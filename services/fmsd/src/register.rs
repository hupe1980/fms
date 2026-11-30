//! Serve `flex-register@1` to the operator and the listed providers over mutual TLS: each
//! client certificate is pinned, by the SHA-256 of its DER, to one party. A provider sees its
//! own entry and units, the operator the whole register, anyone else nothing: the handshake
//! refuses a certificate the issuer did not sign, and the service refuses one it does not know.
use crate::hex;
use crate::profiles::register::{self, Register};
use axum::{Extension, Json, Router, http::StatusCode, response::IntoResponse, routing::get};
use clap::Args;
use hyper_util::{rt::TokioIo, server::conn::auto, service::TowerToHyperService};
use prometheus_client::{
    encoding::EncodeLabelSet,
    metrics::{counter::Counter, family::Family},
};
use rustls::{
    RootCertStore, ServerConfig,
    pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
    server::WebPkiClientVerifier,
};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, net::SocketAddr, path::PathBuf, sync::Arc};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const MAX_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Args)]
pub(super) struct Options {
    /// The operator's flex-register@1 document.
    #[arg(long)]
    register: PathBuf,
    /// The pinned clients: `{"clients": [{"sha256": HEX, "party": "operator" or a provider id}]}`,
    /// HEX the SHA-256 of a client certificate's DER.
    #[arg(long)]
    clients: PathBuf,
    /// A directory with the issuer of client certificates (ca.pem) and the service's own
    /// certificate chain (cert.pem) and key (key.pem).
    #[arg(long)]
    tls_dir: PathBuf,
    /// The address to listen on, such as 0.0.0.0:8443.
    #[arg(long)]
    listen: SocketAddr,
    #[command(flatten)]
    ops: crate::ops::Args,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
struct Outcome {
    outcome: &'static str,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Clients {
    clients: Vec<Client>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Client {
    sha256: String,
    party: String,
}

/// Who a connection's certificate is pinned to.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Party {
    Operator,
    Provider(String),
}

fn read(path: &PathBuf) -> Result<Vec<u8>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(format!("{}: more than 16 MiB", path.display()).into());
    }
    Ok(bytes)
}

/// The register and the pins, checked against each other: every pinned provider is listed,
/// every fingerprint is a SHA-256 and pinned once.
fn load(o: &Options) -> Result<(Register, BTreeMap<String, Party>)> {
    let r = register::read(serde_json::from_slice(&read(&o.register)?)?).map_err(|e| format!("{}: {e}", o.register.display()))?;
    let c: Clients = serde_json::from_slice(&read(&o.clients)?).map_err(|e| format!("{}: {e}", o.clients.display()))?;
    let mut pins = BTreeMap::new();
    for client in c.clients {
        let fingerprint = client.sha256.to_ascii_lowercase();
        if fingerprint.len() != 64 || !fingerprint.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("{}: {} is not a SHA-256 fingerprint", o.clients.display(), client.sha256).into());
        }
        let party = if client.party == "operator" {
            Party::Operator
        } else if r.providers.iter().any(|p| p.id == client.party) {
            Party::Provider(client.party)
        } else {
            return Err(format!("{}: {} is neither the operator nor a listed provider", o.clients.display(), client.party).into());
        };
        if pins.insert(fingerprint.clone(), party).is_some() {
            return Err(format!("{}: {fingerprint} is pinned twice", o.clients.display()).into());
        }
    }
    Ok((r, pins))
}

fn tls(o: &Options) -> Result<ServerConfig> {
    let pem = |name: &str| o.tls_dir.join(name);
    let mut roots = RootCertStore::empty();
    for ca in CertificateDer::pem_file_iter(pem("ca.pem"))? {
        roots.add(ca?)?;
    }
    let chain = CertificateDer::pem_file_iter(pem("cert.pem"))?.collect::<std::result::Result<Vec<_>, _>>()?;
    let key = PrivateKeyDer::from_pem_file(pem("key.pem"))?;
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let verifier = WebPkiClientVerifier::builder_with_provider(Arc::new(roots), Arc::clone(&provider)).build()?;
    let mut config = ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_client_cert_verifier(verifier)
        .with_single_cert(chain, key)?;
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(config)
}

async fn document(Extension(register): Extension<Arc<Register>>, Extension(party): Extension<Party>) -> impl IntoResponse {
    let headers = [("cache-control", "no-store"), ("x-content-type-options", "nosniff")];
    let body = match &party {
        Party::Operator => Some((*register).clone()),
        Party::Provider(id) => register.view(id),
    };
    match body {
        Some(r) => (StatusCode::OK, headers, Json(serde_json::to_value(r).unwrap_or_default())).into_response(),
        None => (StatusCode::FORBIDDEN, headers).into_response(),
    }
}

pub(super) async fn serve(mut o: Options) -> Result<()> {
    let connections = Family::<Outcome, Counter>::default();
    let ops = crate::ops::Ops::new("serve-register", |r| {
        r.register("register_connections", "Register connections by outcome", connections.clone());
    });
    crate::ops::listen(&std::mem::take(&mut o.ops), &ops).await?;
    let (register, pins) = load(&o)?;
    let acceptor = TlsAcceptor::from(Arc::new(tls(&o)?));
    let listener = TcpListener::bind(o.listen).await?;
    let register = Arc::new(register);
    let pins = Arc::new(pins);
    eprintln!("flex-register@1 at https://{}/api/v1/flex/register for {} pinned clients", listener.local_addr()?, pins.len());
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
        let (acceptor, register, pins, ops, connections) = (acceptor.clone(), Arc::clone(&register), Arc::clone(&pins), Arc::clone(&ops), connections.clone());
        let count = move |outcome| connections.get_or_create(&Outcome { outcome }).inc();
        open.spawn(async move {
            let Ok(Ok(tls)) = tokio::time::timeout(std::time::Duration::from_secs(10), acceptor.accept(stream)).await else {
                count("handshake-refused");
                eprintln!("register: {peer}: handshake refused");
                return;
            };
            let fingerprint = tls.get_ref().1.peer_certificates().and_then(|c| c.first()).map(|leaf| hex(&Sha256::digest(leaf)));
            let Some(party) = fingerprint.as_ref().and_then(|f| pins.get(f)).cloned() else {
                count("unpinned");
                eprintln!("register: {peer}: certificate {} is not pinned", fingerprint.as_deref().unwrap_or("absent"));
                return;
            };
            let app = Router::new()
                .route("/api/v1/flex/register", get(document))
                .layer(Extension(register))
                .layer(Extension(party))
                .layer(axum::middleware::from_fn(crate::review::trace_context))
                .layer(axum::middleware::from_fn_with_state(ops, crate::ops::track));
            count("served");
            let served = auto::Builder::new(hyper_util::rt::TokioExecutor::new()).serve_connection(TokioIo::new(tls), TowerToHyperService::new(app)).await;
            if let Err(e) = served {
                eprintln!("register: {peer}: {e}");
            }
        });
    }
    // Stop accepting, then give open connections ten seconds to finish.
    let _ = tokio::time::timeout(std::time::Duration::from_secs(10), async { while open.join_next().await.is_some() {} }).await;
    Ok(())
}
