//! `fmsd monitor --cluster FILE`: three or more fmsd nodes that share one journal.
//!
//! The journal ([`factlog::raft`]) holds the monitor's ordered inputs, the same rows a
//! recording holds: measurements, ticks, and every order's receipts. A row counts once a majority has it on
//! disk. The engine is a pure function of the rows, so every node derives the same evidence log
//! with the same hash chain, the same open orders and the same answers. Only the leader of a
//! majority reads the station, decides and sends; a node without a majority does nothing, and its
//! limits end at their own end time.

use crate::hex;
use crate::recording::{Position, check_version};
use axum::{Router, body::Bytes, extract::DefaultBodyLimit, extract::State, routing::post};
use factlog::raft::{RaftJournal, Transport};
use factlog::{Fact, Head};
use fms_adapters::feeder_export::Row;
use rustls::client::verify_server_name;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, pem::PemObject};
use rustls::server::ParsedCertificate;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::task::JoinSet;
use tokio_rustls::TlsAcceptor;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// The most one message holds. A longer journal reaches a node that lost its own in several.
const MAX_MESSAGE: usize = factlog::raft::MAX_MESSAGE_BYTES;
const HEARTBEAT: Duration = Duration::from_millis(500);
const ELECTION: (Duration, Duration) = (Duration::from_millis(1500), Duration::from_secs(3));
/// How long a row may wait for a majority.
const COMMIT: Duration = Duration::from_secs(10);

/// The membership file, the same on every node but for `node`, `data`, `listen` and `tls_dir`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Config {
    /// This node's number in `members`.
    pub node: u64,
    /// This node's own directory for the journal and the recording.
    pub data: PathBuf,
    /// Where the other nodes reach this one.
    pub listen: SocketAddr,
    /// `ca.pem` (the group's own issuer), `cert.pem` and `key.pem`.
    pub tls_dir: PathBuf,
    /// Every voter: its number and `host:port`. Its certificate names the host.
    pub members: BTreeMap<u64, String>,
}

/// The host of `host:port`, as a name a certificate can carry.
fn host(address: &str) -> std::result::Result<ServerName<'static>, String> {
    let url = reqwest::Url::parse(&format!("https://{address}")).map_err(|e| format!("member {address:?}: {e}"))?;
    if url.path() != "/" || url.port_or_known_default().is_none() || !address.contains(':') {
        return Err(format!("member {address:?}: expected host:port"));
    }
    let name = url.host_str().unwrap_or_default().trim_matches(['[', ']']).to_owned();
    ServerName::try_from(name).map_err(|e| format!("member {address:?}: {e}"))
}

impl Config {
    pub(crate) fn load(path: &Path) -> Result<Self> {
        let at = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
        let text = std::fs::read_to_string(path).map_err(|e| at(&e))?;
        let config: Self = serde_json::from_str(&text).map_err(|e| at(&e))?;
        config.check().map_err(|e| at(&e))?;
        Ok(config)
    }

    fn check(&self) -> std::result::Result<(), String> {
        if self.members.len() < 3 || self.members.len().is_multiple_of(2) {
            return Err(format!("{} members: a group needs three, five or seven nodes to outlive the loss of one", self.members.len()));
        }
        if !self.members.contains_key(&self.node) {
            return Err(format!("node {} is not in members", self.node));
        }
        if self.members.values().collect::<BTreeSet<_>>().len() != self.members.len() {
            return Err("two members share an address".into());
        }
        self.members.values().try_for_each(|a| host(a).map(drop))?;
        fms_adapters::msb::client::check_private(&self.tls_dir.join("key.pem")).map_err(|e| e.to_string())
    }

    /// This node's recording of the rows the group agreed on.
    pub(crate) fn recording(&self) -> PathBuf {
        self.data.join("recording")
    }

    /// The two ends of a node's TLS 1.3: it accepts only a certificate of the group's issuer, and
    /// calls only a host whose certificate names it.
    fn tls(&self) -> Result<(rustls::ServerConfig, rustls::ClientConfig)> {
        let file = |name: &str| self.tls_dir.join(name);
        let at = |name: &str, e: &dyn std::fmt::Display| format!("{}: {e}", file(name).display());
        let mut roots = rustls::RootCertStore::empty();
        for ca in CertificateDer::pem_file_iter(file("ca.pem")).map_err(|e| at("ca.pem", &e))? {
            roots.add(ca.map_err(|e| at("ca.pem", &e))?)?;
        }
        if roots.is_empty() {
            return Err(at("ca.pem", &"no certificate in file").into());
        }
        let roots = Arc::new(roots);
        let chain =
            CertificateDer::pem_file_iter(file("cert.pem")).and_then(Iterator::collect::<std::result::Result<Vec<_>, _>>).map_err(|e| at("cert.pem", &e))?;
        let key = || PrivateKeyDer::from_pem_file(file("key.pem")).map_err(|e| at("key.pem", &e));
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let verifier = rustls::server::WebPkiClientVerifier::builder_with_provider(Arc::clone(&roots), Arc::clone(&provider)).build()?;
        let mut server = rustls::ServerConfig::builder_with_provider(Arc::clone(&provider))
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .with_client_cert_verifier(verifier)
            .with_single_cert(chain.clone(), key()?)?;
        server.alpn_protocols = vec![b"http/1.1".to_vec()];
        let client = rustls::ClientConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .with_root_certificates(roots)
            .with_client_auth_cert(chain, key()?)?;
        Ok((server, client))
    }
}

/// Serve `routes` over TLS until the task is dropped. `admit` sees the peer's certificate.
pub(crate) async fn serve(
    listener: TcpListener,
    acceptor: TlsAcceptor,
    routes: Router,
    what: &'static str,
    admit: impl Fn(Option<&CertificateDer<'_>>) -> bool + Send + Sync + 'static,
    limit: Option<Duration>,
) {
    let admit = Arc::new(admit);
    // Dropped with this future, so no connection outlives the listener.
    let mut connections = JoinSet::new();
    let slots = Arc::new(tokio::sync::Semaphore::new(crate::connection::MAX_CONNECTIONS));
    loop {
        while connections.try_join_next().is_some() {}
        let Ok(slot) = Arc::clone(&slots).acquire_owned().await else { return };
        let Ok((stream, peer)) = listener.accept().await else {
            tokio::time::sleep(Duration::from_millis(50)).await;
            continue;
        };
        let (acceptor, routes, admit) = (acceptor.clone(), routes.clone(), Arc::clone(&admit));
        connections.spawn(async move {
            let _slot = slot;
            let Ok(Ok(tls)) = tokio::time::timeout(Duration::from_secs(10), acceptor.accept(stream)).await else {
                eprintln!("{what} from {peer}: handshake refused");
                return;
            };
            if !admit(tls.get_ref().1.peer_certificates().and_then(|c| c.first())) {
                eprintln!("{what} from {peer}: the certificate names no member; refused");
                return;
            }
            // Members reconnect at will; only a bounded connection is worth a line.
            if let Err(e) = crate::connection::serve(tls, routes, limit).await
                && limit.is_some()
            {
                eprintln!("{what} from {peer}: {e}");
            }
        });
    }
}

/// Raft messages as HTTPS POSTs between members.
struct Peers {
    client: reqwest::Client,
}

impl Transport for Peers {
    async fn send(&self, _: u64, address: &str, message: Vec<u8>) -> std::io::Result<Vec<u8>> {
        let answer = self.client.post(format!("https://{address}/raft")).body(message).send().await.map_err(std::io::Error::other)?;
        let answer = answer.error_for_status().map_err(std::io::Error::other)?;
        Ok(answer.bytes().await.map_err(std::io::Error::other)?.into())
    }
}

/// This node cannot record: another one leads, or no majority answers. Nothing was applied here;
/// a row may still commit and then arrives like any other node's.
#[derive(Debug)]
pub(crate) struct LostLead(pub String);

impl std::fmt::Display for LostLead {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for LostLead {}

/// What every node must share to derive the same evidence. The first record of a journal.
const SESSION: &str = "fms.session";
/// One row, and the evidence head it was decided on.
const ROW: &str = "fms.row";

#[derive(Serialize, Deserialize)]
struct Session {
    commissioned: String,
    fmsd: String,
    /// The recording this journal goes on from; empty for a new one.
    #[serde(default)]
    continues: Position,
}

#[derive(Serialize)]
struct Entry<'a> {
    after: &'a str,
    row: &'a Row,
}

#[derive(Deserialize)]
struct Recorded<'a> {
    after: String,
    #[serde(borrow)]
    row: &'a RawValue,
}

/// The digest of what this node was commissioned with: the feeder model with its rule set, the
/// point map and the MSB.
pub(crate) fn commissioned(parts: &[&[u8]]) -> String {
    let mut digest = Sha256::new();
    for part in parts {
        digest.update(u64::try_from(part.len()).unwrap_or(u64::MAX).to_be_bytes());
        digest.update(part);
    }
    hex(&digest.finalize())
}

/// How the group stands, for the desk and the metrics.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct View {
    node: u64,
    members: usize,
    leader: Option<u64>,
    /// How many more nodes may fail before nothing is recorded; known to the leader.
    spare: Option<usize>,
}

impl View {
    pub(crate) fn leading(&self) -> bool {
        self.leader == Some(self.node)
    }

    pub(crate) fn spare(&self) -> Option<usize> {
        self.spare
    }

    pub(crate) fn has_leader(&self) -> bool {
        self.leader.is_some()
    }
}

/// This node's part in the group.
pub(crate) struct Group {
    pub(crate) node: Arc<RaftJournal>,
    config: Config,
    session: Session,
    /// The last record applied here.
    head: Head,
    /// Where the journal's first row follows, once the journal says so.
    base: Option<Position>,
    _server: JoinSet<()>,
}

impl Group {
    /// Open this node's journal, listen for the others and, with `form`, found the group.
    pub(crate) async fn open(config: Config, commissioned: String, form: bool) -> Result<Self> {
        let (server, client) = config.tls()?;
        let mut dir = std::fs::DirBuilder::new();
        dir.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut dir, 0o700);
        dir.create(&config.data).map_err(|e| format!("{}: {e}", config.data.display()))?;
        let client = reqwest::Client::builder()
            .use_preconfigured_tls(client)
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(2))
            .timeout(Duration::from_secs(30))
            .build()?;
        let journal = config.data.join("journal");
        let existed = journal.exists();
        let node = RaftJournal::options()
            .timing(HEARTBEAT, ELECTION)
            .append_timeout(COMMIT)
            .open(config.node, &journal, Peers { client })
            .await
            .map_err(|e| format!("{}: {e}", config.data.display()))?;
        let listener = TcpListener::bind(config.listen).await.map_err(|e| format!("cluster listen {}: {e}", config.listen))?;
        let routes = Router::new()
            .route("/raft", post(|State(node): State<Arc<RaftJournal>>, body: Bytes| async move { node.handle(Vec::from(body)).await }))
            .layer(DefaultBodyLimit::max(MAX_MESSAGE))
            .with_state(Arc::clone(&node));
        let names = config.members.values().map(|a| host(a)).collect::<std::result::Result<Vec<_>, _>>()?;
        let member = move |cert: Option<&CertificateDer<'_>>| {
            let cert = cert.and_then(|c| ParsedCertificate::try_from(c).ok());
            cert.is_some_and(|c| names.iter().any(|n| verify_server_name(&c, n).is_ok()))
        };
        let mut served = JoinSet::new();
        served.spawn(serve(listener, TlsAcceptor::from(Arc::new(server)), routes, "cluster node", member, None));
        // openraft publishes the stored membership shortly after the start.
        let mut formed = !node.status().voters.is_empty();
        for _ in 0..if existed { 40 } else { 0 } {
            if formed {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
            formed = !node.status().voters.is_empty();
        }
        if form && !formed {
            node.initialize(config.members.clone()).await.map_err(|e| format!("cannot form the group: {e}"))?;
        } else if !formed {
            eprintln!("This node has no journal yet and waits for its group. Form a new group once, on one node, with --form-cluster.");
        }
        let session = Session { commissioned, fmsd: env!("CARGO_PKG_VERSION").into(), continues: Position::default() };
        Ok(Self { node, config, session, head: Head::EMPTY, base: None, _server: served })
    }

    pub(crate) fn view(&self) -> View {
        let leader = if self.node.is_leader() { Some(self.node.id()) } else { self.node.leader().filter(|&l| l != self.node.id()) };
        View { node: self.node.id(), members: self.config.members.len(), leader, spare: self.node.status().spare() }
    }

    /// The last record applied here.
    pub(crate) fn applied(&self) -> u64 {
        self.head.seq
    }

    /// Whether every record this node holds is applied.
    pub(crate) fn caught_up(&self) -> bool {
        self.node.head() == self.head
    }

    /// The decision ticks recorded before this journal began; `None` until the journal is read.
    pub(crate) fn ticks_before(&self) -> Option<u64> {
        self.base.as_ref().map(|b| b.ticks)
    }

    /// The row a journal record holds, counted from the start of the recording.
    fn row_at(&self, seq: u64) -> Option<u64> {
        self.base.as_ref().map(|b| b.rows + seq - 1)
    }

    /// Pass over the records whose rows this node's recording, which stands at `position`, holds.
    pub(crate) fn align(&mut self, position: &Position) -> Result<()> {
        let last = self.node.head().seq;
        if self.head != Head::EMPTY || last == 0 {
            return Ok(());
        }
        self.take(&self.node.record(1)?, &position.head, position)?;
        let held = self.base.as_ref().map_or(1, |b| position.rows - b.rows + 1);
        if (2..=last).contains(&held) {
            self.head = Head { seq: held, digest: self.node.record(held)?.digest() };
        }
        Ok(())
    }

    /// Begin to lead: bind an empty journal to this commissioning, and make the members of the
    /// configuration the voters.
    pub(crate) async fn lead(&mut self, position: &Position) -> Result<()> {
        if self.head == Head::EMPTY {
            self.session.continues = position.clone();
            let fact = Fact::json(SESSION, &self.session)?;
            self.head = self.node.append_if_head(self.head, fact).await.map_err(lost)?;
            self.base = Some(position.clone());
        }
        if self.row_at(self.head.seq) != Some(position.rows) {
            return Err(format!("this node's recording holds {} rows, its group's journal ends at another", position.rows).into());
        }
        let voters: BTreeSet<u64> = self.node.status().voters.into_iter().collect();
        if !voters.iter().eq(self.config.members.keys()) {
            eprintln!("Changing the voters from {voters:?} to {:?}", self.config.members.keys());
            self.node.set_voters(self.config.members.clone(), Duration::from_secs(30)).await.map_err(lost)?;
        }
        Ok(())
    }

    /// Record `row`, decided on the evidence head `after`, with a majority.
    pub(crate) async fn commit(&mut self, after: &str, row: &Row) -> Result<()> {
        let fact = Fact::json(ROW, &Entry { after, row })?;
        self.head = self.node.append_if_head(self.head, fact).await.map_err(lost)?;
        Ok(())
    }

    /// Take the next record of the journal: its row, once it is known to continue this node's
    /// evidence. `None` for a row its recording, which stands at `position`, already holds.
    pub(crate) fn take(&mut self, record: &factlog::Record, evidence: &str, position: &Position) -> Result<Option<Row>> {
        let seq = record.seq();
        let row = match record.kind() {
            SESSION if seq == 1 => {
                let s: Session = serde_json::from_slice(record.body())?;
                if s.commissioned != self.session.commissioned {
                    return Err("the group records another feeder model, rule set, point map or MSB than this node was given".into());
                }
                check_version(&s.fmsd).map_err(|e| format!("the group's journal was {e}"))?;
                let base = s.continues;
                if position.rows < base.rows || (position.rows == base.rows && position.head != base.head) {
                    return Err(format!(
                        "the group goes on from a recording of {} rows with head {}, and this node's holds {}: copy the directory `recording` from a node that has it",
                        base.rows, base.head, position.rows
                    )
                    .into());
                }
                self.base = Some(base);
                None
            }
            ROW if self.row_at(seq).is_some_and(|row| row <= position.rows) => None,
            ROW if seq > 1 => {
                let entry: Recorded<'_> = serde_json::from_slice(record.body())?;
                if entry.after != evidence {
                    return Err(format!("journal record {seq} continues evidence head {}, this node derived {evidence}", entry.after).into());
                }
                Some(serde_json::from_str(entry.row.get())?)
            }
            kind => return Err(format!("journal record {seq} is a {kind:?}, not a row of this session").into()),
        };
        self.head = Head { seq, digest: record.digest() };
        Ok(row)
    }
}

/// Why this node could not record. A damaged or unwritable journal is this node's own fault, not a
/// lost lead: following again would only fail again, without naming the cause.
fn lost(e: factlog::Error) -> Box<dyn std::error::Error> {
    use factlog::Error as E;
    match e {
        E::Io { .. } | E::Poisoned | E::Broken { .. } | E::ReadOnly => format!("this node cannot write its journal: {e}").into(),
        e => LostLead(e.to_string()).into(),
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    fn members(addresses: &[&str]) -> std::result::Result<(), String> {
        let members = (1..).zip(addresses.iter().map(|a| (*a).to_owned())).collect();
        let config = Config { node: 1, data: "data".into(), listen: "127.0.0.1:7101".parse().expect("address"), tls_dir: "no-such-directory".into(), members };
        config.check()
    }

    #[test]
    fn a_group_is_an_odd_number_of_named_nodes() {
        for (addresses, why) in [
            (&["a:1"][..], "1 members"),
            (&["a:1", "b:1", "c:1", "d:1"], "4 members"),
            (&["a:1", "b:1", "a:1"], "share an address"),
            (&["a:1", "b", "c:1"], "expected host:port"),
            (&["a:1", "b:1/raft", "c:1"], "expected host:port"),
            // Everything about the members is right; only the key is missing.
            (&["a:1", "[::1]:1", "10.0.0.3:1"], "key.pem"),
        ] {
            let e = members(addresses).expect_err("refused");
            assert!(e.contains(why), "{addresses:?}: {e}");
        }
    }
}
