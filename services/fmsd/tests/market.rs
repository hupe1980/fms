//! `fmsd market` over TLS 1.3: a pinned party reads the register it may see, an aggregator
//! delivers signed offers to the inbox, and everything else is refused with a reason.
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

use base64::{Engine as _, engine::general_purpose::STANDARD};
use rcgen::{BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair, KeyUsagePurpose};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use standardwebhooks::Webhook;
use std::{
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};

const PROVIDER: &str = "9912345000007";
const OTHER: &str = "9912345000014";

struct Pki {
    issuer: Issuer<'static, KeyPair>,
    ca_pem: String,
}

impl Pki {
    fn new(name: &str) -> Pki {
        let mut params = CertificateParams::new(Vec::new()).unwrap();
        params.distinguished_name.push(DnType::CommonName, name);
        params.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
        params.key_usages = vec![KeyUsagePurpose::KeyCertSign];
        let key = KeyPair::generate().unwrap();
        let ca_pem = params.self_signed(&key).unwrap().pem();
        Pki { issuer: Issuer::new(params, key), ca_pem }
    }

    /// A leaf for `name`, as (certificate PEM, key PEM, SHA-256 of the DER).
    fn leaf(&self, name: &str, purpose: ExtendedKeyUsagePurpose) -> (String, String, String) {
        let mut params = CertificateParams::new(vec![name.to_owned()]).unwrap();
        params.distinguished_name.push(DnType::CommonName, name);
        params.use_authority_key_identifier_extension = true;
        params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        params.extended_key_usages = vec![purpose];
        let key = KeyPair::generate().unwrap();
        let cert = params.signed_by(&key, &self.issuer).unwrap();
        let fingerprint = Sha256::digest(cert.der()).iter().map(|b| format!("{b:02x}")).collect();
        (cert.pem(), key.serialize_pem(), fingerprint)
    }
}

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn secret(byte: u8) -> String {
    format!("whsec_{}", STANDARD.encode([byte; 32]))
}

/// Start `fmsd market` in `dir`; the address of the listener and of its metrics.
fn start(dir: &Path) -> (Server, u16, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_fmsd"))
        .current_dir(dir)
        .args(["market", "--register", "register.json", "--parties", "parties.json", "--tls-dir", "tls", "--listen", "127.0.0.1:0"])
        .args(["--inbox", "inbox.jsonl", "--ops-listen", "127.0.0.1:0"])
        .env("FMS_WHSEC_AGR", format!("{} {}", secret(1), secret(2)))
        .env("FMS_WHSEC_OTHER", secret(3))
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stderr = BufReader::new(child.stderr.take().unwrap());
    let (mut ops, mut line) = (String::new(), String::new());
    stderr.read_line(&mut ops).unwrap();
    stderr.read_line(&mut line).unwrap();
    std::thread::spawn(move || for _ in stderr.lines() {});
    let ops = ops.split_whitespace().last().unwrap_or_default().to_owned();
    let url = line.split_whitespace().find(|w| w.starts_with("https://")).unwrap_or_else(|| panic!("no address in {line:?}"));
    let port = url.trim_end_matches(':').rsplit(':').next().unwrap().parse().unwrap();
    (Server(child), port, ops)
}

fn client(ca: &str, port: u16, identity: Option<(&str, &str)>) -> reqwest::Client {
    let mut client = reqwest::Client::builder()
        .tls_certs_only([reqwest::Certificate::from_pem(ca.as_bytes()).unwrap()])
        .resolve("market.localhost", ([127, 0, 0, 1], port).into())
        .no_proxy();
    if let Some((cert, key)) = identity {
        client = client.identity(reqwest::Identity::from_pem(format!("{cert}{key}").as_bytes()).unwrap());
    }
    client.build().unwrap()
}

async fn register(ca: &str, port: u16, identity: Option<(&str, &str)>) -> Result<(u16, Value), reqwest::Error> {
    let response = client(ca, port, identity).get(format!("https://market.localhost:{port}/api/v1/flex/register")).send().await?;
    let status = response.status().as_u16();
    Ok((status, serde_json::from_slice(&response.bytes().await?).unwrap_or(Value::Null)))
}

/// Deliver `body` signed with `key` at `at` (Unix seconds); the status and the answer.
async fn deliver(ca: &str, port: u16, key: Option<&Webhook>, at: i64, body: &[u8]) -> (u16, Value) {
    let mut request = client(ca, port, None)
        .post(format!("https://market.localhost:{port}/api/v1/events"))
        .header("content-type", "application/cloudevents+json")
        .body(body.to_vec());
    if let Some(key) = key {
        let id = format!("msg_{}", Sha256::digest(body).iter().take(6).map(|b| format!("{b:02x}")).collect::<String>());
        let signature = key.sign(&id, at, body).unwrap();
        request = request.header("webhook-id", id).header("webhook-timestamp", at.to_string()).header("webhook-signature", signature);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    let kind = response.headers().get("content-type").map(|v| v.to_str().unwrap().to_owned()).unwrap_or_default();
    let answer: Value = serde_json::from_slice(&response.bytes().await.unwrap()).unwrap_or(Value::Null);
    if status >= 400 {
        assert_eq!(kind, "application/problem+json", "{status}: {answer}");
    }
    (status, answer)
}

fn inbox_lines(dir: &Path) -> Vec<Value> {
    std::fs::read_to_string(dir.join("inbox.jsonl")).unwrap_or_default().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

fn fmsd(dir: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_fmsd")).current_dir(dir).env("FMS_ACTOR", "jana.schulz").args(args).output().unwrap()
}

#[tokio::test]
async fn partners_read_the_register_and_deliver_to_the_inbox() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let dir = tempfile::tempdir().unwrap();
    let pki = Pki::new("Elm DSO issuer");
    let (server_cert, server_key, _) = pki.leaf("market.localhost", ExtendedKeyUsagePurpose::ServerAuth);
    let provider = pki.leaf("provider", ExtendedKeyUsagePurpose::ClientAuth);
    let rotated = pki.leaf("provider-2027", ExtendedKeyUsagePurpose::ClientAuth);
    let operator = pki.leaf("operator", ExtendedKeyUsagePurpose::ClientAuth);
    let unpinned = pki.leaf("unpinned", ExtendedKeyUsagePurpose::ClientAuth);
    let foreign = Pki::new("Foreign issuer").leaf("provider", ExtendedKeyUsagePurpose::ClientAuth);

    let tls = dir.path().join("tls");
    std::fs::create_dir(&tls).unwrap();
    for (name, pem) in [("ca.pem", &pki.ca_pem), ("cert.pem", &server_cert), ("key.pem", &server_key)] {
        std::fs::write(tls.join(name), pem).unwrap();
    }
    let example = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/profiles/flex/flex-register@1.example.json");
    let mut reg: Value = serde_json::from_slice(&std::fs::read(example).unwrap()).unwrap();
    reg["providers"].as_array_mut().unwrap().push(json!({"id": OTHER, "name": "Andere Flex GmbH", "uftp_domain": "other.example", "products": []}));
    let mut theirs = reg["units"][0].clone();
    theirs["id"] = json!("cu-0099");
    theirs["provider"] = json!(OTHER);
    reg["units"].as_array_mut().unwrap().push(theirs);
    std::fs::write(dir.path().join("register.json"), serde_json::to_vec(&reg).unwrap()).unwrap();
    let parties = json!({"parties": [
        {"id": PROVIDER, "certificates": [provider.2, rotated.2], "webhook_secret_env": "FMS_WHSEC_AGR"},
        {"id": OTHER, "webhook_secret_env": "FMS_WHSEC_OTHER"},
        {"id": "operator", "certificates": [operator.2]},
    ]});
    std::fs::write(dir.path().join("parties.json"), serde_json::to_vec(&parties).unwrap()).unwrap();

    let (server, port, ops) = start(dir.path());
    let ca = &pki.ca_pem;

    // The register: each pinned party its view, a rotated certificate the same.
    let (status, view) = register(ca, port, Some((&provider.0, &provider.1))).await.unwrap();
    assert_eq!(status, 200);
    let ids = |v: &Value, list: &str| v[list].as_array().unwrap().iter().map(|x| x["id"].as_str().unwrap().to_owned()).collect::<Vec<_>>();
    assert_eq!(ids(&view, "providers"), [PROVIDER]);
    assert_eq!(ids(&view, "units"), ["cu-0001", "cu-0002"], "never another provider's unit");
    assert_eq!(register(ca, port, Some((&rotated.0, &rotated.1))).await.unwrap(), (200, view.clone()), "a second pinned certificate for rotation");
    let (status, all) = register(ca, port, Some((&operator.0, &operator.1))).await.unwrap();
    assert_eq!((status, ids(&all, "units").len()), (200, 3), "the operator sees the whole register");
    let (status, problem) = register(ca, port, Some((&unpinned.0, &unpinned.1))).await.unwrap();
    assert_eq!((status, problem["type"].as_str().unwrap().ends_with("#certificate-not-pinned"), problem.get("units")), (403, true, None));
    let (status, problem) = register(ca, port, None).await.unwrap();
    assert_eq!((status, problem["status"].clone(), problem.get("units")), (401, json!(401), None), "no certificate, no register");
    assert!(register(ca, port, Some((&foreign.0, &foreign.1))).await.is_err(), "a foreign issuer's certificate fails the handshake");
    check(dir.path(), &view);

    // Deliveries.
    assert!(fmsd(dir.path(), &["example", "flex-offer", "--out", "offer.json"]).status.success());
    let offer = std::fs::read(dir.path().join("offer.json")).unwrap();
    let offer: Value = serde_json::from_slice(&offer).unwrap();
    let body = serde_json::to_vec(&offer).unwrap();
    let (agr, agr_next, other) = (Webhook::new(&secret(1)).unwrap(), Webhook::new(&secret(2)).unwrap(), Webhook::new(&secret(3)).unwrap());
    let now = jiff::Timestamp::now().as_second();

    assert_eq!(deliver(ca, port, Some(&agr), now, &body).await, (202, json!({"outcome": "accepted", "kept": true})));
    assert_eq!(deliver(ca, port, Some(&agr_next), now, &body).await, (200, json!({"outcome": "duplicate", "kept": true})), "either secret of a rotation");
    let mut cheaper = offer.clone();
    cheaper["data"]["options"][0]["price"]["value"] = json!("1.00");
    let (status, problem) = deliver(ca, port, Some(&agr), now, &serde_json::to_vec(&cheaper).unwrap()).await;
    assert_eq!((status, problem["type"].as_str().unwrap().ends_with("#conflict")), (409, true), "the first stays");

    let mut fresh = offer.clone();
    fresh["id"] = json!("agr-offer-2");
    let fresh = serde_json::to_vec(&fresh).unwrap();
    let stranger = Webhook::new(&secret(9)).unwrap();
    for (key, at, why) in [(None, now, "missing"), (Some(&stranger), now, "does not verify"), (Some(&agr), now - 301, "s from the receiver's clock")] {
        let (status, problem) = deliver(ca, port, key, at, &fresh).await;
        assert_eq!(status, 401, "{why}: {problem}");
        assert!(problem["detail"].as_str().unwrap().contains(why), "{problem}");
    }
    let (status, problem) = deliver(ca, port, Some(&other), now, &fresh).await;
    assert_eq!(status, 422, "another provider may not speak for agr.example");
    assert!(problem["detail"].as_str().unwrap().starts_with("data.market.sender"), "{problem}");
    let big = vec![b' '; 1024 * 1024 + 1];
    assert_eq!(deliver(ca, port, Some(&agr), now, &big).await.0, 413);
    let mut erasure = offer.clone();
    erasure["dataschema"] = json!("urn:open-utility-stack:erasure:1:confirmation");
    erasure["id"] = json!("an-erasure-confirmation");
    assert_eq!(deliver(ca, port, Some(&agr), now, &serde_json::to_vec(&erasure).unwrap()).await, (202, json!({"outcome": "ignored", "kept": false})));

    let lines = inbox_lines(dir.path());
    assert_eq!(lines.len(), 1, "exactly the accepted offer is kept");
    assert_eq!((&lines[0]["sender"], &lines[0]["event"]), (&json!(PROVIDER), &offer));

    // A second market on the same inbox is refused.
    let second = fmsd(
        dir.path(),
        &["market", "--register", "register.json", "--parties", "parties.json", "--tls-dir", "tls", "--listen", "127.0.0.1:0", "--inbox", "inbox.jsonl"],
    );
    assert!(!second.status.success(), "{}", String::from_utf8_lossy(&second.stderr));

    let wanted = [
        r#"market_deliveries_total{outcome="accepted"} 1"#,
        r#"market_deliveries_total{outcome="duplicate"} 1"#,
        r#"market_deliveries_total{outcome="conflict"} 1"#,
        r#"market_deliveries_total{outcome="unauthenticated"} 3"#,
        r#"market_deliveries_total{outcome="refused"} 2"#,
        r#"market_deliveries_total{outcome="ignored"} 1"#,
        "fms_market_inbox_events 1",
        r#"outcome="handshake-refused"} 1"#,
    ];
    let mut metrics = String::new();
    for _ in 0..50 {
        metrics = reqwest::get(&ops).await.unwrap().text().await.unwrap();
        if wanted.iter().all(|w| metrics.contains(w)) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert!(wanted.iter().all(|w| metrics.contains(w)), "{metrics}");
    for secret_or_party in [PROVIDER, OTHER, "CN=", &secret(1)] {
        assert!(!metrics.contains(secret_or_party), "no party or secret in a label: {metrics}");
    }
    drop(server);

    // The planner orders from what was delivered, as from the file.
    for (case, file) in [("baseline", "feeder.json"), ("flex-forecast", "forecast.json")] {
        assert!(fmsd(dir.path(), &["example", case, "--out", file]).status.success());
    }
    let order = |from: &[&str]| {
        let mut args =
            vec!["flex", "order", "feeder.json", "--forecast", "forecast.json", "--expiration", "2026-11-30T12:00:00Z", "--at", "2026-11-30T11:00:00Z"];
        args.extend(from);
        let out = fmsd(dir.path(), &args);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        out.stdout
    };
    assert_eq!(order(&["--inbox", "inbox.jsonl"]), order(&["--offer", "offer.json"]), "byte for byte");
}

#[test]
fn what_cannot_work_is_refused_at_start() {
    let dir = tempfile::tempdir().unwrap();
    let example = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/profiles/flex/flex-register@1.example.json");
    std::fs::copy(example, dir.path().join("register.json")).unwrap();
    let start = |parties: Value, inbox: bool| {
        std::fs::write(dir.path().join("parties.json"), parties.to_string()).unwrap();
        let mut args = vec!["market", "--register", "register.json", "--parties", "parties.json", "--tls-dir", "tls", "--listen", "127.0.0.1:0"];
        if inbox {
            args.extend(["--inbox", "inbox.jsonl"]);
        }
        let out = Command::new(env!("CARGO_BIN_EXE_fmsd"))
            .current_dir(dir.path())
            .env_remove("FMS_WHSEC_UNSET")
            .env("FMS_WHSEC_BAD", "nope")
            .args(args)
            .output()
            .unwrap();
        assert!(!out.status.success());
        String::from_utf8_lossy(&out.stderr).into_owned()
    };
    let pin = "00".repeat(32);
    assert!(start(json!({"parties": [{"id": "9999999999999", "certificates": [pin]}]}), false).contains("neither the operator nor a listed provider"));
    assert!(start(json!({"parties": [{"id": "operator", "certificates": [pin]}, {"id": PROVIDER, "certificates": [pin]}]}), false).contains("pinned twice"));
    assert!(start(json!({"parties": [{"id": PROVIDER, "webhook_secret_env": "FMS_WHSEC_UNSET"}]}), true).contains("FMS_WHSEC_UNSET is not set"));
    let bad = start(json!({"parties": [{"id": PROVIDER, "webhook_secret_env": "FMS_WHSEC_BAD"}]}), true);
    assert!(bad.contains("FMS_WHSEC_BAD") && !bad.contains("nope"), "names the variable, never the value: {bad}");
    assert!(start(json!({"parties": [{"id": PROVIDER, "webhook_secret_env": "FMS_WHSEC_BAD"}]}), false).contains("no --inbox"));
    assert!(start(json!({"parties": [{"id": "operator", "webhook_secret_env": "FMS_WHSEC_BAD"}]}), true).contains("only a provider delivers events"));
}

/// `check.py flex-register@1` when the umbrella checkout and `uv` are present.
fn check(dir: &Path, data: &Value) {
    let umbrella =
        std::env::var_os("FMS_UMBRELLA").map_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../open-utility-stack"), PathBuf::from);
    let script = umbrella.join("contracts/check.py");
    if !script.exists() || Command::new("uv").arg("--version").output().is_err() {
        eprintln!("skipped: no umbrella checkout at {} or no uv", umbrella.display());
        return;
    }
    let path = dir.join("view.json");
    std::fs::write(&path, serde_json::to_vec_pretty(data).unwrap()).unwrap();
    let out = Command::new("uv").args(["run", "--quiet"]).arg(&script).arg("flex-register@1").arg(&path).output().unwrap();
    assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
}
