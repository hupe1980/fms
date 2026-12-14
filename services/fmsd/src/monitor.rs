//! Receive-only, bounded shadow observation of one commissioned feeder.
mod capture;
#[cfg(test)]
mod tests;

use crate::{intake, review, trends};
use capture::Capture;
use clap::Args;
use fms_adapters::{
    feeder_export::{Event, Row},
    iec104::{self, Observation, PointMap, SecurityEvent, Target, Transport, Update},
};
use fms_core::{
    command::{Cause, InputRef, ReadingTarget},
    evidence::EvidenceHead,
    prelude::*,
    state::{CongestionKind, Quality},
};
use jiff::Timestamp;
use prometheus_client::{
    encoding::EncodeLabelSet,
    metrics::{counter::Counter, family::Family, gauge::Gauge},
    registry::Registry,
};
use serde::Serialize;
use std::sync::{Arc, Mutex};
use std::{collections::VecDeque, io::Read, net::SocketAddr, path::PathBuf, time::Duration};
use tokio::{
    net::TcpListener,
    sync::{mpsc, watch},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const HISTORY: usize = 20;
const PROPOSAL_INPUTS: usize = 12;

#[derive(Args)]
pub(super) struct Options {
    /// Commissioned v2 feeder model with empty or omitted rows.
    #[arg(long)]
    model: PathBuf,
    /// Local RTU point mapping for the same feeder and topology revision.
    #[arg(long)]
    map: PathBuf,
    /// The IEC 104 station. Plain IEC 104 only to a numeric loopback address (a protected local
    /// forward); with --tls-dir any address, over IEC 62351-3 mutual TLS.
    #[arg(long)]
    station: SocketAddr,
    /// IEC 62351-3: a directory with the trust anchors (ca.pem) and the master's certificate
    /// chain (cert.pem) and key (key.pem).
    #[arg(long)]
    tls_dir: Option<PathBuf>,
    /// The name the station's certificate must carry. Default: the station's IP address.
    #[arg(long, requires = "tls_dir")]
    tls_server_name: Option<String>,
    /// New replay bundle. Atomically checkpointed after each decision tick.
    #[arg(long)]
    capture: PathBuf,
    /// The header in which the operator's authenticating reverse proxy names the person, as
    /// for `fmsd serve`.
    #[arg(long, value_name = "NAME")]
    identity_header: Option<axum::http::HeaderName>,
    /// Loopback operator desk port (0 chooses a free port). Requires FMS_REVIEW_TOKEN.
    #[arg(long, default_value_t = 8787)]
    port: u16,
    /// Decision interval in seconds, including during loss of telemetry.
    #[arg(long, default_value_t = 5, value_parser = clap::value_parser!(u64).range(1..=300))]
    tick_seconds: u64,
    /// Hand each limit and release to this commissioned MSB (JSON: destination, identity, trust,
    /// signing, callback with its origin). Without it nothing is sent. The destination is the operator's test
    /// MSB or the lab peer; a field destination is a commissioning decision for people.
    #[arg(long, value_name = "FILE")]
    msb: Option<PathBuf>,
    /// Finish after this many ticks, including the opening tick. Leave the desk available.
    #[arg(long, value_parser = clap::value_parser!(u64).range(1..=10000))]
    ticks: Option<u64>,
    #[command(flatten)]
    ops: crate::ops::Args,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
struct Freshness {
    freshness: &'static str,
}

/// What `monitor` adds to the ops registry.
#[derive(Clone, Default)]
struct Metrics {
    link_up: Gauge,
    points: Family<Freshness, Gauge>,
    ticks: Counter,
    proposals: Counter,
    capture_failed: Gauge,
    dispatch: crate::dispatch::Metrics,
}

impl Metrics {
    fn register(&self, r: &mut Registry) {
        r.register("telemetry_link_up", "1 while the IEC 104 link to the station is up", self.link_up.clone());
        r.register("telemetry_points", "Mapped points by freshness", self.points.clone());
        r.register("decision_ticks", "Decision ticks recorded", self.ticks.clone());
        r.register("proposals", "Shadow limit proposals recorded", self.proposals.clone());
        r.register("capture_failed", "1 once the capture has stopped on an error", self.capture_failed.clone());
        self.dispatch.register(r);
    }

    fn observe(&self, view: &Snapshot) {
        self.link_up.set(i64::from(view.connection == "connected"));
        for freshness in ["waiting", "fresh", "stale"] {
            self.points.get_or_create(&Freshness { freshness }).set(0);
        }
        for p in &view.points {
            self.points.get_or_create(&Freshness { freshness: p.freshness }).inc();
        }
        self.proposals.inc_by(view.proposal_count.saturating_sub(self.proposals.get()));
        self.capture_failed.set(i64::from(view.capture == "failed"));
    }
}

#[derive(Clone, Serialize)]
struct Point {
    ca: u16,
    ioa: u32,
    kind: trends::Kind,
    target: String,
    measured_at: Option<Timestamp>,
    arrived_at: Option<Timestamp>,
    kw: Option<f64>,
    quality: String,
    freshness: &'static str,
    #[serde(skip)]
    watermark: Option<Timestamp>,
    #[serde(skip)]
    admitted: Option<InputRef>,
}

#[derive(Clone, Serialize)]
struct Proposal {
    at: Timestamp,
    target: String,
    asset: String,
    limit_kw: Kw,
    evidence_seq: u64,
    cause: Cause,
    floor_kw: Kw,
    valid_until: Timestamp,
    constraint: Constraint,
    input_count: usize,
    inputs: Vec<ProposalInput>,
}

#[derive(Clone, Serialize)]
struct Constraint {
    kind: CongestionKind,
    voltage_node: Option<NodeId>,
    estimate: f64,
    threshold: f64,
    unit: &'static str,
    quality: Quality,
}

#[derive(Clone, Serialize)]
struct ProposalInput {
    source: String,
    kind: &'static str,
    target: String,
    measured_at: Timestamp,
    kw: Option<f64>,
    arrived_at: Option<Timestamp>,
    ca: Option<u16>,
    ioa: Option<u32>,
}

impl ProposalInput {
    fn capture(input: InputRef, points: &[Point]) -> Self {
        let point = points.iter().find(|p| p.admitted.as_ref() == Some(&input));
        let (kind, target) = match input.target {
            ReadingTarget::Asset(asset) => ("asset", asset),
            ReadingTarget::Connection(connection) => ("connection", connection.0),
        };
        Self {
            source: input.source,
            kind,
            target,
            measured_at: input.at,
            kw: point.and_then(|p| p.kw),
            arrived_at: point.and_then(|p| p.arrived_at),
            ca: point.map(|p| p.ca),
            ioa: point.map(|p| p.ioa),
        }
    }
}

impl Proposal {
    fn from_command(command: Command, evidence_seq: u64, points: &[Point]) -> Self {
        let reason = command.reason;
        let premises = command.assignment.as_ref().map_or(&command.connection, |a| &a.premises);
        let mut refs = reason.inputs;
        let input_count = refs.len();
        // Voltage is estimated at a node. Its input rows can be power readings from elsewhere.
        refs.sort_by_key(|input| match &input.target {
            ReadingTarget::Asset(id) if reason.kind == CongestionKind::Thermal && *id == reason.asset => 0,
            ReadingTarget::Connection(id) if id == premises => 1,
            _ => 2,
        });
        let inputs = refs.into_iter().take(PROPOSAL_INPUTS).map(|input| ProposalInput::capture(input, points)).collect();
        Self {
            at: command.decided_at,
            target: command.connection.0,
            asset: reason.asset,
            limit_kw: command.limit,
            evidence_seq,
            cause: reason.cause,
            floor_kw: command.floor,
            valid_until: command.valid_until,
            constraint: Constraint {
                kind: reason.kind,
                voltage_node: reason.voltage_node,
                estimate: reason.estimate.mean,
                threshold: reason.limit,
                unit: match reason.kind {
                    CongestionKind::Thermal => "kW",
                    CongestionKind::Voltage => "p.u.",
                },
                quality: reason.estimate.quality,
            },
            input_count,
            inputs,
        }
    }
}

#[derive(Clone, Serialize)]
pub(crate) struct Snapshot {
    feeder: String,
    topology_revision: String,
    source: String,
    connection: &'static str,
    transport: String,
    capture: &'static str,
    updated_at: Timestamp,
    last_tick_at: Option<Timestamp>,
    diagnostic: Option<String>,
    ignored: u64,
    points: Vec<Point>,
    proposals: VecDeque<Proposal>,
    proposal_count: u64,
    head: String,
    /// The commissioned MSB, when `--msb` is given.
    msb: Option<crate::dispatch::Status>,
    #[serde(skip)]
    trends: Arc<trends::Store>,
}

impl Snapshot {
    pub(crate) fn trend_directory(&self) -> serde_json::Value {
        self.trends.directory(&self.feeder, &self.head, None)
    }

    pub(crate) fn trend_series(&self, channel: &trends::Channel) -> Option<serde_json::Value> {
        self.trends.series(channel, &self.feeder, &self.head, None)
    }

    fn record_proposal(&mut self, command: Command, evidence_seq: u64) {
        if command.attempt != 1 {
            return;
        }
        self.proposal_count += 1;
        if self.proposals.len() == HISTORY {
            self.proposals.pop_front();
        }
        self.proposals.push_back(Proposal::from_command(command, evidence_seq, &self.points));
    }
}

struct Session {
    engine: Engine,
    capture: Capture,
    view: Snapshot,
    head: EvidenceHead,
    last_arrival: Timestamp,
    /// Limits and releases decided since the dispatcher last looked.
    orders: Vec<Output>,
}

impl Session {
    fn new(engine: Engine, map: &PointMap, capture: Capture, now: Timestamp) -> Self {
        let mut trends = trends::Store::new(engine.rules().max_data_age);
        let points = map
            .points
            .iter()
            .map(|p| {
                let (kind, id) = match &p.target {
                    Target::Asset(id) => (trends::Kind::Asset, id),
                    Target::Connection(id) => (trends::Kind::Connection, id),
                };
                trends.register(trends::Channel { source: map.source.clone(), kind, target: id.clone() });
                Point {
                    ca: p.ca,
                    ioa: p.ioa,
                    kind,
                    target: id.clone(),
                    measured_at: None,
                    arrived_at: None,
                    kw: None,
                    quality: "unobserved".into(),
                    freshness: "waiting",
                    watermark: None,
                    admitted: None,
                }
            })
            .collect();
        let view = Snapshot {
            feeder: map.feeder.clone(),
            topology_revision: map.topology_revision.clone(),
            source: map.source.clone(),
            connection: "connecting",
            transport: PLAIN.into(),
            capture: "recording",
            updated_at: now,
            last_tick_at: None,
            diagnostic: None,
            ignored: 0,
            points,
            proposals: VecDeque::new(),
            proposal_count: 0,
            head: String::new(),
            msb: None,
            trends: Arc::new(trends),
        };
        Self { engine, capture, view, head: EvidenceHead::default(), last_arrival: now, orders: Vec::new() }
    }

    /// Capture each input before applying it through the same code path used by offline replay.
    fn apply(&mut self, event: Event, now: Timestamp) -> Result<()> {
        if now < self.last_arrival {
            return Err("controller UTC clock moved backwards; capture stopped".into());
        }
        let row = Row { id: format!("live-{}", self.capture.rows + 1), feeder: self.view.feeder.clone(), arrived_at: now, event };
        self.capture.append(&row)?;
        self.last_arrival = now;
        if !matches!(row.event, Event::Tick) {
            Arc::make_mut(&mut self.view.trends).row(&row);
        }
        for out in row.advance(&mut self.engine, |_| {}) {
            let evidence_seq = self.head.append(now, &out);
            if matches!(out, Output::Command(_) | Output::Release(_)) {
                self.orders.push(out.clone());
            }
            match out {
                Output::Command(c) => self.view.record_proposal(c, evidence_seq),
                Output::Rejected { input, reason } => {
                    Arc::make_mut(&mut self.view.trends).reject(&input);
                    if let Some(p) = self.view.points.iter_mut().find(|p| p.admitted.as_ref() == Some(&input)) {
                        p.freshness = "rejected";
                        p.kw = None;
                        p.quality = format!("engine: {reason}");
                        p.admitted = None;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn sample(&mut self, sample: Observation, now: Timestamp) -> Result<()> {
        if now < sample.arrived_at {
            return Err("controller UTC clock moved backwards after receiving a sample".into());
        }
        let Some(point) = self.view.points.iter_mut().find(|p| (p.ca, p.ioa) == (sample.ca, sample.ioa)) else {
            self.view.ignored += 1;
            self.view.diagnostic = Some(format!("Unmapped point CA {} IOA {}", sample.ca, sample.ioa));
            return Ok(());
        };
        // Delayed observations cannot displace newer values or renew their age after reconnect.
        if sample.at.zip(point.watermark).is_some_and(|(a, w)| a < w) {
            self.view.ignored += 1;
            return Ok(());
        }
        let mut quality = sample.quality.clone();
        let mut measurement = sample.measurement(&self.view.source);
        if let Some(at) = sample.at.filter(|at| *at <= now) {
            if point.watermark == Some(at) && sample.admitted {
                if point.measured_at == Some(at) && point.kw == sample.kw && point.quality == "good" {
                    self.view.ignored += 1;
                    return Ok(());
                }
                // Conflicting data at one commissioned timestamp cannot repair or replace that sample.
                quality = "conflicting-timestamp".to_string();
                measurement = None;
            }
            point.watermark = Some(at);
        }
        let previous = point.admitted.take();
        point.measured_at = sample.at;
        point.arrived_at = Some(sample.arrived_at);
        point.kw = sample.kw;
        point.quality = quality.clone();
        if let Some(m) = measurement {
            let reference = InputRef::from_reading(&m.source, m.at, &m.reading);
            point.admitted = Some(reference);
            point.freshness = "fresh";
            self.apply(Event::Measurement { source: m.source, at: m.at, reading: m.reading }, now)?;
            // If the engine refused the replacement before storing it, withdraw the old cache entry.
            if self.view.points.iter().any(|p| (p.ca, p.ioa) == (sample.ca, sample.ioa) && p.admitted.is_none())
                && let Some(observation) = previous
            {
                self.apply(Event::Withdraw { observation, reason: "replacement refused by engine".into() }, now)?;
            }
        } else {
            point.freshness = "rejected";
            point.kw = None;
            self.view.ignored += 1;
            if let Some(observation) = previous {
                self.apply(Event::Withdraw { observation, reason: quality }, now)?;
            }
        }
        Ok(())
    }

    fn tick(&mut self, now: Timestamp) -> Result<()> {
        self.apply(Event::Tick, now)?;
        self.capture.checkpoint()?;
        for point in &mut self.view.points {
            if let Some(input) = &point.admitted {
                point.freshness = if now.duration_since(input.at) > self.engine.rules().max_data_age { "stale" } else { "fresh" };
            }
        }
        self.view.head = self.head.hash().to_owned();
        self.view.last_tick_at = Some(now);
        self.view.updated_at = now;
        Ok(())
    }
}

const PLAIN: &str = "plain IEC 104 on loopback";
const TLS: &str = "IEC 62351-3";

pub(super) async fn run(mut options: Options) -> Result<()> {
    let metrics = Metrics::default();
    let ops = crate::ops::new("monitor", |r| metrics.register(r));
    crate::ops::listen(&std::mem::take(&mut options.ops), &ops).await?;
    if options.station.port() == 0 {
        return Err("give the IEC 104 station a nonzero port".into());
    }
    let security = Arc::new(Mutex::new(PLAIN.to_owned()));
    let transport = match &options.tls_dir {
        None if !options.station.ip().is_loopback() => {
            return Err("plain IEC 104 reaches only a loopback station (a protected local forward); pass --tls-dir for IEC 62351-3".into());
        }
        None => Transport::Plain,
        Some(dir) => {
            let name = options.tls_server_name.clone().unwrap_or_else(|| options.station.ip().to_string());
            let seen = Arc::clone(&security);
            *security.lock().map_err(|_| "security state poisoned")? = format!("{TLS} · connecting to {name}");
            Transport::tls(&dir.join("ca.pem"), &dir.join("cert.pem"), &dir.join("key.pem"), name, move |event| {
                let text = match event {
                    SecurityEvent::Established { version, suite, key_exchange, peer_subject, .. } => {
                        format!("{TLS} · {version} · {suite} · {key_exchange} · {}", peer_subject.as_deref().unwrap_or("no subject"))
                    }
                    SecurityEvent::Rejected { error, .. } => format!("{TLS} · handshake refused: {error}"),
                    other => format!("{TLS} · {other:?}"),
                };
                eprintln!("{text}");
                if let Ok(mut s) = seen.lock() {
                    *s = text;
                }
            })
            .map_err(|e| format!("{}: {e}", dir.display()))?
        }
    };
    let token = fms_service::secret("FMS_REVIEW_TOKEN")?.ok_or("set FMS_REVIEW_TOKEN (or FMS_REVIEW_TOKEN_FILE) before monitoring a feeder")?;
    let msb = options.msb.as_deref().map(fms_adapters::msb::client::MsbConfig::load).transpose().map_err(|e| format!("--msb: {e}"))?;
    let mut map_bytes = Vec::new();
    std::fs::File::open(&options.map)?.take(128 * 1024 + 1).read_to_end(&mut map_bytes)?;
    if map_bytes.len() > 128 * 1024 {
        return Err("point map exceeds 128 KiB".into());
    }
    let map: PointMap = serde_json::from_slice(&map_bytes)?;
    map.validate()?;
    let (engine, model) = intake::monitor_model(&options.model, &map)?;
    let listener = TcpListener::bind(("127.0.0.1", options.port)).await?;
    let address = listener.local_addr()?;
    let now = Timestamp::now();
    let mut session = Session::new(engine, &map, Capture::new(options.capture, &model)?, now);
    let mut dispatch = match &msb {
        Some(config) => {
            let (d, inbound) = crate::dispatch::Dispatch::start(config, metrics.dispatch.clone()).await?;
            session.view.msb = Some(d.status.clone());
            Some((d, inbound))
        }
        None => None,
    };
    session.tick(now)?;
    if let Some((d, _)) = &mut dispatch {
        hand_over(&mut session, d, now);
    }
    let (snapshot, rx) = watch::channel(session.view.clone());
    let app = review::telemetry_router(address, token.expose(), options.identity_header.clone(), rx)
        .layer(axum::middleware::from_fn_with_state(Arc::clone(&ops), crate::ops::track));
    metrics.ticks.inc();
    metrics.observe(&session.view);
    ops.ready();
    eprintln!("FMS telemetry desk at http://{address}/telemetry");
    session.view.transport = security.lock().map_err(|_| "security state poisoned")?.clone();
    let collection = collect(session, dispatch, map, options.station, (transport, security), (options.tick_seconds, options.ticks), snapshot, (&ops, &metrics));
    tokio::select! {
        result = axum::serve(listener, app).into_future() => { result?; Err("telemetry HTTP server stopped".into()) }
        result = collection => result,
    }
}

/// Give every limit and release decided since the last call to the MSB.
fn hand_over(session: &mut Session, dispatch: &mut crate::dispatch::Dispatch, now: Timestamp) {
    for out in std::mem::take(&mut session.orders) {
        let id = match &out {
            Output::Command(c) => &c.connection,
            Output::Release(r) => &r.connection,
            _ => continue,
        };
        if let Some(why) = dispatch.order(&out, session.engine.connections().get(id), now) {
            session.view.diagnostic = Some(why);
        }
    }
    session.view.msb = Some(dispatch.status.clone());
}

async fn next<T>(rx: Option<&mut mpsc::Receiver<T>>) -> Option<T> {
    match rx {
        Some(rx) => rx.recv().await,
        None => std::future::pending().await,
    }
}

async fn next_unbounded<T>(rx: Option<&mut mpsc::UnboundedReceiver<T>>) -> Option<T> {
    match rx {
        Some(rx) => rx.recv().await,
        None => std::future::pending().await,
    }
}

#[allow(clippy::too_many_arguments)]
async fn collect(
    mut session: Session,
    dispatch: Option<(crate::dispatch::Dispatch, crate::dispatch::Inbound)>,
    map: PointMap,
    station: SocketAddr,
    (transport, security): (Transport, Arc<Mutex<String>>),
    (tick_seconds, max_ticks): (u64, Option<u64>),
    snapshot: watch::Sender<Snapshot>,
    (ops, metrics): (&crate::ops::Ops, &Metrics),
) -> Result<()> {
    let (send, mut updates) = mpsc::channel(64);
    let reader = tokio::spawn(iec104::run(station, transport, map, send));
    let mut ticks = 1;
    let period = Duration::from_secs(tick_seconds);
    let mut timer = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let stop = crate::ops::shutdown();
    tokio::pin!(stop);
    let (mut dispatch, inbound) = dispatch.map_or((None, None), |(d, i)| (Some(d), Some(i)));
    let (mut receipts, mut answers) = inbound.map_or((None, None), |i| (Some(i.receipts), Some(i.answers)));
    let outcome: Result<()> = async {
        while Some(ticks) != max_ticks {
            tokio::select! {
                biased;
                () = &mut stop => { session.tick(Timestamp::now())?; metrics.ticks.inc(); return Ok(()); }
                Some(receipt) = next_unbounded(receipts.as_mut()) => {
                    let now = Timestamp::now();
                    if let Some(d) = &mut dispatch { d.observe(&receipt); }
                    session.apply(Event::Dispatch(receipt), now)?;
                    if let Some(d) = &mut dispatch { hand_over(&mut session, d, now); }
                    snapshot.send_replace(session.view.clone());
                }
                Some(answer) = next(answers.as_mut()) => {
                    let now = Timestamp::now();
                    if let Some(d) = &mut dispatch {
                        match d.answer(answer, now) {
                            Ok(receipt) => {
                                d.observe(&receipt);
                                session.apply(Event::Dispatch(receipt), now)?;
                                hand_over(&mut session, d, now);
                            }
                            Err(why) => session.view.diagnostic = Some(format!("MSB answer ignored: {why}")),
                        }
                    }
                    snapshot.send_replace(session.view.clone());
                }
                _ = timer.tick() => {
                    let now = Timestamp::now();
                    session.tick(now)?;
                    if let Some(d) = &mut dispatch { hand_over(&mut session, d, now); }
                    ticks += 1;
                    metrics.ticks.inc();
                    metrics.observe(&session.view);
                    snapshot.send_replace(session.view.clone());
                }
                update = updates.recv() => match update.ok_or("IEC 104 reader stopped")? {
                    Update::Link(up) => {
                        session.view.connection = if up { "connected" } else { "disconnected" };
                        metrics.link_up.set(i64::from(up));
                        session.view.transport = security.lock().map_err(|_| "security state poisoned")?.clone();
                        snapshot.send_modify(|v| {
                            v.connection = session.view.connection;
                            v.transport.clone_from(&session.view.transport);
                        });
                    }
                    Update::Sample(s) => {
                        let now = Timestamp::now();
                        session.sample(s, now)?;
                        if let Some(d) = &mut dispatch { hand_over(&mut session, d, now); }
                    }
                }
            }
        }
        Ok(())
    }
    .await;
    reader.abort();
    if let Err(err) = &outcome {
        // Only expose a head for rows which reached the last successful checkpoint.
        snapshot.send_modify(|v| {
            v.capture = "failed";
            v.connection = "disconnected";
            v.diagnostic = Some(err.to_string());
        });
        eprintln!("Capture stopped: {err}");
        metrics.link_up.set(0);
        metrics.capture_failed.set(1);
        ops.not_ready("capture failed");
    } else {
        session.view.capture = "complete";
        session.view.connection = "disconnected";
        metrics.observe(&session.view);
        snapshot.send_replace(session.view);
    }
    // A finite capture stays available for inspection; Ctrl-C ends the process.
    if Some(ticks) == max_ticks || outcome.is_err() {
        crate::ops::shutdown().await;
    }
    outcome
}
