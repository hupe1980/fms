//! A TLS 1.3 listener's configuration on aws-lc-rs, preferring the post-quantum X25519MLKEM768
//! key exchange.

use crate::Error;
use rustls::RootCertStore;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::{ServerConfig, WebPkiClientVerifier};
use std::path::Path;
use std::sync::Arc;

/// The server configuration from `dir`: `cert.pem` (the chain), `key.pem`, and `ca.pem`, the
/// issuers a client certificate must chain to. A client certificate is optional at the
/// handshake; the application decides what an anonymous peer may do. ALPN offers h2 and
/// HTTP/1.1.
///
/// # Errors
/// If a file is missing or unreadable, or the key does not fit the certificate.
pub fn server(dir: &Path) -> Result<ServerConfig, Error> {
    let mut roots = RootCertStore::empty();
    for ca in CertificateDer::pem_file_iter(dir.join("ca.pem"))? {
        roots.add(ca?)?;
    }
    let chain = CertificateDer::pem_file_iter(dir.join("cert.pem"))?.collect::<Result<Vec<_>, _>>()?;
    let key = PrivateKeyDer::from_pem_file(dir.join("key.pem"))?;
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let verifier = WebPkiClientVerifier::builder_with_provider(Arc::new(roots), Arc::clone(&provider)).allow_unauthenticated().build()?;
    let mut config = ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_client_cert_verifier(verifier)
        .with_single_cert(chain, key)?;
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(config)
}
