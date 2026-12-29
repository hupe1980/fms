//! The commissioned sender against energy-api's Control Measures router over mutual TLS.
#![cfg(feature = "control-measures")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use energy_api::models::electricity::{CommandControl, LocationId, RequestMeta};
use energy_api::server::control_measures::{ControlMeasuresHandler, verified_router};
use energy_api::transport::content_security::{self, ContentSigningKey, SignedInputs};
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

/// A brainpoolP256r1 content-signing leaf under `issuer` (TR-03109-4: key usage digitalSignature,
/// critical, and no extended key usage). rcgen writes no brainpool key, so x509-cert builds it.
fn content_signer(issuer_der: &[u8], issuer_key: &KeyPair, name: &str) -> (Vec<u8>, ContentSigningKey) {
    use p256::elliptic_curve::Generate;
    use p256::pkcs8::DecodePrivateKey;
    use x509_cert::builder::{Builder, CertificateBuilder, profile::BuilderProfile};
    use x509_cert::der::{Decode, Encode};
    use x509_cert::ext::{Extension, ToExtension, pkix::KeyUsage, pkix::KeyUsages};
    use x509_cert::name::Name;
    use x509_cert::spki::{SubjectPublicKeyInfoOwned, SubjectPublicKeyInfoRef};
    struct Leaf(Name, Name);
    impl BuilderProfile for Leaf {
        fn get_issuer(&self, _: &Name) -> Name {
            self.0.clone()
        }
        fn get_subject(&self) -> Name {
            self.1.clone()
        }
        fn build_extensions(
            &self,
            _: SubjectPublicKeyInfoRef<'_>,
            _: SubjectPublicKeyInfoRef<'_>,
            tbs: &x509_cert::TbsCertificate,
        ) -> x509_cert::builder::Result<Vec<Extension>> {
            Ok(vec![KeyUsage(KeyUsages::DigitalSignature.into()).to_extension(tbs.subject(), &[])?])
        }
    }
    let issuer = x509_cert::Certificate::from_der(issuer_der).unwrap().tbs_certificate().subject().clone();
    let key = ContentSigningKey::generate();
    let spki = SubjectPublicKeyInfoOwned::from_key(key.verifying_key()).unwrap();
    let validity = x509_cert::time::Validity::from_now(Duration::from_secs(86_400)).unwrap();
    let serial = x509_cert::serial_number::SerialNumber::from(u32::from_be_bytes(*b"sign"));
    let profile = Leaf(issuer, format!("CN={name}").parse().unwrap());
    let ca = p256::ecdsa::SigningKey::from_pkcs8_der(&issuer_key.serialize_der()).unwrap();
    let cert = CertificateBuilder::new(profile, serial, validity, spki).unwrap().build::<_, p256::ecdsa::DerSignature>(&ca).unwrap();
    (cert.to_der().unwrap(), key)
}

fn pem(label: &str, der: &[u8]) -> String {
    x509_cert::der::pem::encode_string(label, x509_cert::der::pem::LineEnding::LF, der).unwrap()
}

struct Pki {
    dir: tempfile::TempDir,
    ca: Vec<u8>,
    server: (String, String),
    /// The MSB's content-signing certificate and key, for signed callbacks.
    msb_signer: (Vec<u8>, ContentSigningKey),
}

/// One issuer; a server leaf for 127.0.0.1, a client leaf for fmsd, and content-signing leaves
/// for fmsd and the MSB.
fn pki() -> Pki {
    use p256::pkcs8::EncodePrivateKey;
    let dir = tempfile::tempdir().unwrap();
    let mut ca = CertificateParams::new(Vec::new()).unwrap();
    ca.distinguished_name.push(DnType::CommonName, "test SM-PKI");
    ca.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    ca.key_usages = vec![KeyUsagePurpose::KeyCertSign];
    let ca_key = KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).unwrap();
    let ca_cert = ca.self_signed(&ca_key).unwrap();
    let (signing, signing_key) = content_signer(ca_cert.der(), &ca_key, "fmsd content signing");
    let msb_signer = content_signer(ca_cert.der(), &ca_key, "msb content signing");
    let issuer = Issuer::new(ca, ca_key);
    let leaf = |name: &str, san: &str, usage: ExtendedKeyUsagePurpose| {
        let mut p = CertificateParams::new(vec![san.to_owned()]).unwrap();
        p.distinguished_name.push(DnType::CommonName, name);
        p.extended_key_usages = vec![usage];
        let key = KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).unwrap();
        (p.signed_by(&key, &issuer).unwrap(), key)
    };
    let (server, server_key) = leaf("msb", "127.0.0.1", ExtendedKeyUsagePurpose::ServerAuth);
    let (client, client_key) = leaf("fmsd", "fmsd.localhost", ExtendedKeyUsagePurpose::ClientAuth);
    let d = dir.path();
    write(&d.join("ca.pem"), &ca_cert.pem(), 0o644);
    write(&d.join("client.pem"), &client.pem(), 0o644);
    write(&d.join("client.key"), &client_key.serialize_pem(), 0o600);
    write(&d.join("signing.pem"), &pem("CERTIFICATE", &signing), 0o644);
    write(&d.join("signing.key"), &signing_key.to_pkcs8_pem(p256::pkcs8::LineEnding::LF).unwrap(), 0o600);
    write(&d.join("callback.pem"), &server.pem(), 0o644);
    write(&d.join("callback.key"), &server_key.serialize_pem(), 0o600);
    Pki { server: (server.pem(), server_key.serialize_pem()), ca: ca_cert.der().to_vec(), msb_signer, dir }
}

fn config(pki: &Pki, destination: &str) -> MsbConfig {
    let d = pki.dir.path().display();
    serde_json::from_str(&format!(
        r#"{{"destination":"{destination}",
            "identity":{{"cert":"{d}/client.pem","key":"{d}/client.key"}},
            "trust":["{d}/ca.pem"],
            "signing":{{"cert":"{d}/signing.pem","key":"{d}/signing.key"}},
            "callback":{{"listen":"127.0.0.1:0","origin":"https://127.0.0.1","identity":{{"cert":"{d}/callback.pem","key":"{d}/callback.key"}},"trust":["{d}/ca.pem"]}}}}"#
    ))
    .unwrap()
}

#[derive(Clone, Default)]
struct Msb {
    seen: Arc<Mutex<Vec<HeaderMap>>>,
    refuse_first: Arc<AtomicUsize>,
}

impl ControlMeasuresHandler for Msb {
    async fn on_konfiguration(&self, _: RequestMeta, _: LocationId, _: CommandControl) -> Result<(), energy_api::Error> {
        Ok(())
    }
}

/// Records every request; the first `refuse_first` get HTTP 503 before the signature is checked.
async fn record(State(msb): State<Msb>, request: Request, next: Next) -> Response {
    msb.seen.lock().unwrap().push(request.headers().clone());
    if msb.refuse_first.load(Ordering::SeqCst) > 0 {
        msb.refuse_first.fetch_sub(1, Ordering::SeqCst);
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    next.run(request).await
}

/// A Control Measures MSB on 127.0.0.1 that requires a client certificate from the test issuer
/// and a content signature that chains to it (energy-api's verified router).
async fn serve(pki: &Pki, msb: Msb) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("https://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut roots = rustls::RootCertStore::empty();
    roots.add(rustls::pki_types::CertificateDer::from(pki.ca.clone())).unwrap();
    let verifier = rustls::server::WebPkiClientVerifier::builder_with_provider(Arc::new(roots), provider.clone()).build().unwrap();
    use rustls::pki_types::pem::PemObject;
    let tls = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_client_cert_verifier(verifier)
        .with_single_cert(
            vec![rustls::pki_types::CertificateDer::from_pem_slice(pki.server.0.as_bytes()).unwrap()],
            rustls::pki_types::PrivateKeyDer::from_pem_slice(pki.server.1.as_bytes()).unwrap(),
        )
        .unwrap();
    let app = verified_router(Arc::new(msb.clone()), base.parse().unwrap(), std::slice::from_ref(&pki.ca), &[])
        .unwrap()
        .layer(middleware::from_fn_with_state(msb, record));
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
    let rules = RuleSet { max_switch_share: 1.0, ..RuleSet::current() };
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
    let ps = conns.iter().map(|c| Profile { connection: c.id.clone(), total: Kw(11.0), sigma: Kw(1.0), shared: Kw::ZERO, steuve: Kw(11.0) }).collect();
    engine.step(Input::Profiles(ps), t0());
    let command = engine.step(Input::Tick, t0()).into_iter().find(|o| matches!(o, Output::Command(_))).expect("a limit");
    let Output::Command(c) = &command else { unreachable!() };
    let target = conns.iter().find(|x| x.id == c.connection).unwrap();
    Order::new(&command, target, t0()).unwrap()
}

async fn run(sender: &Sender, order: &Order, offset_s: i64) -> (Stage, Vec<Receipt>) {
    let clock = move || t0().checked_add(SignedDuration::from_secs(offset_s)).unwrap();
    let mut receipts = Vec::new();
    let stage = sender.send(order, 1, &clock, &mut |r| receipts.push(r)).await;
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
    assert_eq!(stages, [(Stage::Accepted, 2)]);
    assert_eq!(receipts[0].issue_seconds(), Some(30.0), "the first attempt's clock, not the second's");
    let seen = msb.seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    let first = seen[0].get("transactionId").unwrap();
    assert_eq!(first.to_str().unwrap(), order.transaction().to_string());
    assert!(seen[0].get("initialTransactionId").is_none());
    assert_eq!(seen[1].get("initialTransactionId"), Some(first));
    assert_ne!(seen[1].get("transactionId"), Some(first), "a retry is a new transaction");
    assert!(seen[1].get(content_security::HEADER_CERT).is_some());
    // The guideline's answer references the first transaction; one naming the retry still correlates.
    let retry: uuid::Uuid = seen[1].get("transactionId").unwrap().to_str().unwrap().parse().unwrap();
    assert_eq!(retry, order.attempt_transaction(2));
    let at = t0().checked_add(SignedDuration::from_secs(60)).unwrap();
    let location = order.location().clone();
    for reference in [order.transaction(), retry] {
        assert!(order.clone().receive(reference, &location, Reply::Succeeded, at).is_ok(), "{reference} belongs to the order");
    }
    assert!(order.clone().receive(uuid::Uuid::new_v4(), &location, Reply::Succeeded, at).is_err(), "another reference does not");
}

/// The node that sent an order is lost: whoever takes over repeats it under its transaction.
#[tokio::test]
async fn a_taken_over_order_names_the_transaction_recorded_for_it() {
    let pki = pki();
    let msb = Msb::default();
    let base = serve(&pki, msb.clone()).await;
    let sender = Sender::new(&config(&pki, &base)).unwrap();
    let first = order();
    let again = order().with_transaction(first.transaction());
    let mut receipts = Vec::new();
    let stage = sender.send(&again, 2, &|| t0().checked_add(SignedDuration::from_secs(20)).unwrap(), &mut |r| receipts.push(r)).await;
    assert_eq!((stage, receipts[0].attempt), (Stage::Accepted, 2));
    let seen = msb.seen.lock().unwrap();
    assert_eq!(seen[0].get("initialTransactionId").unwrap().to_str().unwrap(), first.transaction().to_string());
    assert_eq!(seen[0].get("transactionId").unwrap().to_str().unwrap(), first.attempt_transaction(2).to_string());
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
    assert_eq!(last.attempt, fms_adapters::msb::MAX_ATTEMPTS);
    assert!(last.detail.as_deref().unwrap().ends_with("transport: connection refused"), "the evidence names the cause: {last:?}");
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
async fn a_trust_bundle_is_read_whole_and_an_empty_one_is_refused() {
    let (pki, other) = (pki(), pki());
    let d = pki.dir.path();
    let bundle = format!("{}{}", std::fs::read_to_string(other.dir.path().join("ca.pem")).unwrap(), std::fs::read_to_string(d.join("ca.pem")).unwrap());
    std::fs::write(d.join("ca.pem"), bundle).unwrap();
    let msb = Msb::default();
    let base = serve(&pki, msb.clone()).await;
    let sender = Sender::new(&config(&pki, &base)).unwrap().with_backoff(Duration::from_millis(5));
    let (stage, receipts) = run(&sender, &order(), 10).await;
    assert_eq!(stage, Stage::Accepted, "our root is the second in the file: {receipts:?}");

    std::fs::write(d.join("ca.pem"), "# the issuers go here\n").unwrap();
    let e = Sender::new(&config(&pki, &base)).unwrap_err();
    assert!(e.to_string().ends_with("ca.pem: no certificate in file"), "{e}");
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
    let detail = receipts.last().and_then(|r| r.detail.as_deref()).unwrap_or_default();
    assert!(detail.ends_with("transport: TLS certificate verification failed"), "told apart from an MSB that is down: {detail}");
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
    let signing = std::fs::read_to_string(pki.dir.path().join("signing.pem")).unwrap();
    use rustls::pki_types::pem::PemObject;
    let key = content_security::certificate_key(&rustls::pki_types::CertificateDer::from_pem_slice(signing.as_bytes()).unwrap()).unwrap();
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
    assert!(check(&sent).is_ok(), "the sender signs exactly the URI Order::uri_at encodes");
    let other = sent.replacen("maximumPowerValue%22%3A%227.124", "maximumPowerValue%22%3A%2211.000", 1);
    assert_ne!(other, sent, "the URI carries the limit");
    assert!(check(&other).is_err(), "the same signature does not cover another order");
}

#[test]
fn a_p256_signing_key_is_refused() {
    let pki = pki();
    let key = pki.dir.path().join("signing.key");
    std::fs::remove_file(&key).unwrap();
    write(&key, &KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).unwrap().serialize_pem(), 0o600);
    let e = Sender::new(&config(&pki, "https://127.0.0.1:1")).unwrap_err();
    assert!(e.to_string().contains("brainpoolP256r1"), "{e}");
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

/// A callback as an MSB sends it, signed with `signer` for `url`.
fn signed(client: &reqwest::Client, url: &str, signer: &(Vec<u8>, ContentSigningKey)) -> reqwest::RequestBuilder {
    let url = reqwest::Url::parse(url).unwrap().to_string();
    let (created, tx) = ("2027-01-15T17:00:30Z", uuid::Uuid::new_v4().to_string());
    let inputs = SignedInputs { uri: &url, payload: &[], creation_date_time: created, transaction_id: &tx, initial_transaction_id: None };
    let (digest, signature) = content_security::sign_request(&inputs, &signer.1).unwrap();
    client
        .post(&url)
        .header("creationDateTime", created)
        .header("transactionId", tx)
        .header(content_security::HEADER_DIGEST, digest)
        .header(content_security::HEADER_SIGNATURE, signature)
        .header(content_security::HEADER_CERT, content_security::cert_header_value(&signer.0))
}

#[tokio::test]
async fn the_callback_listener_takes_only_signed_answers_without_a_body() {
    use fms_adapters::msb::client::{Callbacks, callback_router, callback_tls};
    let pki = pki();
    let mut config = config(&pki, "https://127.0.0.1:1");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    config.callback.listen = listener.local_addr().unwrap();
    let origin = format!("https://127.0.0.1:{}", config.callback.listen.port());
    config.callback.origin.clone_from(&origin);
    let (tx, mut answers) = tokio::sync::mpsc::channel(1);
    let tls = axum_server::tls_rustls::RustlsConfig::from_config(Arc::new(callback_tls(&config.callback).unwrap()));
    listener.set_nonblocking(true).unwrap();
    let routes = callback_router(Callbacks(tx), &config.callback).unwrap();
    tokio::spawn(axum_server::from_tcp_rustls(listener, tls).unwrap().serve(routes.into_make_service()));
    let reference = uuid::Uuid::new_v4();
    let url = format!(
        "{origin}/[Post]/steuerbefehl/positiveAntwort/?referenceId={reference}&locationId=C1137355923&resultPositive=%7B%22statePositive%22%3A%22succeeded%22%7D"
    );

    let anonymous = callback_client(&pki, false).post(&url).send().await;
    assert!(anonymous.is_err(), "no client certificate, no handshake: {anonymous:?}");

    let client = callback_client(&pki, true);
    // The listener answers 413 before reading the body; a client still writing it may see the
    // connection close instead. Either way the body is refused, never accepted. It gets a client of
    // its own: the next request must not reuse the connection the listener is closing.
    match signed(&callback_client(&pki, true), &url, &pki.msb_signer).body(vec![b'x'; 1 << 20]).send().await {
        Ok(large) => assert_eq!(large.status(), reqwest::StatusCode::PAYLOAD_TOO_LARGE),
        Err(e) => assert!(e.is_request(), "{e:?}"),
    }
    let unsigned = client.post(&url).send().await.unwrap();
    assert_eq!(unsigned.status(), reqwest::StatusCode::UNAUTHORIZED);
    let stranger = crate::pki();
    let foreign = signed(&client, &url, &stranger.msb_signer).send().await.unwrap();
    assert_eq!(foreign.status(), reqwest::StatusCode::UNAUTHORIZED, "a signer outside callback.trust");
    let mut tampered = signed(&client, &url, &pki.msb_signer).build().unwrap();
    tampered
        .url_mut()
        .set_query(Some(&format!("referenceId={}&locationId=C1137355923&resultPositive=%7B%22statePositive%22%3A%22succeeded%22%7D", uuid::Uuid::new_v4())));
    assert_eq!(client.execute(tampered).await.unwrap().status(), reqwest::StatusCode::UNAUTHORIZED, "another reference");
    assert!(answers.try_recv().is_err(), "nothing reached the session");

    // The MSB hears success only once the answer is kept; otherwise it retries.
    for keep in [false, true] {
        let sent = tokio::spawn(signed(&client, &url, &pki.msb_signer).send());
        let received = answers.recv().await.unwrap();
        assert_eq!(received.answer.reference, reference);
        assert!(matches!(received.answer.reply, Reply::Succeeded), "{:?}", received.answer.reply);
        if keep {
            received.kept.send(()).unwrap();
        } else {
            drop(received);
        }
        let status = sent.await.unwrap().unwrap().status();
        assert_eq!(status, if keep { reqwest::StatusCode::ACCEPTED } else { reqwest::StatusCode::SERVICE_UNAVAILABLE });
    }
}
