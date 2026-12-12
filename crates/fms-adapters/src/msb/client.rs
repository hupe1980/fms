//! Hand an [`Order`] to a commissioned MSB over the Control Measures API.
//!
//! One [`Sender`] holds the mutual-TLS identity, the trust anchors and the content-signing key
//! (Regelungen zum Übertragungsweg für API-Webdienste 1.2, Kap. 3.3, TR-03116-3). It follows no
//! redirect, uses no proxy and speaks https only. Before every attempt it checks the order's
//! deadline ([`Order::deadline`]): a limit that cannot leave within five minutes of its grid
//! decision is withheld, never sent late. A retry is a new transaction that names the first in
//! `initialTransactionId`, the API's idempotency key.
//!
//! Every observation is reported as a [`Receipt`] for the evidence log; the sender decides
//! nothing about the grid.

use super::{Order, Reply};
use energy_api::models::electricity::{LocationId, PreliminaryStatePositive, ReasonNegative, StateNegative, StatePositive, StateUnknown};
use energy_api::server::control_measures::ControlMeasuresHandler;
use energy_api::transport::content_security::{self, ContentSigningKey, SignedInputs};
use fms_core::receipt::{Receipt, Stage};
use jiff::Timestamp;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

/// A certificate and its private key, as PEM files.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pair {
    /// Certificate (chain) PEM.
    pub cert: PathBuf,
    /// PKCS#8 private key PEM, readable by its owner only.
    pub key: PathBuf,
}

/// Where fmsd listens for the MSB's answers.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Callback {
    /// Socket address, e.g. `0.0.0.0:8443`.
    pub listen: std::net::SocketAddr,
    /// fmsd's server certificate and key.
    pub identity: Pair,
    /// Issuers an MSB's client certificate must chain to. Required: an anonymous answer is refused.
    pub trust: Vec<PathBuf>,
}

/// One commissioned MSB, read from a JSON file (`fmsd monitor --msb FILE`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MsbConfig {
    /// The MSB's Control Measures base URL, https only, e.g. `https://msb.example.de/api`.
    pub destination: String,
    /// fmsd's client certificate (EMT.API, SM-PKI) for mutual TLS.
    pub identity: Pair,
    /// Issuers the MSB's server certificate must chain to (the SM-PKI roots).
    pub trust: Vec<PathBuf>,
    /// The content-signing certificate and P-256 key (TR-03116-3).
    pub signing: Pair,
    /// Where the MSB's callbacks arrive.
    pub callback: Callback,
    /// Attempts per order, 1 to 5. Default 3.
    #[serde(default = "three")]
    pub max_attempts: u32,
}

const fn three() -> u32 {
    3
}

/// Why a sender could not be set up. Never carries key material.
#[derive(Debug)]
pub struct ConfigError(pub String);

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for ConfigError {}

fn err(what: impl std::fmt::Display) -> ConfigError {
    ConfigError(what.to_string())
}

/// A private key file must not be readable by group or others.
pub fn check_private(path: &Path) -> Result<(), ConfigError> {
    let meta = std::fs::metadata(path).map_err(|e| err(format_args!("{}: {e}", path.display())))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o077 != 0 {
            return Err(err(format_args!("{}: a private key must be readable by its owner only (chmod 600)", path.display())));
        }
    }
    #[cfg(not(unix))]
    let _ = meta;
    Ok(())
}

impl MsbConfig {
    /// Read and check a configuration file.
    ///
    /// # Errors
    /// If the file is unreadable or invalid, the destination is not https, an attempt count is
    /// outside 1–5, no trust anchor is named for either direction, or a key is readable by others.
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let text = std::fs::read_to_string(path).map_err(|e| err(format_args!("{}: {e}", path.display())))?;
        let config: Self = serde_json::from_str(&text).map_err(|e| err(format_args!("{}: {e}", path.display())))?;
        config.check()?;
        Ok(config)
    }

    /// The checks [`MsbConfig::load`] applies.
    ///
    /// # Errors
    /// See [`MsbConfig::load`].
    pub fn check(&self) -> Result<(), ConfigError> {
        let url = reqwest::Url::parse(&self.destination).map_err(|e| err(format_args!("destination: {e}")))?;
        if url.scheme() != "https" || url.host().is_none() || !url.username().is_empty() || url.password().is_some() {
            return Err(err("destination must be an https URL without credentials"));
        }
        if url.query().is_some() || url.fragment().is_some() {
            return Err(err("destination must carry no query or fragment"));
        }
        if !(1..=super::MAX_ATTEMPTS).contains(&self.max_attempts) {
            return Err(err("max_attempts must be 1 to 5"));
        }
        if self.trust.is_empty() || self.callback.trust.is_empty() {
            return Err(err("name the issuers to trust for the MSB (trust) and for its callbacks (callback.trust)"));
        }
        for key in [&self.identity.key, &self.signing.key, &self.callback.identity.key] {
            check_private(key)?;
        }
        Ok(())
    }
}

fn roots(paths: &[PathBuf]) -> Result<rustls::RootCertStore, ConfigError> {
    let mut roots = rustls::RootCertStore::empty();
    for path in paths {
        for cert in CertificateDer::pem_file_iter(path).map_err(|e| err(format_args!("{}: {e}", path.display())))? {
            roots.add(cert.map_err(|e| err(format_args!("{}: {e}", path.display())))?).map_err(|e| err(format_args!("{}: {e}", path.display())))?;
        }
    }
    Ok(roots)
}

fn chain(path: &Path) -> Result<Vec<CertificateDer<'static>>, ConfigError> {
    CertificateDer::pem_file_iter(path).and_then(|i| i.collect::<Result<Vec<_>, _>>()).map_err(|e| err(format_args!("{}: {e}", path.display())))
}

fn key(path: &Path) -> Result<PrivateKeyDer<'static>, ConfigError> {
    PrivateKeyDer::from_pem_file(path).map_err(|e| err(format_args!("{}: {e}", path.display())))
}

/// The rustls server configuration for the callback listener: TLS 1.2 or 1.3, and a client
/// certificate from `callback.trust` is required at the handshake.
///
/// # Errors
/// If a file is unreadable or the key does not fit the certificate.
pub fn callback_tls(callback: &Callback) -> Result<rustls::ServerConfig, ConfigError> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let verifier =
        rustls::server::WebPkiClientVerifier::builder_with_provider(Arc::new(roots(&callback.trust)?), Arc::clone(&provider)).build().map_err(err)?;
    let mut config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(err)?
        .with_client_cert_verifier(verifier)
        .with_single_cert(chain(&callback.identity.cert)?, key(&callback.identity.key)?)
        .map_err(err)?;
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(config)
}

/// Sends orders to one MSB.
pub struct Sender {
    client: reqwest::Client,
    base: String,
    signing: ContentSigningKey,
    cert_header: String,
    max_attempts: u32,
    backoff: Duration,
}

impl std::fmt::Debug for Sender {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sender").field("base", &self.base).field("max_attempts", &self.max_attempts).finish_non_exhaustive()
    }
}

impl Sender {
    /// Build the sender: mutual TLS with `identity`, server certificates checked against `trust`,
    /// a 10-second answer timeout (the API's service-response time).
    ///
    /// # Errors
    /// If a certificate or key is unreadable, the signing key is not P-256, or the configuration
    /// fails [`MsbConfig::check`].
    pub fn new(config: &MsbConfig) -> Result<Self, ConfigError> {
        config.check()?;
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let tls = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(err)?
            .with_root_certificates(roots(&config.trust)?)
            .with_client_auth_cert(chain(&config.identity.cert)?, key(&config.identity.key)?)
            .map_err(err)?;
        let client = reqwest::Client::builder()
            .use_preconfigured_tls(tls)
            .https_only(true)
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .timeout(Duration::from_secs(10))
            .build()
            .map_err(err)?;
        let signing_pem = std::fs::read_to_string(&config.signing.key).map_err(|e| err(format_args!("{}: {e}", config.signing.key.display())))?;
        let signing = content_security::signing_key_from_pem(&signing_pem).map_err(|_| err("signing key: not a PKCS#8 P-256 key"))?;
        let signing_cert = chain(&config.signing.cert)?.into_iter().next().ok_or_else(|| err("signing certificate: none in file"))?;
        Ok(Self {
            client,
            base: config.destination.trim_end_matches('/').to_owned(),
            signing,
            cert_header: content_security::cert_header_value(signing_cert.as_ref()),
            max_attempts: config.max_attempts,
            backoff: Duration::from_millis(500),
        })
    }

    /// The pause before the second attempt; it doubles with every further one.
    #[must_use]
    pub fn with_backoff(mut self, backoff: Duration) -> Self {
        self.backoff = backoff;
        self
    }

    /// Send `order`, reporting each observation to `record`, and return the last stage:
    /// [`Stage::Accepted`] when the MSB took the order (its business answer arrives as a callback),
    /// [`Stage::Withheld`] when the deadline passed before an attempt could leave, and
    /// [`Stage::Unresolved`] when no attempt was accepted.
    pub async fn send(&self, order: &Order, now: &(dyn Fn() -> Timestamp + Sync), record: &mut (dyn FnMut(Receipt) + Send)) -> Stage {
        let mut first_issue = None;
        record(order.receipt(Stage::Submission, 1, None, now()));
        let mut last = String::new();
        for attempt in 1..=self.max_attempts {
            let at = now();
            let uri = match order.uri_at(at) {
                Ok(uri) => uri,
                Err(e) => {
                    let detail = if attempt == 1 { e.to_string() } else { format!("{e} Last attempt: {last}.") };
                    record(Receipt { detail: Some(detail), ..order.receipt(Stage::Withheld, attempt, first_issue, at) });
                    return Stage::Withheld;
                }
            };
            first_issue.get_or_insert(at);
            match self.post(order, uri, attempt, at).await {
                Ok(()) => {
                    record(order.receipt(Stage::Accepted, attempt, first_issue, now()));
                    return Stage::Accepted;
                }
                Err(Failure::Final(why)) => {
                    record(Receipt { detail: Some(why), ..order.receipt(Stage::Unresolved, attempt, first_issue, now()) });
                    return Stage::Unresolved;
                }
                Err(Failure::Transient(why)) => last = why,
            }
            if attempt < self.max_attempts {
                let pause = self.backoff.saturating_mul(1 << (attempt - 1).min(8));
                tokio::time::sleep(pause).await;
            }
        }
        let detail = format!("no attempt of {} was accepted; last: {last}", self.max_attempts);
        record(Receipt { detail: Some(detail), ..order.receipt(Stage::Unresolved, self.max_attempts, first_issue, now()) });
        Stage::Unresolved
    }

    async fn post(&self, order: &Order, uri: &str, attempt: u32, at: Timestamp) -> Result<(), Failure> {
        // Sign the URL exactly as it goes on the wire.
        let url = reqwest::Url::parse(&format!("{}{uri}", self.base)).map_err(|_| Failure::Final("order URL is invalid".into()))?.to_string();
        let first = order.transaction().to_string();
        let transaction = order.attempt_transaction(attempt).to_string();
        let initial = (attempt > 1).then_some(first.as_str());
        let created = Timestamp::from_second(at.as_second()).map_err(|_| Failure::Final("clock out of range".into()))?.to_string();
        let inputs = SignedInputs { uri: &url, payload: &[], creation_date_time: &created, transaction_id: &transaction, initial_transaction_id: initial };
        let (digest, signature) = content_security::sign_request(&inputs, &self.signing).map_err(|_| Failure::Final("content signature failed".into()))?;
        let mut request = self
            .client
            .post(&url)
            .header("transactionId", &transaction)
            .header("creationDateTime", &created)
            .header(content_security::HEADER_DIGEST, digest)
            .header(content_security::HEADER_SIGNATURE, signature)
            .header(content_security::HEADER_CERT, &self.cert_header);
        if let Some(initial) = initial {
            request = request.header("initialTransactionId", initial);
        }
        let response = request.send().await.map_err(|e| {
            Failure::Transient(if e.is_timeout() {
                "no answer within 10 s".into()
            } else if e.is_connect() {
                "connection or TLS handshake failed".into()
            } else {
                "transport error".into()
            })
        })?;
        let status = response.status();
        match status.as_u16() {
            202 => Ok(()),
            408 | 429 | 500..=599 => Err(Failure::Transient(format!("HTTP {status}"))),
            _ => Err(Failure::Final(format!("MSB answered HTTP {status}; not retried"))),
        }
    }
}

enum Failure {
    Transient(String),
    Final(String),
}

/// One answer from the MSB, as its callback carried it.
#[derive(Debug)]
pub struct Answer {
    /// The first transaction of the order answered (`referenceId`).
    pub reference: Uuid,
    /// The callback's own `transactionId`.
    pub transaction: String,
    /// The resource answered for.
    pub location: LocationId,
    /// What the MSB reported.
    pub reply: Reply,
}

/// The operator side of the Control Measures callbacks: each answer goes into a bounded channel;
/// a full channel answers HTTP 503, so the MSB retries instead of being lost.
#[derive(Clone, Debug)]
pub struct Callbacks(pub tokio::sync::mpsc::Sender<Answer>);

impl Callbacks {
    fn deliver(&self, transaction: String, reference: &str, location: LocationId, reply: Reply) -> Result<(), energy_api::Error> {
        let reference = Uuid::parse_str(reference).map_err(|_| energy_api::Error::Http { status: 400, body: "referenceId is not a UUID".into() })?;
        if transaction.is_empty() || transaction.len() > 64 {
            return Err(energy_api::Error::Http { status: 400, body: "transactionId missing or too long".into() });
        }
        self.0.try_send(Answer { reference, transaction, location, reply }).map_err(|_| energy_api::Error::Http { status: 503, body: "busy, retry".into() })
    }
}

impl ControlMeasuresHandler for Callbacks {
    async fn on_vorlaeufigepositiveantwort(
        &self,
        tx: String,
        _: String,
        reference: String,
        loc: LocationId,
        _: PreliminaryStatePositive,
    ) -> Result<(), energy_api::Error> {
        self.deliver(tx, &reference, loc, Reply::Preliminary)
    }
    async fn on_vorlaeufige_negative_antwort(
        &self,
        tx: String,
        _: String,
        reference: String,
        loc: LocationId,
        _: StateNegative,
        reason: ReasonNegative,
    ) -> Result<(), energy_api::Error> {
        self.deliver(tx, &reference, loc, Reply::Failed(reason))
    }
    async fn on_positive_antwort(&self, tx: String, _: String, reference: String, loc: LocationId, _: StatePositive) -> Result<(), energy_api::Error> {
        self.deliver(tx, &reference, loc, Reply::Succeeded)
    }
    async fn on_negative_antwort(
        &self,
        tx: String,
        _: String,
        reference: String,
        loc: LocationId,
        _: StateNegative,
        reason: ReasonNegative,
    ) -> Result<(), energy_api::Error> {
        self.deliver(tx, &reference, loc, Reply::Failed(reason))
    }
    async fn on_information_anweisung(&self, _: String, _: String, _: String, _: LocationId, _: StateUnknown) -> Result<(), energy_api::Error> {
        // The state is unknown to the MSB as well: nothing settles; the engine's timeout decides.
        Ok(())
    }
}

/// The callback endpoints. A body larger than [`CALLBACK_BODY_LIMIT`], or one of unknown length
/// over HTTP/1.1, is refused with 413; answers carry their data in the query.
pub fn callback_router(callbacks: Callbacks) -> axum::Router {
    energy_api::server::control_measures::router(Arc::new(callbacks)).layer(axum::middleware::from_fn(bounded_body))
}

/// The largest body a callback may declare. Control Measures callbacks carry their data in the
/// query; the router's handlers never read a body, so a size limit on body extractors would not
/// apply. This refuses a large or unbounded body before any handler runs.
pub const CALLBACK_BODY_LIMIT: u64 = 4096;

async fn bounded_body(request: axum::extract::Request, next: axum::middleware::Next) -> axum::response::Response {
    use axum::http::{StatusCode, header};
    use axum::response::IntoResponse;
    let headers = request.headers();
    let declared = headers.get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok());
    let unbounded = headers.contains_key(header::TRANSFER_ENCODING) || (declared.is_none() && headers.contains_key(header::CONTENT_LENGTH));
    if unbounded || declared.is_some_and(|n| n > CALLBACK_BODY_LIMIT) {
        return (StatusCode::PAYLOAD_TOO_LARGE, "a callback carries no body").into_response();
    }
    next.run(request).await
}
