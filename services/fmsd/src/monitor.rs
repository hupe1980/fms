//! Receive-only, bounded shadow observation of one commissioned feeder.
#[cfg(test)]
mod tests;

use crate::{
    cluster::{self, Group, LostLead},
    dispatch::{Dispatch, Inbound},
    intake,
    recording::{Recording, Resumed},
    review::{self, Change, Condition},
    trends,
};
use clap::Args;
use fms_adapters::msb::client::Received;
use fms_adapters::{
    feeder_export::{Event, Row},
    iec104::{self, Observation, PointMap, SecurityEvent, Target, Transport, Update},
};
use fms_core::{
    command::{Cause, InputRef, ReadingTarget},
    evidence::{EvidenceHead, Record},
    prelude::*,
    state::{CongestionKind, Quality},
};
use futures_util::StreamExt;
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
    /// The recording: a directory for every input and the evidence, begun here or continued. A
    /// node of a group keeps it in its own data directory instead.
    #[arg(long, value_name = "DIR", required_unless_present = "cluster", conflicts_with = "cluster")]
    recording: Option<PathBuf>,
    /// Share one journal with other nodes (JSON: node, data, listen, tls_dir, members), so the
    /// loss of one interrupts nothing. Only the leader of a majority reads the station and sends.
    #[arg(long, value_name = "FILE")]
    cluster: Option<PathBuf>,
    /// Found the group: once, on one node, while the others run. Without effect afterwards.
    #[arg(long, requires = "cluster")]
    form_cluster: bool,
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
    alarms: Gauge,
    capture_failed: Gauge,
    leading: Gauge,
    spare: Gauge,
    dispatch: crate::dispatch::Metrics,
}

impl Metrics {
    fn register(&self, r: &mut Registry) {
        r.register("telemetry_link_up", "1 while the IEC 104 link to the station is up", self.link_up.clone());
        r.register("telemetry_points", "Mapped points by freshness", self.points.clone());
        r.register("decision_ticks", "Decision ticks recorded", self.ticks.clone());
        r.register("proposals", "Shadow limit proposals recorded", self.proposals.clone());
        r.register("open_alarms", "Alarms of the decision core that are still open", self.alarms.clone());
        r.register("capture_failed", "1 once the recording has stopped on an error", self.capture_failed.clone());
        r.register("cluster_leading", "1 while this node leads its group: it reads the station, decides and sends", self.leading.clone());
        r.register("cluster_spare_nodes", "How many more nodes may fail before nothing is recorded (known to the leader; 0 is an alarm)", self.spare.clone());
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
        self.alarms.set(i64::try_from(view.alarms.len()).unwrap_or(i64::MAX));
        self.capture_failed.set(i64::from(view.capture == "failed"));
        if let Some(c) = &view.cluster {
            self.leading.set(i64::from(c.leading()));
            self.spare.set(c.spare().and_then(|n| i64::try_from(n).ok()).unwrap_or(0));
        }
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
    value: Option<f64>,
    unit: &'static str,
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
    kind: trends::Kind,
    target: String,
    measured_at: Timestamp,
    value: Option<f64>,
    unit: &'static str,
    arrived_at: Option<Timestamp>,
    ca: Option<u16>,
    ioa: Option<u32>,
}

impl ProposalInput {
    fn capture(input: InputRef, points: &[Point]) -> Self {
        let point = points.iter().find(|p| p.admitted.as_ref() == Some(&input));
        let trends::Channel { source, kind, target } = trends::Channel::new(&input.source, &input.target);
        Self {
            source,
            kind,
            target,
            measured_at: input.at,
            value: point.and_then(|p| p.value),
            unit: kind.unit(),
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

/// One open alarm, in the words the review desk uses for the same record.
#[derive(Clone, Serialize)]
struct OpenAlarm {
    #[serde(skip)]
    condition: Condition,
    title: &'static str,
    subject: String,
    outcome: &'static str,
    since: Timestamp,
    evidence_seq: u64,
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
    /// What the decision core reports to the operator and has not withdrawn, oldest first.
    alarms: Vec<OpenAlarm>,
    head: String,
    /// The commissioned MSB, when `--msb` is given.
    msb: Option<crate::dispatch::Status>,
    /// The group this node belongs to, when `--cluster` is given.
    cluster: Option<cluster::View>,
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

    /// Show a reading the engine works with.
    fn admit(&mut self, reference: InputRef, reading: &Reading, arrived_at: Option<Timestamp>) {
        let channel = trends::Channel::new(&reference.source, &reference.target);
        if let Some(p) = self.points.iter_mut().find(|p| (p.kind, &p.target) == (channel.kind, &channel.target)) {
            p.measured_at = Some(reference.at);
            p.watermark = Some(reference.at);
            p.arrived_at = arrived_at;
            p.value = Some(trends::value(reading));
            p.quality = "good".into();
            p.freshness = "fresh";
            p.admitted = Some(reference);
        }
    }

    fn record_alarm(&mut self, alarm: &Alarm, evidence_seq: u64, now: Timestamp) {
        let Some(condition) = Condition::of(alarm, &self.feeder).filter(|c| c.change != Change::Noted) else { return };
        let open = self.alarms.iter().position(|a| a.condition.key == condition.key);
        match (open, condition.change) {
            (Some(i), Change::Closed) => {
                self.alarms.remove(i);
            }
            (Some(i), _) => {
                if let Some(a) = self.alarms.get_mut(i) {
                    a.evidence_seq = evidence_seq;
                }
            }
            (None, Change::Closed) => {}
            (None, _) => self.alarms.push(OpenAlarm {
                title: condition.title,
                subject: condition.subject.clone(),
                outcome: condition.outcome,
                since: now,
                evidence_seq,
                condition,
            }),
        }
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
    recording: Recording,
    view: Snapshot,
    head: EvidenceHead,
    last_arrival: Timestamp,
    /// Decision ticks recorded before this session.
    before: u64,
    dispatch: Option<Dispatch>,
    group: Option<Group>,
}

impl Session {
    fn new(engine: Engine, map: &PointMap, recording: Recording, now: Timestamp) -> Self {
        let mut trends = trends::Store::new(engine.rules().max_data_age);
        let points = map
            .points
            .iter()
            .map(|p| {
                let (kind, id) = match &p.target {
                    Target::Asset(id) => (trends::Kind::Asset, id.clone()),
                    Target::Connection(id) => (trends::Kind::Connection, id.clone()),
                    Target::Busbar(phase) => (trends::Kind::Busbar, phase.to_string()),
                };
                trends.register(trends::Channel { source: map.source.clone(), kind, target: id.clone() });
                Point {
                    ca: p.ca,
                    ioa: p.ioa,
                    kind,
                    target: id,
                    measured_at: None,
                    arrived_at: None,
                    value: None,
                    unit: kind.unit(),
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
            alarms: Vec::new(),
            head: String::new(),
            msb: None,
            cluster: None,
            trends: Arc::new(trends),
        };
        let before = recording.position.ticks;
        Self { engine, recording, view, head: EvidenceHead::default(), last_arrival: now, before, dispatch: None, group: None }
    }

    /// Continue the recording: the desk and the open orders from its evidence, the readings from
    /// the engine's state, and the rows of the open file once more.
    fn resume(&mut self, rows: &[Row]) -> Result<()> {
        let Self { recording, view, dispatch, engine, .. } = self;
        self.head = recording.history(|record| note(view, dispatch.as_mut(), engine, record))?;
        for m in self.engine.readings() {
            let reference = InputRef::from_reading(&m.source, m.at, &m.reading);
            self.view.admit(reference, &m.reading, None);
        }
        if self.recording.position.ticks > 0 {
            self.ticked(self.last_arrival);
        }
        for row in rows {
            self.recording.replayed(row);
            self.follow(row)?;
        }
        self.recording.resumed()?;
        self.recording.sync()?;
        self.view.head = self.head.hash().to_owned();
        self.before = self.recording.position.ticks;
        Ok(())
    }

    /// Whether this session has recorded its `max` ticks.
    fn finished(&self, max: Option<u64>) -> bool {
        let before = self.group.as_ref().map_or(Some(self.before), Group::ticks_before);
        max.zip(before).is_some_and(|(max, before)| self.recording.position.ticks >= before + max)
    }

    /// Record an input with the group, then apply it. Without a majority nothing is applied.
    async fn apply(&mut self, event: Event, now: Timestamp) -> Result<()> {
        if now < self.last_arrival {
            return Err("an input arrived before the last recorded one".into());
        }
        let row = Row { id: format!("live-{}", self.recording.position.rows + 1), feeder: self.view.feeder.clone(), arrived_at: now, event };
        if let Some(group) = &mut self.group {
            group.commit(self.head.hash(), &row).await?;
        }
        self.record(&row)?;
        self.derive(&row)
    }

    /// The time to record at: this node's clock, or the last recorded instant while the clock is
    /// a little behind it, as after a correction by NTP.
    fn now(&self) -> Result<Timestamp> {
        let now = Timestamp::now();
        let behind = Duration::try_from(self.last_arrival.duration_since(now)).unwrap_or_default();
        if behind > MAX_CLOCK_LAG {
            return Err(format!("this node's clock moved back by {} s; synchronise it and start again", behind.as_secs()).into());
        }
        Ok(now.max(self.last_arrival))
    }

    /// Record what became of the orders still on their way, for at most `wait`.
    async fn settle(&mut self, mut receipts: Option<&mut mpsc::UnboundedReceiver<fms_core::receipt::Receipt>>, wait: Duration) -> Result<()> {
        let end = tokio::time::Instant::now() + wait;
        while self.dispatch.as_ref().is_some_and(Dispatch::sending) || receipts.as_ref().is_some_and(|r| !r.is_empty()) {
            let Ok(Some(receipt)) = tokio::time::timeout_at(end, next_unbounded(receipts.as_deref_mut())).await else { break };
            let now = self.now()?;
            self.apply(Event::Dispatch(receipt), now).await?;
        }
        self.recording.sync()?;
        self.view.head = self.head.hash().to_owned();
        Ok(())
    }

    /// Apply a row that is recorded already, here or by another node, and show it as it was seen.
    fn follow(&mut self, row: &Row) -> Result<()> {
        match &row.event {
            Event::Measurement { source, at, reading } => {
                let reference = InputRef::from_reading(source, *at, reading);
                self.view.admit(reference, reading, Some(row.arrived_at));
            }
            Event::Withdraw { observation, reason } => {
                if let Some(p) = self.view.points.iter_mut().find(|p| p.admitted.as_ref() == Some(observation)) {
                    p.admitted = None;
                    p.value = None;
                    p.quality.clone_from(reason);
                    p.freshness = "rejected";
                }
            }
            Event::Tick | Event::Dispatch(_) => {}
        }
        self.derive(row)?;
        if matches!(row.event, Event::Tick) {
            self.ticked(row.arrived_at);
        }
        Ok(())
    }

    /// Take a row into the recording, in a new file once the open one is full.
    fn record(&mut self, row: &Row) -> Result<()> {
        if self.recording.full() {
            self.recording.close(self.engine.state())?;
        }
        self.recording.append(row)
    }

    /// Apply a recorded input through the same code path used by offline replay.
    fn derive(&mut self, row: &Row) -> Result<()> {
        let now = row.arrived_at;
        self.last_arrival = now;
        if !matches!(row.event, Event::Tick) {
            Arc::make_mut(&mut self.view.trends).row(row);
        }
        for out in row.advance(&mut self.engine, |_| {}) {
            let record = self.head.append(now, out);
            self.recording.record(&record)?;
            note(&mut self.view, self.dispatch.as_mut(), &self.engine, record);
        }
        Ok(())
    }

    /// Fix each decided order's transaction in the record, then let it leave.
    async fn hand_over(&mut self, now: Timestamp) -> Result<()> {
        while let Some(next) = self.dispatch.as_mut().and_then(|d| d.outbox.submission(now)) {
            match next {
                Ok(receipt) => {
                    let reference = receipt.order_reference.clone();
                    self.apply(Event::Dispatch(receipt), now).await?;
                    self.keep()?;
                    if let Some(d) = &mut self.dispatch {
                        d.launch(&reference, 1);
                    }
                }
                Err(why) => {
                    eprintln!("Order {why}");
                    self.view.diagnostic = Some(why);
                }
            }
        }
        self.view.msb = self.dispatch.as_ref().map(|d| d.outbox.status.clone());
        Ok(())
    }

    /// Put what is recorded on disk before anybody outside learns of it. In a group a majority has
    /// it already.
    fn keep(&mut self) -> Result<()> {
        if self.group.is_none() { self.recording.sync() } else { Ok(()) }
    }

    /// Record an MSB answer before the MSB hears that it arrived.
    async fn answer(&mut self, received: Received, now: Timestamp) -> Result<()> {
        let Some(d) = &self.dispatch else { return Ok(()) };
        match d.outbox.answer(&received.answer, now) {
            Ok(receipt) => {
                self.apply(Event::Dispatch(receipt), now).await?;
                self.keep()?;
                self.hand_over(now).await?;
            }
            Err(why) => self.view.diagnostic = Some(format!("MSB answer ignored: {why}")),
        }
        // A closed channel means the MSB gave up waiting; it will answer again.
        let _ = received.kept.send(());
        Ok(())
    }

    async fn sample(&mut self, sample: Observation, now: Timestamp) -> Result<()> {
        let now = now.max(sample.arrived_at);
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
                if point.measured_at == Some(at) && point.value == sample.value && point.quality == "good" {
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
        point.value = sample.value;
        point.quality = quality.clone();
        if let Some(m) = measurement {
            let reference = InputRef::from_reading(&m.source, m.at, &m.reading);
            point.admitted = Some(reference);
            point.freshness = "fresh";
            self.apply(Event::Measurement { source: m.source, at: m.at, reading: m.reading }, now).await?;
            // If the engine refused the replacement before storing it, withdraw the old cache entry.
            if self.view.points.iter().any(|p| (p.ca, p.ioa) == (sample.ca, sample.ioa) && p.admitted.is_none())
                && let Some(observation) = previous
            {
                self.apply(Event::Withdraw { observation, reason: "replacement refused by engine".into() }, now).await?;
            }
        } else {
            point.freshness = "rejected";
            point.value = None;
            self.view.ignored += 1;
            if let Some(observation) = previous {
                self.apply(Event::Withdraw { observation, reason: quality }, now).await?;
            }
        }
        Ok(())
    }

    async fn tick(&mut self, now: Timestamp) -> Result<()> {
        self.apply(Event::Tick, now).await?;
        self.recording.sync()?;
        self.ticked(now);
        Ok(())
    }

    fn ticked(&mut self, now: Timestamp) {
        for point in &mut self.view.points {
            if let Some(input) = &point.admitted {
                point.freshness = if now.duration_since(input.at) > self.engine.rules().max_data_age { "stale" } else { "fresh" };
            }
        }
        self.view.head = self.head.hash().to_owned();
        self.view.last_tick_at = Some(now);
        self.view.updated_at = now;
    }
}

/// Follow one evidence record: what the desk shows and which orders are open.
fn note(view: &mut Snapshot, dispatch: Option<&mut Dispatch>, engine: &Engine, record: Record) {
    let Record { seq, at, event, .. } = record;
    if let Some(d) = dispatch {
        let target = match &event {
            Output::Command(c) => Some(&c.connection),
            Output::Release(r) => Some(&r.connection),
            Output::Dispatch(receipt) => {
                d.outbox.observe(receipt);
                None
            }
            _ => None,
        };
        if let Some(target) = target.and_then(|id| engine.targets().get(id)) {
            d.outbox.decided(event.clone(), target);
        }
    }
    match event {
        Output::Command(c) => view.record_proposal(c, seq),
        Output::Alarm(alarm) => view.record_alarm(&alarm, seq, at),
        Output::Rejected { input, reason } => {
            Arc::make_mut(&mut view.trends).reject(&input);
            if let Some(p) = view.points.iter_mut().find(|p| p.admitted.as_ref() == Some(&input)) {
                p.freshness = "rejected";
                p.value = None;
                p.quality = format!("engine: {reason}");
                p.admitted = None;
            }
        }
        _ => {}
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
    let (mut engine, model) = intake::monitor_model(&options.model, &map)?;
    let cluster = options.cluster.as_deref().map(cluster::Config::load).transpose().map_err(|e| format!("--cluster {e}"))?;
    let listener = TcpListener::bind(("127.0.0.1", options.port)).await?;
    let address = listener.local_addr()?;
    let now = Timestamp::now();
    let dir = match (options.recording, &cluster) {
        (Some(dir), None) => dir,
        (None, Some(c)) => c.recording(),
        _ => return Err("give --recording or --cluster".into()),
    };
    let commissioned_model = serde_json::to_vec(&model)?;
    let (recording, Resumed { start, rows }) = Recording::open(&dir, model)?;
    // The rows bring their own clock.
    let mut last_arrival = if cluster.is_some() { Timestamp::UNIX_EPOCH } else { now };
    if let Some(start) = start {
        last_arrival = start.at;
        engine.resume(start.state)?;
    }
    let mut session = Session::new(engine, &map, recording, last_arrival);
    // Opened before the group, so a wrong certificate or port stops every node at its start.
    let callback = msb.as_ref().map(|c| c.callback.listen);
    let destination = msb.as_ref().map(|c| c.destination.clone()).unwrap_or_default();
    session.dispatch = msb.map(|config| Dispatch::new(config, metrics.dispatch.clone())).transpose()?;
    session.resume(&rows)?;
    if session.recording.position.rows > 0 {
        eprintln!("Continuing {} after {} rows and {} records", dir.display(), session.recording.position.rows, session.recording.position.records);
    }
    session.view.msb = session.dispatch.as_ref().map(|d| d.outbox.status.clone());
    if let Some(config) = cluster {
        let commissioned = cluster::commissioned(&[&commissioned_model, &map_bytes, destination.as_bytes(), &options.tick_seconds.to_be_bytes()]);
        let group = Group::open(config, commissioned, options.form_cluster).await?;
        session.view.cluster = Some(group.view());
        session.view.connection = "standby";
        session.group = Some(group);
    } else {
        // A taken address stops the start, not the first limit.
        if let Some(listen) = callback {
            drop(TcpListener::bind(listen).await.map_err(|e| format!("callback.listen {listen}: {e}"))?);
        }
        session.tick(session.now()?).await?;
    }
    let (snapshot, rx) = watch::channel(session.view.clone());
    let app = review::telemetry_router(address, token.expose(), options.identity_header.clone(), rx)
        .layer(axum::middleware::from_fn_with_state(Arc::clone(&ops), crate::ops::track));
    metrics.observe(&session.view);
    eprintln!("FMS telemetry desk at http://{address}/telemetry");
    session.view.transport = security.lock().map_err(|_| "security state poisoned")?.clone();
    let collection = Live {
        map,
        station: options.station,
        transport,
        security,
        period: Duration::from_secs(options.tick_seconds),
        max_ticks: options.ticks,
        snapshot,
        ops: &ops,
        metrics: &metrics,
    }
    .run(session);
    tokio::select! {
        result = axum::serve(listener, app).into_future() => { result?; Err("telemetry HTTP server stopped".into()) }
        result = collection => result,
    }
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

/// Resolves when this node may no longer lead in `term`; never without a group.
async fn lost_lead(group: Option<(Arc<factlog::raft::RaftJournal>, u64)>) {
    match group {
        Some((node, term)) => node.leadership_lost(term).await,
        None => std::future::pending().await,
    }
}

/// How far another node's clock may be ahead of ours before this node refuses to lead.
const MAX_CLOCK_LAG: Duration = Duration::from_secs(5);
/// How often a follower looks whether it leads.
const WATCH: Duration = Duration::from_millis(200);
/// How long a node that stops waits for the orders it has sent.
const SETTLE: Duration = Duration::from_secs(10);

/// Whether the process is asked to stop, for as often as somebody asks.
struct Stop(watch::Receiver<bool>);

impl Stop {
    fn new() -> Self {
        let (tx, rx) = watch::channel(false);
        tokio::spawn(async move {
            crate::ops::shutdown().await;
            tx.send_replace(true);
            // Later signals end the process as usual.
            tx.closed().await;
        });
        Self(rx)
    }

    async fn asked(&mut self) {
        // The sender lives as long as this receiver.
        let _ = self.0.wait_for(|asked| *asked).await;
    }
}

/// Why a node stopped following or leading.
enum Turn {
    /// The session is over, or the process is asked to stop.
    Done,
    /// This node leads, in this term.
    Lead(u64),
    /// Another node may lead.
    Follow,
}

/// What stays the same while a session changes between leading and following.
struct Live<'a> {
    map: PointMap,
    station: SocketAddr,
    transport: Transport,
    security: Arc<Mutex<String>>,
    period: Duration,
    max_ticks: Option<u64>,
    snapshot: watch::Sender<Snapshot>,
    ops: &'a crate::ops::Ops,
    metrics: &'a Metrics,
}

impl Live<'_> {
    async fn run(self, mut session: Session) -> Result<()> {
        let mut stop = Stop::new();
        let outcome = match self.turns(&mut session, &mut stop).await {
            // The next start, by whatever version, continues from the state this one ended in.
            Ok(()) => session.recording.close(session.engine.state()),
            failed => failed,
        };
        if let Some(d) = &mut session.dispatch {
            d.step_down();
        }
        if let Err(err) = &outcome {
            // Only expose a head for rows which reached the last successful checkpoint.
            self.snapshot.send_modify(|v| {
                v.capture = "failed";
                v.connection = "disconnected";
                v.diagnostic = Some(err.to_string());
            });
            eprintln!("Recording stopped: {err}");
            self.metrics.link_up.set(0);
            self.metrics.leading.set(0);
            self.metrics.capture_failed.set(1);
            self.ops.not_ready("recording failed");
            // A node that cannot follow its group must not lead it either.
            if let Some(group) = session.group.take() {
                let _ = group.node.shutdown().await;
            }
        } else {
            session.view.capture = "complete";
            session.view.connection = "disconnected";
            self.publish(&mut session);
        }
        // A finite capture stays available for inspection; Ctrl-C ends the process.
        if session.finished(self.max_ticks) || outcome.is_err() {
            stop.asked().await;
        }
        if let Some(group) = &session.group {
            group.node.shutdown().await?;
        }
        outcome
    }

    async fn turns(&self, session: &mut Session, stop: &mut Stop) -> Result<()> {
        let mut turn = if session.group.is_some() { Turn::Follow } else { Turn::Lead(0) };
        loop {
            turn = match turn {
                Turn::Done => return Ok(()),
                Turn::Follow => self.follow(session, stop).await?,
                Turn::Lead(term) => {
                    let led = self.lead(session, term, stop).await;
                    if let Some(d) = &mut session.dispatch {
                        d.step_down();
                    }
                    match led {
                        Err(e) if e.is::<LostLead>() => {
                            eprintln!("This node no longer leads: {e}");
                            session.view.diagnostic = Some(format!("Handed over: {e}"));
                            Turn::Follow
                        }
                        other => other?,
                    }
                }
            };
        }
    }

    fn publish(&self, session: &mut Session) {
        if let Some(group) = &session.group {
            let view = group.view();
            if view.has_leader() {
                self.ops.ready()
            } else {
                self.ops.not_ready("no majority")
            }
            session.view.cluster = Some(view);
        }
        session.view.msb = session.dispatch.as_ref().map(|d| d.outbox.status.clone());
        self.metrics.ticks.inc_by(session.recording.position.ticks.saturating_sub(self.metrics.ticks.get()));
        self.metrics.observe(&session.view);
        self.snapshot.send_replace(session.view.clone());
    }

    /// Apply what the leader records, until the session ends or this node is elected.
    async fn follow(&self, session: &mut Session, stop: &mut Stop) -> Result<Turn> {
        let Some(group) = &mut session.group else { return Ok(Turn::Lead(0)) };
        group.align(&session.recording.position)?;
        let node = Arc::clone(&group.node);
        let mut records = std::pin::pin!(node.follow(group.applied()));
        let mut watch = tokio::time::interval(WATCH);
        watch.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        session.view.connection = "standby";
        self.publish(session);
        loop {
            if session.finished(self.max_ticks) {
                return Ok(Turn::Done);
            }
            tokio::select! {
                biased;
                () = stop.asked() => return Ok(Turn::Done),
                record = records.next() => {
                    let record = record.ok_or("the journal ended")??;
                    let head = session.head.hash().to_owned();
                    let row = session.group.as_mut().ok_or("no group")?.take(&record, &head, &session.recording.position)?;
                    if let Some(row) = row {
                        session.record(&row)?;
                        session.follow(&row)?;
                        // A joining node writes once it has caught up, not at every tick it reads.
                        if matches!(row.event, Event::Tick) && session.group.as_ref().is_some_and(Group::caught_up) {
                            session.recording.sync()?;
                        }
                        if matches!(row.event, Event::Tick) {
                            self.publish(session);
                        }
                    }
                }
                _ = watch.tick() => {
                    let group = session.group.as_ref().ok_or("no group")?;
                    if session.view.cluster.as_ref() != Some(&group.view()) {
                        self.publish(session);
                    }
                    // The confirmation asks a majority, and returns once everything committed
                    // before it is in this node's journal.
                    if node.is_leader()
                        && let Ok(term) = node.confirm_leadership(Duration::from_secs(2)).await
                        && session.group.as_ref().is_some_and(Group::caught_up)
                    {
                        return Ok(Turn::Lead(term));
                    }
                }
            }
        }
    }

    /// Everything another node left open: its clock, its orders, its answers.
    async fn take_over(&self, session: &mut Session, term: u64) -> Result<()> {
        let Some(group) = &mut session.group else { return Ok(()) };
        let taken_over = group.applied() > 0;
        eprintln!("This node leads its group (term {term}, {} records)", group.applied());
        group.lead(&session.recording.position).await?;
        let ahead = Duration::try_from(session.last_arrival.duration_since(Timestamp::now())).unwrap_or_default();
        if ahead > MAX_CLOCK_LAG {
            // The records may be ahead because the lost leader's clock was: wait, and let another lead.
            return Err(LostLead(format!("its clock is {} s behind the group's records; it leads once the clock has caught up", ahead.as_secs())).into());
        }
        tokio::time::sleep(ahead).await;
        session.view.diagnostic = taken_over.then(|| format!("This node took over at tick {}", session.recording.position.ticks));
        Ok(())
    }

    /// Repeat the orders nobody knows to have arrived, under their recorded transactions.
    async fn resume(&self, session: &mut Session) -> Result<()> {
        let now = session.now()?;
        let (again, closed) = session.dispatch.as_ref().map(|d| d.outbox.unsettled(now)).unwrap_or_default();
        for receipt in closed {
            session.apply(Event::Dispatch(receipt), now).await?;
        }
        if let Some(d) = &mut session.dispatch {
            for reference in again {
                eprintln!("Repeating order {reference}: its arrival is not recorded");
                d.launch(&reference, 2);
            }
        }
        Ok(())
    }

    /// Read the station, decide and send, until the session ends or the lead is lost.
    async fn lead(&self, session: &mut Session, term: u64, stop: &mut Stop) -> Result<Turn> {
        self.take_over(session, term).await?;
        let inbound = match &mut session.dispatch {
            Some(d) => Some(d.lead(session.group.is_some()).await?),
            None => None,
        };
        let (mut receipts, mut answers) = inbound.map_or((None, None), |Inbound { receipts, answers }| (Some(receipts), Some(answers)));
        self.resume(session).await?;
        let now = session.now()?;
        if session.group.is_some() {
            session.tick(now).await?;
        }
        session.hand_over(now).await?;
        session.view.connection = "connecting";
        session.view.transport = self.security.lock().map_err(|_| "security state poisoned")?.clone();
        self.publish(session);
        self.ops.ready();
        let (send, mut updates) = mpsc::channel(64);
        // Aborted when this node stops to lead: one station, one reader.
        let mut reader = tokio::task::JoinSet::new();
        reader.spawn(iec104::run(self.station, self.transport.clone(), self.map.clone(), send));
        let mut timer = tokio::time::interval_at(tokio::time::Instant::now() + self.period, self.period);
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let lost = lost_lead(session.group.as_ref().map(|g| (Arc::clone(&g.node), term)));
        tokio::pin!(lost);
        while !session.finished(self.max_ticks) {
            tokio::select! {
                biased;
                () = stop.asked() => {
                    // No decision on the way out: nobody would be left to follow it up.
                    session.settle(receipts.as_mut(), SETTLE).await?;
                    self.publish(session);
                    return Ok(Turn::Done);
                }
                () = &mut lost => return Err(LostLead("no majority confirms its lead".into()).into()),
                Some(receipt) = next_unbounded(receipts.as_mut()) => {
                    let now = session.now()?;
                    session.apply(Event::Dispatch(receipt), now).await?;
                    session.hand_over(now).await?;
                    self.publish(session);
                }
                Some(received) = next(answers.as_mut()) => {
                    let now = session.now()?;
                    session.answer(received, now).await?;
                    self.publish(session);
                }
                _ = timer.tick() => {
                    let now = session.now()?;
                    session.tick(now).await?;
                    session.hand_over(now).await?;
                    self.publish(session);
                }
                update = updates.recv() => match update.ok_or("IEC 104 reader stopped")? {
                    Update::Link(up) => {
                        session.view.connection = if up { "connected" } else { "disconnected" };
                        self.metrics.link_up.set(i64::from(up));
                        session.view.transport = self.security.lock().map_err(|_| "security state poisoned")?.clone();
                        self.snapshot.send_modify(|v| {
                            v.connection = session.view.connection;
                            v.transport.clone_from(&session.view.transport);
                        });
                    }
                    Update::Sample(s) => {
                        let now = session.now()?;
                        let before = session.group.is_some().then(|| session.view.points.clone());
                        if let Err(e) = session.sample(s, now).await {
                            // Nothing was recorded, so nothing was seen.
                            session.view.points = before.unwrap_or_default();
                            return Err(e);
                        }
                        session.hand_over(now).await?;
                    }
                }
            }
        }
        session.settle(receipts.as_mut(), SETTLE).await?;
        self.publish(session);
        Ok(Turn::Done)
    }
}
