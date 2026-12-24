//! Hand an [`Order`] to a commissioned MSB over the Control Measures API.
//!
//! One [`Sender`] holds the mutual-TLS identity, the trust anchors and the brainpoolP256r1
//! content-signing key (Regelungen zum Übertragungsweg für API-Webdienste 1.2, Kap. 3.3,
//! TR-03116-3); energy-api's `ControlMeasuresClient` signs and sends, with no redirect, no proxy
//! and https only. Before every attempt the sender checks the order's deadline
//! ([`Order::deadline`]): a limit that cannot leave within five minutes of its grid decision is
//! withheld, never sent late. A retry is a new transaction that names the first in
//! `initialTransactionId`, the API's idempotency key.
//!
//! The callback listener ([`callback_router`]) refuses an answer whose content signature does not
//! verify against `callback.trust`, and any request with a body.
//!
//! Every observation is reported as a [`Receipt`] for the evidence log; the sender decides
//! nothing about the grid.

use super::{Command, Order, Reply};
use energy_api::client::control_measures::{ControlMeasuresClient, Delivery};
use energy_api::models::electricity::{LocationId, PreliminaryStatePositive, ReasonNegative, RequestMeta, StateNegative, StatePositive, StateUnknown};
use energy_api::server::control_measures::{ControlMeasuresHandler, verified_router};
use energy_api::transport::content_security;
use energy_api::transport::http::TlsConfig;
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
    /// The public origin the MSB calls and signs, e.g. `https://fms.example.de`.
    pub origin: String,
    /// fmsd's server certificate and key.
    pub identity: Pair,
    /// Issuers the MSB's TLS client certificate and its content-signing certificate chain to.
    /// Required: an anonymous or unsigned answer is refused.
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
    /// The content-signing certificate and brainpoolP256r1 key (TR-03116-3, TR-03109-4).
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
    /// If the file is unreadable or invalid, the destination or callback origin is not https, an
    /// attempt count is outside 1–5, no trust anchor is named for either direction, or a key is
    /// readable by others.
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
        origin(&self.callback.origin)?;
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

fn origin(text: &str) -> Result<reqwest::Url, ConfigError> {
    let url = reqwest::Url::parse(text).map_err(|e| err(format_args!("callback.origin: {e}")))?;
    let bare = url.path() == "/" && url.query().is_none() && url.fragment().is_none() && url.username().is_empty() && url.password().is_none();
    if url.scheme() != "https" || url.host().is_none() || !bare {
        return Err(err("callback.origin must be an https origin such as https://fms.example.de, without path"));
    }
    Ok(url)
}

fn certificates(paths: &[PathBuf]) -> Result<Vec<CertificateDer<'static>>, ConfigError> {
    paths.iter().map(|path| chain(path)).collect::<Result<Vec<_>, _>>().map(|all| all.concat())
}

fn roots(paths: &[PathBuf]) -> Result<rustls::RootCertStore, ConfigError> {
    let mut roots = rustls::RootCertStore::empty();
    for cert in certificates(paths)? {
        roots.add(cert).map_err(err)?;
    }
    Ok(roots)
}

/// Every certificate in a PEM file; a file without one is refused, so a mistyped trust file
/// fails at startup instead of at the first handshake.
fn chain(path: &Path) -> Result<Vec<CertificateDer<'static>>, ConfigError> {
    let certs = CertificateDer::pem_file_iter(path).and_then(|i| i.collect::<Result<Vec<_>, _>>()).map_err(|e| err(format_args!("{}: {e}", path.display())))?;
    if certs.is_empty() {
        return Err(err(format_args!("{}: no certificate in file", path.display())));
    }
    Ok(certs)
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
    client: ControlMeasuresClient,
    base: String,
    max_attempts: u32,
    backoff: Duration,
}

impl std::fmt::Debug for Sender {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sender").field("base", &self.base).field("max_attempts", &self.max_attempts).finish_non_exhaustive()
    }
}

impl Sender {
    /// Build the sender: mutual TLS with `identity`, server certificates checked against `trust`
    /// only, a 10-second answer timeout (the API's service-response time).
    ///
    /// # Errors
    /// If a certificate or key is unreadable, the signing key is not brainpoolP256r1 or does not
    /// fit a content-signing certificate, or the configuration fails [`MsbConfig::check`].
    pub fn new(config: &MsbConfig) -> Result<Self, ConfigError> {
        config.check()?;
        let read = |path: &Path| std::fs::read_to_string(path).map_err(|e| err(format_args!("{}: {e}", path.display())));
        let tls = TlsConfig {
            client_cert_pem: Some(read(&config.identity.cert)?),
            client_key_pem: Some(read(&config.identity.key)?),
            root_ca_pems: config.trust.iter().map(|path| chain(path).and_then(|_| read(path))).collect::<Result<_, _>>()?,
            accept_invalid_certs: false,
        };
        let signing = content_security::signing_key_from_pem(&read(&config.signing.key)?).map_err(|_| err("signing key: not a PKCS#8 brainpoolP256r1 key"))?;
        let signing_cert = chain(&config.signing.cert)?.into_iter().next().ok_or_else(|| err("signing certificate: none in file"))?;
        let base = reqwest::Url::parse(&config.destination).map_err(|e| err(format_args!("destination: {e}")))?;
        let client = ControlMeasuresClient::new(base, &tls, signing, signing_cert.as_ref()).map_err(|e| err(format_args!("MSB client: {e}")))?;
        Ok(Self { client, base: config.destination.clone(), max_attempts: config.max_attempts, backoff: Duration::from_millis(500) })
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
    ///
    /// Record the order's [`Stage::Submission`] durably before calling this: whoever finds it
    /// without a later stage does not know whether an attempt left, and takes over with
    /// `first_attempt` 2, which names the first transaction so the MSB can tell a repeat.
    pub async fn send(&self, order: &Order, first_attempt: u32, now: &(dyn Fn() -> Timestamp + Sync), record: &mut (dyn FnMut(Receipt) + Send)) -> Stage {
        let mut first_issue = None;
        let mut last = String::new();
        let last_attempt = self.max_attempts.max(first_attempt);
        for attempt in first_attempt..=last_attempt {
            let at = now();
            match order.uri_at(at) {
                Ok(_) => {}
                Err(e) => {
                    let detail = if attempt == first_attempt { e.to_string() } else { format!("{e} Last attempt: {last}.") };
                    record(Receipt { detail: Some(detail), ..order.receipt(Stage::Withheld, attempt, first_issue, at) });
                    return Stage::Withheld;
                }
            };
            first_issue.get_or_insert(at);
            match self.post(order, attempt, at).await {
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
            if attempt < last_attempt {
                let pause = self.backoff.saturating_mul(1 << (attempt - 1).min(8));
                tokio::time::sleep(pause).await;
            }
        }
        let detail = format!("no attempt of {last_attempt} was accepted; last: {last}");
        record(Receipt { detail: Some(detail), ..order.receipt(Stage::Unresolved, last_attempt, first_issue, now()) });
        Stage::Unresolved
    }

    async fn post(&self, order: &Order, attempt: u32, at: Timestamp) -> Result<(), Failure> {
        let meta = RequestMeta {
            transaction_id: order.attempt_transaction(attempt),
            initial_transaction_id: (attempt > 1).then(|| order.transaction()),
            creation_date_time: time::OffsetDateTime::from_unix_timestamp(at.as_second()).map_err(|_| Failure::Final("clock out of range".into()))?,
        };
        let delivery = match order.command() {
            Command::Limit(body) => self.client.konfiguration(order.location(), body, meta).await,
            Command::Release(body) => self.client.initial_zustand(order.location(), body, meta).await,
        };
        match delivery {
            Ok(Delivery::Accepted) => Ok(()),
            Ok(Delivery::Retryable(status)) => Err(Failure::Transient(format!("HTTP {status}"))),
            Ok(Delivery::Rejected(status)) => Err(Failure::Final(format!("MSB answered HTTP {status}; not retried"))),
            Err(energy_api::Error::Transport(why)) => Err(Failure::Transient(format!("transport: {why}"))),
            Err(e) => Err(Failure::Final(e.to_string())),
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

/// An answer and the way to say it is kept: the MSB hears success only then.
#[derive(Debug)]
pub struct Received {
    /// What the MSB answered.
    pub answer: Answer,
    /// Send once the answer is recorded, or known to need no record.
    pub kept: tokio::sync::oneshot::Sender<()>,
}

/// How long the MSB waits for an answer to be recorded before it hears HTTP 503.
const KEEP_WITHIN: Duration = Duration::from_secs(8);

/// The operator side of the Control Measures callbacks: each answer goes into a bounded channel.
/// A full channel, and an answer nobody recorded, give HTTP 503, so the MSB retries.
#[derive(Clone, Debug)]
pub struct Callbacks(pub tokio::sync::mpsc::Sender<Received>);

impl Callbacks {
    async fn deliver(&self, meta: RequestMeta, reference: &str, location: LocationId, reply: Reply) -> Result<(), energy_api::Error> {
        let reference = Uuid::parse_str(reference).map_err(|_| energy_api::Error::Http { status: 400, body: "referenceId is not a UUID".into() })?;
        let answer = Answer { reference, transaction: meta.transaction_id.to_string(), location, reply };
        let busy = || energy_api::Error::Http { status: 503, body: "not recorded, retry".into() };
        let (kept, recorded) = tokio::sync::oneshot::channel();
        self.0.try_send(Received { answer, kept }).map_err(|_| busy())?;
        match tokio::time::timeout(KEEP_WITHIN, recorded).await {
            Ok(Ok(())) => Ok(()),
            _ => Err(busy()),
        }
    }
}

impl ControlMeasuresHandler for Callbacks {
    async fn on_vorlaeufigepositiveantwort(
        &self,
        meta: RequestMeta,
        reference: String,
        loc: LocationId,
        _: PreliminaryStatePositive,
    ) -> Result<(), energy_api::Error> {
        self.deliver(meta, &reference, loc, Reply::Preliminary).await
    }
    async fn on_vorlaeufige_negative_antwort(
        &self,
        meta: RequestMeta,
        reference: String,
        loc: LocationId,
        _: StateNegative,
        reason: ReasonNegative,
    ) -> Result<(), energy_api::Error> {
        self.deliver(meta, &reference, loc, Reply::Failed(reason)).await
    }
    async fn on_positive_antwort(&self, meta: RequestMeta, reference: String, loc: LocationId, _: StatePositive) -> Result<(), energy_api::Error> {
        self.deliver(meta, &reference, loc, Reply::Succeeded).await
    }
    async fn on_negative_antwort(
        &self,
        meta: RequestMeta,
        reference: String,
        loc: LocationId,
        _: StateNegative,
        reason: ReasonNegative,
    ) -> Result<(), energy_api::Error> {
        self.deliver(meta, &reference, loc, Reply::Failed(reason)).await
    }
    async fn on_information_anweisung(&self, _: RequestMeta, _: String, _: LocationId, _: StateUnknown) -> Result<(), energy_api::Error> {
        // The state is unknown to the MSB as well: nothing settles; the engine's timeout decides.
        Ok(())
    }
}

/// The callback endpoints behind `callback.origin`: an answer needs a content signature by a
/// certificate that chains to `callback.trust` (401 otherwise) and carries no body (413).
///
/// # Errors
/// If the origin is not an https origin or a trust file is unreadable.
pub fn callback_router(callbacks: Callbacks, callback: &Callback) -> Result<axum::Router, ConfigError> {
    let anchors: Vec<Vec<u8>> = certificates(&callback.trust)?.iter().map(|c| c.as_ref().to_vec()).collect();
    verified_router(Arc::new(callbacks), origin(&callback.origin)?, &anchors, &[]).map_err(|e| err(format_args!("callback: {e}")))
}
