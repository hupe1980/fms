//! The decision core: `step(input, now) → outputs`.
//!
//! The engine owns no socket, thread, database or clock. Measurements, profiles,
//! acknowledgements and operator instructions go in; commands, releases, alarms and state
//! changes come out, and every one of them belongs in the evidence log.
//!
//! One control cycle runs per [`Input::Tick`]:
//!
//! 1. dispatch bookkeeping — retries, timeouts, expiry;
//! 2. the grid state ([`crate::state::estimate`]) and the congestions it is confident about;
//! 3. one controller per congested asset solves a depth `α`: every SteuVE it draws on may take
//!    `floor + (1 − α) · (installed − floor)`; relay-only resources switch whole. It relies only
//!    on households that answer and whose meter shows the limit kept, and on as much of the
//!    ordered reduction as arrives at the asset;
//! 4. `α` deepens at once and returns stepwise, one slot at a time, with hysteresis;
//! 5. at most a rule-set share of a feeder's resources changes state per cycle.

use crate::command::{BusbarVoltage, Cause, Command, InputRef, MessageId, ReadingTarget, Reason, Release};
use crate::curtail::{Curtailment, Utopia};
use crate::dispatch::{Delivery, State, Tracker, Transition};
use crate::grid::{AssetRef, Topology};
use crate::held::{self, LimitHistory};
use crate::model::{Connection, ConnectionId, ControlMode, Device, NodeId};
use crate::phases::Phase;
use crate::rules::{Regime, RuleSet, VoltageReference};
use crate::state::{self, Congestion, CongestionKind, Determination, Estimate, Measurement, MeteringSetup, Profile, Quality, Reading, Rejection, Snapshot};
use crate::time::local_date;
use crate::units::{Kw, PerUnit};
use jiff::civil::Date;
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// What goes in.
#[derive(Debug, Clone, PartialEq)]
pub enum Input {
    /// Meter and RTU values.
    Measurements(Vec<Measurement>),
    /// Forecasts of unconstrained demand.
    Profiles(Vec<Profile>),
    /// The Steuerbox acknowledged a command.
    Ack {
        /// Resource.
        connection: ConnectionId,
        /// The command.
        msg: MessageId,
    },
    /// The Steuerbox refused a command.
    Refused {
        /// Resource.
        connection: ConnectionId,
        /// The command.
        msg: MessageId,
        /// Its reason.
        why: String,
    },
    /// The GWA reports the CLS channel down.
    ChannelLost(ConnectionId),
    /// The channel is back.
    ChannelRestored(ConnectionId),
    /// An operator's instruction: a limit (floored like any other) or `None` to release.
    Operator {
        /// Who — a named credential.
        author: String,
        /// Resource.
        connection: ConnectionId,
        /// The requested limit.
        limit: Option<Kw>,
        /// Why.
        note: String,
    },
    /// Run a control cycle.
    Tick,
}

/// Something the operator must know.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "alarm", rename_all = "kebab-case")]
pub enum Alarm {
    /// Every candidate is at its floor and the asset is still congested.
    Shortfall {
        /// Asset.
        asset: String,
        /// Relief that could not be found.
        missing: Kw,
    },
    /// The congestion ended or relief became sufficient again.
    ShortfallCleared {
        /// Asset.
        asset: String,
    },
    /// Available relief cannot bring this node back inside the voltage band.
    VoltageShortfall {
        /// Node where voltage was estimated.
        node: NodeId,
        /// Remaining voltage deficit at this node, in per unit.
        missing_pu: PerUnit,
    },
    /// The voltage shortfall at this node ended.
    VoltageShortfallCleared {
        /// Node identified by the original alarm.
        node: NodeId,
    },
    /// With the busbar as the station measured it, this node leaves the ±10 % customers are owed
    /// ([`state::VOLTAGE_BAND`]). For the operator: the cause may lie in the medium-voltage grid
    /// or the transformer tap. It limits nobody by itself.
    VoltageBand {
        /// Below or above the band.
        side: BandSide,
        /// The worst node.
        node: NodeId,
        /// The worst phase at the busbar.
        phase: Phase,
        /// The voltage there, p.u. of nominal.
        estimate: Estimate,
        /// The busbar on that phase, p.u. of nominal: how much of it the station itself brings.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        busbar: Option<PerUnit>,
    },
    /// Every node is back inside the band on this side.
    VoltageBandCleared {
        /// The side.
        side: BandSide,
    },
    /// No fresh measurement at all. Recorded by fms before 0.10; newer logs record [`Alarm::NotDeterminable`].
    StaleData,
    /// Fresh data again. Recorded by fms before 0.10; newer logs record [`Alarm::Determinable`].
    DataRestored,
    /// The cycle's measurements are below VDE FNN Hinweis 2e Table 1: the grid state is not
    /// determinable, so netzorientierte Steuerung issues no limit and renews none. Limits in
    /// force run out at their end time.
    NotDeterminable {
        /// The station measurement present.
        setup: MeteringSetup,
        /// Share of connections with a fresh meter value.
        share: f64,
        /// Share Table 1 requires for `setup`.
        required: f64,
    },
    /// The measurements meet FNN Table 1 again.
    Determinable {
        /// The station measurement present.
        setup: MeteringSetup,
        /// Share of connections with a fresh meter value.
        share: f64,
    },
    /// State changes held back by the mass-switching limit.
    Deferred {
        /// How many.
        count: usize,
    },
    /// The rule set does not authorise commands today.
    RuleSetInactive {
        /// Its name.
        rule_set: String,
    },
    /// A congestion the floor-respecting reductions could act on is in feed-in — out of § 14a scope.
    FeedIn {
        /// Asset.
        asset: String,
    },
    /// The feed-in on this asset is back below its rating.
    FeedInCleared {
        /// Asset.
        asset: String,
    },
    /// The Steuerbox refused a command.
    Refused {
        /// Resource.
        connection: ConnectionId,
        /// Its reason.
        why: String,
    },
    /// The meter shows the SteuVE above the limit five minutes and more after the order, whether or
    /// not it was acknowledged. Their relief is no longer relied on; the others make up for it.
    LimitNotKept {
        /// Resource.
        connection: ConnectionId,
        /// The limit ordered.
        limit: Kw,
        /// What the meter shows.
        measured: Kw,
    },
    /// The resource keeps its limit again, or has none any more.
    LimitKept {
        /// Resource.
        connection: ConnectionId,
    },
    /// An Ortsnetzstation measurement keeps contradicting everything else: a faulty sensor, a
    /// spoofed value — or meters that under-report. Someone should look.
    Inconsistent {
        /// The measurement's source.
        source: String,
        /// Consecutive cycles with a refused reading, not counting cycles without a new one.
        cycles: u32,
    },
    /// The station delivers readings that agree with everything else again.
    InconsistentCleared {
        /// The measurement's source.
        source: String,
    },
}

/// Which edge of the voltage band.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BandSide {
    /// Below −10 %.
    Low,
    /// Above +10 %.
    High,
}

/// What comes out. Every variant is an evidence record.
/// Use [`Output::from_json`] to read a standalone JSON event with the replay format's number handling.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Output {
    /// Simulated transformer observation and decision produced by a development rehearsal.
    DevelopmentFeederTick(crate::evidence::DevelopmentFeederTick),
    /// Receipt appended to the evidence log by the development transport.
    DevelopmentMsbReceipt(crate::evidence::DevelopmentReceipt),
    /// What a commissioned MSB did with an order, appended by the sender, never by the engine.
    Dispatch(crate::receipt::Receipt),
    /// Send this limit.
    Command(Command),
    /// Send this release.
    Release(Release),
    /// Tell the operator.
    Alarm(Alarm),
    /// A measurement was not used.
    Rejected {
        /// The original measurement and its electrical target.
        input: InputRef,
        /// Why.
        reason: Rejection,
    },
    /// A resource changed state.
    Transition(Transition),
    /// An acknowledgement was not applied.
    IgnoredAck {
        /// Resource.
        connection: ConnectionId,
        /// The message.
        msg: MessageId,
        /// Why.
        why: String,
    },
}

impl Output {
    /// Read one complete event with the same numeric rules as [`crate::evidence::Log::from_jsonl`].
    pub fn from_json(text: &str) -> serde_json::Result<Self> {
        let mut reader = serde_json::Deserializer::from_str(text);
        let output = crate::replay_json::event(&mut reader)?;
        reader.end()?;
        Ok(output)
    }
}

/// Why the engine could not be built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SetupError {
    /// Two connections share an id.
    DuplicateConnection(ConnectionId),
    /// A connection hangs at a node the topology does not have.
    UnknownNode(ConnectionId, NodeId),
    /// The rule set breaks a legal bound.
    RuleSet(Vec<String>),
    /// The curtailment rule is not valid.
    Curtailment(String),
    /// The state to resume belongs to another feeder.
    State,
}

impl std::fmt::Display for SetupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SetupError::DuplicateConnection(c) => write!(f, "connection {c} appears twice"),
            SetupError::UnknownNode(c, n) => write!(f, "connection {c} hangs at node {n}, which the topology does not have"),
            SetupError::RuleSet(e) => write!(f, "the rule set is not lawful: {}", e.join("; ")),
            SetupError::Curtailment(e) => write!(f, "the curtailment rule is not valid: {e}"),
            SetupError::State => f.write_str("the state to resume belongs to another feeder: its control targets differ"),
        }
    }
}

impl std::error::Error for SetupError {}

/// A summary of the last cycle, for displays.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CycleView {
    /// The transformer's estimated loading.
    pub transformer: Option<Estimate>,
    /// Congestions acted on.
    pub congestions: Vec<Congestion>,
    /// Resources with a reduction in effect or in flight.
    pub reduced: usize,
    /// FNN Table 1 for this cycle; `None` under a rule set that does not require a determined state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub determination: Option<Determination>,
}

/// Everything the engine carries from one input to the next.
///
/// [`Engine::state`] and [`Engine::resume`] move it to another process: an engine built from the
/// same feeder and rules continues as if nothing had happened. It is a checkpoint, not evidence:
/// replaying the inputs gives the same state, and that is how to check it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EngineState {
    meters: BTreeMap<ConnectionId, Measurement>,
    assets: BTreeMap<String, Measurement>,
    busbar: BTreeMap<Phase, Measurement>,
    /// Sides of the voltage band with an open alarm.
    off_band: BTreeSet<BandSide>,
    profiles: BTreeMap<ConnectionId, Profile>,
    tracker: Tracker,
    operator_held: BTreeSet<ConnectionId>,
    budget: BTreeMap<ConnectionId, (Date, SignedDuration)>,
    last_tick: Option<Timestamp>,
    next_msg: u64,
    /// The station setup of the last cycle below FNN Table 1, while it lasts.
    undetermined: Option<MeteringSetup>,
    inactive: bool,
    shortfall: BTreeSet<ShortfallSite>,
    /// Per source: cycles with a refused value, and the assets still without an accepted one.
    bad_data: BTreeMap<String, (u32, BTreeSet<String>)>,
    /// Assets whose feed-in is above their rating.
    feed_in: BTreeSet<String>,
    /// Per thermal asset. `None` is the feeder-wide voltage controller.
    #[serde(with = "pairs")]
    controllers: BTreeMap<Option<AssetRef>, Control>,
    /// Which limits each premises was under in the last minutes.
    held: BTreeMap<ConnectionId, LimitHistory>,
    /// Premises whose meter shows more than their limit allows.
    not_kept: BTreeSet<ConnectionId>,
    voltage_node: Option<NodeId>,
    /// The voltage controller acts on a measured busbar.
    on_busbar: bool,
    /// The measured busbar lies at the trigger by itself.
    busbar_low: bool,
}

/// A map whose keys are no JSON strings, as a list of pairs.
mod pairs {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::collections::BTreeMap;

    pub fn serialize<K: Serialize, V: Serialize, S: Serializer>(map: &BTreeMap<K, V>, to: S) -> Result<S::Ok, S::Error> {
        to.collect_seq(map)
    }

    pub fn deserialize<'de, K: Deserialize<'de> + Ord, V: Deserialize<'de>, D: Deserializer<'de>>(from: D) -> Result<BTreeMap<K, V>, D::Error> {
        Ok(Vec::<(K, V)>::deserialize(from)?.into_iter().collect())
    }
}

/// The engine for one radial feeder.
#[derive(Debug)]
pub struct Engine {
    topo: Topology,
    conns: BTreeMap<ConnectionId, Connection>,
    // The grid estimator always sees physical connections. Commissioned orders use
    // independent resource IDs for tracking, retries, limits and daily budgets.
    controls: Option<BTreeMap<ConnectionId, Connection>>,
    parents: BTreeMap<ConnectionId, ConnectionId>,
    children: BTreeMap<ConnectionId, Vec<ConnectionId>>,
    rules: RuleSet,
    curtailment: Curtailment,
    state: EngineState,
    view: CycleView,
}

impl Engine {
    /// Build an engine over a checked topology, its connections and a rule set.
    ///
    /// # Errors
    /// [`SetupError`] if the rule set breaks a legal bound or the master data does not fit the topology.
    pub fn new(topo: Topology, connections: Vec<Connection>, rules: RuleSet) -> Result<Engine, SetupError> {
        rules.validate().map_err(SetupError::RuleSet)?;
        let mut conns = BTreeMap::new();
        let mut tracker = Tracker::default();
        for c in connections {
            if !topo.contains(&c.node) {
                return Err(SetupError::UnknownNode(c.id.clone(), c.node.clone()));
            }
            tracker.register(c.id.clone(), c.failsafe, c.failsafe_for);
            if let Some(dup) = conns.insert(c.id.clone(), c) {
                return Err(SetupError::DuplicateConnection(dup.id));
            }
        }
        Ok(Engine {
            topo,
            conns,
            controls: None,
            parents: BTreeMap::new(),
            children: BTreeMap::new(),
            rules,
            curtailment: Curtailment::default(),
            state: EngineState { tracker, next_msg: 1, ..EngineState::default() },
            view: CycleView::default(),
        })
    }

    /// Build a feeder with independent dispatch targets behind physical meter points.
    ///
    /// # Errors
    /// Invalid topology bindings or rule parameters.
    pub fn commissioned(topo: Topology, layout: crate::commission::Commissioning, rules: RuleSet) -> Result<Self, SetupError> {
        let mut e = Self::new(topo, layout.electrical, rules)?;
        let mut targets = BTreeMap::new();
        e.state.tracker = Tracker::default();
        for (parent, target) in layout.targets {
            e.state.tracker.register(target.id.clone(), target.failsafe, target.failsafe_for);
            e.children.entry(parent.clone()).or_default().push(target.id.clone());
            e.parents.insert(target.id.clone(), parent);
            targets.insert(target.id.clone(), target);
        }
        e.controls = Some(targets);
        Ok(e)
    }

    /// What this engine carries to the next input.
    #[must_use]
    pub fn state(&self) -> &EngineState {
        &self.state
    }

    /// Continue from the `state` of an engine built from the same feeder and rules.
    ///
    /// # Errors
    /// [`SetupError::State`] if the state follows other control targets than this engine.
    pub fn resume(&mut self, state: EngineState) -> Result<(), SetupError> {
        if !self.state.tracker.follows_same(&state.tracker) {
            return Err(SetupError::State);
        }
        self.state = state;
        Ok(())
    }

    /// The readings the next cycle starts from: the last accepted one of each connection, asset and
    /// busbar phase.
    pub fn readings(&self) -> impl Iterator<Item = &Measurement> {
        self.state.meters.values().chain(self.state.assets.values()).chain(self.state.busbar.values())
    }

    /// Share reductions by `curtailment` instead of fms's default (utopia = installed power).
    ///
    /// # Errors
    /// [`SetupError::Curtailment`] if the configuration is not valid.
    pub fn with_curtailment(mut self, curtailment: Curtailment) -> Result<Self, SetupError> {
        curtailment.validate().map_err(SetupError::Curtailment)?;
        self.curtailment = curtailment;
        Ok(self)
    }

    /// The curtailment rule in force.
    #[must_use]
    pub fn curtailment(&self) -> &Curtailment {
        &self.curtailment
    }

    /// Dispatch master data keyed by target. Meter readings use the electrical connections.
    #[must_use]
    pub fn targets(&self) -> &BTreeMap<ConnectionId, Connection> {
        self.controls.as_ref().unwrap_or(&self.conns)
    }

    /// The rule set in force.
    #[must_use]
    pub fn rules(&self) -> &RuleSet {
        &self.rules
    }

    /// The topology.
    #[must_use]
    pub fn topology(&self) -> &Topology {
        &self.topo
    }

    /// The master data.
    #[must_use]
    pub fn connections(&self) -> &BTreeMap<ConnectionId, Connection> {
        &self.conns
    }

    /// The dispatch state of a resource.
    #[must_use]
    pub fn state_of(&self, c: &ConnectionId) -> State {
        self.state.tracker.state(c)
    }

    /// The limit that may be in force at a resource, confirmed or not.
    #[must_use]
    pub fn possible_limit(&self, c: &ConnectionId) -> Option<Kw> {
        self.state.tracker.may_hold(c)
    }

    /// What the last cycle saw.
    #[must_use]
    pub fn view(&self) -> &CycleView {
        &self.view
    }

    fn delivery(&self) -> Delivery {
        Delivery { ack_timeout: self.rules.ack_timeout, max_attempts: self.rules.max_attempts }
    }

    fn msg(&mut self) -> MessageId {
        let m = MessageId(self.state.next_msg);
        self.state.next_msg += 1;
        m
    }

    /// Withdraw a cached measurement after the reporting station marks its channel unusable.
    /// The identity includes the meter and its timestamp so an older withdrawal cannot erase a replacement.
    pub fn withdraw_measurement(&mut self, input: &InputRef) {
        let matches = |m: &Measurement| m.at == input.at && m.source == input.source;
        match &input.target {
            ReadingTarget::Connection(id) if self.state.meters.get(id).is_some_and(matches) => {
                self.state.meters.remove(id);
            }
            ReadingTarget::Asset(id) if self.state.assets.get(id).is_some_and(matches) => {
                self.state.assets.remove(id);
            }
            ReadingTarget::Busbar(phase) if self.state.busbar.get(phase).is_some_and(matches) => {
                self.state.busbar.remove(phase);
            }
            _ => {}
        }
    }

    /// Feed one input; collect what it caused.
    pub fn step(&mut self, input: Input, now: Timestamp) -> Vec<Output> {
        let mut out = Vec::new();
        match input {
            Input::Measurements(ms) => {
                for m in ms {
                    if let Err(reason) = state::plausible(&m, &self.conns, now) {
                        out.push(Output::Rejected { input: InputRef::from_reading(&m.source, m.at, &m.reading), reason });
                        continue;
                    }
                    match &m.reading {
                        Reading::Connection { connection, .. } => {
                            if self.state.meters.get(connection).is_none_or(|old| old.at <= m.at) {
                                self.state.meters.insert(connection.clone(), m);
                            }
                        }
                        Reading::Asset { asset, .. } => {
                            if !self.topo.assets().any(|a| self.topo.asset_id(a) == asset) {
                                out.push(Output::Rejected { input: InputRef::from_reading(&m.source, m.at, &m.reading), reason: Rejection::UnknownAsset });
                                continue;
                            }
                            if self.state.assets.get(asset).is_none_or(|old| old.at <= m.at) {
                                self.state.assets.insert(asset.clone(), m);
                            }
                        }
                        Reading::Busbar { phase, volts } => {
                            // Half of nominal is a fault, twice as much a wrong unit or a phase-to-phase value.
                            if !(0.5..1.5).contains(&(volts / state::nominal_volts(&self.topo))) {
                                out.push(Output::Rejected { input: InputRef::from_reading(&m.source, m.at, &m.reading), reason: Rejection::Implausible });
                            } else if self.state.busbar.get(phase).is_none_or(|old| old.at <= m.at) {
                                self.state.busbar.insert(*phase, m);
                            }
                        }
                    }
                }
            }
            Input::Profiles(ps) => {
                for p in ps {
                    if self.conns.contains_key(&p.connection) {
                        self.state.profiles.insert(p.connection.clone(), p);
                    }
                }
            }
            Input::Ack { connection, msg } => match self.state.tracker.ack(&connection, msg) {
                Ok(t) => out.extend(t.map(Output::Transition)),
                Err(why) => out.push(Output::IgnoredAck { connection, msg, why }),
            },
            Input::Refused { connection, msg, why } => {
                if self.state.tracker.current(&connection).is_some_and(|c| c.msg == msg) {
                    out.extend(self.state.tracker.refuse(&connection, msg, now).map(Output::Transition));
                    out.push(Output::Alarm(Alarm::Refused { connection, why }));
                } else {
                    out.push(Output::IgnoredAck { connection, msg, why: format!("refusal of unknown message: {why}") });
                }
            }
            Input::ChannelLost(c) => out.extend(self.state.tracker.channel_lost(&c, now).map(Output::Transition)),
            Input::ChannelRestored(c) => out.extend(self.state.tracker.channel_restored(&c).map(Output::Transition)),
            Input::Operator { author, connection, limit, note } => self.operator(author, connection, limit, note, now, &mut out),
            Input::Tick => return self.tick_with_snapshot(now, |_| {}),
        }
        out
    }

    fn emit_release(&mut self, connection: &ConnectionId, asset: String, projected: Estimate, out: &mut Vec<Output>) {
        let Some(current) = self.state.tracker.current(connection) else { return };
        let assignment = current.assignment.clone();
        let voltage_node = current.reason.voltage_node.clone();
        let msg = self.msg();
        out.push(Output::Release(Release { assignment, msg, connection: connection.clone(), asset, voltage_node, projected }));
        out.extend(self.state.tracker.release(connection, msg).map(Output::Transition));
    }

    fn operator(&mut self, author: String, connection: ConnectionId, limit: Option<Kw>, note: String, now: Timestamp, out: &mut Vec<Output>) {
        let on = local_date(now);
        let Some(c) = self.targets().get(&connection) else { return };
        match limit {
            None => {
                self.state.operator_held.remove(&connection);
                let projected = Estimate { mean: 0.0, sd: 0.0, quality: Quality::Pseudo };
                self.emit_release(&connection, format!("operator:{author}"), projected, out);
            }
            Some(requested) => {
                if !self.rules.valid_on(on) {
                    out.push(Output::Alarm(Alarm::RuleSetInactive { rule_set: self.rules.name.clone() }));
                    return;
                }
                if !self.budget_left(&connection, on) {
                    let why = "the two hours of präventive Steuerung a day are used up (Ziff. 10.5 c)".to_owned();
                    out.push(Output::Alarm(Alarm::Refused { connection, why }));
                    return;
                }
                let Some(lim) = self.rules.limit(c, requested, on) else { return };
                let reason = Reason {
                    cause: Cause::Operator,
                    asset: format!("operator:{author}"),
                    kind: CongestionKind::Thermal,
                    voltage_node: None,
                    busbar: None,
                    limit: requested.0,
                    estimate: Estimate { mean: 0.0, sd: 0.0, quality: Quality::Pseudo },
                    needed: 0.0,
                    inputs: Vec::new(),
                    rule_set: self.rules.name.clone(),
                    author: Some(author),
                    note: Some(note),
                    curtailment: None,
                };
                let cmd = self.command(c.clone(), lim.value(), lim.floor(), lim.raised(), reason, now);
                self.state.operator_held.insert(connection);
                self.emit(cmd, now, out);
            }
        }
    }

    fn command(&mut self, c: Connection, limit: Kw, floor: Kw, at_floor: bool, reason: Reason, now: Timestamp) -> Command {
        let on = local_date(now);
        let per_device = if c.mode == ControlMode::Direct {
            // Above-floor headroom split in proportion to each device's own headroom.
            let steuve = c.steuve(on, self.rules.grouping);
            let heads: Vec<(String, Kw, Kw)> =
                steuve.iter().map(|d| (d.id.clone(), self.rules.device_floor(d), d.nominal - self.rules.device_floor(d))).collect();
            let total_head: Kw = heads.iter().map(|h| h.2).sum();
            let spare = (limit - floor).max(Kw::ZERO);
            heads.into_iter().map(|(id, f, h)| (id, (f + if total_head.0 > 0.0 { spare * (h.0 / total_head.0) } else { Kw::ZERO }).round_w())).collect()
        } else {
            Vec::new()
        };
        let assignment = self.parents.get(&c.id).and_then(|parent| {
            self.rules
                .floor(&c, on)
                .map(|f| crate::command::Assignment {
                    premises: parent.clone(),
                    resource: c.resource.clone(),
                    mode: c.mode,
                    units: c.steuve(on, self.rules.grouping),
                    calculation: f.explanation,
                })
                .map(Box::new)
        });
        let valid_until = self.valid_until(&c, now);
        Command {
            assignment,
            msg: self.msg(),
            connection: c.id.clone(),
            limit,
            floor,
            at_floor,
            per_device,
            decided_at: now,
            valid_until,
            regime: self.rules.regime,
            attempt: 1,
            reason,
        }
    }

    /// When an order decided now ends: after the rule set's duration, but not past anything that
    /// takes away its basis.
    fn valid_until(&self, c: &Connection, now: Timestamp) -> Timestamp {
        let on = local_date(now);
        let mut until = now.saturating_add(self.rules.command_duration).unwrap_or(now);
        let midnight = |d: Date| d.at(0, 0, 0, 0).to_zoned_datetime(crate::time::berlin()).ok().map(|z| z.timestamp());
        // An order can otherwise survive a dated transfer and undercut the new group floor.
        let transfer = c.devices.iter().filter_map(Device::active_from).filter(|d| *d > on).min().and_then(midnight);
        let regime_over = self.rules.valid_until.and_then(|d| d.tomorrow().ok()).and_then(midnight);
        let budget_over = self.rules.daily_budget.and_then(|b| now.checked_add(b.saturating_sub(self.used(&c.id, on))).ok());
        for end in [transfer, regime_over, budget_over].into_iter().flatten() {
            until = until.min(end);
        }
        until
    }

    /// Time under a präventiv limit today.
    fn used(&self, c: &ConnectionId, on: Date) -> SignedDuration {
        self.state.budget.get(c).filter(|(d, _)| *d == on).map_or(SignedDuration::ZERO, |(_, used)| *used)
    }

    /// Record which limit each premises may be under from now on.
    fn remember(&mut self, now: Timestamp) {
        let on = local_date(now);
        let keep = self.rules.max_data_age.saturating_add(held::SETTLE);
        for (id, c) in &self.conns {
            let own = std::slice::from_ref(id);
            let targets = self.children.get(id).map_or(own, Vec::as_slice);
            let limits: Vec<_> = targets.iter().map(|t| (t, self.state.tracker.may_hold(t))).collect();
            let limit = limits.iter().any(|(_, l)| l.is_some()).then(|| {
                limits.iter().map(|(t, l)| l.unwrap_or_else(|| self.targets().get(*t).unwrap_or(c).steuve_nominal(on, self.rules.grouping))).sum::<Kw>()
            });
            let confirmed = limits.iter().all(|(t, l)| l.is_none() || matches!(self.state.tracker.state(t), State::Confirmed | State::Failsafe));
            if limit.is_some() || self.state.held.contains_key(id) {
                self.state.held.entry(id.clone()).or_default().note(now, limit, confirmed, keep);
            }
        }
    }

    /// Hold each premises' own SteuVE meter against its limit, once it had time to follow.
    fn check_kept(&mut self, now: Timestamp, out: &mut Vec<Output>) {
        for (id, history) in &self.state.held {
            let measured = self.state.meters.get(id).filter(|m| now.duration_since(m.at) <= self.rules.max_data_age).and_then(|m| match &m.reading {
                Reading::Connection { steuve: Some(s), .. } => history.at(m.at).loosest.map(|limit| (*s, limit)),
                _ => None,
            });
            let kept = match measured {
                Some((s, limit)) => {
                    if s > limit + tolerance(limit) {
                        if self.state.not_kept.insert(id.clone()) {
                            out.push(Output::Alarm(Alarm::LimitNotKept { connection: id.clone(), limit, measured: s }));
                        }
                        continue;
                    }
                    true
                }
                // Without a value the suspicion stays as long as a limit does.
                None => history.at(now).tightest.is_none(),
            };
            if kept && self.state.not_kept.remove(id) {
                out.push(Output::Alarm(Alarm::LimitKept { connection: id.clone() }));
            }
        }
    }

    /// Of the reduction our limits should bring by now, the share the estimate shows. `None` while
    /// too little of it could be seen yet.
    fn delivered(&self, snap: &Snapshot, weight: impl Fn(&Connection) -> f64) -> Option<f64> {
        let station = snap.assets.iter().map(|(_, at, _)| *at).min();
        let (mut all, mut due, mut seen) = (0.0, 0.0, 0.0);
        for c in self.conns.values() {
            let w = weight(c);
            let Some(l) = snap.loads.get(&c.id).filter(|_| w > 0.0 && !self.state.not_kept.contains(&c.id)) else { continue };
            let own = std::slice::from_ref(&c.id);
            if !self.children.get(&c.id).map_or(own, Vec::as_slice).iter().all(|t| self.state.tracker.answers(t)) {
                continue;
            }
            all += w * l.steuve_demand.0;
            let at = l.source.as_ref().map(|(_, at)| *at).or(station);
            if let Some(limit) = at.and_then(|at| self.state.held.get(&c.id)?.at(at).loosest)
                && limit < l.steuve_demand
            {
                due += w * (l.steuve_demand - limit).0;
                seen += w * (l.steuve_demand - l.steuve).0;
            }
        }
        // Nine tenths is as good as the estimate can tell.
        (due > 0.05 * all).then(|| (seen / due).max(0.05)).map(|d| if d < 0.9 { d } else { 1.0 })
    }

    fn emit(&mut self, cmd: Command, now: Timestamp, out: &mut Vec<Output>) {
        let d = self.delivery();
        let t = self.state.tracker.send(&cmd, now, d);
        out.push(Output::Command(cmd));
        out.extend(t.map(Output::Transition));
    }

    /// Run the same decision cycle as `Input::Tick` and inspect the estimator snapshot
    /// used by that cycle. An inactive rule set skips estimation and supplies `None`.
    pub fn tick_with_snapshot(&mut self, now: Timestamp, observe: impl FnOnce(Option<&Snapshot>)) -> Vec<Output> {
        self.remember(now);
        let out = self.cycle(now, observe);
        self.remember(now);
        out
    }

    fn cycle(&mut self, now: Timestamp, observe: impl FnOnce(Option<&Snapshot>)) -> Vec<Output> {
        let mut out = Vec::new();
        let on = local_date(now);
        let d = self.delivery();
        // Präventiv budget: time each resource spent reduced today. An order that ran out since the
        // last cycle counts until its end.
        if let Some(prev) = self.state.last_tick {
            for id in self.controls.as_ref().unwrap_or(&self.conns).keys() {
                let Some(order) = self.state.tracker.current(id).filter(|c| c.regime == Regime::Praeventiv) else { continue };
                if self.state.tracker.may_hold(id).is_none() {
                    continue;
                }
                let dt = now.min(order.valid_until).duration_since(prev).max(SignedDuration::ZERO);
                let e = self.state.budget.entry(id.clone()).or_insert((on, SignedDuration::ZERO));
                if e.0 != on {
                    *e = (on, SignedDuration::ZERO);
                }
                e.1 = e.1.saturating_add(dt);
            }
        }
        self.state.last_tick = Some(now);

        let tick = self.state.tracker.tick(now, d);
        // A rule set past its validity authorises nothing — not even a retry of an older command.
        if self.rules.valid_on(on) {
            out.extend(tick.resend.into_iter().map(Output::Command));
        }
        out.extend(tick.transitions.into_iter().map(Output::Transition));
        // An operator's hold lasts as long as the order it stands for.
        let tracker = &self.state.tracker;
        self.state.operator_held.retain(|c| tracker.current(c).is_some_and(|k| k.reason.cause == Cause::Operator));

        if !self.rules.valid_on(on) {
            if !self.state.inactive {
                out.push(Output::Alarm(Alarm::RuleSetInactive { rule_set: self.rules.name.clone() }));
                // No basis, no limit.
                let bound: Vec<_> =
                    self.targets().keys().filter_map(|c| self.state.tracker.current(c)).map(|c| (c.connection.clone(), c.reason.asset.clone())).collect();
                for (c, asset) in bound {
                    self.emit_release(&c, asset, Estimate { mean: 0.0, sd: 0.0, quality: Quality::Pseudo }, &mut out);
                }
                self.state.operator_held.clear();
                self.state.controllers.clear();
            }
            self.state.inactive = true;
            observe(None);
            return out;
        }
        self.state.inactive = false;

        let inputs = state::Inputs {
            topology: &self.topo,
            connections: &self.conns,
            meters: &self.state.meters,
            assets: &self.state.assets,
            busbar: &self.state.busbar,
            profiles: &self.state.profiles,
            limits: &self.state.held,
            rules: &self.rules,
        };
        let (snap, rejected) = state::estimate(&inputs, now);
        observe(Some(&snap));
        let mut refused_now = BTreeSet::new();
        for state::RejectedAsset { asset, source, at, reason } in rejected {
            // A refused value is dropped, so it is refused once, not on every cycle it stays fresh.
            self.state.assets.remove(&asset);
            if matches!(reason, Rejection::BadData { .. }) {
                let (n, without) = self.state.bad_data.entry(source.clone()).or_default();
                without.insert(asset.clone());
                if refused_now.insert(source.clone()) {
                    *n += 1;
                    if *n == 2 {
                        out.push(Output::Alarm(Alarm::Inconsistent { source: source.clone(), cycles: *n }));
                    }
                }
            }
            out.push(Output::Rejected { input: InputRef { source, at, target: ReadingTarget::Asset(asset) }, reason });
        }
        // A cycle without a new reading says nothing: only an accepted one ends the suspicion.
        let accepted = &self.state.assets;
        self.state.bad_data.retain(|source, (n, without)| {
            without.retain(|asset| !accepted.contains_key(asset));
            let suspect = !without.is_empty();
            if !suspect && *n >= 2 {
                out.push(Output::Alarm(Alarm::InconsistentCleared { source: source.clone() }));
            }
            suspect
        });

        self.check_kept(now, &mut out);
        self.watch_band(&snap, &mut out);

        let determination = self.rules.require_determined.then(|| snap.determination(&self.topo));
        if let Some(d) = determination {
            if !d.met() {
                if self.state.undetermined != Some(d.setup) {
                    out.push(Output::Alarm(Alarm::NotDeterminable { setup: d.setup, share: d.share, required: d.required }));
                }
                self.state.undetermined = Some(d.setup);
                self.view = CycleView { transformer: None, congestions: Vec::new(), reduced: self.reduced(), determination };
                return out;
            }
            if self.state.undetermined.take().is_some() {
                out.push(Output::Alarm(Alarm::Determinable { setup: d.setup, share: d.share }));
            }
        }

        let (plan, congestions) = self.control(&snap, now, &mut out);
        self.apply(&snap, &plan, now, &mut out);
        self.view =
            CycleView { transformer: Some(snap.flow(&self.topo, &self.conns, AssetRef::Transformer)), congestions, reduced: self.reduced(), determination };
        out
    }

    /// Tell the operator when a node leaves the voltage band, and when all are well inside again.
    /// Without a fresh busbar reading nothing is known: an open alarm stays open.
    fn watch_band(&mut self, snap: &Snapshot, out: &mut Vec<Output>) {
        /// Back inside by this much, p.u., before the alarm clears.
        const BACK: f64 = 0.01;
        let z = self.rules.confidence_z;
        let (topo, conns) = (&self.topo, &self.conns);
        let seen: Vec<(&NodeId, Phase, Estimate)> =
            topo.nodes().flat_map(|n| Phase::ALL.map(|p| (n, p))).filter_map(|(n, p)| snap.supply_voltage(topo, conns, n, p).map(|e| (n, p, e))).collect();
        for (side, sign) in [(BandSide::Low, -1.0), (BandSide::High, 1.0)] {
            // How far outside the band: positive is outside.
            let beyond = |e: &Estimate| sign * (e.mean - 1.0) - state::VOLTAGE_BAND;
            let Some((node, phase, e)) = seen.iter().max_by(|a, b| beyond(&a.2).total_cmp(&beyond(&b.2))) else { continue };
            // The node furthest out is not always the one most surely out.
            let sure = seen.iter().any(|(_, _, e)| beyond(e) - z * e.sd > 0.0);
            if sure && self.state.off_band.insert(side) {
                out.push(Output::Alarm(Alarm::VoltageBand {
                    side,
                    node: (*node).clone(),
                    phase: *phase,
                    estimate: *e,
                    busbar: snap.busbar.get(phase.index()).copied().flatten().map(PerUnit),
                }));
            } else if beyond(e) < -BACK && self.state.off_band.remove(&side) {
                out.push(Output::Alarm(Alarm::VoltageBandCleared { side }));
            }
        }
    }

    fn reduced(&self) -> usize {
        self.targets().keys().filter(|c| self.state.tracker.may_hold(c).is_some()).count()
    }

    fn inputs_for(&self, snap: &Snapshot, involved: impl Fn(&NodeId) -> bool) -> Vec<InputRef> {
        let mut v: Vec<InputRef> = snap
            .loads
            .iter()
            .filter(|(id, _)| self.conns.get(*id).is_some_and(|c| involved(&c.node)))
            .filter_map(|(id, l)| l.source.as_ref().map(|(s, at)| InputRef { source: s.clone(), at: *at, target: ReadingTarget::Connection(id.clone()) }))
            .collect();
        // An Ortsnetzstation measurement is an input only where it covers an involved connection.
        for (s, at, asset) in &snap.assets {
            let covers = self
                .topo
                .assets()
                .find(|a| self.topo.asset_id(*a) == asset)
                .is_some_and(|a| self.conns.values().any(|c| involved(&c.node) && self.topo.downstream(a, &c.node)));
            if covers {
                v.push(InputRef { source: s.clone(), at: *at, target: ReadingTarget::Asset(asset.clone()) });
            }
        }
        v
    }

    fn budget_left(&self, c: &ConnectionId, on: Date) -> bool {
        match self.rules.daily_budget {
            None => true,
            Some(b) => self.state.budget.get(c).is_none_or(|(d, used)| *d != on || *used < b),
        }
    }

    /// What a reduced resource would draw back if released.
    fn restore(&self, snap: &Snapshot, c: &ConnectionId) -> f64 {
        let reduced = self
            .children
            .get(c)
            .map_or_else(|| self.state.tracker.may_hold(c).is_some(), |targets| targets.iter().any(|t| self.state.tracker.may_hold(t).is_some()));
        match (snap.loads.get(c), reduced) {
            (Some(l), true) => (l.steuve_demand - l.steuve).0.max(0.0),
            _ => 0.0,
        }
    }

    /// The members of a controller: those whose reduction relieves it (`weight > 0`), and under
    /// [`Selection::Netzbereich`] every other SteuVE of the same Netzbereiche too — with weight
    /// zero, so they share the depth without being counted as relief.
    fn members(&self, snap: &Snapshot, on: Date, weight: impl Fn(&Connection) -> f64) -> Vec<Member> {
        let areas: BTreeSet<&str> = self.conns.values().filter(|c| weight(c) > 0.0).map(|c| c.area.as_str()).collect();
        self.targets()
            .values()
            .filter_map(|c| {
                let w = weight(c);
                let in_scope = w > 0.0 || (self.rules.selection == crate::rules::Selection::Netzbereich && areas.contains(c.area.as_str()));
                if in_scope { self.member(snap, c, w, on) } else { None }
            })
            .collect()
    }

    fn member(&self, snap: &Snapshot, c: &Connection, weight: f64, on: Date) -> Option<Member> {
        if weight < 0.0 || self.state.operator_held.contains(&c.id) || self.state.tracker.state(&c.id) == State::Failsafe || !self.budget_left(&c.id, on) {
            return None;
        }
        let floor = self.rules.floor(c, on)?.total;
        let parent = self.parents.get(&c.id).unwrap_or(&c.id);
        let load = snap.loads.get(parent)?;
        let installed = c.steuve_nominal(on, self.rules.grouping);
        // One meter for several targets: each accounts for its part of the installed power.
        let part = if parent == &c.id { 1.0 } else { installed.0 / self.conns.get(parent)?.steuve_nominal(on, self.rules.grouping).0.max(f64::MIN_POSITIVE) };
        // Präventiv: the depth tapers over the last half hour of the daily budget, so the end of
        // the budget is a step-down rather than a load step.
        let cap = match self.rules.daily_budget {
            None => 1.0,
            Some(b) => (b.saturating_sub(self.used(&c.id, on)).as_secs_f64() / 1800.0).clamp(0.0, 1.0),
        };
        let premises = load.steuve_demand.max(load.steuve).0;
        let demand = premises * part;
        let utopia = match self.curtailment.utopia {
            Utopia::Installed => installed.0,
            // Any one of them may be the one that draws.
            Utopia::Demand => premises.clamp(floor.0, installed.0.max(floor.0)),
        };
        // A resource that stayed silent or refused is asked like the others but relied on only
        // while its own meter shows that it keeps the limit. Its share falls to the others.
        let observed =
            load.source.is_some() && self.state.tracker.current(&c.id).is_some_and(|cur| load.steuve.0 <= cur.limit.0 + state::meter_sigma(cur.limit));
        let counted = !self.state.not_kept.contains(parent) && (self.state.tracker.answers(&c.id) || observed);
        Some(Member { id: c.id.clone(), weight, demand, utopia, floor: floor.0, relay: c.relay_only, base: 0.0, cap, counted })
    }

    /// One controller per congested asset (and one for voltage). Each holds a depth `α`: every
    /// SteuVE behind it may draw `floor + (1 − α) · (installed − floor)`. The same `α` for all of
    /// them is the non-discriminatory share of Ziff. 4.3; it is solved each cycle against the
    /// projected *unconstrained* flow, and it falls back stepwise. Where assets lie one behind the
    /// other, the one furthest out decides first and the next counts on its relief.
    fn control(&mut self, snap: &Snapshot, now: Timestamp, out: &mut Vec<Output>) -> (Plan, Vec<Congestion>) {
        const P99: f64 = 2.326;
        let on = local_date(now);
        let r = self.rules.clone();
        let z = r.confidence_z;

        let mut acc = Acc::default();
        let mut assets: Vec<AssetRef> = self.topo.assets().collect();
        assets.sort_by_key(|a| std::cmp::Reverse(self.topo.asset_depth(*a)));
        for a in assets {
            let e = snap.flow(&self.topo, &self.conns, a);
            let rating = self.topo.rating(a).0;
            let limit = r.trigger * rating;
            let determined = !r.require_determined || P99 * e.sd <= r.accuracy_current * rating;
            let congested = determined && e.mean - z * e.sd > limit;
            let id = self.topo.asset_id(a);
            if determined && -e.mean - z * e.sd > rating {
                if self.state.feed_in.insert(id.to_owned()) {
                    out.push(Output::Alarm(Alarm::FeedIn { asset: id.to_owned() }));
                }
            } else if determined && -e.mean < rating && self.state.feed_in.remove(id) {
                out.push(Output::Alarm(Alarm::FeedInCleared { asset: id.to_owned() }));
            }
            if !congested && !self.state.controllers.contains_key(&Some(a)) {
                continue;
            }
            let downstream = |c: &Connection| self.topo.downstream(a, &c.node);
            let restore: f64 = self.conns.values().filter(|c| downstream(c)).map(|c| self.restore(snap, &c.id)).sum();
            let weight = |c: &Connection| f64::from(u8::from(downstream(c)));
            let members = self.members(snap, on, weight);
            let inputs = self.inputs_for(snap, |n| self.topo.downstream(a, n));
            let spec = Spec {
                controller: Controller::Thermal(a),
                limit,
                estimate: e,
                unconstrained: e.mean + restore,
                target: limit * (1.0 - r.margin),
                determined,
                congested,
                delivered: self.delivered(snap, weight),
                hold: false,
                members,
                inputs,
            };
            self.run_controller(&mut acc, spec, now, out);
        }

        // Voltage: one controller, at the worst node — or where it was already acting.
        let v_trigger = self.rules.v_trigger();
        let (busbar, hold) = self.voltage_reference(snap, v_trigger);
        let voltage = |n: &NodeId| {
            let below_nominal = snap.voltage(&self.topo, &self.conns, n);
            busbar.map_or(below_nominal, |b| b.at(below_nominal))
        };
        let mut worst: Option<(NodeId, Estimate)> = self.state.voltage_node.clone().map(|n| {
            let e = voltage(&n);
            (n, e)
        });
        for n in self.topo.nodes() {
            let e = voltage(n);
            if worst.as_ref().is_none_or(|(_, w)| e.mean < w.mean) && e.mean + z * e.sd < v_trigger {
                worst = Some((n.clone(), e));
            }
        }
        self.state.voltage_node = None;
        if let Some((n, e)) = worst {
            let determined = !hold && (!r.require_determined || P99 * e.sd <= r.accuracy_voltage);
            let congested = determined && e.mean + z * e.sd < v_trigger;
            let sens = |c: &Connection| -self.topo.voltage_sensitivity(&n, &c.node);
            let restore: f64 = self.conns.values().map(|c| sens(c) * self.restore(snap, &c.id)).sum();
            let members = self.members(snap, on, |c| sens(c).max(0.0));
            let mut inputs = self.inputs_for(snap, |m| self.topo.voltage_sensitivity(&n, m) != 0.0);
            if busbar.is_some() {
                inputs.extend(self.state.busbar.values().map(|m| InputRef::from_reading(&m.source, m.at, &m.reading)));
            }
            let spec = Spec {
                controller: Controller::Voltage(n.clone(), busbar),
                limit: v_trigger,
                estimate: e,
                unconstrained: e.mean - restore,
                target: v_trigger + 0.005,
                determined,
                congested,
                delivered: self.delivered(snap, sens),
                hold,
                members,
                inputs,
            };
            if self.run_controller(&mut acc, spec, now, out) {
                self.state.voltage_node = Some(n);
            }
        }
        self.state.on_busbar = self.state.voltage_node.is_some() && (busbar.is_some() || hold);

        for a in self.state.shortfall.difference(&acc.short) {
            out.push(Output::Alarm(match a {
                ShortfallSite::Thermal(asset) => Alarm::ShortfallCleared { asset: asset.clone() },
                ShortfallSite::Voltage(node) => Alarm::VoltageShortfallCleared { node: node.clone() },
            }));
        }
        self.state.shortfall = acc.short;
        self.state.controllers = acc.next;
        (acc.plan, acc.congestions)
    }

    /// What voltages are reckoned from in this cycle, and whether the voltage controller holds:
    /// it acts on a measured busbar and that reading is missing. Its limits then stand as they
    /// are and run out at their end; after that the feeder's own drop decides.
    ///
    /// The measured busbar counts unless it lies at the trigger by itself: then the cause is the
    /// medium voltage or the tap, a feeder without any load would not help the customers, and
    /// only the drop the feeder adds justifies a limit (Ziff. 4.2: suitable and necessary).
    fn voltage_reference(&mut self, snap: &Snapshot, v_trigger: f64) -> (Option<BusbarVoltage>, bool) {
        /// Above the trigger by this much, p.u., before a busbar that lay at it counts again.
        const BACK: f64 = 0.01;
        if self.rules.voltage_reference == VoltageReference::Nominal {
            return (None, false);
        }
        let Some(b) = snap.lowest_busbar() else { return (None, self.state.on_busbar) };
        self.state.busbar_low = b.pu <= if self.state.busbar_low { v_trigger + BACK } else { v_trigger };
        ((!self.state.busbar_low).then_some(b), false)
    }

    /// Advance one controller; `true` if it stays active.
    fn run_controller(&self, acc: &mut Acc, mut s: Spec, now: Timestamp, out: &mut Vec<Output>) -> bool {
        let r = &self.rules;
        let (key, kind, asset, voltage_node, busbar) = match &s.controller {
            Controller::Thermal(a) => (Some(*a), CongestionKind::Thermal, self.topo.asset_id(*a), None, None),
            Controller::Voltage(node, busbar) => (None, CongestionKind::Voltage, "voltage", Some(node), *busbar),
        };
        let mut state = self.state.controllers.get(&key).copied().unwrap_or(Control { alpha: 0.0, stepped: now, delivered: 1.0 });
        // A depth nobody holds any more is history: after a gap in the data it starts from zero.
        if !s.members.iter().any(|m| self.state.tracker.may_hold(&m.id).is_some()) {
            state.alpha = 0.0;
        }
        let Control { alpha: prev, stepped: last_back, .. } = state;
        let delivered = s.delivered.unwrap_or(state.delivered);
        for m in &mut s.members {
            m.base = acc.plan.get(&m.id).map_or(0.0, |p| p.alpha);
        }
        if !s.congested && prev == 0.0 {
            return false;
        }
        let needed = match kind {
            CongestionKind::Thermal => s.unconstrained - s.target,
            CongestionKind::Voltage => s.target - s.unconstrained,
        };
        let (star, _) = solve(&s.members, needed, delivered);
        // A shortfall is about the hard limit — the rating, the voltage band — not the trigger:
        // the floors may fail to reach the target and still hold the asset.
        let hard = match kind {
            CongestionKind::Thermal => s.unconstrained - s.limit / r.trigger.max(f64::EPSILON),
            CongestionKind::Voltage => r.v_min.0 - s.unconstrained,
        };
        let (_, missing) = solve(&s.members, hard, delivered);
        // Stepping back aims below the target by the hysteresis, so it does not invite the next step down.
        let margin = match kind {
            CongestionKind::Thermal => r.hysteresis * s.limit,
            CongestionKind::Voltage => 0.01,
        };
        let (star_back, _) = solve(&s.members, needed + margin, delivered);
        // Nor is it taken back for an estimate that wavers around the target: until the asset is
        // congested, a deeper step needs as much of a reason.
        let (star_down, _) = if s.congested { (star, 0.0) } else { solve(&s.members, needed - margin, delivered) };
        let slot_over = now.duration_since(last_back) >= r.release_interval;
        // Deeper at once; back only stepwise, one slot at a time (Ziff. 4.3, FNN 2c);
        // hold while the state is not determined.
        let (mut alpha, mut stepped) = (prev, last_back);
        if !s.determined {
        } else if star_down >= prev {
            alpha = star;
        } else if slot_over && star_back < prev && !s.congested {
            alpha = star_back.max(prev * (1.0 - r.release_step));
            stepped = now;
        }
        // What the controllers further down bring by themselves.
        let already = relief(&s.members, 0.0) * delivered;
        let release_ok = match kind {
            CongestionKind::Thermal => s.unconstrained - already + r.confidence_z * s.estimate.sd < s.limit * (1.0 - r.hysteresis),
            CongestionKind::Voltage => s.unconstrained + already - r.confidence_z * s.estimate.sd > s.limit + 0.01,
        };
        if alpha < 0.03 {
            alpha = if release_ok || (prev == 0.0 && star == 0.0) { 0.0 } else { 0.03 };
        }
        if missing > 0.0 && alpha >= 1.0 {
            let site = voltage_node.map_or_else(|| ShortfallSite::Thermal(asset.to_owned()), |node| ShortfallSite::Voltage(node.clone()));
            if !self.state.shortfall.contains(&site) {
                out.push(Output::Alarm(match &site {
                    ShortfallSite::Thermal(id) => Alarm::Shortfall { asset: id.clone(), missing: Kw(missing).round_w() },
                    ShortfallSite::Voltage(node) => Alarm::VoltageShortfall { node: node.clone(), missing_pu: PerUnit(missing) },
                }));
            }
            acc.short.insert(site);
        }
        if alpha <= 0.0 {
            return false;
        }
        acc.next.insert(key, Control { alpha, stepped, delivered });
        let cause = if r.regime == Regime::Praeventiv { Cause::Plan } else { Cause::Relieve };
        let reason = Reason {
            cause,
            asset: asset.to_owned(),
            kind,
            voltage_node: voltage_node.cloned(),
            busbar,
            limit: s.limit,
            estimate: s.estimate,
            needed: match kind {
                CongestionKind::Thermal => Kw(needed.max(0.0)).round_w().0,
                CongestionKind::Voltage => needed.max(0.0),
            },
            inputs: s.inputs,
            rule_set: r.name.clone(),
            author: None,
            note: None,
            curtailment: (!self.curtailment.is_default()).then(|| self.curtailment.label()),
        };
        for m in &s.members {
            let a = alpha.min(m.cap);
            if s.hold && self.state.tracker.may_hold(&m.id).is_none() {
                continue;
            }
            if a > 0.0 && acc.plan.get(&m.id).is_none_or(|p| a > p.alpha) {
                acc.plan.insert(m.id.clone(), Planned { alpha: a, reason: reason.clone(), utopia: m.utopia, urgent: s.congested, hold: s.hold });
            }
        }
        acc.congestions.push(Congestion { asset: asset.to_owned(), kind, voltage_node: voltage_node.cloned(), limit: s.limit, estimate: s.estimate });
        true
    }

    fn apply(&mut self, snap: &Snapshot, plan: &Plan, now: Timestamp, out: &mut Vec<Output>) {
        let on = local_date(now);
        let controllable = self.targets().values().filter(|c| !c.steuve(on, self.rules.grouping).is_empty()).count();
        let mut cap = ((controllable as f64) * self.rules.max_switch_share).ceil().max(1.0) as usize;

        enum Change {
            Command(Box<(Connection, crate::rules::Limit, Reason)>),
            Release(ConnectionId, String),
        }
        // Priority: deeper first (grid safety), then restores, then releases.
        let mut changes: Vec<(u8, f64, Change)> = Vec::new();
        let mut renewals = Vec::new();
        for c in self.targets().values() {
            if self.state.operator_held.contains(&c.id) {
                continue;
            }
            let cur = self.state.tracker.current(&c.id).cloned();
            match (plan.get(&c.id), cur) {
                (Some(Planned { hold: true, .. }), _) => {}
                (Some(Planned { alpha, reason, utopia, urgent, .. }), cur) => {
                    let Some(floor) = self.rules.floor(c, on) else { continue };
                    if c.relay_only && *alpha < 0.5 {
                        if let Some(cur) = cur {
                            changes.push((2, 0.0, Change::Release(c.id.clone(), cur.reason.asset)));
                        }
                        continue;
                    }
                    let installed = c.steuve_nominal(on, self.rules.grouping);
                    let requested = floor.total + (Kw(*utopia) - floor.total) * (1.0 - alpha);
                    let Some(lim) = self.rules.limit(c, requested, on) else { continue };
                    match cur {
                        None if self.state.tracker.held_back(&c.id, now) => {}
                        None => changes.push((0, installed.0 - lim.value().0, Change::Command(Box::new((c.clone(), lim, reason.clone()))))),
                        Some(cur) => {
                            // The limit in force stands while a refusal holds back the order that would replace it.
                            if self.state.tracker.held_back(&c.id, now) {
                                continue;
                            }
                            let delta = lim.value().0 - cur.limit.0;
                            // Small changes wait — unless the asset is congested and this is what is missing.
                            if delta.abs() > tolerance(cur.limit).0 || (*urgent && delta <= -0.05) {
                                let mut reason = reason.clone();
                                let prio = if delta < 0.0 {
                                    0
                                } else {
                                    reason.cause = Cause::Restore;
                                    1
                                };
                                changes.push((prio, -delta, Change::Command(Box::new((c.clone(), lim, reason)))));
                            } else if self.state.tracker.state(&c.id) == State::Unknown
                                || (cur.valid_until.duration_since(now) < self.rules.command_duration / 4
                                    && self.valid_until(c, now).duration_since(cur.valid_until) > SignedDuration::from_mins(1))
                            {
                                // An order nobody answered is decided afresh: it may never have arrived.
                                let reason = Reason { cause: Cause::Renew, ..reason.clone() };
                                // A renewal goes through the floor computation like any other command.
                                if let Some(lim) = self.rules.limit(c, cur.limit, on) {
                                    renewals.push((c.clone(), lim.value(), lim.floor(), lim.raised(), reason));
                                }
                            }
                        }
                    }
                }
                // A präventiv budget that has run out is a legal limit: its release goes first and is never deferred.
                (None, Some(cur)) if !self.budget_left(&c.id, on) => changes.push((0, f64::INFINITY, Change::Release(c.id.clone(), cur.reason.asset))),
                (None, Some(cur)) => changes.push((2, 0.0, Change::Release(c.id.clone(), cur.reason.asset))),
                (None, None) => {}
            }
        }
        changes.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.total_cmp(&a.1)));
        let mut deferred = 0;
        for (_, prio, ch) in changes {
            let forced = prio.is_infinite();
            if cap == 0 && !forced {
                deferred += 1;
                continue;
            }
            cap = cap.saturating_sub(1);
            match ch {
                Change::Command(b) => {
                    let (c, lim, reason) = *b;
                    let cmd = self.command(c, lim.value(), lim.floor(), lim.raised(), reason, now);
                    self.emit(cmd, now, out);
                }
                Change::Release(id, asset) => {
                    let e = snap.loads.get(self.parents.get(&id).unwrap_or(&id)).map_or(Estimate { mean: 0.0, sd: 0.0, quality: Quality::Pseudo }, |l| l.total);
                    self.emit_release(&id, asset, e, out);
                }
            }
        }
        for (c, limit, floor, at_floor, reason) in renewals {
            let cmd = self.command(c, limit, floor, at_floor, reason, now);
            self.emit(cmd, now, out);
        }
        if deferred > 0 {
            out.push(Output::Alarm(Alarm::Deferred { count: deferred }));
        }
    }
}

/// The point at which this cycle's thermal or voltage estimate was calculated.
enum Controller {
    Thermal(AssetRef),
    Voltage(NodeId, Option<BusbarVoltage>),
}

/// An open shortfall is tied to a physical location for its entire lifetime.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) enum ShortfallSite {
    Thermal(String),
    Voltage(NodeId),
}

/// What a cycle asks of each target.
type Plan = BTreeMap<ConnectionId, Planned>;

struct Planned {
    /// The depth α.
    alpha: f64,
    reason: Reason,
    /// The utopia the depth applies to.
    utopia: f64,
    /// The asset is congested now.
    urgent: bool,
    /// The order in force stands as it is: no change, no renewal.
    hold: bool,
}

/// What a controller carries from one cycle to the next.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
struct Control {
    /// Its depth α.
    alpha: f64,
    /// The last step back.
    stepped: Timestamp,
    /// The share of the ordered reduction that shows in the grid.
    delivered: f64,
}

/// How far a meter may read above a limit that is kept, and by how much a limit moves before it is
/// worth a new order.
fn tolerance(limit: Kw) -> Kw {
    Kw(0.5).max(limit * 0.05)
}

/// What one cycle's controllers decided.
#[derive(Default)]
struct Acc {
    plan: Plan,
    congestions: Vec<Congestion>,
    short: BTreeSet<ShortfallSite>,
    next: BTreeMap<Option<AssetRef>, Control>,
}

/// One controller's inputs this cycle.
struct Spec {
    /// Its measurement is missing: what it ordered stands, and nothing new is decided.
    hold: bool,
    controller: Controller,
    limit: f64,
    estimate: Estimate,
    unconstrained: f64,
    target: f64,
    determined: bool,
    congested: bool,
    /// The share of the ordered reduction that shows, where it can be seen.
    delivered: Option<f64>,
    members: Vec<Member>,
    inputs: Vec<InputRef>,
}

/// A SteuVE connection behind a controller.
struct Member {
    id: ConnectionId,
    /// Relief per kW (1 for thermal; p.u. per kW for voltage).
    weight: f64,
    /// Unconstrained SteuVE demand.
    demand: f64,
    /// The curtailment rule's upper reference point (installed power or demand), at least the floor.
    utopia: f64,
    floor: f64,
    relay: bool,
    /// The depth a controller further down already asks of it.
    base: f64,
    /// The deepest `α` this member may take (below 1 only for a präventiv budget running out).
    cap: f64,
    /// Whether its relief may be relied on.
    counted: bool,
}

impl Member {
    fn allowed(&self, alpha: f64) -> f64 {
        let alpha = alpha.max(self.base).min(self.cap);
        if self.relay { if alpha >= 0.5 { self.floor } else { f64::INFINITY } } else { self.floor + (1.0 - alpha) * (self.utopia - self.floor).max(0.0) }
    }
}

/// What the members that count draw less at depth `alpha`, weighted.
fn relief(members: &[Member], alpha: f64) -> f64 {
    members.iter().filter(|m| m.counted).map(|m| m.weight * (m.demand - m.allowed(alpha)).max(0.0)).sum()
}

/// The smallest `α` whose relief covers `needed`, and what is missing at `α = 1`, when `delivered`
/// is the share of a reduction that arrives.
fn solve(members: &[Member], needed: f64, delivered: f64) -> (f64, f64) {
    if needed <= 0.0 {
        return (0.0, 0.0);
    }
    let relief = |alpha: f64| relief(members, alpha) * delivered;
    let full = relief(1.0);
    if full < needed {
        return (1.0, needed - full);
    }
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..40 {
        let mid = 0.5 * (lo + hi);
        if relief(mid) >= needed { hi = mid } else { lo = mid }
    }
    (hi, 0.0)
}
