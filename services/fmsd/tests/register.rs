//! `fmsd serve-register` over mutual TLS: a pinned provider sees its own units, the operator
//! the whole register, and an unpinned or foreign certificate, or none, gets nothing.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use rcgen::{BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair, KeyUsagePurpose};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};

const PROVIDER: &str = "9912345000007";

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
    }
}

fn start(dir: &Path) -> (Server, String, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_fmsd"))
        .current_dir(dir)
        .args(["serve-register", "--register", "register.json", "--clients", "clients.json", "--tls-dir", "tls", "--listen", "127.0.0.1:0"])
        .args(["--ops-listen", "127.0.0.1:0"])
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stderr = BufReader::new(child.stderr.take().unwrap());
    let (mut ops, mut line) = (String::new(), String::new());
    stderr.read_line(&mut ops).unwrap();
    stderr.read_line(&mut line).unwrap();
    let ops = ops.split_whitespace().last().unwrap_or_default().to_owned();
    let url = line.split_whitespace().find(|w| w.starts_with("https://"));
    assert!(url.is_some(), "no address in {line:?}");
    let url = url.unwrap().replace("127.0.0.1", "register.localhost");
    let port = url.rsplit(':').next().unwrap().split('/').next().unwrap().to_owned();
    (Server(child), format!("https://register.localhost:{port}/api/v1/flex/register"), ops)
}

async fn get(url: &str, ca: &str, identity: Option<(&str, &str)>) -> Result<(u16, Value), reqwest::Error> {
    let port: u16 = url.rsplit(':').next().unwrap().split('/').next().unwrap().parse().unwrap();
    let mut client = reqwest::Client::builder()
        .tls_certs_only([reqwest::Certificate::from_pem(ca.as_bytes()).unwrap()])
        .resolve("register.localhost", ([127, 0, 0, 1], port).into())
        .no_proxy();
    if let Some((cert, key)) = identity {
        client = client.identity(reqwest::Identity::from_pem(format!("{cert}{key}").as_bytes()).unwrap());
    }
    let response = client.build().unwrap().get(url).send().await?;
    let status = response.status().as_u16();
    let body = response.bytes().await?;
    Ok((status, serde_json::from_slice(&body).unwrap_or(Value::Null)))
}

#[tokio::test]
async fn each_party_sees_what_it_is_pinned_to() {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let dir = tempfile::tempdir().unwrap();
    let pki = Pki::new("Elm DSO issuer");
    let (server_cert, server_key, _) = pki.leaf("register.localhost", ExtendedKeyUsagePurpose::ServerAuth);
    let provider = pki.leaf("provider", ExtendedKeyUsagePurpose::ClientAuth);
    let operator = pki.leaf("operator", ExtendedKeyUsagePurpose::ClientAuth);
    let unpinned = pki.leaf("unpinned", ExtendedKeyUsagePurpose::ClientAuth);
    let foreign = Pki::new("Foreign issuer").leaf("provider", ExtendedKeyUsagePurpose::ClientAuth);

    let tls = dir.path().join("tls");
    std::fs::create_dir(&tls).unwrap();
    for (name, pem) in [("ca.pem", &pki.ca_pem), ("cert.pem", &server_cert), ("key.pem", &server_key)] {
        std::fs::write(tls.join(name), pem).unwrap();
    }
    let example = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../services/fmsd/fixtures/profiles/flex/flex-register@1.example.json");
    let mut register: Value = serde_json::from_slice(&std::fs::read(example).unwrap()).unwrap();
    register["providers"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "9912345000014", "name": "Andere Flex GmbH", "uftp_domain": "other.example", "products": []}));
    let mut theirs = register["units"][0].clone();
    theirs["id"] = json!("cu-0099");
    theirs["provider"] = json!("9912345000014");
    register["units"].as_array_mut().unwrap().push(theirs);
    std::fs::write(dir.path().join("register.json"), serde_json::to_vec(&register).unwrap()).unwrap();
    let clients = json!({"clients": [{"sha256": provider.2, "party": PROVIDER}, {"sha256": operator.2, "party": "operator"}]});
    std::fs::write(dir.path().join("clients.json"), serde_json::to_vec(&clients).unwrap()).unwrap();

    let (_server, url, ops) = start(dir.path());
    let ca = &pki.ca_pem;
    let (status, view) = get(&url, ca, Some((&provider.0, &provider.1))).await.unwrap();
    assert_eq!(status, 200);
    let ids = |v: &Value, list: &str| v[list].as_array().unwrap().iter().map(|x| x["id"].as_str().unwrap().to_owned()).collect::<Vec<_>>();
    assert_eq!(ids(&view, "providers"), [PROVIDER]);
    assert_eq!(ids(&view, "units"), ["cu-0001", "cu-0002"], "never another provider's unit");
    let (status, all) = get(&url, ca, Some((&operator.0, &operator.1))).await.unwrap();
    assert_eq!((status, ids(&all, "units").len()), (200, 3), "the operator sees the whole register");
    assert!(get(&url, ca, Some((&unpinned.0, &unpinned.1))).await.is_err(), "a certificate of the right issuer but not pinned gets nothing");
    assert!(get(&url, ca, Some((&foreign.0, &foreign.1))).await.is_err(), "a foreign issuer's certificate is refused in the handshake");
    assert!(get(&url, ca, None).await.is_err(), "no certificate, no register");
    check(dir.path(), &view);

    let wanted = [r#"outcome="served"} 2"#, r#"outcome="unpinned"} 1"#, r#"outcome="handshake-refused"} 2"#];
    let mut metrics = String::new();
    for _ in 0..50 {
        metrics = reqwest::get(&ops).await.unwrap().text().await.unwrap();
        if wanted.iter().all(|w| metrics.contains(w)) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert!(wanted.iter().all(|w| metrics.contains(w)), "{metrics}");
    assert!(!metrics.contains(PROVIDER) && !metrics.contains("CN="), "no party or subject in a label: {metrics}");
}

#[test]
fn a_pin_for_an_unlisted_party_is_refused_at_start() {
    let dir = tempfile::tempdir().unwrap();
    let example = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../services/fmsd/fixtures/profiles/flex/flex-register@1.example.json");
    std::fs::copy(example, dir.path().join("register.json")).unwrap();
    std::fs::write(dir.path().join("clients.json"), json!({"clients": [{"sha256": "00".repeat(32), "party": "9999999999999"}]}).to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_fmsd"))
        .current_dir(dir.path())
        .args(["serve-register", "--register", "register.json", "--clients", "clients.json", "--tls-dir", "tls", "--listen", "127.0.0.1:0"])
        .output()
        .unwrap();
    assert!(!out.status.success() && String::from_utf8_lossy(&out.stderr).contains("neither the operator nor a listed provider"));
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
