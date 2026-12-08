//! Probes and metrics for an orchestrator, on a listener of their own: `/livez`, `/readyz` and
//! `/metrics` (OpenMetrics text). Requests are counted by route template, never by path, so a
//! metric cannot carry an id from a URL. The listener answers nothing else.
use axum::{
    Router,
    extract::{MatchedPath, Request, State},
    http::{StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
    routing::get,
};
use prometheus_client::{
    encoding::{EncodeLabelSet, text::encode},
    metrics::{
        counter::Counter,
        family::Family,
        histogram::{Histogram, exponential_buckets},
        info::Info,
    },
    registry::Registry,
};
use std::{
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Instant,
};

type Result<T> = std::result::Result<T, crate::Error>;

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
struct RequestLabels {
    route: String,
    status: u16,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
struct RouteLabels {
    route: String,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
struct BuildLabels {
    version: &'static str,
    command: &'static str,
}

/// What a service says about itself in `<prefix>_build_info`.
#[derive(Clone, Copy, Debug)]
pub struct Build {
    /// The metric prefix, such as `fms`.
    pub prefix: &'static str,
    /// The service's version.
    pub version: &'static str,
    /// The command or role running, such as `monitor`.
    pub command: &'static str,
}

type Latency = Family<RouteLabels, Histogram, fn() -> Histogram>;

/// A service's probes and metric registry.
pub struct Ops {
    registry: Registry,
    /// `None` when ready, otherwise why not.
    not_ready: Mutex<Option<String>>,
    requests: Family<RequestLabels, Counter>,
    latency: Latency,
}

/// The route label of a request: its matched template, or `unmatched`, never the raw path.
const UNMATCHED: &str = "unmatched";

fn latency_histogram() -> Histogram {
    Histogram::new(exponential_buckets(0.001, 2.5, 10))
}

impl Ops {
    /// A registry with the build info and the HTTP families, plus what `register` adds. Not
    /// ready until [`Ops::ready`].
    pub fn new(build: Build, register: impl FnOnce(&mut Registry)) -> Arc<Self> {
        let mut registry = Registry::with_prefix(build.prefix);
        registry.register("build", "The service's version and command", Info::new(BuildLabels { version: build.version, command: build.command }));
        let requests = Family::<RequestLabels, Counter>::default();
        registry.register("http_requests", "HTTP requests by route template and status", requests.clone());
        let latency: Latency = Family::new_with_constructor(latency_histogram);
        registry.register_with_unit(
            "http_request_duration",
            "HTTP request latency by route template",
            prometheus_client::registry::Unit::Seconds,
            latency.clone(),
        );
        register(&mut registry);
        Arc::new(Self { registry, not_ready: Mutex::new(Some("starting".into())), requests, latency })
    }

    /// Ready: `/readyz` answers 200.
    pub fn ready(&self) {
        self.set(None);
    }

    /// Not ready, and why: `/readyz` answers 503 with the reason.
    pub fn not_ready(&self, reason: &str) {
        self.set(Some(reason.to_owned()));
    }

    fn set(&self, reason: Option<String>) {
        if let Ok(mut r) = self.not_ready.lock() {
            *r = reason;
        }
    }

    fn readiness(&self) -> Option<String> {
        self.not_ready.lock().map_or_else(|_| Some("state poisoned".into()), |r| r.clone())
    }

    fn exposition(&self) -> Result<String> {
        let mut text = String::new();
        encode(&mut text, &self.registry)?;
        Ok(text)
    }

    /// The probe and metrics routes, to serve on a listener of their own.
    pub fn router(self: Arc<Self>) -> Router {
        Router::new()
            .route("/livez", get(|| async { "ok\n" }))
            .route(
                "/readyz",
                get(async |State(ops): State<Arc<Self>>| match ops.readiness() {
                    None => (StatusCode::OK, "ready\n".to_owned()),
                    Some(reason) => (StatusCode::SERVICE_UNAVAILABLE, format!("not ready: {reason}\n")),
                }),
            )
            .route(
                "/metrics",
                get(async |State(ops): State<Arc<Self>>| match ops.exposition() {
                    Ok(text) => ([(header::CONTENT_TYPE, "application/openmetrics-text; version=1.0.0; charset=utf-8")], text).into_response(),
                    Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
                }),
            )
            .with_state(self)
    }
}

/// Bind `addr` and serve the probes and metrics there in the background.
pub async fn listen(addr: SocketAddr, ops: &Arc<Ops>) -> Result<SocketAddr> {
    let listener = tokio::net::TcpListener::bind(addr).await?;
    let local = listener.local_addr()?;
    let app = Arc::clone(ops).router();
    tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, app).await {
            eprintln!("ops listener stopped: {e}");
        }
    });
    Ok(local)
}

/// Axum middleware: count each request and its latency by route template and status.
pub async fn track(State(ops): State<Arc<Ops>>, req: Request, next: Next) -> Response {
    let route = req.extensions().get::<MatchedPath>().map_or(UNMATCHED, MatchedPath::as_str).to_owned();
    let started = Instant::now();
    let response = next.run(req).await;
    ops.latency.get_or_create(&RouteLabels { route: route.clone() }).observe(started.elapsed().as_secs_f64());
    ops.requests.get_or_create(&RequestLabels { route, status: response.status().as_u16() }).inc();
    response
}

/// Resolves on Ctrl-C or, on Unix, SIGTERM: an orchestrator's stop.
pub async fn shutdown() {
    let interrupt = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    {
        let terminate = async {
            match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
                Ok(mut s) => {
                    s.recv().await;
                }
                Err(_) => std::future::pending().await,
            }
        };
        tokio::select! { () = interrupt => {}, () = terminate => {} }
    }
    #[cfg(not(unix))]
    interrupt.await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::Body, http::Request as HttpRequest, middleware};
    use prometheus_client::metrics::gauge::Gauge;
    use tower::ServiceExt;

    const BUILD: Build = Build { prefix: "fms", version: "0.0.0", command: "serve" };

    async fn fetch(app: &Router, path: &str) -> Result<(StatusCode, String)> {
        let res = app.clone().oneshot(HttpRequest::get(path).body(Body::empty())?).await?;
        let status = res.status();
        let bytes = axum::body::to_bytes(res.into_body(), 1 << 20).await?;
        Ok((status, String::from_utf8(bytes.to_vec())?))
    }

    #[tokio::test]
    async fn probes_answer_and_nothing_else_does() -> Result<()> {
        let ops = Ops::new(BUILD, |_| {});
        let app = Arc::clone(&ops).router();
        assert_eq!(fetch(&app, "/livez").await?, (StatusCode::OK, "ok\n".into()));
        assert_eq!(fetch(&app, "/readyz").await?, (StatusCode::SERVICE_UNAVAILABLE, "not ready: starting\n".into()));
        ops.ready();
        assert_eq!(fetch(&app, "/readyz").await?.0, StatusCode::OK);
        ops.not_ready("capture failed");
        assert_eq!(fetch(&app, "/readyz").await?.1, "not ready: capture failed\n");
        for path in ["/", "/api/v1/incidents", "/mcp", "/telemetry"] {
            assert_eq!(fetch(&app, path).await?.0, StatusCode::NOT_FOUND, "{path}");
        }
        Ok(())
    }

    #[tokio::test]
    async fn requests_are_labelled_by_template_never_by_path() -> Result<()> {
        let gauge = Gauge::<i64>::default();
        let ops = Ops::new(BUILD, |r| r.register("incidents", "Incidents loaded", gauge.clone()));
        gauge.set(3);
        let app = Router::new().route("/api/v1/incidents/{id}", get(|| async { "x" })).layer(middleware::from_fn_with_state(Arc::clone(&ops), track));
        fetch(&app, "/api/v1/incidents/H405c").await?;
        fetch(&app, "/premises/P-0042").await?;
        let text = ops.exposition()?;
        assert!(text.contains(r#"fms_build_info{version=""#), "{text}");
        assert!(text.contains(r#"fms_http_requests_total{route="/api/v1/incidents/{id}",status="200"} 1"#), "{text}");
        assert!(text.contains(r#"fms_http_requests_total{route="unmatched",status="404"} 1"#), "{text}");
        assert!(text.contains("fms_http_request_duration_seconds_bucket"), "{text}");
        assert!(text.contains("fms_incidents 3"), "{text}");
        assert!(!text.contains("H405c") && !text.contains("P-0042"), "{text}");
        assert!(text.ends_with("# EOF\n"), "{text}");
        Ok(())
    }
}
