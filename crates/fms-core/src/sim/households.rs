//! Measured households on the synthetic feeder: a truth that does not flatter the estimator.
//!
//! The reference days draw their loads from the same shapes the estimator's profiles come from.
//! Here every load is a household somebody measured, per phase, that no profile has seen, and the
//! busbar moves as the station's own meter recorded it. The estimator reads what it would in the
//! field: a share of the households through their gateways, the station's balanced power, generic
//! profiles for the rest, and its busbar either not at all or per phase.

use super::{Feeder, PhaseError, PhaseLoad, PhaseTruth, Prng, WINTER, base_kw, heat_share, nominal_of};
use crate::grid::{AssetRef, Topology};
use crate::model::{Connection, ConnectionId, DeviceKind};
use crate::phases::{self, Phase};
use crate::rules::RuleSet;
use crate::sim::{U_PHASE_V, Wiring};
use crate::state::{Inputs, Measurement, MeteringSetup, Profile, Reading, estimate};
use crate::time::berlin;
use crate::units::Kw;
use jiff::{SignedDuration, Timestamp};
use serde::Serialize;
use std::collections::BTreeMap;

/// Measured loads: one step per row, on one time grid.
#[derive(Debug, Clone, PartialEq)]
pub struct Measured {
    /// The first step.
    pub start: Timestamp,
    /// Minutes per step.
    pub step_min: i64,
    /// The station's phase-to-neutral voltages, V.
    pub station_v: Vec<[f64; 3]>,
    /// Per house its name and the kW each phase draws, per step.
    pub houses: Vec<(String, Vec<[f64; 3]>)>,
}

/// Voltage errors in volts phase to neutral, as field studies report them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct VoltError {
    /// Mean absolute error.
    pub mae_v: f64,
    /// Root mean square error.
    pub rmse_v: f64,
    /// 99th percentile of the absolute error.
    pub p99_v: f64,
    /// Largest absolute error.
    pub max_v: f64,
}

impl VoltError {
    fn of(mut errors: Vec<f64>) -> VoltError {
        errors.sort_by(f64::total_cmp);
        let n = errors.len().max(1) as f64;
        let round = |x: f64| (x * 1000.0).round() / 1000.0;
        VoltError {
            mae_v: round(errors.iter().sum::<f64>() / n),
            rmse_v: round((errors.iter().map(|e| e * e).sum::<f64>() / n).sqrt()),
            p99_v: round(super::p99(&errors)),
            max_v: round(errors.last().copied().unwrap_or(0.0)),
        }
    }
}

/// What the estimator made of measured households, and what their phases say.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HouseholdReport {
    /// Connections on the feeder, and measured houses behind them (a house stands for several
    /// connections, days apart).
    pub connections: usize,
    /// Measured houses.
    pub houses: usize,
    /// Steps solved.
    pub steps: usize,
    /// The share of households with a gateway.
    pub metered_share: f64,
    /// P99 of the current error over every asset, as a share of its rating (FNN Hinweis
    /// Netzzustandsermittlung §6: 10 %).
    pub current_p99: f64,
    /// Against the mean of each node's three phase voltages, the busbar at nominal: what the
    /// linear balanced model is meant to give.
    pub mean_phase: VoltError,
    /// Against every single phase, the busbar still at nominal.
    pub each_phase: VoltError,
    /// Against every single phase with the busbar as the station measured it: what a customer's
    /// meter would show, against an estimator told nothing of the busbar.
    pub at_the_meter: VoltError,
    /// The same, the station also reporting its busbar per phase.
    pub with_busbar: VoltError,
    /// The lowest and the highest phase voltage at any node, p.u.
    pub phase_voltage: (f64, f64),
    /// The largest voltage unbalance, per cent (EN 50160: 2 %).
    pub unbalance_percent: f64,
    /// What the station's per-phase currents say, asset by asset.
    pub station: Vec<phases::Assessment>,
}

/// Put `measured` on the synthetic winter feeder of `seed` and estimate it at every step.
///
/// # Errors
/// If the generated feeder does not fit together (a bug), `measured` holds no house, or a step has
/// no power flow (the houses draw more than the feeder can carry).
pub fn households(measured: &Measured, seed: u64, ons: MeteringSetup, metered: f64) -> Result<HouseholdReport, PhaseError> {
    let steps = measured.station_v.len();
    if measured.houses.is_empty() || measured.houses.iter().any(|(_, kw)| kw.len() != steps) || measured.step_min <= 0 {
        return Err(PhaseError::Input("no measured houses, or series of different lengths"));
    }
    let feeder = Feeder::generate(seed, WINTER, metered);
    let topo = Topology::new(feeder.grid.clone()).map_err(|_| PhaseError::Input("the generated feeder is not radial"))?;
    let truth = PhaseTruth::new(&topo, &feeder.lengths_m, 1.0);
    let conns: BTreeMap<ConnectionId, Connection> = feeder.connections.iter().map(|c| (c.id.clone(), c.clone())).collect();
    let rules = RuleSet::current();
    let bus = &feeder.grid.transformer.node;
    let mut rng = Prng::new(seed.wrapping_mul(131).wrapping_add(17));
    let mut busbar_rng = Prng::new(seed.wrapping_mul(137).wrapping_add(29));
    // Which conductor each house's phases hang on.
    let wired: Vec<[Phase; 3]> = conns.iter().map(|_| shuffle(&mut rng)).collect();

    // A house measured once stands for several connections, four days apart.
    let shift = (4 * 24 * 60 / measured.step_min) as usize;
    let load = |i: usize, s: usize| -> [f64; 3] {
        let n = measured.houses.len();
        let row = measured.houses.get(i % n).and_then(|(_, kw)| kw.get((s + i / n * shift) % steps)).copied().unwrap_or_default();
        // The house's phase k hangs on the conductor it is wired to.
        let mut out = [0.0; 3];
        for (kw, p) in row.iter().zip(wired.get(i).copied().unwrap_or(Phase::ALL)) {
            *p.slot(&mut out) = *kw;
        }
        out
    };

    let mut station: Vec<phases::Series> = truth
        .station_assets()
        .into_iter()
        .map(|(asset, rated_a)| phases::Series { station: bus.0.clone(), asset, rated_a, readings: Vec::with_capacity(steps) })
        .collect();
    let (mut current, mut mean_phase, mut each_phase, mut at_the_meter, mut with_busbar) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let (mut low, mut high, mut unbalance): (f64, f64, f64) = (f64::INFINITY, 0.0, 0.0);
    for (s, bus_v) in measured.station_v.iter().enumerate() {
        let now = measured.start.saturating_add(SignedDuration::from_mins(measured.step_min * s as i64)).unwrap_or(measured.start);
        let mut loads = Vec::with_capacity(feeder.connections.len());
        let mut totals = Vec::with_capacity(feeder.connections.len());
        for (i, c) in feeder.connections.iter().enumerate() {
            let kw = load(i, s);
            let total: f64 = kw.iter().sum();
            totals.push(total);
            for p in Phase::ALL {
                loads.push(PhaseLoad { device: c.id.0.clone(), node: c.node.clone(), kw: p.of(kw), wiring: Some(Wiring::One(p)) });
            }
        }
        // Leaving out a step without a solution would leave out the heaviest: no report rather than a kind one.
        let flows = truth.flows(&loads)?;
        for (series, amps) in station.iter_mut().zip(&flows.station) {
            series.readings.push(phases::Reading { at: now, amps: *amps });
        }

        // What the estimator may read.
        let noise = |rng: &mut Prng, x: f64, share: f64| x * (1.0 + share * rng.sym());
        let mut meters = BTreeMap::new();
        for ((h, c), total) in feeder.households.iter().zip(&feeder.connections).zip(&totals) {
            if h.metered {
                let reading = Reading::Connection { connection: c.id.clone(), total: Kw(noise(&mut rng, *total, 0.01)), steuve: None };
                meters.insert(c.id.clone(), Measurement { source: format!("smgw:{}", c.id), at: now, reading });
            }
        }
        let mut assets = BTreeMap::new();
        let mut rtu = |asset: &str, kw: f64, rng: &mut Prng| {
            let reading = Reading::Asset { asset: asset.to_owned(), total: Kw(noise(rng, kw, 0.005)) };
            assets.insert(asset.to_owned(), Measurement { source: format!("rtu:{asset}"), at: now, reading });
        };
        match ons {
            MeteringSetup::Transformer => rtu(&feeder.grid.transformer.id, flows.seen.transformer, &mut rng),
            MeteringSetup::Feeders => {
                for (l, kw) in feeder.grid.lines.iter().zip(&flows.seen.line).filter(|(l, _)| l.from == *bus) {
                    rtu(&l.id, *kw, &mut rng);
                }
            }
            MeteringSetup::None => {}
        }
        // A class 0.5 meter; drawn from its own stream so the other readings stay what they were.
        let busbar = Phase::ALL
            .into_iter()
            .map(|phase| {
                let reading = Reading::Busbar { phase, volts: noise(&mut busbar_rng, phase.of(*bus_v), 0.005) };
                (phase, Measurement { source: "rtu:busbar".into(), at: now, reading })
            })
            .collect();
        let clock = berlin().to_datetime(now).time();
        let h = f64::from(clock.hour()) + f64::from(clock.minute()) / 60.0;
        let profiles = feeder.connections.iter().map(|c| (c.id.clone(), generic(c, h))).collect();
        let (snap, _) = estimate(
            &Inputs {
                topology: &topo,
                connections: &conns,
                meters: &meters,
                assets: &assets,
                busbar: &busbar,
                profiles: &profiles,
                limits: &BTreeMap::new(),
                rules: &rules,
            },
            now,
        );

        for a in topo.assets() {
            let is = match a {
                AssetRef::Transformer => flows.seen.transformer,
                AssetRef::Line(i) => flows.seen.line.get(i).copied().unwrap_or(0.0),
            };
            current.push((snap.flow(&topo, &conns, a).mean - is).abs() / topo.rating(a).0);
        }
        for (node, is) in flows.phase_voltage.iter().filter(|(n, _)| *n != bus) {
            let believed = snap.voltage(&topo, &conns, node).mean * U_PHASE_V;
            mean_phase.push((believed - is.iter().sum::<f64>() / 3.0 * U_PHASE_V).abs());
            for (pu, bus) in is.iter().zip(bus_v) {
                each_phase.push((believed - pu * U_PHASE_V).abs());
                at_the_meter.push((believed - (bus - (1.0 - pu) * U_PHASE_V)).abs());
                (low, high) = (low.min(*pu), high.max(*pu));
            }
            for phase in Phase::ALL {
                if let Some(e) = snap.supply_voltage(&topo, &conns, node, phase) {
                    with_busbar.push((e.mean * U_PHASE_V - (phase.of(*bus_v) - (1.0 - phase.of(*is)) * U_PHASE_V)).abs());
                }
            }
        }
        unbalance = unbalance.max(flows.unbalance_percent);
    }

    current.sort_by(f64::total_cmp);
    Ok(HouseholdReport {
        connections: feeder.connections.len(),
        houses: measured.houses.len(),
        steps,
        metered_share: metered,
        current_p99: super::p99(&current),
        mean_phase: VoltError::of(mean_phase),
        each_phase: VoltError::of(each_phase),
        at_the_meter: VoltError::of(at_the_meter),
        with_busbar: VoltError::of(with_busbar),
        phase_voltage: (low, high),
        unbalance_percent: unbalance,
        station: station.iter().map(|s| phases::assess(s, rules.trigger, rules.margin)).collect(),
    })
}

fn shuffle(rng: &mut Prng) -> [Phase; 3] {
    let mut p = Phase::ALL;
    p.swap(0, (rng.uniform() * 3.0) as usize);
    p.swap(1, 1 + (rng.uniform() * 2.0) as usize);
    p
}

/// What a DSO's planning data says of a connection it does not measure: the simulator's own
/// household shape and a heat pump at 5 °C. It knows nothing of the measured houses.
fn generic(c: &Connection, h: f64) -> Profile {
    let hp = nominal_of(c, DeviceKind::HeatPump) * heat_share(5.0, h);
    let total = base_kw(h) + hp;
    Profile { connection: c.id.clone(), total: Kw(total), sigma: Kw(((0.6 * total).powi(2) + 0.16).sqrt()), shared: Kw::ZERO, steuve: Kw(hp) }
}
