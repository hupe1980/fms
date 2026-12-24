//! Netzzustandsermittlung: measurements and profiles in, a grid state with its uncertainty out.
//!
//! Every connection's load starts as a Gaussian from its profile. Each fresh measurement — a
//! smart meter gateway's TAF 10 value, the transformer or an LV feeder measured at the
//! Ortsnetzstation — is a linear observation of those loads, and is folded in by the exact
//! Gaussian update (a Kalman step, which is weighted least squares). Every flow and voltage is
//! linear in the loads, so its mean and standard deviation follow exactly from the posterior.
//!
//! An Ortsnetzstation measurement whose normalised innovation against everything else exceeds
//! [`BAD_DATA_SIGMA`] is refused as bad data before it is used: one lying sensor cannot cause a
//! reduction. Smart-meter values are checked for plausibility against the connection's fuse.
//!
//! The voltages that decide a limit count from a busbar at nominal ([`Snapshot::voltage`]). Where
//! the station also reports its busbar per phase, [`Snapshot::supply_voltage`] gives what the
//! customer gets. That one raises an alarm and never causes a limit.

use crate::grid::{AssetRef, Topology};
use crate::model::{Connection, ConnectionId, NodeId};
use crate::phases::Phase;
use crate::rules::RuleSet;
use crate::units::Kw;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A transformer measurement further than this many standard deviations from the rest is refused.
pub const BAD_DATA_SIGMA: f64 = 5.0;

/// The voltage band customers are owed, as a share of nominal: ±10 % (DIN EN 50160; VDE FNN
/// Hinweis 2e §4.1 names 230 V ±10 % at any node and on every phase).
pub const VOLTAGE_BAND: f64 = 0.10;

/// Standard deviation of a busbar voltage reading, p.u.: a class 0.5 meter.
const BUSBAR_SIGMA: f64 = 0.005;

/// What a meter reported.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Reading {
    /// A connection's net consumption from its smart meter gateway.
    Connection {
        /// The connection.
        connection: ConnectionId,
        /// Net active power (feed-in negative).
        total: Kw,
        /// The SteuVE share, where the gateway meters it separately.
        #[serde(default)]
        steuve: Option<Kw>,
    },
    /// An asset measured at the Ortsnetzstation: the transformer, or an LV feeder's first section.
    Asset {
        /// The asset id in the topology (`T1`, `L1-01`).
        asset: String,
        /// Active power through it, towards the loads.
        total: Kw,
    },
    /// One phase of the low-voltage busbar, measured at the Ortsnetzstation.
    Busbar {
        /// The phase.
        phase: Phase,
        /// Phase to neutral, V.
        volts: f64,
    },
}

/// One measurement.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Measurement {
    /// The meter or RTU it came from — recorded in every reason that uses it.
    pub source: String,
    /// When it was measured.
    pub at: Timestamp,
    /// The value.
    pub reading: Reading,
}

/// A forecast for one connection: its expected unconstrained demand and the spread.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    /// The connection.
    pub connection: ConnectionId,
    /// Expected net consumption.
    pub total: Kw,
    /// Standard deviation of that expectation: what this connection alone may be off by.
    pub sigma: Kw,
    /// What every connection of the feeder is off by together, signed, at one standard deviation:
    /// a quarter of the expected feed-in, for example, because clouds and a voltage dip meet every
    /// inverter at once. Zero, the default, treats all errors as independent.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub shared: Kw,
    /// Expected SteuVE consumption, unconstrained.
    pub steuve: Kw,
}

fn is_zero(kw: &Kw) -> bool {
    *kw == Kw::ZERO
}

/// How an estimate was determined.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Quality {
    /// From profiles alone — planning data.
    Pseudo,
    /// Profiles conditioned on a measurement upstream.
    Reconciled,
    /// Every input measured.
    Measured,
}

/// A value with its uncertainty.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Estimate {
    /// Mean.
    pub mean: f64,
    /// Standard deviation.
    pub sd: f64,
    /// How it was determined.
    pub quality: Quality,
}

/// Why a measurement was not used.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Rejection {
    /// The connection is not in the master data.
    UnknownConnection,
    /// The asset is not in the topology.
    UnknownAsset,
    /// Outside what the connection's fuse allows.
    Implausible,
    /// A SteuVE share larger than the total or negative.
    InconsistentShare,
    /// Time stamp in the future.
    FromTheFuture,
    /// Contradicts the rest of the grid state by more than the bad-data bound.
    BadData {
        /// Normalised residual.
        sigma: f64,
    },
}

impl std::fmt::Display for Rejection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownConnection => f.write_str("Unknown electrical connection."),
            Self::UnknownAsset => f.write_str("Unknown grid asset."),
            Self::Implausible => f.write_str("The value is outside the accepted range."),
            Self::InconsistentShare => f.write_str("The controlled load is inconsistent with the total power."),
            Self::FromTheFuture => f.write_str("Measurement time is after receipt."),
            Self::BadData { sigma } => write!(f, "The asset reading differs from the grid estimate by {} standard deviations.", sigma.abs()),
        }
    }
}

/// One connection's load in the snapshot.
#[derive(Debug, Clone, PartialEq)]
pub struct Load {
    /// Net consumption.
    pub total: Estimate,
    /// Current SteuVE consumption (point estimate).
    pub steuve: Kw,
    /// Expected unconstrained SteuVE consumption (from the profile).
    pub steuve_demand: Kw,
    /// The smart-meter measurement used, if any.
    pub source: Option<(String, Timestamp)>,
}

/// The grid state at one instant: the posterior over all connection loads.
#[derive(Debug, Clone)]
pub struct Snapshot {
    /// When it was computed.
    pub at: Timestamp,
    /// Per connection.
    pub loads: BTreeMap<ConnectionId, Load>,
    /// Asset measurements used: source, time, asset.
    pub assets: Vec<(String, Timestamp, String)>,
    /// The station's busbar, p.u. of nominal per phase; `None` where no fresh reading arrived.
    pub busbar: [Option<f64>; 3],
    ids: Vec<ConnectionId>,
    mean: Vec<f64>,
    /// Row-major covariance, `n × n`.
    cov: Vec<f64>,
    /// Connections covered by a used asset measurement.
    covered: Vec<bool>,
    /// Per line: the I²R losses of that line and every line beyond it, at the mean flows (kW).
    losses_below: Vec<f64>,
}

/// Accuracy of a smart meter or RTU value: 1 % plus 50 W.
#[must_use]
pub fn meter_sigma(value: Kw) -> f64 {
    0.01 * value.0.abs() + 0.05
}

impl Snapshot {
    fn weights(&self, w: impl Fn(&ConnectionId) -> f64) -> Vec<f64> {
        self.ids.iter().map(w).collect()
    }

    fn mean_var(&self, w: &[f64]) -> (f64, f64) {
        let n = self.ids.len();
        let mut mean = 0.0;
        let mut var = 0.0;
        for (i, wi) in w.iter().enumerate() {
            if *wi == 0.0 {
                continue;
            }
            mean += wi * self.mean.get(i).copied().unwrap_or(0.0);
            let row = self.cov.get(i * n..(i + 1) * n).unwrap_or(&[]);
            var += wi * row.iter().zip(w).map(|(c, wj)| c * wj).sum::<f64>();
        }
        (mean, var.max(0.0))
    }

    /// Mean and standard deviation of `Σ w(c)·P(c)` over the connections.
    #[must_use]
    pub fn functional(&self, w: impl Fn(&ConnectionId) -> f64) -> (f64, f64) {
        let (m, v) = self.mean_var(&self.weights(w));
        (m, v.sqrt())
    }

    /// The flow through a thermal asset.
    #[must_use]
    pub fn flow(&self, topo: &Topology, conns: &BTreeMap<ConnectionId, Connection>, a: AssetRef) -> Estimate {
        let involved = |id: &ConnectionId| conns.get(id).is_some_and(|c| topo.downstream(a, &c.node));
        let weights = self.weights(|id| f64::from(involved(id)));
        let (mean, var) = self.mean_var(&weights);
        let losses = match a {
            AssetRef::Transformer => topo.transformer_losses(&self.losses_below),
            AssetRef::Line(i) => self.losses_below.get(i).copied().unwrap_or(0.0),
        };
        Estimate { mean: mean + losses, sd: var.sqrt(), quality: self.quality_of(&weights) }
    }

    /// The voltage at a node with the busbar at nominal: how far the feeder itself lowers it.
    /// Decisions rest on this one.
    #[must_use]
    pub fn voltage(&self, topo: &Topology, conns: &BTreeMap<ConnectionId, Connection>, node: &NodeId) -> Estimate {
        let s = |id: &ConnectionId| conns.get(id).map_or(0.0, |c| topo.voltage_sensitivity(node, &c.node));
        let weights = self.weights(s);
        let (dv, var) = self.mean_var(&weights);
        // The loss flow along the path drops voltage too.
        let dv_loss = topo.loss_voltage_drop(node, &self.losses_below);
        Estimate { mean: 1.0 + dv - dv_loss, sd: var.sqrt(), quality: self.quality_of(&weights) }
    }

    /// What the customers at a node get on one phase: the measured busbar less the feeder's drop,
    /// which the balanced model takes to be the same on every phase. `None` without a fresh
    /// reading of that phase. For the operator; no limit rests on it.
    #[must_use]
    pub fn supply_voltage(&self, topo: &Topology, conns: &BTreeMap<ConnectionId, Connection>, node: &NodeId, phase: Phase) -> Option<Estimate> {
        let bus = self.busbar.get(phase.index()).copied().flatten()?;
        let e = self.voltage(topo, conns, node);
        Some(Estimate { mean: bus + e.mean - 1.0, sd: e.sd.hypot(BUSBAR_SIGMA), quality: e.quality })
    }

    fn quality_of(&self, weights: &[f64]) -> Quality {
        let mut q = Quality::Measured;
        for (i, (id, weight)) in self.ids.iter().zip(weights).enumerate() {
            if *weight == 0.0 || self.loads.get(id).is_some_and(|l| l.source.is_some()) {
                continue;
            }
            q = q.min(if self.covered.get(i).copied().unwrap_or(false) { Quality::Reconciled } else { Quality::Pseudo });
        }
        q
    }

    /// Fold in one linear observation `y = w·P + ε`, `ε ~ N(0, r)`. Returns `Err` with the
    /// normalised innovation if it fails the bad-data test.
    fn observe(&mut self, w: &[f64], y: f64, r: f64) -> Result<(), f64> {
        let n = self.ids.len();
        let (pred, var) = self.mean_var(w);
        let s = var + r;
        let innovation = y - pred;
        let z = innovation / s.sqrt();
        if z.abs() > BAD_DATA_SIGMA {
            return Err(z);
        }
        // k = Σw / s;  μ += k·innovation;  Σ −= k (Σw)ᵀ
        let sw: Vec<f64> = (0..n).map(|i| self.cov.get(i * n..(i + 1) * n).unwrap_or(&[]).iter().zip(w).map(|(c, wj)| c * wj).sum()).collect();
        for (i, swi) in sw.iter().enumerate() {
            if let Some(m) = self.mean.get_mut(i) {
                *m += swi / s * innovation;
            }
            for (j, swj) in sw.iter().enumerate() {
                if let Some(c) = self.cov.get_mut(i * n + j) {
                    *c -= swi * swj / s;
                }
            }
        }
        Ok(())
    }
}

/// Check one measurement against the master data.
///
/// # Errors
/// The [`Rejection`] reason.
pub fn plausible(m: &Measurement, conns: &BTreeMap<ConnectionId, Connection>, now: Timestamp) -> Result<(), Rejection> {
    if m.at > now {
        return Err(Rejection::FromTheFuture);
    }
    match &m.reading {
        Reading::Connection { connection, total, steuve } => {
            let c = conns.get(connection).ok_or(Rejection::UnknownConnection)?;
            if !total.0.is_finite() || total.0.abs() > c.fuse.0 * 1.1 {
                return Err(Rejection::Implausible);
            }
            if let Some(s) = steuve
                && (!s.0.is_finite() || s.0 < -0.05 || s.0 > total.0.max(0.0) + 0.05 + meter_sigma(*total) * 3.0)
            {
                return Err(Rejection::InconsistentShare);
            }
            Ok(())
        }
        Reading::Asset { total, .. } => {
            if total.0.is_finite() {
                Ok(())
            } else {
                Err(Rejection::Implausible)
            }
        }
        // A dead phase is a fault for the protection, not a voltage to subtract a drop from.
        Reading::Busbar { volts, .. } => {
            if volts.is_finite() && *volts > 0.0 {
                Ok(())
            } else {
                Err(Rejection::Implausible)
            }
        }
    }
}

/// Inputs to one estimation.
pub struct Inputs<'a> {
    /// The topology.
    pub topology: &'a Topology,
    /// Master data.
    pub connections: &'a BTreeMap<ConnectionId, Connection>,
    /// Latest plausible measurement per connection.
    pub meters: &'a BTreeMap<ConnectionId, Measurement>,
    /// Latest plausible measurement per asset.
    pub assets: &'a BTreeMap<String, Measurement>,
    /// Latest plausible busbar reading per phase.
    pub busbar: &'a BTreeMap<Phase, Measurement>,
    /// Current profiles.
    pub profiles: &'a BTreeMap<ConnectionId, Profile>,
    /// Parameters.
    pub rules: &'a RuleSet,
}

/// An asset observation excluded from the posterior. One source can report several assets.
#[derive(Debug)]
pub struct RejectedAsset {
    /// Grid asset whose retained sample was rejected.
    pub asset: String,
    /// Metering source for the evidence record.
    pub source: String,
    /// Measurement time of the rejected asset sample.
    pub at: Timestamp,
    /// Why the observation was excluded.
    pub reason: Rejection,
}

/// Estimate the state at `now`. Returns the snapshot and the observations excluded from it.
#[must_use]
pub fn estimate(i: &Inputs<'_>, now: Timestamp) -> (Snapshot, Vec<RejectedAsset>) {
    let fresh = |m: &&Measurement| now.duration_since(m.at) <= i.rules.max_data_age;
    let on = crate::time::local_date(now);
    let ids: Vec<ConnectionId> = i.connections.keys().cloned().collect();
    let n = ids.len();
    let mut snap = Snapshot {
        at: now,
        loads: BTreeMap::new(),
        assets: Vec::new(),
        busbar: [None; 3],
        ids: ids.clone(),
        mean: vec![0.0; n],
        cov: vec![0.0; n * n],
        covered: vec![false; n],
        losses_below: Vec::new(),
    };
    let mut rejected = Vec::new();

    // Prior: the profiles. Without one, nothing is known but the fuse — an uninformative prior,
    // so a meter value is taken as it is rather than pulled towards zero.
    for (k, id) in ids.iter().enumerate() {
        let fuse = i.connections.get(id).map_or(50.0, |c| c.fuse.0);
        let (mean, sd) = i.profiles.get(id).map_or((0.0, fuse), |p| (p.total.0, p.sigma.0.max(0.05)));
        if let Some(m) = snap.mean.get_mut(k) {
            *m = mean;
        }
        if let Some(c) = snap.cov.get_mut(k * n + k) {
            *c = sd * sd;
        }
    }
    let prior = snap.mean.clone();

    // Smart meters first, then the Ortsnetzstation — so the bad-data test on an asset
    // measurement is made against everything else that is known.
    let mut metered = vec![None; n];
    for (k, id) in ids.iter().enumerate() {
        let Some(m) = i.meters.get(id).filter(fresh) else { continue };
        let Reading::Connection { total, .. } = &m.reading else { continue };
        // Before the first asset observation the covariance is diagonal. A direct meter
        // conditions just its own connection, with exactly the same scalar Kalman update.
        if let (Some(mean), Some(var), Some(source)) = (snap.mean.get_mut(k), snap.cov.get_mut(k * n + k), metered.get_mut(k)) {
            let s = *var + meter_sigma(*total).powi(2);
            *mean += *var / s * (total.0 - *mean);
            *var -= *var * *var / s;
            *source = Some(m);
        }
    }
    // What the unmetered connections are off by together. A metered one is known, so its reading
    // tells nothing of its neighbours: one lying meter cannot move the rest of the feeder.
    let shared: Vec<f64> = ids.iter().zip(&metered).map(|(id, m)| if m.is_some() { 0.0 } else { i.profiles.get(id).map_or(0.0, |p| p.shared.0) }).collect();
    for (k, a) in shared.iter().enumerate().filter(|(_, a)| **a != 0.0) {
        for (j, b) in shared.iter().enumerate() {
            if let Some(c) = snap.cov.get_mut(k * n + j) {
                *c += a * b;
            }
        }
    }
    // A measurement at the sending end of an asset includes the losses beyond it; the loads are
    // what is left once those losses — predicted from the state so far — are taken off.
    let pre_losses = losses(i.topology, i.connections, &snap);
    for m in i.assets.values().filter(fresh) {
        let Reading::Asset { asset, total } = &m.reading else { continue };
        let Some(a) = i.topology.assets().find(|a| i.topology.asset_id(*a) == asset) else {
            rejected.push(RejectedAsset { asset: asset.clone(), source: m.source.clone(), at: m.at, reason: Rejection::UnknownAsset });
            continue;
        };
        let w: Vec<f64> = ids.iter().map(|id| f64::from(u8::from(i.connections.get(id).is_some_and(|c| i.topology.downstream(a, &c.node))))).collect();
        let loss = match a {
            AssetRef::Transformer => i.topology.transformer_losses(&pre_losses),
            AssetRef::Line(k) => pre_losses.get(k).copied().unwrap_or(0.0),
        };
        match snap.observe(&w, total.0 - loss, meter_sigma(*total).powi(2)) {
            Ok(()) => {
                for (k, wk) in w.iter().enumerate() {
                    if *wk > 0.0
                        && let Some(c) = snap.covered.get_mut(k)
                    {
                        *c = true;
                    }
                }
                snap.assets.push((m.source.clone(), m.at, asset.clone()));
            }
            Err(z) => rejected.push(RejectedAsset {
                asset: asset.clone(),
                source: m.source.clone(),
                at: m.at,
                reason: Rejection::BadData { sigma: (z * 10.0).round() / 10.0 },
            }),
        }
    }

    for m in i.busbar.values().filter(fresh) {
        let Reading::Busbar { phase, volts } = &m.reading else { continue };
        *phase.slot(&mut snap.busbar) = Some(volts / nominal_volts(i.topology));
    }

    for (k, id) in ids.iter().enumerate() {
        let Some(c) = i.connections.get(id) else { continue };
        let profile = i.profiles.get(id);
        let nominal = c.steuve_nominal(on);
        let demand = profile.map_or(Kw::ZERO, |p| p.steuve.min(nominal));
        let mean = snap.mean.get(k).copied().unwrap_or(0.0);
        let sd = snap.cov.get(k * n + k).copied().unwrap_or(0.0).max(0.0).sqrt();
        let load = match metered.get(k).copied().flatten() {
            Some(m) => {
                let (total, steuve) = match &m.reading {
                    Reading::Connection { total, steuve, .. } => (*total, *steuve),
                    Reading::Asset { total, .. } => (*total, None),
                    Reading::Busbar { .. } => (Kw::ZERO, None),
                };
                // Without a separately metered share, the SteuVE are assumed to draw what the
                // profile expects of them (or their nominal power without a profile), capped by the total.
                let cap = if profile.is_some() { demand } else { nominal };
                let s = steuve.unwrap_or_else(|| total.max(Kw::ZERO).min(cap));
                Load {
                    total: Estimate { mean, sd, quality: Quality::Measured },
                    steuve: s,
                    steuve_demand: demand.max(s),
                    source: Some((m.source.clone(), m.at)),
                }
            }
            None => {
                let before = prior.get(k).copied().unwrap_or(0.0);
                let share = if before > 0.0 { (demand.0 / before).clamp(0.0, 1.0) } else { 0.0 };
                // The SteuVE share moves in proportion with the connection, within [0, nominal].
                let s = Kw(demand.0 + (mean - before) * share).max(Kw::ZERO).min(nominal);
                let quality = if snap.covered.get(k).copied().unwrap_or(false) { Quality::Reconciled } else { Quality::Pseudo };
                Load { total: Estimate { mean, sd, quality }, steuve: s, steuve_demand: demand.max(s), source: None }
            }
        };
        snap.loads.insert(id.clone(), load);
    }
    snap.losses_below = losses(i.topology, i.connections, &snap);
    (snap, rejected)
}

/// Nominal voltage phase to neutral, V: 230 V in a 400 V grid, as the band is defined, not 400/√3.
#[must_use]
pub fn nominal_volts(topo: &Topology) -> f64 {
    topo.spec().v_nom_kv * 230.0 / 0.4
}

/// The second-order loss correction at the posterior mean flows.
fn losses(topo: &Topology, conns: &BTreeMap<ConnectionId, Connection>, snap: &Snapshot) -> Vec<f64> {
    let spec = topo.spec();
    let mean = |weight: &dyn Fn(&Connection) -> f64| -> f64 { conns.values().zip(&snap.mean).map(|(c, value)| weight(c) * value).sum() };
    let loads: Vec<f64> = (0..spec.lines.len()).map(|i| mean(&|c| f64::from(topo.downstream(AssetRef::Line(i), &c.node)))).collect();
    let vm: Vec<f64> = spec.lines.iter().map(|l| 1.0 + mean(&|c| topo.voltage_sensitivity(&l.to, &c.node))).collect();
    topo.losses_below(&loads, &vm)
}

/// A limit the estimate says is violated, with the confidence the rule set demands.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Congestion {
    /// The asset.
    pub asset: String,
    /// Thermal or voltage.
    pub kind: CongestionKind,
    /// Topology node selected by the voltage controller, when recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voltage_node: Option<crate::model::NodeId>,
    /// The limit (kW, or p.u. for voltage).
    pub limit: f64,
    /// The estimate that violates it.
    pub estimate: Estimate,
}

/// What kind of limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CongestionKind {
    /// Loading above rating.
    Thermal,
    /// Voltage below the band.
    Voltage,
}

/// What the Ortsnetzstation measures (VDE FNN Hinweis 2e, Table 1).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MeteringSetup {
    /// Every LV feeder outgoing from the busbar.
    Feeders,
    /// The transformer total.
    Transformer,
    /// Nothing.
    #[default]
    None,
}

/// FNN Hinweis 2e, Table 1, radial grids: the share of connections whose gateways must deliver
/// TAF 10 values for the grid state to count as determined.
#[must_use]
pub fn required_metering_share(setup: MeteringSetup) -> f64 {
    match setup {
        MeteringSetup::Feeders => 0.15,
        MeteringSetup::Transformer => 0.30,
        MeteringSetup::None => 0.70,
    }
}

/// FNN Hinweis 2e, Table 1, applied to one cycle: which station measurement arrived, and the share
/// of connections whose gateway value arrived fresh.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Determination {
    /// The station measurement present: every outgoing feeder, the transformer, or none.
    pub setup: MeteringSetup,
    /// Connections with a fresh, accepted meter value, as a share of all connections (three decimals).
    pub share: f64,
    /// The share Table 1 requires for `setup` in a radial grid.
    pub required: f64,
}

impl Determination {
    /// Whether the grid state counts as determined.
    #[must_use]
    pub fn met(&self) -> bool {
        self.share >= self.required
    }
}

impl Snapshot {
    /// The measurement configuration this snapshot rests on, against FNN Table 1 (radial). The
    /// outgoing feeders count only when every line leaving the busbar was measured; otherwise
    /// the transformer counts when it was. Refused measurements are not in the snapshot.
    #[must_use]
    pub fn determination(&self, topo: &Topology) -> Determination {
        let measured = |id: &str| self.assets.iter().any(|(_, _, asset)| asset == id);
        let spec = topo.spec();
        let mut outgoing = spec.lines.iter().filter(|l| l.from == spec.transformer.node).peekable();
        let feeders = outgoing.peek().is_some() && outgoing.all(|l| measured(&l.id));
        let setup = if feeders {
            MeteringSetup::Feeders
        } else if measured(&spec.transformer.id) {
            MeteringSetup::Transformer
        } else {
            MeteringSetup::None
        };
        let fresh = self.loads.values().filter(|l| l.source.is_some()).count();
        let share = if self.loads.is_empty() { 0.0 } else { (fresh as f64 / self.loads.len() as f64 * 1000.0).floor() / 1000.0 };
        Determination { setup, share, required: required_metering_share(setup) }
    }
}
