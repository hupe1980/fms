//! The commissioned sender against energy-api's Control Measures router over mutual TLS.
#![cfg(feature = "control-measures")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use energy_api::models::electricity::{CommandControl, LocationId};
use energy_api::server::control_measures::{ControlMeasuresHandler, router};
use energy_api::transport::content_security::{self, SignedInputs};
use fms_adapters::msb::client::{MsbConfig, Sender};
use fms_adapters::msb::{Order, Reply};
use fms_core::engine::{Engine, Input, Output};
use fms_core::grid::{GridSpec, Line, Topology, Transformer};
use fms_core::model::{Connection, ControlMode, Device, DeviceKind, SrId};
use fms_core::receipt::{Receipt, Stage};
use fms_core::rules::RuleSet;
use fms_core::state::{Measurement, Profile, Reading};
use fms_core::units::Kw;
use jiff::{SignedDuration, Timestamp};
use rcgen::{BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair, KeyUsagePurpose};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn write(path: &Path, text: &str, mode: u32) {
    let mut options = std::fs::File::options();
    options.create_new(true).write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, mode);
    options.open(path).unwrap().write_all(text.as_bytes()).unwrap();
}

struct Pki {
    dir: tempfile::TempDir,
    server: (String, String),
    signing_public: String,
}

/// One issuer; a server leaf for 127.0.0.1, a client leaf for fmsd and a signing leaf.
fn pki() -> Pki {
    let dir = tempfile::tempdir().unwrap();
    let mut ca = CertificateParams::new(Vec::new()).unwrap();
    ca.distinguished_name.push(DnType::CommonName, "test SM-PKI");
    ca.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    ca.key_usages = vec![KeyUsagePurpose::KeyCertSign];
    let ca_key = KeyPair::generate().unwrap();
    let ca_cert = ca.self_signed(&ca_key).unwrap();
    let issuer = Issuer::new(ca, ca_key);
    let leaf = |name: &str, san: &str, usage: ExtendedKeyUsagePurpose| {
        let mut p = CertificateParams::new(vec![san.to_owned()]).unwrap();
        p.distinguished_name.push(DnType::CommonName, name);
        p.extended_key_usages = vec![usage];
        // TR-03116-3 content signatures are ECDSA P-256; rcgen's default here is P-384.
        let key = KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).unwrap();
        (p.signed_by(&key, &issuer).unwrap(), key)
    };
    let (server, server_key) = leaf("msb", "127.0.0.1", ExtendedKeyUsagePurpose::ServerAuth);
    let (client, client_key) = leaf("fmsd", "fmsd.localhost", ExtendedKeyUsagePurpose::ClientAuth);
    let (signing, signing_key) = leaf("fmsd signing", "fmsd.localhost", ExtendedKeyUsagePurpose::ClientAuth);
    let d = dir.path();
    write(&d.join("ca.pem"), &ca_cert.pem(), 0o644);
    write(&d.join("client.pem"), &client.pem(), 0o644);
    write(&d.join("client.key"), &client_key.serialize_pem(), 0o600);
    write(&d.join("signing.pem"), &signing.pem(), 0o644);
    write(&d.join("signing.key"), &signing_key.serialize_pem(), 0o600);
    write(&d.join("callback.pem"), &server.pem(), 0o644);
    write(&d.join("callback.key"), &server_key.serialize_pem(), 0o600);
    Pki { server: (server.pem(), server_key.serialize_pem()), signing_public: signing_key.public_key_pem(), dir }
}

fn config(pki: &Pki, destination: &str) -> MsbConfig {
    let d = pki.dir.path().display();
    serde_json::from_str(&format!(
        r#"{{"destination":"{destination}",
            "identity":{{"cert":"{d}/client.pem","key":"{d}/client.key"}},
            "trust":["{d}/ca.pem"],
            "signing":{{"cert":"{d}/signing.pem","key":"{d}/signing.key"}},
            "callback":{{"listen":"127.0.0.1:0","identity":{{"cert":"{d}/callback.pem","key":"{d}/callback.key"}},"trust":["{d}/ca.pem"]}}}}"#
    ))
    .unwrap()
}

#[derive(Clone, Default)]
struct Msb {
    seen: Arc<Mutex<Vec<HeaderMap>>>,
    refuse_first: Arc<AtomicUsize>,
}

impl ControlMeasuresHandler for Msb {
    async fn on_konfiguration(&self, _: String, _: String, _: LocationId, _: CommandControl) -> Result<(), energy_api::Error> {
        Ok(())
    }
}

/// Every request must carry a valid content signature; the first `refuse_first` get HTTP 503.
async fn verify(State((msb, public, base)): State<(Msb, String, String)>, request: Request, next: Next) -> Response {
    let h = request.headers().clone();
    let get = |name: &str| h.get(name).and_then(|v| v.to_str().ok()).map(str::to_owned);
    let uri = format!("{base}{}", request.uri());
    let initial = get("initialTransactionId");
    let inputs = SignedInputs {
        uri: &uri,
        payload: &[],
        creation_date_time: &get("creationDateTime").unwrap_or_default(),
        transaction_id: &get("transactionId").unwrap_or_default(),
        initial_transaction_id: initial.as_deref(),
    };
    let key = content_security::verifying_key_from_pem(&public).unwrap();
    let ok = content_security::verify_request(
        &inputs,
        &get(content_security::HEADER_DIGEST).unwrap_or_default(),
        &get(content_security::HEADER_SIGNATURE).unwrap_or_default(),
        &key,
    )
    .is_ok();
    msb.seen.lock().unwrap().push(h);
    if !ok {
        return (StatusCode::UNAUTHORIZED, "bad signature").into_response();
    }
    if msb.refuse_first.load(Ordering::SeqCst) > 0 {
        msb.refuse_first.fetch_sub(1, Ordering::SeqCst);
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    next.run(request).await
}

/// A Control Measures MSB on 127.0.0.1 that requires a client certificate from the test issuer.
async fn serve(pki: &Pki, msb: Msb) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("https://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut roots = rustls::RootCertStore::empty();
    use rustls::pki_types::pem::PemObject;
    roots.add(rustls::pki_types::CertificateDer::from_pem_file(pki.dir.path().join("ca.pem")).unwrap()).unwrap();
    let verifier = rustls::server::WebPkiClientVerifier::builder_with_provider(Arc::new(roots), provider.clone()).build().unwrap();
    let tls = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_client_cert_verifier(verifier)
        .with_single_cert(
            vec![rustls::pki_types::CertificateDer::from_pem_slice(pki.server.0.as_bytes()).unwrap()],
            rustls::pki_types::PrivateKeyDer::from_pem_slice(pki.server.1.as_bytes()).unwrap(),
        )
        .unwrap();
    let app = router(Arc::new(msb.clone())).layer(middleware::from_fn_with_state((msb, pki.signing_public.clone(), base.clone()), verify));
    let tls = axum_server::tls_rustls::RustlsConfig::from_config(Arc::new(tls));
    listener.set_nonblocking(true).unwrap();
    tokio::spawn(axum_server::from_tcp_rustls(listener, tls).unwrap().serve(app.into_make_service()));
    base
}

fn t0() -> Timestamp {
    "2027-01-15T17:00:00Z".parse().unwrap()
}

/// A real first limit from the engine: twelve 11 kW wallboxes on 100 kVA.
fn order() -> Order {
    let grid = GridSpec {
        v_nom_kv: 0.4,
        transformer: Transformer { id: "T1".into(), node: "ONS".into(), rating: Kw(100.0) },
        lines: vec![Line { id: "L1".into(), from: "ONS".into(), to: "N1".into(), rating: Kw(1000.0), r_ohm: 0.0001, x_ohm: 0.0 }],
    };
    let conns: Vec<Connection> = (0..12)
        .map(|i| Connection {
            id: format!("H{i:02}").as_str().into(),
            resource: Some(SrId::new("C1137355923").unwrap()),
            node: "N1".into(),
            mode: ControlMode::Ems,
            area: "NB-1".into(),
            postcode: "34117".into(),
            devices: vec![Device {
                participates_from: None,
                operator: String::new(),
                id: "wb".into(),
                kind: DeviceKind::ChargingPoint,
                nominal: Kw(11.0),
                commissioned: jiff::civil::date(2025, 1, 1),
                opted_in: false,
                exempt: false,
            }],
            relay_only: false,
            failsafe: Some(Kw(4.2)),
            failsafe_for: SignedDuration::from_hours(2),
            fuse: Kw(44.0),
        })
        .collect();
    let rules = RuleSet { max_switch_share: 1.0, ..RuleSet::bk6_22_300() };
    let mut engine = Engine::new(Topology::new(grid).unwrap(), conns.clone(), rules).unwrap();
    let mut ms: Vec<Measurement> = conns
        .iter()
        .map(|c| Measurement {
            source: format!("smgw:{}", c.id),
            at: t0(),
            reading: Reading::Connection { connection: c.id.clone(), total: Kw(11.0), steuve: Some(Kw(11.0)) },
        })
        .collect();
    ms.push(Measurement { source: "rtu:T1".into(), at: t0(), reading: Reading::Asset { asset: "T1".into(), total: Kw(132.0) } });
    engine.step(Input::Measurements(ms), t0());
    let ps = conns.iter().map(|c| Profile { connection: c.id.clone(), total: Kw(11.0), sigma: Kw(1.0), steuve: Kw(11.0) }).collect();
    engine.step(Input::Profiles(ps), t0());
    let command = engine.step(Input::Tick, t0()).into_iter().find(|o| matches!(o, Output::Command(_))).expect("a limit");
    let Output::Command(c) = &command else { unreachable!() };
    let target = conns.iter().find(|x| x.id == c.connection).unwrap();
    Order::new(&command, target, t0()).unwrap()
}

async fn run(sender: &Sender, order: &Order, offset_s: i64) -> (Stage, Vec<Receipt>) {
    let clock = move || t0().checked_add(SignedDuration::from_secs(offset_s)).unwrap();
    let mut receipts = Vec::new();
    let stage = sender.send(order, &clock, &mut |r| receipts.push(r)).await;
    (stage, receipts)
}

#[tokio::test]
async fn a_retry_is_signed_and_names_the_first_transaction() {
    let pki = pki();
    let msb = Msb { refuse_first: Arc::new(AtomicUsize::new(1)), ..Msb::default() };
    let base = serve(&pki, msb.clone()).await;
    let sender = Sender::new(&config(&pki, &base)).unwrap().with_backoff(Duration::from_millis(10));
    let order = order();
    let (stage, receipts) = run(&sender, &order, 30).await;
    assert_eq!(stage, Stage::Accepted, "{receipts:?}");
    let stages: Vec<_> = receipts.iter().map(|r| (r.stage, r.attempt)).collect();
    assert_eq!(stages, [(Stage::Submission, 1), (Stage::Accepted, 2)]);
    assert_eq!(receipts[1].issue_seconds(), Some(30.0), "the first attempt's clock, not the second's");
    let seen = msb.seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    let first = seen[0].get("transactionId").unwrap();
    assert_eq!(first.to_str().unwrap(), order.transaction().to_string());
    assert!(seen[0].get("initialTransactionId").is_none());
    assert_eq!(seen[1].get("initialTransactionId"), Some(first));
    assert_ne!(seen[1].get("transactionId"), Some(first), "a retry is a new transaction");
    assert!(seen[1].get(content_security::HEADER_CERT).is_some());
    // The MSB answers the request it accepted: its referenceId is the retry's transactionId.
    let retry: uuid::Uuid = seen[1].get("transactionId").unwrap().to_str().unwrap().parse().unwrap();
    assert_eq!(retry, order.attempt_transaction(2));
    let mut order = order.clone();
    let at = t0().checked_add(SignedDuration::from_secs(60)).unwrap();
    let location = order.location().clone();
    assert!(order.receive(retry, &location, Reply::Succeeded, at).is_ok(), "an answer to the retry belongs to the order");
    assert!(order.receive(uuid::Uuid::new_v4(), &location, Reply::Succeeded, at).is_err(), "another reference does not");
}

#[tokio::test]
async fn a_limit_past_five_minutes_is_withheld_and_never_sent() {
    let pki = pki();
    let msb = Msb::default();
    let base = serve(&pki, msb.clone()).await;
    let sender = Sender::new(&config(&pki, &base)).unwrap();
    let (stage, receipts) = run(&sender, &order(), 5 * 60 + 1).await;
    assert_eq!(stage, Stage::Withheld);
    let withheld = receipts.last().unwrap();
    assert!(withheld.detail.as_deref().unwrap().contains("five minutes"), "{withheld:?}");
    assert!(matches!(withheld.engine_input(), Some(Input::Refused { .. })), "the engine learns it was not applied");
    assert!(msb.seen.lock().unwrap().is_empty(), "nothing left the building");
}

#[tokio::test]
async fn an_unreachable_msb_is_unresolved_after_every_attempt_and_the_engine_is_not_told() {
    let pki = pki();
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let sender = Sender::new(&config(&pki, &format!("https://127.0.0.1:{port}"))).unwrap().with_backoff(Duration::from_millis(5));
    let (stage, receipts) = run(&sender, &order(), 10).await;
    assert_eq!(stage, Stage::Unresolved);
    let last = receipts.last().unwrap();
    assert_eq!(last.attempt, 3);
    assert!(last.detail.as_deref().unwrap().contains("connection"), "{last:?}");
    assert!(last.engine_input().is_none(), "the engine's own acknowledgement timeout decides");
}

#[test]
fn plain_http_and_a_readable_key_are_refused() {
    let pki = pki();
    let e = Sender::new(&config(&pki, "http://127.0.0.1:1")).unwrap_err();
    assert!(e.to_string().contains("https"), "{e}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(pki.dir.path().join("signing.key"), std::fs::Permissions::from_mode(0o644)).unwrap();
        let e = Sender::new(&config(&pki, "https://127.0.0.1:1")).unwrap_err();
        assert!(e.to_string().contains("chmod 600"), "{e}");
    }
}

#[tokio::test]
async fn an_msb_outside_the_trust_anchors_is_never_reached() {
    let (ours, theirs) = (pki(), pki());
    let msb = Msb::default();
    let base = serve(&theirs, msb.clone()).await;
    let sender = Sender::new(&config(&ours, &base)).unwrap().with_backoff(Duration::from_millis(5));
    let (stage, receipts) = run(&sender, &order(), 10).await;
    assert_eq!(stage, Stage::Unresolved, "{receipts:?}");
    assert!(msb.seen.lock().unwrap().is_empty(), "no request reached an MSB the anchors do not name");
    assert!(receipts.iter().all(|r| r.engine_input().is_none()), "nothing is acknowledged");
}

#[tokio::test]
async fn the_signature_covers_the_order_and_fails_for_another() {
    let pki = pki();
    let msb = Msb::default();
    let base = serve(&pki, msb.clone()).await;
    let sender = Sender::new(&config(&pki, &base)).unwrap();
    let order = order();
    let (stage, _) = run(&sender, &order, 10).await;
    assert_eq!(stage, Stage::Accepted, "the MSB verified the signature");
    let h = msb.seen.lock().unwrap()[0].clone();
    let get = |name: &str| h.get(name).unwrap().to_str().unwrap().to_owned();
    let at = t0().checked_add(SignedDuration::from_secs(10)).unwrap();
    let uri = format!("{base}{}", order.uri_at(at).unwrap());
    let key = content_security::verifying_key_from_pem(&pki.signing_public).unwrap();
    let check = |uri: &str| {
        let inputs = SignedInputs {
            uri,
            payload: &[],
            creation_date_time: &get("creationDateTime"),
            transaction_id: &get("transactionId"),
            initial_transaction_id: None,
        };
        content_security::verify_request(&inputs, &get(content_security::HEADER_DIGEST), &get(content_security::HEADER_SIGNATURE), &key)
    };
    let sent = reqwest::Url::parse(&uri).unwrap().to_string();
    assert!(check(&sent).is_ok());
    let other = sent.replacen("maximumPowerValue%22%3A%227.124", "maximumPowerValue%22%3A%2211.000", 1);
    assert_ne!(other, sent, "the URI carries the limit");
    assert!(check(&other).is_err(), "the same signature does not cover another order");
}

/// A client of the callback listener, with or without fmsd's test identity as its certificate.
fn callback_client(pki: &Pki, with_identity: bool) -> reqwest::Client {
    use rustls::pki_types::pem::PemObject;
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut roots = rustls::RootCertStore::empty();
    roots.add(rustls::pki_types::CertificateDer::from_pem_file(pki.dir.path().join("ca.pem")).unwrap()).unwrap();
    let builder = rustls::ClientConfig::builder_with_provider(provider).with_safe_default_protocol_versions().unwrap().with_root_certificates(roots);
    let tls = if with_identity {
        builder
            .with_client_auth_cert(
                vec![rustls::pki_types::CertificateDer::from_pem_file(pki.dir.path().join("client.pem")).unwrap()],
                rustls::pki_types::PrivateKeyDer::from_pem_file(pki.dir.path().join("client.key")).unwrap(),
            )
            .unwrap()
    } else {
        builder.with_no_client_auth()
    };
    reqwest::Client::builder().use_preconfigured_tls(tls).build().unwrap()
}

#[tokio::test]
async fn the_callback_listener_refuses_an_anonymous_client_and_a_large_body() {
    use fms_adapters::msb::client::{Callbacks, callback_router, callback_tls};
    let pki = pki();
    let mut config = config(&pki, "https://127.0.0.1:1");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    config.callback.listen = listener.local_addr().unwrap();
    let (tx, mut answers) = tokio::sync::mpsc::channel(1);
    let tls = axum_server::tls_rustls::RustlsConfig::from_config(Arc::new(callback_tls(&config.callback).unwrap()));
    listener.set_nonblocking(true).unwrap();
    tokio::spawn(axum_server::from_tcp_rustls(listener, tls).unwrap().serve(callback_router(Callbacks(tx)).into_make_service()));
    let url = format!("https://127.0.0.1:{}/[Post]/steuerbefehl/positiveAntwort/", config.callback.listen.port());

    let anonymous = callback_client(&pki, false).post(&url).send().await;
    assert!(anonymous.is_err(), "no client certificate, no handshake: {anonymous:?}");

    let client = callback_client(&pki, true);
    // The listener answers 413 before reading the body; a client still writing it may see the
    // connection close instead. Either way the body is refused, never accepted.
    match client.post(&url).body(vec![b'x'; 1 << 20]).send().await {
        Ok(large) => assert_eq!(large.status(), reqwest::StatusCode::PAYLOAD_TOO_LARGE),
        Err(e) => assert!(e.is_request(), "{e:?}"),
    }
    let small = client.post(&url).send().await.unwrap();
    assert_eq!(small.status(), reqwest::StatusCode::BAD_REQUEST, "reached the router, which wants its query");
    assert!(answers.try_recv().is_err(), "nothing reached the session");
}
