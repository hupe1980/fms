//! Private trust roots and exact peer leaf pins for the loopback rehearsal.
use super::Result;
use axum_server::tls_rustls::RustlsConfig;
use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, DistinguishedName, Error, RootCertStore, ServerConfig, SignatureScheme,
    client::{
        WebPkiServerVerifier,
        danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    },
    pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime, pem::PemObject},
    server::{
        WebPkiClientVerifier,
        danger::{ClientCertVerified, ClientCertVerifier},
    },
};
use sha2::{Digest, Sha256};
use std::{path::Path, sync::Arc};

/// The pin narrows a normal WebPKI verification to one provisioned end-entity certificate.
#[derive(Debug)]
struct Pinned<V: ?Sized> {
    verifier: Arc<V>,
    leaf: CertificateDer<'static>,
}
impl<V: ?Sized> Pinned<V> {
    fn check(&self, presented: &CertificateDer<'_>) -> std::result::Result<(), Error> {
        if presented == &self.leaf { Ok(()) } else { Err(Error::InvalidCertificate(CertificateError::ApplicationVerificationFailure)) }
    }
}

// Both rustls verifier traits delegate handshake signature verification to WebPKI.
macro_rules! delegate_signatures {
    () => {
        fn verify_tls12_signature(
            &self,
            message: &[u8],
            cert: &CertificateDer<'_>,
            sig: &DigitallySignedStruct,
        ) -> std::result::Result<HandshakeSignatureValid, Error> {
            self.verifier.verify_tls12_signature(message, cert, sig)
        }
        fn verify_tls13_signature(
            &self,
            message: &[u8],
            cert: &CertificateDer<'_>,
            sig: &DigitallySignedStruct,
        ) -> std::result::Result<HandshakeSignatureValid, Error> {
            self.verifier.verify_tls13_signature(message, cert, sig)
        }
        fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
            self.verifier.supported_verify_schemes()
        }
    };
}
impl ServerCertVerifier for Pinned<WebPkiServerVerifier> {
    fn verify_server_cert(
        &self,
        leaf: &CertificateDer<'_>,
        chain: &[CertificateDer<'_>],
        name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> std::result::Result<ServerCertVerified, Error> {
        self.check(leaf)?;
        self.verifier.verify_server_cert(leaf, chain, name, ocsp, now)
    }
    delegate_signatures!();
}
impl ClientCertVerifier for Pinned<dyn ClientCertVerifier> {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        self.verifier.root_hint_subjects()
    }
    fn verify_client_cert(&self, leaf: &CertificateDer<'_>, chain: &[CertificateDer<'_>], now: UnixTime) -> std::result::Result<ClientCertVerified, Error> {
        self.check(leaf)?;
        self.verifier.verify_client_cert(leaf, chain, now)
    }
    delegate_signatures!();
}

pub(super) struct Profile {
    pub client: ClientConfig,
    pub server: RustlsConfig,
    pub fingerprint: String,
}

impl Profile {
    pub fn load(dir: &Path) -> Result<Self> {
        let own = CertificateDer::from_pem_file(dir.join("cert.pem"))?;
        let key = PrivateKeyDer::from_pem_file(dir.join("key.pem"))?;
        let leaf = CertificateDer::from_pem_file(dir.join("peer.pem"))?;
        if own == leaf {
            return Err("peer.pem must identify the opposite role".into());
        }
        let fingerprint = hex(&Sha256::digest(leaf.as_ref()));
        let mut roots = RootCertStore::empty();
        roots.add(CertificateDer::from_pem_file(dir.join("ca.pem"))?)?;
        let roots = Arc::new(roots);
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let server_peer = WebPkiServerVerifier::builder_with_provider(roots.clone(), provider.clone()).build()?;
        let client_peer = WebPkiClientVerifier::builder_with_provider(roots, provider.clone()).build()?;
        let versions = &[&rustls::version::TLS13];
        let mut client = ClientConfig::builder_with_provider(provider.clone())
            .with_protocol_versions(versions)?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(Pinned { verifier: server_peer, leaf: leaf.clone() }))
            .with_client_auth_cert(vec![own.clone()], key.clone_key())?;
        client.resumption = rustls::client::Resumption::disabled();
        let mut server = ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(versions)?
            .with_client_cert_verifier(Arc::new(Pinned { verifier: client_peer, leaf }))
            .with_single_cert(vec![own], key)?;
        server.send_tls13_tickets = 0;
        Ok(Self { client, server: RustlsConfig::from_config(Arc::new(server)), fingerprint })
    }
}

/// Lowercase hex of a digest.
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn matching_pin_still_requires_expected_name_and_current_validity() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let pair = temp.path().join("pair");
        super::super::identities::generate(&pair)?;
        let dir = pair.join("controller");
        let leaf = CertificateDer::from_pem_file(dir.join("peer.pem"))?;
        let mut roots = RootCertStore::empty();
        roots.add(CertificateDer::from_pem_file(dir.join("ca.pem"))?)?;
        let verifier = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), Arc::new(rustls::crypto::aws_lc_rs::default_provider())).build()?;
        let pinned = Pinned { verifier, leaf: leaf.clone() };
        let now = UnixTime::now();
        let msb = ServerName::try_from("msb.localhost")?;
        pinned.verify_server_cert(&leaf, &[], &msb, &[], now)?;
        assert!(pinned.verify_server_cert(&leaf, &[], &ServerName::try_from("controller.localhost")?, &[], now).is_err());
        let later = UnixTime::since_unix_epoch(Duration::from_secs(now.as_secs() + 2 * 86400));
        assert!(pinned.verify_server_cert(&leaf, &[], &msb, &[], later).is_err());
        Ok(())
    }
}
