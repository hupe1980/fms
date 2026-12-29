//! Loopback workspaces for feeder replay, live telemetry and individual plant checks.
mod demo;
mod desk;
mod directory;
pub(crate) mod events;
mod explain;
mod mcp;
mod model;
mod plants;
pub(crate) mod webhook;

use axum::{
    Extension, Json, Router,
    extract::{MatchedPath, Path, Query, Request, State},
    http::{HeaderName, HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use clap::{ArgGroup, Args};
use fms_core::evidence::Log;
use fms_service::access::Token;
pub(super) use model::Review;
pub(crate) use model::{Change, Condition};
use prometheus_client::{
    encoding::EncodeLabelSet,
    metrics::{counter::Counter, family::Family, gauge::Gauge},
};
use rmcp::schemars;
use serde::Deserialize;
use serde_json::Value;
use std::{io::Read, path::PathBuf, sync::Arc};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
#[derive(Args)]
#[command(group(ArgGroup::new("source").required(true).args(["demo","log","bundle","plant_check","plant_check_dir"])))]
pub struct Options {
    /// Open a bundled synthetic replay. Omit the case name for the channel outage.
    #[arg(long, value_enum, num_args = 0..=1, default_missing_value = "channel-outage")]
    demo: Option<demo::Case>,
    /// Review a local JSON Lines evidence file. Requires FMS_REVIEW_TOKEN.
    #[arg(long)]
    log: Option<PathBuf>,
    /// Open a feeder model, or replay an export or a monitor's recording directory. Requires FMS_REVIEW_TOKEN.
    #[arg(long, conflicts_with = "feeder")]
    bundle: Option<PathBuf>,
    /// Begin a recording at the file that holds this instant, from the state it states.
    #[arg(long, requires = "bundle")]
    since: Option<jiff::Timestamp>,
    /// Open synthetic plant checks, one file per attempt (up to 128 files). Requires FMS_REVIEW_TOKEN.
    #[arg(long, num_args = 1.., value_name = "FILE", conflicts_with_all = ["feeder", "stations", "webhook", "cursor"])]
    plant_check: Vec<PathBuf>,
    /// Import up to 10,000 top-level .json files, with up to 64 attempts per plant. Requires FMS_REVIEW_TOKEN.
    #[arg(long, value_name = "DIR", conflicts_with_all = ["feeder", "stations", "webhook", "cursor", "expect_sha256"])]
    plant_check_dir: Option<PathBuf>,
    /// Independently recorded SHA-256 of the input bundle or plant-check file.
    #[arg(long, conflicts_with_all = ["demo", "log"])]
    expect_sha256: Option<String>,
    /// Independent head hash for the input file.
    #[arg(long, requires = "log")]
    expect_head: Option<String>,
    /// Feeder identifier for an evidence log (default: Feeder 01). A bundle supplies its own identifier.
    #[arg(long)]
    feeder: Option<String>,
    /// Load a protected station directory from a local JSON manifest. Requires FMS_REVIEW_TOKEN.
    #[arg(long)]
    stations: Option<PathBuf>,
    /// Loopback port (0 chooses an available port).
    #[arg(long, default_value_t = 8787)]
    port: u16,
    /// Listen on every interface, for a container whose port the host publishes on its own
    /// loopback (`127.0.0.1:8787:8787`). Only with --demo and a fixed --port: the desk still
    /// answers only to http://127.0.0.1:PORT.
    #[arg(long, requires = "demo", conflicts_with = "public_origin")]
    bind_all: bool,
    /// External HTTPS origin for incident links behind a DSO reverse proxy. Requires FMS_REVIEW_TOKEN.
    #[arg(long)]
    public_origin: Option<String>,
    /// The header in which the operator's authenticating reverse proxy names the person, such
    /// as X-Forwarded-User. Then every request must carry it besides the token; the desk shows
    /// who is signed in, and stderr gets one access line per API request. Requires FMS_REVIEW_TOKEN.
    #[arg(long, value_name = "NAME")]
    identity_header: Option<HeaderName>,
    /// Administrator-configured webhook recipient. HTTPS or local loopback HTTP.
    #[arg(long, requires = "cursor")]
    webhook: Option<String>,
    /// Persistent delivery checkpoint. Use a separate path per receiver and replay.
    #[arg(long, requires = "webhook")]
    cursor: Option<PathBuf>,
    #[command(flatten)]
    ops: crate::ops::Args,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub(super) struct Outcome {
    outcome: &'static str,
}

/// What `serve` adds to the ops registry.
#[derive(Clone, Default)]
pub(super) struct Metrics {
    incidents: Gauge,
    records: Gauge,
    backlog: Gauge,
    attempts: Family<Outcome, Counter>,
}

impl Metrics {
    fn register(&self, r: &mut prometheus_client::registry::Registry) {
        r.register("incidents", "Incidents in the loaded replay", self.incidents.clone());
        r.register("evidence_records", "Records in the loaded evidence chain", self.records.clone());
        r.register("webhook_backlog", "Incident events not yet delivered to the webhook", self.backlog.clone());
        r.register("webhook_attempts", "Webhook delivery attempts by outcome", self.attempts.clone());
    }
    pub(super) fn attempt(&self, outcome: &'static str) {
        self.attempts.get_or_create(&Outcome { outcome }).inc();
    }
    pub(super) fn backlog(&self, n: usize) {
        self.backlog.set(i64::try_from(n).unwrap_or(i64::MAX));
    }
}

#[derive(Clone)]
struct Access {
    authority: String,
    public: Option<reqwest::Url>,
    token: Option<Token>,
    /// The proxy's identity header, when the desk names its operator.
    identity: Option<HeaderName>,
}

/// The person the operator's proxy signed in, for this request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Operator(pub String);

/// The longest operator name accepted, in bytes.
#[cfg(test)]
const MAX_OPERATOR: usize = fms_service::access::MAX_NAME;

/// The operator `value` names: printable, not blank, at most 128 bytes.
fn operator(value: &HeaderValue) -> Option<Operator> {
    fms_service::access::person(value.to_str().ok()?).map(Operator)
}

/// `GET /api/v1/session`: who the proxy signed in, or `null` when the desk names nobody.
async fn session(operator: Option<Extension<Operator>>) -> Json<Value> {
    Json(serde_json::json!({"operator": operator.map(|Extension(o)| o.0)}))
}
/// W3C Trace Context on REST: a request that belongs to a trace is answered with the
/// server's span in `traceresponse`; a request without one starts none.
pub(crate) async fn trace_context(req: Request, next: Next) -> Response {
    let trace = req.headers().get("traceparent").and_then(|v| v.to_str().ok()).and_then(events::Trace::parse);
    let mut response = next.run(req).await;
    if let Some(t) = trace {
        let span = events::Trace::span(t.trace_id, &uuid::Uuid::new_v4().to_string());
        if let Ok(value) = HeaderValue::from_str(&span.traceparent()) {
            response.headers_mut().insert("traceresponse", value);
        }
    }
    response
}

async fn gate(State(access): State<Access>, mut req: Request, next: Next) -> Response {
    let host = req.headers().get(header::HOST).and_then(|x| x.to_str().ok()).unwrap_or("");
    if host != access.authority && !access.public.as_ref().is_some_and(|u| u.authority() == host) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if let Some(origin) = req.headers().get(header::ORIGIN)
        && !(origin.to_str().ok() == Some(&format!("http://{}", access.authority))
            || access.public.as_ref().is_some_and(|u| Some(u.origin().ascii_serialization().as_str()) == origin.to_str().ok()))
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    if let Some(wanted) = &access.token {
        let h = req.headers().get(header::AUTHORIZATION).and_then(|h| h.to_str().ok()).unwrap_or("");
        let basic = h.strip_prefix("Basic ").and_then(|v| STANDARD.decode(v).ok()).and_then(|v| String::from_utf8(v).ok());
        let candidate = h.strip_prefix("Bearer ").or_else(|| basic.as_deref().and_then(|s| s.strip_prefix("operator:")));
        if !candidate.is_some_and(|c| wanted.matches(c)) {
            return (StatusCode::UNAUTHORIZED, [(header::WWW_AUTHENTICATE, "Basic realm=\"FMS review\"")]).into_response();
        }
    }
    let mut named = None;
    if let Some(name) = &access.identity {
        let Some(value) = req.headers().get(name) else {
            return (StatusCode::UNAUTHORIZED, "Sign in through the operator's proxy: it names the person in the identity header.").into_response();
        };
        let Some(op) = operator(value) else {
            return (StatusCode::BAD_REQUEST, "The identity header must name one person: 1 to 128 printable characters.").into_response();
        };
        req.extensions_mut().insert(op.clone());
        named = Some(op);
    }
    let route = req.extensions().get::<MatchedPath>().map(|m| m.as_str().to_owned());
    let method = req.method().clone();
    let mut res = next.run(req).await;
    if let (Some(Operator(who)), Some(route)) = (&named, route.filter(|r| r.starts_with("/api/") || r == "/mcp")) {
        eprintln!("access operator={} method={method} route={route} status={}", fms_service::access::logfmt(who), res.status().as_u16());
    }
    res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res.headers_mut().insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; style-src 'self'; script-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'"),
    );
    res.headers_mut().insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    res
}
async fn openapi() -> impl axum::response::IntoResponse {
    ([(header::CONTENT_TYPE, "application/json")], include_str!("../../openapi.json"))
}

pub(super) fn telemetry_router(
    addr: std::net::SocketAddr,
    token: &str,
    identity: Option<HeaderName>,
    state: tokio::sync::watch::Receiver<crate::monitor::Snapshot>,
) -> Router {
    let auth = Access { authority: addr.to_string(), public: None, token: Some(Token::new(token)), identity };
    let directory = state.clone();
    let series = state.clone();
    Router::new()
        .route("/api/v1/trends", get(async move || Json(directory.borrow().trend_directory())))
        .route(
            "/api/v1/trends/series",
            get(async move |Query(channel): Query<crate::trends::Channel>| series.borrow().trend_series(&channel).map(Json).ok_or(StatusCode::NOT_FOUND)),
        )
        .route("/", get(|| async { axum::response::Redirect::temporary("/telemetry") }))
        .route("/telemetry", get(desk::shell))
        .route("/openapi.json", get(openapi))
        .route("/api/v1/telemetry", get(async move || Json(state.borrow().clone())))
        .route("/api/v1/session", get(session))
        .route("/assets/{file}", get(desk::asset))
        .layer(middleware::from_fn_with_state(auth, gate))
        .layer(middleware::from_fn(trace_context))
}

#[derive(Deserialize, Default)]
struct Page {
    #[serde(default)]
    offset: usize,
    #[serde(default)]
    q: String,
}
async fn list(State(s): State<Arc<Review>>, Query(p): Query<Page>) -> Json<Value> {
    Json(s.list(p.offset, &p.q))
}
#[derive(Deserialize, rmcp::schemars::JsonSchema)]
pub(super) struct PremisesQuery {
    /// Exact, case-sensitive premises ID in the loaded register.
    premises: Option<String>,
    #[serde(default)]
    q: String,
    node: Option<String>,
    #[serde(default)]
    offset: usize,
}
async fn premises(State(s): State<Arc<Review>>, Query(p): Query<PremisesQuery>) -> std::result::Result<Json<Value>, StatusCode> {
    s.premises(&p).map(Json).ok_or(StatusCode::NOT_FOUND)
}
async fn coverage(State(s): State<Arc<Review>>) -> std::result::Result<Json<Value>, StatusCode> {
    s.coverage.as_ref().map(|c| Json(serde_json::json!(c))).ok_or(StatusCode::NOT_FOUND)
}
async fn trend_directory(State(s): State<Arc<Review>>) -> std::result::Result<Json<Value>, StatusCode> {
    let trends = s.trends.as_ref().ok_or(StatusCode::NOT_FOUND)?;
    Ok(Json(trends.directory(&s.feeder, s.log.head(), s.input_sha256.as_deref())))
}
async fn trend_series(State(s): State<Arc<Review>>, Query(channel): Query<crate::trends::Channel>) -> std::result::Result<Json<Value>, StatusCode> {
    let trends = s.trends.as_ref().ok_or(StatusCode::NOT_FOUND)?;
    trends.series(&channel, &s.feeder, s.log.head(), s.input_sha256.as_deref()).map(Json).ok_or(StatusCode::NOT_FOUND)
}
async fn detail(State(s): State<Arc<Review>>, Path(id): Path<String>, Query(p): Query<Page>) -> std::result::Result<Json<Value>, StatusCode> {
    s.find(&id).map(|i| Json(s.detail(i, p.offset))).ok_or(StatusCode::NOT_FOUND)
}
/// `GET /api/v1/incidents/{id}/explanation`: why the incident's limit is what it is, read from its record.
async fn explanation(State(s): State<Arc<Review>>, Path(id): Path<String>) -> std::result::Result<Json<Value>, StatusCode> {
    s.find(&id).map(|i| Json(explain::explain(&s, i))).ok_or(StatusCode::NOT_FOUND)
}
fn default_feeder() -> String {
    "Feeder 01".into()
}

pub async fn serve(mut opt: Options) -> Result<()> {
    let metrics = Metrics::default();
    let ops = crate::ops::new("serve", |r| metrics.register(r));
    crate::ops::listen(&std::mem::take(&mut opt.ops), &ops).await?;
    let token = fms_service::secret("FMS_REVIEW_TOKEN")?;
    if (opt.demo.is_none() || opt.public_origin.is_some() || opt.stations.is_some() || opt.identity_header.is_some()) && token.is_none() {
        return Err("Set FMS_REVIEW_TOKEN before serving private data or a public origin".into());
    }
    if opt.bind_all && opt.port == 0 {
        return Err("--bind-all needs a fixed --port: the host publishes that port on its loopback".into());
    }
    let listener = tokio::net::TcpListener::bind((if opt.bind_all { "0.0.0.0" } else { "127.0.0.1" }, opt.port)).await?;
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], listener.local_addr()?.port()));
    let public = opt.public_origin.as_deref().map(reqwest::Url::parse).transpose()?;
    if public.as_ref().is_some_and(|u| {
        u.scheme() != "https" || !u.username().is_empty() || u.password().is_some() || u.path() != "/" || u.query().is_some() || u.fragment().is_some()
    }) {
        return Err("Public origin must be a bare HTTPS origin".into());
    }
    let base = public.as_ref().map(|u| u.origin().ascii_serialization()).unwrap_or_else(|| format!("http://{addr}"));
    let auth = Access { public, authority: addr.to_string(), token: token.map(|t| Token::new(t.expose())), identity: opt.identity_header.clone() };
    let initial_demo = opt.demo.and_then(demo::Case::plant);
    let plant_workspace = !opt.plant_check.is_empty() || opt.plant_check_dir.is_some() || initial_demo.is_some();
    let plant_entry = if opt.plant_check_dir.is_some() { "/plants" } else { "/plant-check" };
    let (app, investigation) = if plant_workspace {
        if opt.feeder.is_some() || opt.stations.is_some() || opt.webhook.is_some() {
            return Err("Feeder labels, station directories and incident webhooks require a feeder workspace".into());
        }
        (
            plants::routes(&opt.plant_check, opt.plant_check_dir.as_deref(), initial_demo, opt.expect_sha256.as_deref(), None)?
                .route("/", get(move || async move { axum::response::Redirect::temporary(plant_entry) })),
            None,
        )
    } else {
        feeder_router(opt, &format!("http://{addr}"), &base, &metrics)?
    };
    let app = app
        .route("/openapi.json", get(openapi))
        .route("/api/v1/session", get(session))
        .route("/assets/{file}", get(desk::asset))
        .layer(middleware::from_fn_with_state(auth, gate))
        .layer(middleware::from_fn(trace_context))
        .layer(middleware::from_fn_with_state(Arc::clone(&ops), crate::ops::track));
    eprintln!("FMS operator workspace at http://{addr}/");
    if plant_workspace {
        eprintln!("Open the plant workspace at {base}{plant_entry}");
    } else if let Some(url) = investigation {
        eprintln!("Investigate partial delivery at {url}");
    }
    ops.ready();
    axum::serve(listener, app).with_graceful_shutdown(crate::ops::shutdown()).await?;
    Ok(())
}

fn feeder_router(opt: Options, local: &str, base: &str, metrics: &Metrics) -> Result<(Router, Option<String>)> {
    let mut review = if let Some(path) = &opt.bundle {
        crate::intake::review_bundle(path, opt.expect_sha256.as_deref(), opt.since).map_err(|e| format!("{}: {e}", path.display()))?
    } else if let Some(case) = opt.demo {
        case.load(opt.feeder)?
    } else {
        let path = opt.log.as_ref().ok_or("missing replay source")?;
        let mut text = String::new();
        const MAX: u64 = 128 * 1024 * 1024;
        std::fs::File::open(path)?.take(MAX + 1).read_to_string(&mut text)?;
        if text.len() as u64 > MAX {
            return Err("Replay exceeds 128 MiB".into());
        }
        let log = Log::from_jsonl(&text)?;
        if opt.expect_head.as_ref().is_some_and(|h| h != log.head()) {
            return Err("Expected head differs from the replay head; verify the input file".into());
        }
        Review::build(log, opt.feeder.unwrap_or_else(default_feeder), false, opt.expect_head.is_some())
    };
    if opt.expect_sha256.is_some() {
        review.integrity = "Expected input digest matched";
    }
    if let Some(path) = &opt.stations {
        review.directory = Some(directory::Directory::load(path, &review.feeder).map_err(|err| format!("{}: {err}", path.display()))?);
    }
    if let Some(directory) = &review.directory {
        directory.check_local_origin(local, base)?;
    }
    review.has_plant_reviews = opt.demo.is_some();
    metrics.incidents.set(i64::try_from(review.incidents.len()).unwrap_or(i64::MAX));
    metrics.records.set(i64::try_from(review.log.records().len()).unwrap_or(i64::MAX));
    let s = Arc::new(review);
    let tools = s.clone();
    // Behind the access gate and the Host check below.
    let mcp = fms_service::mcp::service(move || Ok(mcp::Tools::new(tools.clone())));
    let app = Router::new()
        .route("/", get(desk::shell))
        .route(
            "/stations",
            get(async |State(s): State<Arc<Review>>| {
                s.directory.as_ref().ok_or(StatusCode::NOT_FOUND)?;
                Ok::<_, StatusCode>(desk::shell().await)
            }),
        )
        .route(
            "/api/v1/stations",
            get(async |State(s): State<Arc<Review>>| s.directory.as_ref().map(|d| Json(serde_json::json!(d))).ok_or(StatusCode::NOT_FOUND)),
        )
        .route("/master-data", get(desk::shell))
        .route("/configuration", get(desk::shell))
        .route("/control-profile", get(desk::shell))
        .route("/incidents", get(desk::shell))
        .route("/api/v1/feeder", get(async |State(s): State<Arc<Review>>| Json(s.feeder_view())))
        .route("/api/v1/premises", get(premises))
        .route("/incidents/{id}", get(desk::incident))
        .route("/api/v1/incidents", get(list))
        .route("/api/v1/replay/coverage", get(coverage))
        .route("/api/v1/trends", get(trend_directory))
        .route("/api/v1/trends/series", get(trend_series))
        .route("/api/v1/incidents/{id}", get(detail))
        .route("/api/v1/incidents/{id}/explanation", get(explanation))
        .route_service("/mcp", mcp)
        .with_state(s.clone());
    let app =
        if s.has_plant_reviews { app.merge(plants::routes(&[], None, Some(crate::plant_check::PlantCase::Response), None, Some(&s.feeder))?) } else { app };
    let investigation = s.featured_incident.as_ref().map(|id| format!("{base}/incidents/{id}?head={}&input=log", s.log.head()));
    if let (Some(url), Some(cursor)) = (opt.webhook, opt.cursor) {
        webhook::start(s, url, cursor, base.to_owned(), metrics.clone())?;
    }
    Ok((app, investigation))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tower::ServiceExt;

    #[test]
    fn an_operator_is_one_printable_name_of_bounded_length() {
        let named = |v: &str| HeaderValue::from_str(v).ok().and_then(|v| operator(&v));
        assert_eq!(named("jana.schulz"), Some(Operator("jana.schulz".into())));
        assert_eq!(named(&"x".repeat(MAX_OPERATOR)).map(|o| o.0.len()), Some(MAX_OPERATOR));
        for bad in ["", "  ", "tab\there", &"x".repeat(MAX_OPERATOR + 1)] {
            assert_eq!(named(bad), None, "{bad:?}");
        }
        assert_eq!(HeaderValue::from_bytes(b"jana\nadmin").ok().and_then(|v| operator(&v)), None, "no forged access line");
    }

    #[tokio::test]
    async fn with_an_identity_header_every_request_names_its_operator() {
        let access =
            Access { authority: "127.0.0.1:1".into(), public: None, token: Some(Token::new("t")), identity: Some(HeaderName::from_static("x-forwarded-user")) };
        let app = Router::new().route("/api/v1/session", get(session)).layer(middleware::from_fn_with_state(access, gate));
        let call = |user: Option<&'static str>| {
            let mut r = axum::http::Request::builder().uri("/api/v1/session").header(header::HOST, "127.0.0.1:1").header(header::AUTHORIZATION, "Bearer t");
            if let Some(u) = user {
                r = r.header("x-forwarded-user", u);
            }
            app.clone().oneshot(r.body(axum::body::Body::empty()).unwrap_or_default())
        };
        assert_eq!(call(None).await.map(|r| r.status()).ok(), Some(StatusCode::UNAUTHORIZED));
        assert_eq!(call(Some(" ")).await.map(|r| r.status()).ok(), Some(StatusCode::BAD_REQUEST));
        let ok = call(Some("jana.schulz")).await.ok();
        assert_eq!(ok.as_ref().map(|r| r.status()), Some(StatusCode::OK));
        let body = match ok {
            Some(r) => axum::body::to_bytes(r.into_body(), 1024).await.unwrap_or_default(),
            None => Default::default(),
        };
        assert_eq!(serde_json::from_slice::<Value>(&body).ok(), Some(serde_json::json!({"operator": "jana.schulz"})));
    }
}
