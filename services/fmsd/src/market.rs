//! `fmsd market` (spec 044, after 041): the grid operator's one listener for its market
//! partners, TLS 1.3 only.
//!
//! - `GET /api/v1/flex/register` serves `flex-register@1` to a pinned client certificate: a
//!   provider sees its own entry and units, the operator the whole register. Without a
//!   certificate the answer is 401, with one of the issuer that is not pinned 403; a foreign
//!   issuer's certificate fails the handshake.
//! - `POST /api/v1/events` takes the aggregators' `flex-offer@1` and `flex-prognosis@1`
//!   CloudEvents, signed with Standard Webhooks (G8). The provider whose secret verifies is the
//!   sender; the document must come from its UFTP domain. Accepted events go to the
//!   [inbox], deduplicated on (sender, `source`, `id`). Nothing is ordered because
//!   an event arrived: ordering stays the planner's command.
use crate::inbox::{self, Admission, Inbox, Stored};
use crate::profiles::register::{self, Register};
use crate::{hex, review::webhook};
use axum::{
    Extension, Json, Router,
    body::Body,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use clap::Args;
use hyper_util::{rt::TokioIo, server::conn::auto, service::TowerToHyperService};
use prometheus_client::{
    encoding::EncodeLabelSet,
    metrics::{counter::Counter, family::Family, gauge::Gauge},
};
use rustls::{
    RootCertStore, ServerConfig,
    pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
    server::WebPkiClientVerifier,
};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use standardwebhooks::Webhook;
use std::{collections::BTreeMap, net::SocketAddr, path::PathBuf, sync::Arc};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;
/// The largest event body accepted.
const MAX_EVENT_BYTES: usize = 1024 * 1024;
/// Standard Webhooks' tolerance, either way of fms's clock.
const TOLERANCE_SECONDS: i64 = 300;
/// Where each problem `type` is explained.
const PROBLEMS: &str = "https://hupe1980.github.io/fms/docs/problems/";
/// Every problem code this service answers with; each has a section on the problems page.
const CODES: [&str; 8] = [
    "unauthenticated",
    "invalid-event",
    "conflict",
    "too-large",
    "unsupported-media-type",
    "inbox-unavailable",
    "certificate-required",
    "certificate-not-pinned",
];

#[derive(Args)]
pub(super) struct Options {
    /// The operator's flex-register@1 document.
    #[arg(long)]
    register: PathBuf,
    /// The parties: `{"parties": [{"id": "operator" or a provider id, "certificates": [SHA-256 …],
    /// "webhook_secret_env": VAR}]}`. A certificate is pinned by the SHA-256 of its DER; VAR
    /// names the environment variable holding a provider's whsec_ secrets.
    #[arg(long)]
    parties: PathBuf,
    /// A directory with the issuer of client certificates (ca.pem) and the service's own
    /// certificate chain (cert.pem) and key (key.pem).
    #[arg(long)]
    tls_dir: PathBuf,
    /// The address to listen on, such as 0.0.0.0:8443.
    #[arg(long)]
    listen: SocketAddr,
    /// The inbox for delivered events (JSON Lines, appended). Without it, POST /api/v1/events
    /// is not served.
    #[arg(long, value_name = "FILE")]
    inbox: Option<PathBuf>,
    #[command(flatten)]
    ops: crate::ops::Args,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
struct Outcome {
    outcome: &'static str,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Parties {
    parties: Vec<PartyEntry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PartyEntry {
    id: String,
    #[serde(default)]
    certificates: Vec<String>,
    #[serde(default)]
    webhook_secret_env: Option<String>,
}

/// Who a connection's certificate is pinned to.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Party {
    Operator,
    Provider(String),
}

/// What a connection presented.
#[derive(Clone, Debug)]
enum Peer {
    Pinned(Party),
    Unpinned,
    Anonymous,
}

/// A provider that may deliver events.
struct Sender {
    id: String,
    uftp_domain: String,
    keys: Vec<Webhook>,
}

/// What the routes share.
struct Market {
    register: Register,
    senders: Vec<Sender>,
    inbox: Option<Inbox>,
    deliveries: Family<Outcome, Counter>,
    held: Gauge,
}

impl Market {
    fn count(&self, outcome: &'static str) {
        self.deliveries.get_or_create(&Outcome { outcome }).inc();
    }
}

fn read(path: &PathBuf) -> Result<Vec<u8>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(format!("{}: more than 16 MiB", path.display()).into());
    }
    Ok(bytes)
}

/// The register, the pins and the senders, checked against each other: every party is the
/// operator or a listed provider, once; every fingerprint is a SHA-256 and pinned once; every
/// secret variable is set and holds one to four whsec_ secrets; a sender needs an inbox.
fn load(o: &Options, env: impl Fn(&str) -> Option<String>) -> Result<(Register, BTreeMap<String, Party>, Vec<Sender>)> {
    let r = register::read(serde_json::from_slice(&read(&o.register)?)?).map_err(|e| format!("{}: {e}", o.register.display()))?;
    let at = o.parties.display();
    let p: Parties = serde_json::from_slice(&read(&o.parties)?).map_err(|e| format!("{at}: {e}"))?;
    let mut pins = BTreeMap::new();
    let mut senders = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for entry in p.parties {
        if !seen.insert(entry.id.clone()) {
            return Err(format!("{at}: {} is listed twice", entry.id).into());
        }
        let party = if entry.id == "operator" {
            Party::Operator
        } else if r.providers.iter().any(|p| p.id == entry.id) {
            Party::Provider(entry.id.clone())
        } else {
            return Err(format!("{at}: {} is neither the operator nor a listed provider", entry.id).into());
        };
        for certificate in &entry.certificates {
            let fingerprint = certificate.to_ascii_lowercase();
            if fingerprint.len() != 64 || !fingerprint.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(format!("{at}: {certificate} is not a SHA-256 fingerprint").into());
            }
            if pins.insert(fingerprint.clone(), party.clone()).is_some() {
                return Err(format!("{at}: {fingerprint} is pinned twice").into());
            }
        }
        if let Some(var) = &entry.webhook_secret_env {
            let Party::Provider(id) = &party else {
                return Err(format!("{at}: only a provider delivers events; the operator has no webhook secret").into());
            };
            if o.inbox.is_none() {
                return Err(format!("{at}: {id} has a webhook secret, but no --inbox keeps what it delivers").into());
            }
            let value = env(var).ok_or_else(|| format!("{at}: {var} is not set"))?;
            let keys = webhook::signers(var, &value)?;
            let uftp_domain = r.providers.iter().find(|p| &p.id == id).map(|p| p.uftp_domain.clone()).unwrap_or_default();
            senders.push(Sender { id: id.clone(), uftp_domain, keys });
        }
    }
    Ok((r, pins, senders))
}

fn tls(o: &Options) -> Result<ServerConfig> {
    let pem = |name: &str| o.tls_dir.join(name);
    let mut roots = RootCertStore::empty();
    for ca in CertificateDer::pem_file_iter(pem("ca.pem"))? {
        roots.add(ca?)?;
    }
    let chain = CertificateDer::pem_file_iter(pem("cert.pem"))?.collect::<std::result::Result<Vec<_>, _>>()?;
    let key = PrivateKeyDer::from_pem_file(pem("key.pem"))?;
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    // A certificate is optional at the handshake: the events route authenticates by signature,
    // the register route answers only a pinned one. One that is presented must chain to ca.pem.
    let verifier = WebPkiClientVerifier::builder_with_provider(Arc::new(roots), Arc::clone(&provider)).allow_unauthenticated().build()?;
    let mut config = ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_client_cert_verifier(verifier)
        .with_single_cert(chain, key)?;
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(config)
}

/// An RFC 9457 problem document; `code` is the anchor of its explanation.
fn problem(status: StatusCode, code: &str, title: &str, detail: &str) -> Response {
    debug_assert!(CODES.contains(&code), "{code} is not explained on the problems page");
    let body = json!({"type": format!("{PROBLEMS}#{code}"), "title": title, "status": status.as_u16(), "detail": detail});
    (status, [(header::CONTENT_TYPE, "application/problem+json"), (header::CACHE_CONTROL, "no-store")], body.to_string()).into_response()
}

async fn document(State(market): State<Arc<Market>>, Extension(peer): Extension<Peer>) -> Response {
    let party = match peer {
        Peer::Pinned(party) => party,
        Peer::Unpinned => {
            return problem(StatusCode::FORBIDDEN, "certificate-not-pinned", "Certificate not pinned", "this certificate is not pinned to a party");
        }
        Peer::Anonymous => {
            return problem(StatusCode::UNAUTHORIZED, "certificate-required", "Certificate required", "the register is served to a pinned client certificate");
        }
    };
    let body = match &party {
        Party::Operator => Some(market.register.clone()),
        Party::Provider(id) => market.register.view(id),
    };
    match body {
        Some(r) => ([(header::CACHE_CONTROL, "no-store")], Json(serde_json::to_value(r).unwrap_or_default())).into_response(),
        None => problem(StatusCode::FORBIDDEN, "certificate-not-pinned", "Certificate not pinned", "the register no longer lists this party"),
    }
}

/// Which sender signed, or why none did. Checked before the body is parsed.
fn authenticate<'a>(senders: &'a [Sender], headers: &HeaderMap, body: &[u8], now: i64) -> std::result::Result<&'a Sender, String> {
    for name in ["webhook-id", "webhook-timestamp", "webhook-signature"] {
        if headers.get(name).is_none() {
            return Err(format!("{name} is missing: sign the delivery with Standard Webhooks"));
        }
    }
    let ts = headers.get("webhook-timestamp").and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<i64>().ok());
    match ts {
        None => return Err("webhook-timestamp is not a number of seconds".into()),
        Some(ts) if (now - ts).abs() > TOLERANCE_SECONDS => {
            return Err(format!("webhook-timestamp is {} s from fms's clock; at most {TOLERANCE_SECONDS} s are accepted", now - ts));
        }
        Some(_) => {}
    }
    senders
        .iter()
        .find(|s| s.keys.iter().any(|k| k.verify_with_timestamp(body, headers, now).is_ok()))
        .ok_or_else(|| "the signature does not verify under any provider's secret".into())
}

async fn deliver(State(market): State<Arc<Market>>, headers: HeaderMap, body: Body) -> Response {
    let refused = |status, code, title, detail: &str| {
        market.count(if status == StatusCode::UNAUTHORIZED { "unauthenticated" } else { "refused" });
        problem(status, code, title, detail)
    };
    let media = headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or_default();
    let media = media.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
    if media != "application/cloudevents+json" && media != "application/json" {
        return refused(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "unsupported-media-type",
            "Unsupported media type",
            "send one structured CloudEvent as application/cloudevents+json",
        );
    }
    let Ok(bytes) = axum::body::to_bytes(body, MAX_EVENT_BYTES).await else {
        return refused(StatusCode::PAYLOAD_TOO_LARGE, "too-large", "Event too large", "an event may have at most 1 MiB");
    };
    let now = jiff::Timestamp::now();
    let sender = match authenticate(&market.senders, &headers, &bytes, now.as_second()) {
        Ok(s) => s,
        Err(detail) => return refused(StatusCode::UNAUTHORIZED, "unauthenticated", "Not authenticated", &detail),
    };
    let event: Value = match serde_json::from_slice(&bytes) {
        Ok(v @ Value::Object(_)) => v,
        _ => return refused(StatusCode::UNPROCESSABLE_ENTITY, "invalid-event", "Invalid event", "the body is not one JSON object"),
    };
    match inbox::admit(&event, &sender.uftp_domain) {
        Ok(Admission::Ignored) => {
            market.count("ignored");
            return (StatusCode::ACCEPTED, Json(json!({"outcome": "ignored", "kept": false}))).into_response();
        }
        Ok(Admission::Consumed) => {}
        Err(r) => return refused(StatusCode::UNPROCESSABLE_ENTITY, "invalid-event", "Invalid event", &r.0),
    }
    let Some(inbox) = &market.inbox else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let received = jiff::Timestamp::from_second(now.as_second()).unwrap_or(now);
    match inbox.offer(&sender.id, &event, received) {
        Ok(Stored::Accepted) => {
            market.count("accepted");
            market.held.set(i64::try_from(inbox.len()).unwrap_or(i64::MAX));
            (StatusCode::ACCEPTED, Json(json!({"outcome": "accepted", "kept": true}))).into_response()
        }
        Ok(Stored::Duplicate) => {
            market.count("duplicate");
            (StatusCode::OK, Json(json!({"outcome": "duplicate", "kept": true}))).into_response()
        }
        Ok(Stored::Conflict) => {
            market.count("conflict");
            problem(StatusCode::CONFLICT, "conflict", "Conflict", "another event was delivered under this source and id; the first is kept")
        }
        Err(e) => {
            market.count("unavailable");
            eprintln!("market: the inbox refused an append: {e}");
            problem(StatusCode::SERVICE_UNAVAILABLE, "inbox-unavailable", "Inbox unavailable", "the event could not be stored; deliver it again")
        }
    }
}

pub(super) async fn serve(mut o: Options) -> Result<()> {
    let connections = Family::<Outcome, Counter>::default();
    let deliveries = Family::<Outcome, Counter>::default();
    let held = Gauge::default();
    let ops = crate::ops::Ops::new("market", |r| {
        r.register("market_connections", "Market connections by outcome", connections.clone());
        r.register("market_deliveries", "Event deliveries by outcome", deliveries.clone());
        r.register("market_inbox_events", "Events held in the inbox", held.clone());
    });
    crate::ops::listen(&std::mem::take(&mut o.ops), &ops).await?;
    let (register, pins, senders) = load(&o, |var| std::env::var(var).ok())?;
    let inbox = o.inbox.as_deref().map(Inbox::open).transpose()?;
    if let Some(i) = &inbox {
        held.set(i64::try_from(i.len()).unwrap_or(i64::MAX));
    }
    let acceptor = TlsAcceptor::from(Arc::new(tls(&o)?));
    let listener = TcpListener::bind(o.listen).await?;
    let events = match (&o.inbox, &inbox) {
        (Some(path), Some(i)) => format!("events from {} providers into {} ({} held)", senders.len(), path.display(), i.len()),
        _ => "no inbox".to_owned(),
    };
    let served_events = inbox.is_some();
    eprintln!("fmsd market at https://{}: register for {} pinned certificates; {events}", listener.local_addr()?, pins.len());
    let market = Arc::new(Market { register, senders, inbox, deliveries, held });
    let pins = Arc::new(pins);
    let mut routes = Router::new().route("/api/v1/flex/register", get(document));
    if served_events {
        routes = routes.route("/api/v1/events", post(deliver));
    }
    let routes = routes.with_state(market);
    ops.ready();
    let stop = crate::ops::shutdown();
    tokio::pin!(stop);
    let mut open = tokio::task::JoinSet::new();
    loop {
        let (stream, peer) = tokio::select! {
            () = &mut stop => break,
            accepted = listener.accept() => accepted?,
        };
        while open.try_join_next().is_some() {}
        let (acceptor, pins, ops, connections, routes) = (acceptor.clone(), Arc::clone(&pins), Arc::clone(&ops), connections.clone(), routes.clone());
        let count = move |outcome| connections.get_or_create(&Outcome { outcome }).inc();
        open.spawn(async move {
            let Ok(Ok(tls)) = tokio::time::timeout(std::time::Duration::from_secs(10), acceptor.accept(stream)).await else {
                count("handshake-refused");
                eprintln!("market: {peer}: handshake refused");
                return;
            };
            let fingerprint = tls.get_ref().1.peer_certificates().and_then(|c| c.first()).map(|leaf| hex(&Sha256::digest(leaf)));
            let who = match fingerprint.as_ref().map(|f| pins.get(f)) {
                Some(Some(party)) => Peer::Pinned(party.clone()),
                Some(None) => Peer::Unpinned,
                None => Peer::Anonymous,
            };
            count(match who {
                Peer::Pinned(_) => "pinned",
                Peer::Unpinned => "unpinned",
                Peer::Anonymous => "anonymous",
            });
            let app = routes
                .layer(Extension(who))
                .layer(axum::middleware::from_fn(crate::review::trace_context))
                .layer(axum::middleware::from_fn_with_state(ops, crate::ops::track));
            let served = auto::Builder::new(hyper_util::rt::TokioExecutor::new()).serve_connection(TokioIo::new(tls), TowerToHyperService::new(app)).await;
            if let Err(e) = served {
                eprintln!("market: {peer}: {e}");
            }
        });
    }
    // Stop accepting, then give open connections ten seconds to finish.
    let _ = tokio::time::timeout(std::time::Duration::from_secs(10), async { while open.join_next().await.is_some() {} }).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine as _, engine::general_purpose::STANDARD};

    fn sender(secret: &str, id: &str) -> Sender {
        Sender { id: id.into(), uftp_domain: "agr.example".into(), keys: webhook::signers("V", secret).unwrap_or_default() }
    }

    fn signed(key: &Webhook, id: &str, ts: i64, body: &[u8]) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert("webhook-id", id.parse().unwrap_or(header::HeaderValue::from_static("x")));
        h.insert("webhook-timestamp", ts.to_string().parse().unwrap_or(header::HeaderValue::from_static("0")));
        let sig = key.sign(id, ts, body).unwrap_or_default();
        h.insert("webhook-signature", sig.parse().unwrap_or(header::HeaderValue::from_static("x")));
        h
    }

    #[test]
    fn the_sender_is_the_provider_whose_secret_verifies_within_300_seconds() -> Result<()> {
        let a = format!("whsec_{}", STANDARD.encode([1u8; 32]));
        let b = format!("whsec_{}", STANDARD.encode([2u8; 32]));
        let rotated = format!("whsec_{}", STANDARD.encode([3u8; 32]));
        let senders = [sender(&a, "A"), sender(&format!("{rotated} {b}"), "B")];
        let body = br#"{"id":"o-1"}"#;
        let now = 1_764_500_000;
        let (ka, kb, kr) = (Webhook::new(&a)?, Webhook::new(&b)?, Webhook::new(&rotated)?);
        assert_eq!(authenticate(&senders, &signed(&ka, "m1", now, body), body, now).map(|s| s.id.as_str()), Ok("A"));
        assert_eq!(authenticate(&senders, &signed(&kb, "m1", now, body), body, now).map(|s| s.id.as_str()), Ok("B"));
        assert_eq!(authenticate(&senders, &signed(&kr, "m1", now, body), body, now).map(|s| s.id.as_str()), Ok("B"), "either secret of a rotation");
        assert!(authenticate(&senders, &signed(&ka, "m1", now, body), b"{}", now).is_err_and(|e| e.contains("does not verify")), "the body is signed");
        assert!(authenticate(&senders, &signed(&ka, "m1", now - 301, body), body, now).is_err_and(|e| e.contains("301 s")));
        assert!(authenticate(&senders, &signed(&ka, "m1", now + 301, body), body, now).is_err_and(|e| e.contains("-301 s")));
        assert!(authenticate(&senders, &signed(&ka, "m1", now - 300, body), body, now).is_ok());
        assert!(authenticate(&senders, &HeaderMap::new(), body, now).is_err_and(|e| e.contains("webhook-id is missing")));
        let stranger = Webhook::from_bytes(vec![9u8; 32])?;
        let refused = authenticate(&senders, &signed(&stranger, "m1", now, body), body, now).err().unwrap_or_default();
        assert!(!refused.contains('A') && !refused.contains(&a), "no party or secret in the detail: {refused}");
        Ok(())
    }

    #[test]
    fn every_problem_code_is_explained_on_the_problems_page() {
        let page = include_str!("../../../site/content/docs/problems.md");
        for code in CODES {
            assert!(page.contains(&format!("\n## {code}\n")), "{code}");
        }
    }

    #[test]
    fn problems_are_rfc_9457_documents() {
        let r = problem(StatusCode::CONFLICT, "conflict", "Conflict", "kept the first");
        assert_eq!(r.status(), StatusCode::CONFLICT);
        assert_eq!(r.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()), Some("application/problem+json"));
    }
}
