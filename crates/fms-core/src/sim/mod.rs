//! The closed-loop simulator and the reference days.
//!
//! A hidden "true" feeder produces the measurements the FMS is allowed to see — a metered
//! subset with noise, an RTU at the Ortsnetzstation where there is one — and profiles for the
//! rest. Simulated Steuerboxen apply the FMS's commands, acknowledge them, lose some, and fall
//! back to their failsafe on a lost channel. Behind each one a household guard applies the limit
//! in the simulated household, and counts every limit below its own computed floor. Each
//! day runs twice — with the FMS and without — on the same seed.

// The simulator walks parallel vectors built together from one feeder (households, boxes,
// draws); every index comes from enumerating one of them. It never decodes untrusted input, so
// the indexing lint the protocol core lives under is relaxed here and only here.
#![allow(clippy::indexing_slicing)]

mod baseline;
mod envelope;
mod feeder;
mod households;
mod truth;

pub use baseline::{Comparison, compare};
pub use envelope::{Comparison as EnvelopeComparison, Dispatch, Envelope, Facet, Site, compare as compare_envelopes, envelope};
pub use feeder::{Feeder, Household, Shape};
pub use households::{HouseholdReport, Measured, VoltError, households};
pub use truth::{AcTruth, CUSTOMER_EARTHING_OHM, Phase, PhaseError, PhaseFlows, PhaseLoad, PhaseTruth, Wiring};

use crate::command::{Cause, MessageId};
use crate::engine::{Alarm, Engine, Input, Output, SetupError};
use crate::evidence::{Log, PublicationRow, publication};
use crate::grid::{AssetRef, Topology};
use crate::model::{Connection, ConnectionId, DeviceKind};
use crate::phases::{self, Assessment};
use crate::rotation::{self, AssetPlan, Charger, Conductors, Step};
use crate::rules::{RuleSet, Selection};
use crate::state::{Measurement, MeteringSetup, Profile, Reading, required_metering_share};
use crate::time::berlin;
use crate::units::Kw;
use jiff::civil::{Date, date};
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A small deterministic generator (SplitMix64) — the simulator needs no global state.
#[derive(Debug, Clone)]
pub struct Prng(u64);

impl Prng {
    /// Seeded.
    #[must_use]
    pub fn new(seed: u64) -> Prng {
        Prng(seed ^ 0x9E37_79B9_7F4A_7C15)
    }

    /// Next 64 bits.
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in [0, 1).
    pub fn uniform(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// Uniform in [−1, 1).
    pub fn sym(&mut self) -> f64 {
        self.uniform() * 2.0 - 1.0
    }
}

/// One standard deviation of the feed-in error every household shares: a quarter of the expected
/// feed-in (engineering judgement ⚠). All inverters off at once is then four of them.
pub const SHARED_PV: f64 = 0.25;

/// A reference day.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Day {
    /// Command-line name.
    pub name: &'static str,
    /// One line.
    pub title: &'static str,
    /// What it shows.
    pub story: &'static str,
    /// The date (sets weekday, sun and the rule set's validity).
    pub date: Date,
    /// Outdoor temperature, °C.
    pub temperature: f64,
    /// The feeder.
    pub shape: Shape,
    /// Share of households with a smart meter gateway sending TAF 10 values.
    pub metered: f64,
    /// What the Ortsnetzstation measures.
    pub ons: MeteringSetup,
    /// Run under the präventiv rule set (planning data only).
    pub praeventiv: bool,
    /// A branch whose CLS channels are down between two hours of the day.
    pub outage: Option<(usize, f64, f64)>,
    /// The transformer RTU is spoofed in the evening and one meter lies.
    pub lying: bool,
    /// Share of commands and acknowledgements lost on the way.
    pub loss: f64,
    /// Loads on single phases: the truth is then the four-wire power flow, phase by phase.
    pub phases: Option<Unbalance>,
    /// The hour a voltage dip trips every inverter; no profile knows of it.
    pub dip: Option<f64>,
    /// How far the expected feed-in may be off for every household at once, as a share of it
    /// ([`Profile::shared`]).
    pub shared_pv: f64,
}

/// Why a feeder's phases carry different loads.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Unbalance {
    /// Share of wallboxes whose car charges on one phase, at [`SINGLE_PHASE_CHARGING_KW`].
    pub single_phase_charging: f64,
    /// Share of the single-phase cars on L1: installers who do not rotate phases. The rest are
    /// spread at random over L1 to L3.
    pub on_l1: f64,
    /// Whether the single-phase cars were rotated at installation: L1, L2, L3 in turn along the
    /// feeder (a grid measure, Ziff. 7.1 c). `on_l1` is then ignored.
    #[serde(default)]
    pub rotated: bool,
    /// Whether each household's base load is spread unevenly over its circuits.
    pub uneven_base: bool,
    /// Whether the station reports each asset it measures at its most loaded conductor (a
    /// per-phase RTU read as its worst phase) instead of the mean phase. A what-if: the engine
    /// and its rules are unchanged.
    #[serde(default)]
    pub worst_phase_station: bool,
}

impl Unbalance {
    /// Every load symmetric: the negative control, the balanced truth built four-wire.
    pub const SYMMETRIC: Unbalance = Unbalance { single_phase_charging: 0.0, on_l1: 0.0, uneven_base: false, worst_phase_station: false, rotated: false };
}

/// A car's single-phase onboard charger: 16 A at 230 V. VDE-AR-N 4100 bounds a customer's
/// unbalance at 4.6 kVA, so 32 A on one phase is not allowed.
pub const SINGLE_PHASE_CHARGING_KW: f64 = 3.7;

/// How one household is wired, as the four-wire truth takes it: its base load over its
/// circuits, its car (if it charges on one phase), and everything else on three phases (heat
/// pumps, 5 kW batteries, PV above 4.6 kVA).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Membership {
    /// The connection.
    pub connection: ConnectionId,
    /// Its base load.
    pub base: Wiring,
    /// The phase its car charges on, when it charges on one.
    pub charging: Option<Phase>,
}

/// Every household's wiring under `u`, from its own stream so the feeder's draws do not move.
fn memberships(feeder: &Feeder, seed: u64, u: &Unbalance) -> Vec<Membership> {
    let mut rng = Prng::new(seed ^ 0x5048_4153_4553);
    let mut turn = 0;
    feeder
        .connections
        .iter()
        .map(|c| {
            let w = [0.4 + rng.uniform(), 0.4 + rng.uniform(), 0.4 + rng.uniform()];
            let sum: f64 = w.iter().sum();
            let base = if u.uneven_base { Wiring::Shares(w.map(|x| x / sum)) } else { Wiring::Three };
            let (one, l1, pick) = (rng.uniform(), rng.uniform(), rng.uniform());
            let charges_on_one = nominal_of(c, DeviceKind::ChargingPoint) > 0.0 && one < u.single_phase_charging;
            let phase = if u.rotated {
                turn += usize::from(charges_on_one);
                Phase::ALL[(turn + 2) % 3]
            } else if l1 < u.on_l1 {
                Phase::L1
            } else {
                Phase::ALL[((pick * 3.0) as usize).min(2)]
            };
            Membership { connection: c.id.clone(), base, charging: charges_on_one.then_some(phase) }
        })
        .collect()
}

/// The four-wire truth's account of one policy's day: the balanced view against the phases.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PhaseTally {
    /// Congested minutes as balanced instruments see them (mean phase, mean voltage).
    pub balanced_minutes: f64,
    /// Congested minutes phase by phase (the worst conductor, the lowest phase voltage).
    pub four_wire_minutes: f64,
    /// Minutes congested phase by phase and not in the balanced view.
    pub hidden_minutes: f64,
    /// Of those, minutes in which the station's per-phase current (transformer or a feeder
    /// head over its rating on one conductor) shows it.
    pub station_minutes: f64,
    /// Of the rest, minutes in which a metered household's phase voltage is below the band.
    pub gateway_minutes: f64,
    /// Hidden minutes neither observation shows.
    pub unseen_minutes: f64,
    /// Highest loading of any asset's worst conductor, per cent.
    pub peak_conductor_percent: f64,
    /// Highest loading of any asset in the balanced view, per cent.
    pub peak_balanced_percent: f64,
    /// Highest neutral loading of any line, per cent.
    pub peak_neutral_percent: f64,
    /// Lowest phase-to-neutral voltage, p.u.
    pub min_phase_voltage: f64,
    /// Lowest mean phase voltage, p.u.
    pub min_balanced_voltage: f64,
    /// Largest voltage unbalance, per cent (EN 50160: 2 %).
    pub max_unbalance_percent: f64,
    /// Steps gridflow could not solve four-wire (counted on LinDistFlow, never as hidden).
    pub unsolved_steps: usize,
}

impl PhaseTally {
    fn round(mut self) -> PhaseTally {
        for x in [&mut self.peak_conductor_percent, &mut self.peak_balanced_percent, &mut self.peak_neutral_percent, &mut self.max_unbalance_percent] {
            *x = round1(*x);
        }
        for x in [&mut self.min_phase_voltage, &mut self.min_balanced_voltage] {
            *x = (*x * 1000.0).round() / 1000.0;
        }
        self
    }
}

/// A day on the four-wire truth, without and with the FMS.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Phases {
    /// What made the phases differ.
    pub unbalance: Unbalance,
    /// The neutral's earthing at each customer, Ω (an assumption of the truth).
    pub customer_earthing_ohm: f64,
    /// Without control.
    pub without: PhaseTally,
    /// With the FMS.
    pub with: PhaseTally,
    /// With the FMS, its station reporting each measured asset at its worst conductor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub with_phase_station: Option<PhaseTally>,
    /// Without control, the single-phase cars rotated over L1 to L3 at installation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotated: Option<PhaseTally>,
}

/// The four-wire experiment on one day and seed: the tallies and the fixture's identity.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PhaseReport {
    /// The day.
    pub day: String,
    /// The seed.
    pub seed: u64,
    /// The tallies.
    #[serde(flatten)]
    pub phases: Phases,
    /// How each household is wired.
    pub membership: Vec<Membership>,
    /// What the station's per-phase currents say, asset by asset, without control.
    pub station: Vec<Assessment>,
    /// The rotation planned from them and the measured chargers, carried out in the truth, when an
    /// asset needs one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rotation: Option<RotationCheck>,
    /// What the station's per-phase RTU reported without control, for `fms rotation`.
    #[serde(skip)]
    pub readings: Vec<phases::Series>,
    /// The single-phase cars as a measured charger register, for `fms rotation`.
    #[serde(skip)]
    pub chargers: Vec<Charger>,
}

/// A rotation plan carried out on the four-wire truth.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RotationCheck {
    /// The plan.
    pub plan: Vec<AssetPlan>,
    /// Every asset afterwards, from the same station data.
    pub after: Vec<Assessment>,
    /// The station's currents afterwards.
    #[serde(skip)]
    pub readings: Vec<phases::Series>,
}

impl RotationCheck {
    /// Whether no asset has an overload left that only one conductor sees.
    #[must_use]
    pub fn clears(&self) -> bool {
        self.after.iter().all(|a| a.phase_only_minutes == 0.0)
    }
}

/// Run `day` on the four-wire truth, with `unbalance` in place of its own (its own, or every
/// load symmetric, by default), and report what the balanced view missed.
///
/// # Errors
/// If the generated feeder does not fit together (a bug).
pub fn phases(day: &Day, seed: u64, unbalance: Option<Unbalance>) -> Result<PhaseReport, SetupError> {
    let unbalance = unbalance.or(day.phases).unwrap_or(Unbalance::SYMMETRIC);
    let day = Day { phases: Some(unbalance), ..day.clone() };
    let run = run(&day, seed)?;
    let feeder = Feeder::generate(seed, day.shape, day.metered);
    let membership = memberships(&feeder, seed, &unbalance);
    let topo = Topology::new(feeder.grid.clone()).map_err(|_| SetupError::UnknownNode(ConnectionId::from("?"), "topology".into()))?;
    let uncontrolled = simulate(&day, &feeder, seed, false, Selection::Netzbereich)?;
    let rules = RuleSet::current();
    let assessments: Vec<Assessment> = uncontrolled.station.iter().map(|s| phases::assess(s, rules.trigger, rules.margin)).collect();
    let chargers = register(&feeder, &topo, &membership, &uncontrolled.station, day.date);
    let plan = rotation::plan(&uncontrolled.station, &chargers, rules.trigger, rules.margin)
        .map_err(|e| SetupError::UnknownNode(ConnectionId::from(e.charger.as_str()), crate::model::NodeId(e.asset)))?;
    let rotation = if plan.is_empty() { None } else { Some(carry_out(&day, &feeder, seed, &membership, plan)?) };
    let station = Day { phases: Some(Unbalance { worst_phase_station: true, ..unbalance }), ..day.clone() };
    let station = simulate(&station, &feeder, seed, true, Selection::Netzbereich)?.tally.map(PhaseTally::round);
    let mut phases = run.report.phases.ok_or_else(|| SetupError::UnknownNode(ConnectionId::from("?"), "no four-wire truth".into()))?;
    phases.with_phase_station = station;
    if unbalance.single_phase_charging > 0.0 {
        let rotated = Day { phases: Some(Unbalance { rotated: true, ..unbalance }), ..day.clone() };
        phases.rotated = simulate(&rotated, &feeder, seed, false, Selection::Netzbereich)?.tally.map(PhaseTally::round);
    }
    Ok(PhaseReport { day: day.name.into(), seed, phases, membership, station: assessments, rotation, readings: uncontrolled.station, chargers })
}

/// The day's single-phase cars as a register an operator would hold once every phase is measured:
/// each behind the transformer and the feeder heads above it.
fn register(feeder: &Feeder, topo: &Topology, membership: &[Membership], station: &[phases::Series], on: Date) -> Vec<Charger> {
    let behind = |asset: &str, c: &Connection| {
        asset == feeder.grid.transformer.id || feeder.grid.lines.iter().position(|l| l.id == asset).is_some_and(|i| topo.downstream(AssetRef::Line(i), &c.node))
    };
    let Some(name) = station.first().map(|s| s.station.clone()) else { return Vec::new() };
    let cars = membership.iter().zip(&feeder.connections).filter_map(|(m, c)| Some((m.charging?, c)));
    cars.map(|(phase, c)| Charger {
        id: c.id.0.clone(),
        station: name.clone(),
        assets: station.iter().filter(|s| behind(&s.asset, c)).map(|s| s.asset.clone()).collect(),
        conductors: Conductors::Three,
        amps: phases::CHARGER_A,
        measured: Some(rotation::Measured { phase, by: "simulation".into(), on, with: "four-wire truth".into() }),
    })
    .collect()
}

/// Carry the plan out on the truth, all moves at once, without control.
fn carry_out(day: &Day, feeder: &Feeder, seed: u64, membership: &[Membership], plan: Vec<AssetPlan>) -> Result<RotationCheck, SetupError> {
    let mut wiring = membership.to_vec();
    for m in plan.iter().filter_map(|p| if let Step::Move { moves, .. } = &p.step { Some(moves) } else { None }).flatten() {
        if let Some(w) = wiring.iter_mut().find(|w| w.connection.0 == m.charger) {
            w.charging = Some(m.to);
        }
    }
    let after = simulate_at(day, feeder, seed, Policy::Off, Selection::Netzbereich, 1.0, None, Some(&wiring))?.station;
    let rules = RuleSet::current();
    Ok(RotationCheck { plan, after: after.iter().map(|s| phases::assess(s, rules.trigger, rules.margin)).collect(), readings: after })
}

const WINTER: Shape =
    Shape { transformer_kva: 400.0, branches: [8, 8, 7, 9], per_node: 3, heat_pumps: 0.36, wallboxes: 0.28, wallboxes_last_branch: 0.28, pv: 0.3 };

/// Every reference day.
#[must_use]
pub fn days() -> Vec<Day> {
    vec![
        Day {
            name: "cold-snap",
            title: "January cold snap: heat pumps overload the transformer",
            story: "−12 °C. From late afternoon the heat pumps and their heating elements run flat out and the 400 kVA transformer goes above its rating. 30 % of the households have a smart meter gateway and the Ortsnetzstation measures the transformer.",
            date: date(2026, 1, 15),
            temperature: -12.0,
            shape: WINTER,
            metered: 0.3,
            ons: MeteringSetup::Transformer,
            praeventiv: false,
            outage: None,
            lying: false,
            loss: 0.02,
            phases: None,
            dip: None,
            shared_pv: SHARED_PV,
        },
        Day {
            name: "wallbox-evening",
            title: "October evening: a new estate plugs in its cars",
            story: "8 °C. On the last branch four households in five have a wallbox, and between 17:00 and 20:00 most of them start charging at 11 kW. The cable heats up and the voltage at the far end sags.",
            date: date(2026, 10, 14),
            temperature: 8.0,
            shape: Shape { heat_pumps: 0.3, wallboxes: 0.2, wallboxes_last_branch: 0.85, ..WINTER },
            metered: 0.3,
            ons: MeteringSetup::Feeders,
            praeventiv: false,
            outage: None,
            lying: false,
            loss: 0.02,
            phases: None,
            dip: None,
            shared_pv: SHARED_PV,
        },
        Day {
            name: "single-phase-evening",
            title: "October evening: the estate's cars charge on one phase",
            story: "The wallbox evening again, but seven cars in ten charge on one phase at 3.7 kW, and six in ten of those hang on L1 because nobody rotated the phases at installation. The feeder's total stays modest; L1 and its neutral carry the evening. The truth is the four-wire power flow, phase by phase; the FMS still reads balanced instruments.",
            date: date(2026, 10, 14),
            temperature: 8.0,
            shape: Shape { heat_pumps: 0.3, wallboxes: 0.2, wallboxes_last_branch: 0.85, ..WINTER },
            metered: 0.3,
            ons: MeteringSetup::Feeders,
            praeventiv: false,
            outage: None,
            lying: false,
            loss: 0.02,
            phases: Some(Unbalance { single_phase_charging: 0.7, on_l1: 0.6, uneven_base: true, worst_phase_station: false, rotated: false }),
            dip: None,
            shared_pv: SHARED_PV,
        },
        Day {
            name: "pv-noon",
            title: "Midsummer noon: plenty of PV, no reason to act",
            story: "24 °C and clear sky. Storage charges from the roof and the feeder runs in feed-in. Nothing in § 14a applies; the right number of commands is zero.",
            date: date(2026, 6, 21),
            temperature: 24.0,
            shape: Shape { heat_pumps: 0.1, wallboxes: 0.12, wallboxes_last_branch: 0.12, pv: 0.7, ..WINTER },
            metered: 0.3,
            ons: MeteringSetup::Transformer,
            praeventiv: false,
            outage: None,
            lying: false,
            loss: 0.02,
            phases: None,
            dip: None,
            shared_pv: SHARED_PV,
        },
        Day {
            name: "voltage-dip",
            title: "Midsummer noon: a voltage dip trips every inverter",
            story: "The clear noon again. At 13:00 a fault in the medium-voltage grid dips the voltage and every inverter trips: within a step the feeder swings from feed-in to consumption, and over a quarter of an hour it swings back. No profile knows. The station's reading is true and contradicts them all. Because the forecast says how far the sun may be wrong for every roof at once, the FMS follows the reading instead of refusing it, and limits nobody.",
            date: date(2026, 6, 21),
            temperature: 24.0,
            shape: Shape { heat_pumps: 0.1, wallboxes: 0.12, wallboxes_last_branch: 0.12, pv: 0.7, ..WINTER },
            metered: 0.3,
            ons: MeteringSetup::Transformer,
            praeventiv: false,
            outage: None,
            lying: false,
            loss: 0.02,
            phases: None,
            dip: Some(13.0),
            shared_pv: SHARED_PV,
        },
        Day {
            name: "channel-outage",
            title: "Cold snap with a lost CLS channel on branch 2",
            story: "The cold snap again, but the gateways on branch 2 lose their channel from 17:30 to 19:00. Their Steuerboxen fall back to the failsafe value and the FMS plans with it instead of with what it commanded.",
            date: date(2026, 1, 15),
            temperature: -12.0,
            shape: WINTER,
            metered: 0.3,
            ons: MeteringSetup::Transformer,
            praeventiv: false,
            outage: Some((1, 17.5, 19.0)),
            lying: false,
            loss: 0.02,
            phases: None,
            dip: None,
            shared_pv: SHARED_PV,
        },
        Day {
            name: "lying-sensor",
            title: "A mild evening and a sensor that lies",
            story: "6 °C, no real congestion. From 17:00 to 19:00 the transformer reading is spoofed 80 % high and one meter reports 120 kW. The FMS refuses both as bad data and sends nothing.",
            date: date(2026, 2, 10),
            temperature: 6.0,
            shape: Shape { wallboxes: 0.1, wallboxes_last_branch: 0.1, ..WINTER },
            metered: 0.3,
            ons: MeteringSetup::Transformer,
            praeventiv: false,
            outage: None,
            lying: true,
            loss: 0.02,
            phases: None,
            dip: None,
            shared_pv: SHARED_PV,
        },
        Day {
            name: "beyond-14a",
            title: "Deep frost on a dense estate: more than § 14a can give",
            story: "−16 °C on a feeder where six households in ten heat electrically. Even with every SteuVE held at its Mindestleistung the transformer stays above its rating. The FMS goes as deep as the law allows, raises a shortfall with the kilowatts missing, and the publication proposes Netzausbau.",
            date: date(2026, 1, 21),
            temperature: -16.0,
            shape: Shape { heat_pumps: 0.6, wallboxes: 0.35, ..WINTER },
            metered: 0.3,
            ons: MeteringSetup::Transformer,
            praeventiv: false,
            outage: None,
            lying: false,
            loss: 0.02,
            phases: None,
            dip: None,
            shared_pv: SHARED_PV,
        },
        Day {
            name: "dark-station",
            title: "Cold snap with a dark Ortsnetzstation: the grid state is not determinable",
            story: "The cold snap again, but the station measures nothing and only half the households have a gateway. FNN Hinweis Netzzustandsermittlung, Table 1, asks for 70 % without a station measurement. The grid state is not determinable, so netzorientierte Steuerung may not limit anyone: the FMS says so once and sends nothing. The transformer stays overloaded; the remedy is a measurement in the station (then 30 % would do), not a guess.",
            date: date(2026, 1, 15),
            temperature: -12.0,
            shape: WINTER,
            metered: 0.5,
            ons: MeteringSetup::None,
            praeventiv: false,
            outage: None,
            lying: false,
            loss: 0.02,
            phases: None,
            dip: None,
            shared_pv: SHARED_PV,
        },
        Day {
            name: "blind-feeder",
            title: "Cold snap on a feeder without measurement: präventive Steuerung",
            story: "The cold snap on a feeder with no gateway and no RTU. Netzorientierte Steuerung is impossible here, so the DSO runs the transitional präventive Steuerung on planning data, at most two hours per household and day. It takes the edge off the evening, and the report shows its price: when the budget runs out the deferred heat comes back — the reason the regime ends in 2028.",
            date: date(2026, 1, 15),
            temperature: -12.0,
            shape: WINTER,
            metered: 0.0,
            ons: MeteringSetup::None,
            praeventiv: true,
            outage: None,
            lying: false,
            loss: 0.02,
            phases: None,
            dip: None,
            shared_pv: SHARED_PV,
        },
    ]
}

/// A reference day by name.
#[must_use]
pub fn day(name: &str) -> Option<Day> {
    days().into_iter().find(|d| d.name == name)
}

/// How the physical feeder fared over the day.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Outcome {
    /// Minutes with any asset above its rating or any node below the voltage limit.
    pub congested_minutes: f64,
    /// Highest loading of any asset, per cent of rating.
    pub peak_loading_percent: f64,
    /// Which asset.
    pub peak_asset: String,
    /// Lowest voltage, p.u.
    pub min_voltage: f64,
    /// EV energy still owed at midnight, kWh.
    pub ev_unserved_kwh: f64,
    /// Share of bus × time samples below the rule set's voltage band.
    #[serde(default)]
    pub voltage_band_share: f64,
    /// Share of bus × time samples below 0.95 p.u. (the VFBR paper's limit).
    #[serde(default)]
    pub below_095_share: f64,
    /// SteuVE energy held back by limits, kWh.
    #[serde(default)]
    pub curtailed_kwh: f64,
}

/// Who controls the simulated feeder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Policy {
    /// Nobody.
    Off,
    /// The FMS.
    Fms,
    /// Voltage-feedback backoff and restoration ([`baseline`]).
    VoltageFeedback,
}

impl From<bool> for Policy {
    fn from(fms: bool) -> Self {
        if fms { Policy::Fms } else { Policy::Off }
    }
}

/// One point of the day's chart (every 15 minutes).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Point {
    /// Local time `HH:MM`.
    pub time: String,
    /// Transformer loading without the FMS, per cent.
    pub without: f64,
    /// With the FMS, per cent.
    pub with: f64,
    /// What the FMS believed, per cent (None while it could not determine the state).
    pub believed: Option<f64>,
    /// Households with a reduction in effect.
    pub reduced: usize,
}

/// The day's report.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Report {
    /// The day.
    pub day: String,
    /// Its title.
    pub title: String,
    /// Its story.
    pub story: String,
    /// Date.
    pub date: Date,
    /// Seed.
    pub seed: u64,
    /// Households.
    pub households: usize,
    /// SteuVE behind them.
    pub steuve: usize,
    /// Share with a gateway.
    pub metered_share: f64,
    /// What the Ortsnetzstation measures.
    pub ons: MeteringSetup,
    /// FNN Hinweis 2e: the gateway share a radial feeder with this measurement needs.
    pub required_share: f64,
    /// Rule set.
    pub rule_set: String,
    /// Without the FMS.
    pub without: Outcome,
    /// With the FMS.
    pub with: Outcome,
    /// Commands by cause.
    pub commands: BTreeMap<String, usize>,
    /// Releases.
    pub releases: usize,
    /// Retries.
    pub retries: usize,
    /// Measurements refused.
    pub rejected: usize,
    /// Alarms by kind.
    pub alarms: BTreeMap<String, usize>,
    /// Commands below the floor, checked independently from the log. Must be zero.
    pub floor_violations: usize,
    /// Limits below the household guard's own floor. Must be zero.
    pub below_minimum: usize,
    /// SteuVE energy curtailed, kWh.
    pub curtailed_kwh: f64,
    /// Most any one household lost, kWh.
    pub worst_household_kwh: f64,
    /// Households reduced at least once.
    pub households_reduced: usize,
    /// Mean absolute error of the believed transformer loading, kW.
    pub estimator_mae_kw: f64,
    /// The publication row this day alone would produce.
    pub publication: Vec<PublicationRow>,
    /// The same three figures from what the simulated Steuerboxen actually applied — the ground
    /// truth the publication is checked against.
    pub truth: TruthRow,
    /// Share of cycles in which the true transformer loading lay within the FMS's 95 % interval.
    pub coverage_95: f64,
    /// Records in the evidence log.
    pub records: usize,
    /// Its head hash.
    pub head: String,
    /// The chart.
    pub series: Vec<Point>,
    /// On a day with unbalance, the four-wire truth's account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phases: Option<Phases>,
}

/// Hours, peak SteuVE and intensity of the day, from the reductions the Steuerboxen applied.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TruthRow {
    /// Hours with any reduction in effect.
    pub hours: f64,
    /// Peak number of SteuVE reduced at once.
    pub steuve: usize,
    /// Eingriffsintensität over the month, per cent.
    pub intensity_percent: f64,
}

/// Feeder-wide physical truth for a five-minute simulation step.
#[derive(Debug, Clone)]
pub struct FeederSample {
    /// Signed transformer power as a percentage of its rating.
    pub loading_percent: f64,
    /// Lowest node voltage in per unit.
    pub min_voltage_pu: f64,
    /// Any asset over its import limit or node below the voltage floor.
    pub congested: bool,
    /// Command outputs issued during this step, including retries.
    pub commands: usize,
}

/// One paired observation on the simulator's virtual clock.
#[derive(Debug, Clone)]
pub struct ReplayPoint {
    /// Start of the five-minute interval.
    pub at: Timestamp,
    /// Uncontrolled baseline.
    pub baseline: FeederSample,
    /// Controlled physical trajectory.
    pub controlled: FeederSample,
}

/// A finished run: the report, the evidence log and the master data it refers to.
#[derive(Debug, Clone)]
pub struct Run {
    /// Five-minute aggregate telemetry for replay.
    pub replay: Vec<ReplayPoint>,
    /// The report.
    pub report: Report,
    /// The evidence log.
    pub log: Log,
    /// The connections (for publication and documentation).
    pub connections: Vec<Connection>,
    /// The rule set it ran under.
    pub rules: RuleSet,
}

const STEP_MIN: i64 = 5;
const STEPS: usize = 24 * 60 / STEP_MIN as usize;
/// Steps in a simulated day: one per five minutes from local midnight.
pub const STEPS_PER_DAY: usize = STEPS;

fn bump(h: f64, centre: f64, width: f64) -> f64 {
    (-((h - centre) / width).powi(2)).exp()
}

fn base_kw(h: f64) -> f64 {
    0.25 + 0.55 * bump(h, 7.5, 1.5) + 0.25 * bump(h, 12.5, 2.0) + 0.9 * bump(h, 19.0, 2.5)
}

/// Electrical draw of a heat pump as a share of its registered Netzanschlussleistung (which
/// includes the Heizstab): about a third at −12 °C through the day, three quarters at the
/// evening peak when the Heizstab joins in.
fn heat_share(t: f64, h: f64) -> f64 {
    let need = ((15.0 - t) / 27.0).clamp(0.0, 1.0);
    (need * (0.33 + 0.15 * bump(h, 7.0, 1.5) + 0.4 * bump(h, 18.5, 2.0)) + 0.03).min(1.0)
}

/// Steps an inverter stays away after a dip and steps it then ramps over: disconnected five
/// minutes, back over ten. ⚠ from memory: VDE-AR-N 4105 asks for the voltage in band for 60 s
/// before reconnection and at most 10 % of the rating per minute after it.
const DIP: (f64, f64) = (5.0 / 60.0, 10.0 / 60.0);

/// The share of its power an inverter feeds at `h` after a dip at `dip`.
fn inverter(dip: Option<f64>, h: f64) -> f64 {
    let Some(since) = dip.map(|d| h - d).filter(|s| *s >= 0.0) else { return 1.0 };
    ((since - DIP.0) / DIP.1).clamp(0.0, 1.0)
}

fn sun(day: Date, h: f64) -> f64 {
    let doy = f64::from(day.day_of_year());
    let season = 0.5 - 0.5 * ((doy + 10.0) / 365.0 * std::f64::consts::TAU).cos();
    let (rise, set) = (8.0 - 3.0 * season, 16.5 + 4.5 * season);
    if h <= rise || h >= set {
        return 0.0;
    }
    (0.25 + 0.55 * season) * (std::f64::consts::PI * (h - rise) / (set - rise)).sin()
}

#[derive(Clone)]
struct Box_ {
    limit: Option<(Kw, Timestamp, MessageId)>,
    channel_up: bool,
    failsafe_since: Option<Timestamp>,
}

struct Physics {
    ev_left: Vec<f64>,
    hp_debt: Vec<f64>,
    /// The most a car can draw: its wallbox, or its single-phase charger.
    ev_cap: Vec<f64>,
}

#[derive(Default)]
struct Draw {
    net: f64,
    steuve_demand: f64,
    steuve_actual: f64,
    /// The base load and the car's actual draw, for the four-wire truth.
    base: f64,
    ev: f64,
}

/// Run a reference day.
///
/// # Errors
/// If the generated feeder does not fit together (a bug).
pub fn run(day: &Day, seed: u64) -> Result<Run, SetupError> {
    run_with(day, seed, Selection::Netzbereich)
}

/// Run a reference day with a choice of who is drawn on (Ziff. 4.3).
///
/// # Errors
/// If the generated feeder does not fit together (a bug).
pub fn run_with(day: &Day, seed: u64, selection: Selection) -> Result<Run, SetupError> {
    let feeder = Feeder::generate(seed, day.shape, day.metered);
    let base = simulate(day, &feeder, seed, false, selection)?;
    let mut with = simulate(day, &feeder, seed, true, selection)?;
    let mut report = with.report.take().unwrap_or_default();
    report.without = base.outcome;
    if let (Some(u), Some(without), Some(w)) = (day.phases, base.tally, with.tally.take()) {
        report.phases = Some(Phases {
            unbalance: u,
            customer_earthing_ohm: CUSTOMER_EARTHING_OHM,
            without: without.round(),
            with: w.round(),
            with_phase_station: None,
            rotated: None,
        });
    }
    report.series = with.series.iter().zip(base.series.iter()).map(|(w, b)| Point { without: b.without, ..w.clone() }).collect();
    let replay = with.samples.into_iter().zip(base.samples).map(|((at, controlled), (_, baseline))| ReplayPoint { at, controlled, baseline }).collect();
    Ok(Run { replay, report, log: with.log, connections: feeder.connections, rules: edition(day.date) })
}

/// Run `day` with the households' base load scaled, step by step, so that the uncontrolled feeder
/// draws `head_kw`: a measured feeder head, one mean per five minutes from local midnight.
/// The forecast knows only the previous step's scale. The topology stays synthetic; its devices
/// are commissioned on 1 January 2024.
///
/// # Errors
/// If the generated feeder does not fit together (a bug).
pub fn run_measured(day: &Day, seed: u64, head_kw: &[f64; STEPS_PER_DAY]) -> Result<Run, SetupError> {
    // Measured days may predate the reference days' commissioning; § 14a applies from 2024.
    let feeder = Feeder::generate_commissioned(seed, day.shape, day.metered, date(2024, 1, 1));
    let base = simulate_at(day, &feeder, seed, Policy::Off, Selection::Netzbereich, 1.0, Some(head_kw), None)?;
    let mut with = simulate_at(day, &feeder, seed, Policy::Fms, Selection::Netzbereich, 1.0, Some(head_kw), None)?;
    let mut report = with.report.take().unwrap_or_default();
    report.without = base.outcome;
    let replay = with.samples.into_iter().zip(base.samples).map(|((at, controlled), (_, baseline))| ReplayPoint { at, controlled, baseline }).collect();
    Ok(Run { replay, report, log: with.log, connections: feeder.connections, rules: edition(day.date) })
}

/// The netzorientiert edition in force on a day: measured days may predate the current one, which
/// would command nothing then.
fn edition(on: Date) -> RuleSet {
    let current = RuleSet::current();
    if current.valid_on(on) { current } else { RuleSet::bk6_22_300() }
}

struct Sim {
    /// Per minute and asset |P_est − P_true| / rating, and per minute and node |U_est − U_true| / U_n.
    errors: Errors,
    samples: Vec<(Timestamp, FeederSample)>,
    outcome: Outcome,
    series: Vec<Point>,
    log: Log,
    report: Option<Report>,
    /// On a day with unbalance, the four-wire tally.
    tally: Option<PhaseTally>,
    /// On a day with unbalance, what a per-phase station RTU reports.
    station: Vec<phases::Series>,
}

/// The estimator's errors against the AC truth, as FNN Hinweis Netzzustandsermittlung §6 counts them.
#[derive(Debug, Clone, Default)]
struct Errors {
    current: Vec<f64>,
    voltage: Vec<f64>,
}

/// How well the grid state was determined over one day, against the AC truth: the 99th
/// percentiles FNN Hinweis Netzzustandsermittlung §6 bounds (current 10 %, voltage 2 %).
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Accuracy {
    /// P99 of |P_est − P_true| / rating over every minute and asset (the current error at
    /// nominal voltage, each asset against its own rating).
    pub current_p99: f64,
    /// P99 of |U_est − U_true| / U_n over every minute and node.
    pub voltage_p99: f64,
    /// The voltage error in volts phase to neutral (U_n = 230 V), as field studies report it:
    /// mean absolute, root mean square and largest, over every minute and node.
    pub voltage_mae_v: f64,
    /// See `voltage_mae_v`.
    pub voltage_rmse_v: f64,
    /// See `voltage_mae_v`.
    pub voltage_max_v: f64,
    /// Minutes × assets and minutes × nodes compared.
    pub samples: (usize, usize),
}

/// Phase-to-neutral nominal voltage, V.
const U_PHASE_V: f64 = 230.0;

/// The 99th percentile of sorted values, 0 of none.
fn p99(sorted: &[f64]) -> f64 {
    sorted.get(((sorted.len() as f64) * 0.99).ceil() as usize).or(sorted.last()).copied().unwrap_or(0.0)
}

/// Run `day` with the FMS under the metering `ons` and the `metered` share of households, with
/// loads at `power_factor`, and measure the estimator against the AC truth.
///
/// # Errors
/// If the generated feeder does not fit together (a bug).
pub fn accuracy(day: &Day, seed: u64, ons: MeteringSetup, metered: f64, power_factor: f64) -> Result<Accuracy, SetupError> {
    let day = Day { ons, metered, ..day.clone() };
    let feeder = Feeder::generate(seed, day.shape, day.metered);
    let sim = simulate_at(&day, &feeder, seed, Policy::Fms, Selection::Netzbereich, power_factor, None, None)?;
    let p99 = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        p99(&v)
    };
    let samples = (sim.errors.current.len(), sim.errors.voltage.len());
    let v = &sim.errors.voltage;
    let n = v.len().max(1) as f64;
    let round3 = |x: f64| (x * 1000.0).round() / 1000.0;
    let voltage_mae_v = round3(v.iter().sum::<f64>() / n * U_PHASE_V);
    let voltage_rmse_v = round3((v.iter().map(|e| e * e).sum::<f64>() / n).sqrt() * U_PHASE_V);
    let voltage_max_v = round3(v.iter().copied().fold(0.0, f64::max) * U_PHASE_V);
    Ok(Accuracy { current_p99: p99(sim.errors.current), voltage_p99: p99(sim.errors.voltage), voltage_mae_v, voltage_rmse_v, voltage_max_v, samples })
}

fn simulate(day: &Day, feeder: &Feeder, seed: u64, fms: bool, selection: Selection) -> Result<Sim, SetupError> {
    simulate_at(day, feeder, seed, fms.into(), selection, 1.0, None, None)
}

#[allow(clippy::too_many_lines)]
/// The truth is an AC power flow at `power_factor`, independent of the estimator's LinDistFlow.
/// `head`: a measured feeder head the base loads are scaled to (see [`run_measured`]).
#[allow(clippy::too_many_arguments)]
fn simulate_at(
    day: &Day,
    feeder: &Feeder,
    seed: u64,
    policy: Policy,
    selection: Selection,
    power_factor: f64,
    head: Option<&[f64; STEPS]>,
    wiring: Option<&[Membership]>,
) -> Result<Sim, SetupError> {
    let fms = policy == Policy::Fms;
    let mut rules = if day.praeventiv { RuleSet::current_praeventiv(date(2026, 1, 1)) } else { edition(day.date) };
    rules.selection = selection;
    let topo = Topology::new(feeder.grid.clone()).map_err(|_| SetupError::UnknownNode(ConnectionId::from("?"), "?".into()))?;
    let mut vfbr = (policy == Policy::VoltageFeedback).then(|| baseline::Vfbr::new(&topo, &feeder.connections));
    let mut bus_samples = (0usize, 0usize, 0usize);
    let ac = AcTruth::new(&topo, power_factor);
    let mut errors = Errors::default();
    // LinDistFlow only for a minute gridflow cannot solve.
    let physics = |loads: &BTreeMap<crate::model::NodeId, f64>| ac.flows(loads).unwrap_or_else(|_| topo.flows(loads));
    let mut engine = Engine::new(topo.clone(), feeder.connections.clone(), rules.clone())?;
    let conns: BTreeMap<ConnectionId, Connection> = feeder.connections.iter().map(|c| (c.id.clone(), c.clone())).collect();
    let n = feeder.households.len();
    let start = day.date.to_zoned_datetime(berlin()).map(|z| z.timestamp()).unwrap_or(Timestamp::UNIX_EPOCH);
    let step = SignedDuration::from_mins(STEP_MIN);
    let dt_h = STEP_MIN as f64 / 60.0;
    // The base-load scale that makes the expected uncontrolled feeder draw the measured head.
    let base_scale = |s: usize| {
        let Some(&head) = head.and_then(|v| v.get(s)) else { return 1.0 };
        let h = s as f64 * dt_h;
        let (mut base, mut rest) = (0.0, 0.0);
        for (hh, c) in feeder.households.iter().zip(&feeder.connections) {
            let (hp, ev, bat, pv) = expected(day, hh, c, h);
            base += base_kw(h) * hh.base_scale;
            rest += hp + ev + bat - pv;
        }
        if base > 0.0 { ((head - rest) / base).max(0.0) } else { 1.0 }
    };
    let mut forecast_scale = base_scale(0);

    let mut rng = Prng::new(seed.wrapping_mul(31).wrapping_add(7));
    let mut boxes = vec![Box_ { limit: None, channel_up: true, failsafe_since: None }; n];
    // On a day with unbalance: the four-wire truth and every household's wiring.
    let phased = day
        .phases
        .map(|u| (PhaseTruth::new(&topo, &feeder.lengths_m, power_factor), wiring.map_or_else(|| memberships(feeder, seed, &u), <[Membership]>::to_vec)));
    let mut station: Vec<phases::Series> = phased
        .as_ref()
        .map(|(pt, _)| {
            pt.station_assets()
                .into_iter()
                .map(|(asset, rated_a)| phases::Series { station: feeder.grid.transformer.node.0.clone(), asset, rated_a, readings: Vec::new() })
                .collect()
        })
        .unwrap_or_default();
    let ev_cap = (0..n)
        .map(|i| {
            let single = phased.as_ref().and_then(|(_, m)| m.get(i)).is_some_and(|m| m.charging.is_some());
            if single { SINGLE_PHASE_CHARGING_KW } else { f64::INFINITY }
        })
        .collect();
    let mut tally = phased.as_ref().map(|_| PhaseTally { min_phase_voltage: 1.0, min_balanced_voltage: 1.0, ..PhaseTally::default() });
    let metered_nodes: std::collections::BTreeSet<&crate::model::NodeId> =
        feeder.households.iter().zip(&feeder.connections).filter(|(h, _)| h.metered).map(|(_, c)| &c.node).collect();
    let mut phys = Physics { ev_left: feeder.households.iter().map(|h| h.ev_need).collect(), hp_debt: vec![0.0; n], ev_cap };
    let mut log = Log::new();
    let mut acks: Vec<(ConnectionId, MessageId)> = Vec::new();
    // Warm start: the minute before midnight looks like the forecast, so the first cycle has data.
    let mut last_net: Vec<f64> = feeder
        .households
        .iter()
        .zip(&feeder.connections)
        .map(|(hh, c)| {
            let (hp, ev, bat, pv) = expected(day, hh, c, 0.0);
            base_kw(0.0) * hh.base_scale * base_scale(0) + hp + ev + bat - pv
        })
        .collect();
    let warm = {
        let mut nl: BTreeMap<crate::model::NodeId, f64> = BTreeMap::new();
        for (c, v) in feeder.connections.iter().zip(&last_net) {
            *nl.entry(c.node.clone()).or_default() += v;
        }
        physics(&nl)
    };
    let mut last_trafo = warm.transformer;
    let mut last_lines: Vec<f64> = warm.line;
    let mut last_voltage = warm.voltage;
    let mut outcome = Outcome { min_voltage: 1.0, ..Outcome::default() };
    let mut series = Vec::new();
    let mut samples = Vec::with_capacity(STEPS);
    let mut curtailed = vec![0.0; n];
    let mut below_minimum = 0;
    let mut est_err = (0.0, 0usize);
    let mut covered = (0usize, 0usize);
    let mut truth_row = TruthRow::default();
    let mut truth_cut_days = 0.0;
    let installed_area: f64 = feeder.connections.iter().map(|c| c.steuve_nominal(day.date, rules.grouping).0).sum();
    let idx: BTreeMap<&ConnectionId, usize> = feeder.households.iter().enumerate().map(|(i, h)| (&h.id, i)).collect();

    for s in 0..STEPS {
        let now = start.saturating_add(step * i32::try_from(s).unwrap_or(0)).unwrap_or(start);
        let h = s as f64 * dt_h;
        let scale = base_scale(s);

        // 1. Channels: the GWA notices a lost channel within the 120 s heartbeat timeout.
        let mut inputs: Vec<Input> = Vec::new();
        for (i, hh) in feeder.households.iter().enumerate() {
            let down = day.outage.is_some_and(|(b, from, to)| hh.branch == b && h >= from && h < to);
            if down && boxes[i].channel_up {
                boxes[i].channel_up = false;
                boxes[i].failsafe_since = Some(now);
                boxes[i].limit = None;
                inputs.push(Input::ChannelLost(hh.id.clone()));
            } else if !down && !boxes[i].channel_up {
                boxes[i].channel_up = true;
                boxes[i].failsafe_since = None;
                inputs.push(Input::ChannelRestored(hh.id.clone()));
            }
        }
        for (c, m) in acks.drain(..) {
            inputs.push(Input::Ack { connection: c, msg: m });
        }

        // 2. What the FMS may see: last step's values, a minute old.
        {
            let at = now.saturating_sub(SignedDuration::from_mins(1)).unwrap_or(now);
            let mut ms = Vec::new();
            let mut first_lie = day.lying && (17.0..19.0).contains(&h);
            for (i, hh) in feeder.households.iter().enumerate() {
                if hh.metered {
                    let mut v = last_net[i] * (1.0 + 0.01 * rng.sym());
                    if first_lie {
                        v = 120.0;
                        first_lie = false;
                    }
                    ms.push(Measurement {
                        source: format!("smgw:{}", hh.id),
                        at,
                        reading: Reading::Connection { connection: hh.id.clone(), total: Kw(v), steuve: None },
                    });
                }
            }
            let spoof = if day.lying && (17.0..19.0).contains(&h) { 1.8 } else { 1.0 };
            match day.ons {
                MeteringSetup::Transformer => {
                    let truth = last_trafo;
                    ms.push(Measurement {
                        source: "rtu:ONS/T1".into(),
                        at,
                        reading: Reading::Asset { asset: "T1".into(), total: Kw(truth * spoof * (1.0 + 0.005 * rng.sym())) },
                    });
                }
                MeteringSetup::Feeders => {
                    for b in 0..day.shape.branches.len() {
                        let line = format!("L{}-01", b + 1);
                        let idx = feeder.grid.lines.iter().position(|l| l.id == line);
                        let truth = idx.and_then(|i| last_lines.get(i)).copied().unwrap_or(0.0);
                        ms.push(Measurement {
                            source: format!("rtu:ONS/{line}"),
                            at,
                            reading: Reading::Asset { asset: line, total: Kw(truth * spoof * (1.0 + 0.005 * rng.sym())) },
                        });
                    }
                }
                MeteringSetup::None => {}
            }
            inputs.push(Input::Measurements(ms));
        }

        // 3. Planning data: what an SLP-style forecast would say about each household.
        let profiles: Vec<Profile> = feeder
            .households
            .iter()
            .zip(&feeder.connections)
            .map(|(hh, c)| {
                let (hp, ev, bat, pv) = expected(day, hh, c, h);
                let base = base_kw(h) * hh.base_scale * forecast_scale;
                let total = base + hp + ev + bat - pv;
                // An honest spread: a wallbox is either off or at 11 kW, whatever the mean says.
                let ev_nom = nominal_of(c, DeviceKind::ChargingPoint);
                let q = if ev_nom > 0.0 { (ev / ev_nom).clamp(0.0, 1.0) } else { 0.0 };
                let sigma = ((0.3 * (base + hp)).powi(2) + (0.2 * pv).powi(2) + ev_nom * ev_nom * q * (1.0 - q) + 0.16).sqrt();
                Profile { connection: c.id.clone(), total: Kw(total), sigma: Kw(sigma), shared: Kw(-day.shared_pv * pv), steuve: Kw(hp + ev + bat) }
            })
            .collect();
        inputs.push(Input::Profiles(profiles));
        inputs.push(Input::Tick);

        let mut commands = 0;
        // 4. The FMS decides; the Steuerboxen receive.
        if fms {
            for input in inputs {
                let outs = if matches!(input, Input::Tick) {
                    // The estimate describes the state the measurements came from: the previous minute.
                    engine.tick_with_snapshot(now, |snap| {
                        let Some(snap) = snap else { return };
                        for a in topo.assets() {
                            let truth = match a {
                                AssetRef::Transformer => last_trafo,
                                AssetRef::Line(i) => last_lines.get(i).copied().unwrap_or(0.0),
                            };
                            errors.current.push((snap.flow(&topo, &conns, a).mean - truth).abs() / topo.rating(a).0);
                        }
                        for (node, truth) in &last_voltage {
                            errors.voltage.push((snap.voltage(&topo, &conns, node).mean - truth).abs());
                        }
                    })
                } else {
                    engine.step(input, now)
                };
                for o in &outs {
                    match o {
                        Output::Command(c) => {
                            commands += 1;
                            let Some(&i) = idx.get(&c.connection) else { continue };
                            if boxes[i].channel_up && rng.uniform() >= day.loss {
                                boxes[i].limit = Some((c.limit, c.valid_until, c.msg));
                                if rng.uniform() >= day.loss {
                                    acks.push((c.connection.clone(), c.msg));
                                }
                            }
                        }
                        Output::Release(r) => {
                            if let Some(&i) = idx.get(&r.connection)
                                && boxes[i].channel_up
                            {
                                boxes[i].limit = None;
                            }
                        }
                        _ => {}
                    }
                }
                log.extend(now, outs);
            }
        }

        // 4'. Or the voltage-feedback baseline, every 15 minutes on the lowest bus voltage it sees.
        if let Some(v) = &mut vfbr
            && s % 3 == 0
        {
            v.control(last_voltage.values().copied().fold(1.0, f64::min));
            let until = start.saturating_add(SignedDuration::from_hours(48)).unwrap_or(start);
            for (i, c) in feeder.connections.iter().enumerate() {
                boxes[i].limit = v.suspended[i].then(|| (Kw(guard_floor(c).unwrap_or(4.2)), until, MessageId(0)));
            }
        }

        // 5. The physical step.
        let mut draws = Vec::with_capacity(n);
        for (i, (hh, c)) in feeder.households.iter().zip(&feeder.connections).enumerate() {
            let b = &mut boxes[i];
            if b.limit.is_some_and(|(_, until, _)| until <= now) {
                b.limit = None;
            }
            let limit = if b.channel_up {
                b.limit.map(|(l, _, _)| l)
            } else {
                b.failsafe_since.filter(|since| now.duration_since(*since) < c.failsafe_for).and(c.failsafe)
            };
            if let (Some(l), Some(f)) = (limit, guard_floor(c))
                && l.0 + 1e-6 < f
            {
                below_minimum += 1;
            }
            let d = household(day, hh, c, h, &mut phys, i, limit, &mut rng, dt_h, scale);
            curtailed[i] += (d.steuve_demand - d.steuve_actual).max(0.0) * dt_h;
            draws.push(d);
        }

        // 6. The truth: an AC power flow of the feeder (gridflow).
        let mut node_loads: BTreeMap<crate::model::NodeId, f64> = BTreeMap::new();
        for (c, d) in feeder.connections.iter().zip(&draws) {
            *node_loads.entry(c.node.clone()).or_default() += d.net;
        }
        // On a day with unbalance the truth is four-wire: congestion phase by phase, while the
        // instruments the FMS reads see the balanced view.
        let four = phased.as_ref().and_then(|(pt, members)| {
            let loads: Vec<PhaseLoad> = feeder
                .connections
                .iter()
                .zip(&draws)
                .zip(members)
                .flat_map(|((c, d), m)| {
                    let car = m.charging.map_or(Wiring::Three, Wiring::One);
                    [
                        PhaseLoad { device: format!("{}/base", c.id), node: c.node.clone(), kw: d.base, wiring: Some(m.base) },
                        PhaseLoad { device: format!("{}/car", c.id), node: c.node.clone(), kw: d.ev, wiring: Some(car) },
                        PhaseLoad { device: format!("{}/rest", c.id), node: c.node.clone(), kw: d.net - d.base - d.ev, wiring: Some(Wiring::Three) },
                    ]
                })
                .collect();
            pt.flows(&loads).ok()
        });
        if let Some(t) = &mut tally
            && four.is_none()
        {
            t.unsolved_steps += 1;
        }
        let (truth, seen) = match four {
            Some(f) => {
                for (series, amps) in station.iter_mut().zip(&f.station) {
                    series.readings.push(phases::Reading { at: now, amps: amps.map(|a| (a * 10.0).round() / 10.0) });
                }
                if let Some(t) = &mut tally {
                    let congested = |fl: &crate::grid::Flows| {
                        topo.assets().any(|a| {
                            let flow = match a {
                                AssetRef::Transformer => fl.transformer,
                                AssetRef::Line(i) => fl.line.get(i).copied().unwrap_or(0.0),
                            };
                            flow > topo.rating(a).0
                        }) || fl.voltage.values().any(|v| *v < rules.v_min.0)
                    };
                    let peak = |fl: &crate::grid::Flows| {
                        topo.assets()
                            .map(|a| {
                                let flow = match a {
                                    AssetRef::Transformer => fl.transformer,
                                    AssetRef::Line(i) => fl.line.get(i).copied().unwrap_or(0.0),
                                };
                                flow.abs() / topo.rating(a).0 * 100.0
                            })
                            .fold(0.0, f64::max)
                    };
                    let minutes = STEP_MIN as f64;
                    let (balanced, phased_over) = (congested(&f.seen), congested(&f.worst));
                    t.balanced_minutes += if balanced { minutes } else { 0.0 };
                    t.four_wire_minutes += if phased_over { minutes } else { 0.0 };
                    if phased_over && !balanced {
                        t.hidden_minutes += minutes;
                        let bus = &feeder.grid.transformer.node;
                        let station = f.worst.transformer > topo.rating(AssetRef::Transformer).0
                            || feeder
                                .grid
                                .lines
                                .iter()
                                .enumerate()
                                .any(|(i, l)| l.from == *bus && f.worst.line.get(i).copied().unwrap_or(0.0) > topo.rating(AssetRef::Line(i)).0);
                        let gateway = f.worst.voltage.iter().any(|(node, v)| *v < rules.v_min.0 && metered_nodes.contains(node));
                        if station {
                            t.station_minutes += minutes;
                        } else if gateway {
                            t.gateway_minutes += minutes;
                        } else {
                            t.unseen_minutes += minutes;
                        }
                    }
                    t.peak_conductor_percent = t.peak_conductor_percent.max(peak(&f.worst));
                    t.peak_balanced_percent = t.peak_balanced_percent.max(peak(&f.seen));
                    t.peak_neutral_percent = t.peak_neutral_percent.max(f.neutral_percent);
                    t.max_unbalance_percent = t.max_unbalance_percent.max(f.unbalance_percent);
                    t.min_phase_voltage = f.worst.voltage.values().copied().fold(t.min_phase_voltage, f64::min);
                    t.min_balanced_voltage = f.seen.voltage.values().copied().fold(t.min_balanced_voltage, f64::min);
                }
                (f.worst, Some(f.seen))
            }
            None => (physics(&node_loads), None),
        };
        let mut over = false;
        for a in topo.assets() {
            let flow = match a {
                AssetRef::Transformer => truth.transformer,
                AssetRef::Line(i) => truth.line.get(i).copied().unwrap_or(0.0),
            };
            let pct = flow.abs() / topo.rating(a).0 * 100.0;
            if pct > outcome.peak_loading_percent {
                outcome.peak_loading_percent = pct;
                outcome.peak_asset = topo.asset_id(a).to_owned();
            }
            over |= flow > topo.rating(a).0;
        }
        let min_voltage = truth.voltage.values().copied().fold(1.0, f64::min);
        outcome.min_voltage = outcome.min_voltage.min(min_voltage);
        for v in truth.voltage.values() {
            bus_samples.0 += 1;
            bus_samples.1 += usize::from(*v < rules.v_min.0);
            bus_samples.2 += usize::from(*v < 0.95);
        }
        over |= min_voltage < rules.v_min.0;
        samples.push((
            now,
            FeederSample {
                loading_percent: truth.transformer / topo.rating(AssetRef::Transformer).0 * 100.0,
                min_voltage_pu: min_voltage,
                congested: over,
                commands,
            },
        ));
        if over {
            outcome.congested_minutes += STEP_MIN as f64;
        }
        let trafo = truth.transformer;
        let believed = engine.view().transformer.filter(|_| fms);
        // The FMS estimated the state its measurements describe: the previous step's truth.
        if let Some(b) = believed {
            est_err.0 += (b.mean - last_trafo).abs();
            est_err.1 += 1;
            covered.1 += 1;
            if (b.mean - last_trafo).abs() <= 1.96 * b.sd + 1e-9 {
                covered.0 += 1;
            }
        }
        // Ground truth of the publication: what the Steuerboxen applied, not what the log says.
        let mut units = 0usize;
        for (b, c) in boxes.iter().zip(&feeder.connections) {
            if let (true, Some((l, _, _))) = (b.channel_up, b.limit) {
                units += c.steuve(day.date, rules.grouping).len();
                if installed_area > 0.0 {
                    truth_cut_days += (c.steuve_nominal(day.date, rules.grouping).0 - l.0).max(0.0) / installed_area * dt_h / 24.0;
                }
            }
        }
        if units > 0 {
            truth_row.hours += dt_h;
        }
        truth_row.steuve = truth_row.steuve.max(units);
        if s % 3 == 0 {
            let r = topo.rating(AssetRef::Transformer).0;
            series.push(Point {
                time: format!("{:02}:{:02}", s * 5 / 60, s * 5 % 60),
                without: (trafo / r * 1000.0).round() / 10.0,
                with: (trafo / r * 1000.0).round() / 10.0,
                believed: believed.map(|b| (b.mean / r * 1000.0).round() / 10.0),
                reduced: boxes.iter().filter(|b| b.limit.is_some() || !b.channel_up).count(),
            });
        }
        forecast_scale = scale;
        last_net = draws.iter().map(|d| d.net).collect();
        // The instruments read the balanced view (a per-phase station its worst conductor); on a
        // balanced day it is the truth.
        let read = match seen {
            Some(seen) if day.phases.is_some_and(|u| u.worst_phase_station) => crate::grid::Flows { voltage: seen.voltage, ..truth },
            Some(seen) => seen,
            None => truth,
        };
        last_trafo = read.transformer;
        last_lines = read.line;
        last_voltage = read.voltage;
    }
    outcome.ev_unserved_kwh = round1(phys.ev_left.iter().sum());
    outcome.congested_minutes = outcome.congested_minutes.round();
    outcome.peak_loading_percent = round1(outcome.peak_loading_percent);
    outcome.min_voltage = (outcome.min_voltage * 1000.0).round() / 1000.0;
    let share = |k: usize| if bus_samples.0 == 0 { 0.0 } else { (k as f64 / bus_samples.0 as f64 * 10_000.0).round() / 10_000.0 };
    outcome.voltage_band_share = share(bus_samples.1);
    outcome.below_095_share = share(bus_samples.2);
    outcome.curtailed_kwh = round1(curtailed.iter().sum());

    let report = fms.then(|| {
        let mut commands: BTreeMap<String, usize> = BTreeMap::new();
        let mut alarms: BTreeMap<String, usize> = BTreeMap::new();
        let (mut releases, mut retries, mut rejected, mut floor_violations) = (0, 0, 0, 0);
        let mut reduced = std::collections::BTreeSet::new();
        for r in log.records() {
            match &r.event {
                Output::Command(c) if c.attempt > 1 => retries += 1,
                Output::Command(c) => {
                    let cause = match c.reason.cause {
                        Cause::Relieve => "relieve",
                        Cause::Renew => "renew",
                        Cause::Plan => "plan",
                        Cause::Restore => "restore",
                        Cause::Operator => "operator",
                    };
                    *commands.entry(cause.into()).or_default() += 1;
                    reduced.insert(c.connection.clone());
                    // Independent check: recompute the floor from the master data.
                    if let Some(f) = conns.get(&c.connection).and_then(|x| rules.floor(x, day.date))
                        && c.limit.0 + 1e-6 < f.total.round_w().0
                    {
                        floor_violations += 1;
                    }
                }
                Output::Release(_) => releases += 1,
                Output::Rejected { .. } => rejected += 1,
                Output::Alarm(a) => *alarms.entry(alarm_name(a).into()).or_default() += 1,
                _ => {}
            }
        }
        let pubrows = publication(&log, &feeder.connections, day.date, &BTreeMap::new()).rows;
        Report {
            day: day.name.into(),
            title: day.title.into(),
            story: day.story.into(),
            date: day.date,
            seed,
            households: n,
            steuve: feeder.connections.iter().map(|c| c.steuve(day.date, edition(day.date).grouping).len()).sum(),
            metered_share: day.metered,
            ons: day.ons,
            required_share: required_metering_share(day.ons),
            rule_set: rules.name.clone(),
            without: Outcome::default(),
            with: outcome.clone(),
            commands,
            releases,
            retries,
            rejected,
            alarms,
            floor_violations,
            below_minimum,
            curtailed_kwh: round1(curtailed.iter().sum()),
            worst_household_kwh: round1(curtailed.iter().copied().fold(0.0, f64::max)),
            households_reduced: reduced.len(),
            estimator_mae_kw: if est_err.1 > 0 { round1(est_err.0 / est_err.1 as f64) } else { 0.0 },
            publication: pubrows,
            truth: TruthRow {
                hours: (truth_row.hours * 100.0).round() / 100.0,
                steuve: truth_row.steuve,
                intensity_percent: (truth_cut_days / f64::from(day.date.days_in_month()) * 100.0 * 100.0).round() / 100.0,
            },
            coverage_95: if covered.1 > 0 { (covered.0 as f64 / covered.1 as f64 * 1000.0).round() / 1000.0 } else { 0.0 },
            records: log.records().len(),
            head: log.head().to_owned(),
            series: Vec::new(),
            phases: None,
        }
    });
    Ok(Sim { errors, samples, outcome, series, log, report, tally, station })
}

fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

fn alarm_name(a: &Alarm) -> &'static str {
    match a {
        Alarm::Shortfall { .. } => "shortfall",
        Alarm::ShortfallCleared { .. } => "shortfall-cleared",
        Alarm::VoltageShortfall { .. } => "voltage-shortfall",
        Alarm::VoltageShortfallCleared { .. } => "voltage-shortfall-cleared",
        Alarm::VoltageBand { .. } => "voltage-band",
        Alarm::VoltageBandCleared { .. } => "voltage-band-cleared",
        Alarm::StaleData => "stale-data",
        Alarm::DataRestored => "data-restored",
        Alarm::NotDeterminable { .. } => "not-determinable",
        Alarm::Determinable { .. } => "determinable",
        Alarm::Deferred { .. } => "deferred",
        Alarm::RuleSetInactive { .. } => "rule-set-inactive",
        Alarm::FeedIn { .. } => "feed-in",
        Alarm::FeedInCleared { .. } => "feed-in-cleared",
        Alarm::Refused { .. } => "refused",
        Alarm::LimitNotKept { .. } => "limit-not-kept",
        Alarm::LimitKept { .. } => "limit-kept",
        Alarm::Inconsistent { .. } => "inconsistent",
        Alarm::InconsistentCleared { .. } => "inconsistent-cleared",
    }
}

/// The household EMS's own idea of what it is owed — written here from Ziff. 4.5 independently of
/// `RuleSet::floor`, so that "never below the minimum" is not the engine agreeing with itself.
/// The simulator's devices are all commissioned in 2025, take part and are not exempt.
fn guard_floor(c: &Connection) -> Option<f64> {
    const GZF: [f64; 10] = [1.0, 1.0, 0.8, 0.75, 0.7, 0.65, 0.6, 0.55, 0.5, 0.45];
    let sum = |k: DeviceKind| -> f64 { c.devices.iter().filter(|d| d.kind == k).map(|d| d.nominal.0).sum() };
    let (hp, cool) = (sum(DeviceKind::HeatPump), sum(DeviceKind::Cooling));
    let mut units: Vec<(bool, f64)> = Vec::new();
    for t in [hp, cool] {
        if t > 4.2 {
            units.push((true, t));
        }
    }
    for d in c.devices.iter().filter(|d| matches!(d.kind, DeviceKind::ChargingPoint | DeviceKind::Storage) && d.nominal.0 > 4.2) {
        units.push((false, d.nominal.0));
    }
    if units.is_empty() {
        return None;
    }
    let raw = match c.mode {
        crate::model::ControlMode::Direct => units.iter().map(|(thermal, p)| if *thermal && *p > 11.0 { 0.4 * p } else { 4.2 }).sum(),
        crate::model::ControlMode::Ems => {
            let n = units.len();
            let base = if hp > 11.0 || cool > 11.0 { (0.4 * hp).max(0.4 * cool) } else { 4.2 };
            base + (n as f64 - 1.0) * GZF.get(n.min(9)).copied().unwrap_or(0.45) * 4.2
        }
    };
    Some((raw * 1000.0_f64).round() / 1000.0)
}

fn nominal_of(c: &Connection, kind: DeviceKind) -> f64 {
    c.devices.iter().filter(|d| d.kind == kind).map(|d| d.nominal.0).sum()
}

/// What a forecast expects of a household — no knowledge of its car.
fn expected(day: &Day, hh: &Household, c: &Connection, h: f64) -> (f64, f64, f64, f64) {
    let hp = nominal_of(c, DeviceKind::HeatPump) * heat_share(day.temperature, h);
    let ev = nominal_of(c, DeviceKind::ChargingPoint) * 0.4 * bump(h, 19.5, 2.8);
    let pv = hh.pv_kwp * sun(day.date, h);
    let bat = nominal_of(c, DeviceKind::Storage).min((pv - base_kw(h) * hh.base_scale).max(0.0));
    (hp, ev, bat, pv)
}

#[allow(clippy::too_many_arguments)]
fn household(
    day: &Day,
    hh: &Household,
    c: &Connection,
    h: f64,
    phys: &mut Physics,
    i: usize,
    limit: Option<Kw>,
    rng: &mut Prng,
    dt_h: f64,
    scale: f64,
) -> Draw {
    let base = base_kw(h) * hh.base_scale * (1.0 + 0.12 * rng.sym()) * scale;
    let hp_nom = nominal_of(c, DeviceKind::HeatPump);
    let debt = phys.hp_debt.get(i).copied().unwrap_or(0.0);
    let mut hp = (hp_nom * heat_share(day.temperature, h) * (1.0 + 0.08 * rng.sym())).min(hp_nom);
    let catch_up = (debt / dt_h).min(hp_nom - hp).max(0.0);
    hp += catch_up;
    let ev_nom = nominal_of(c, DeviceKind::ChargingPoint).min(phys.ev_cap.get(i).copied().unwrap_or(f64::INFINITY));
    let left = phys.ev_left.get(i).copied().unwrap_or(0.0);
    let ev = if ev_nom > 0.0 && h >= hh.ev_arrival && left > 0.0 { ev_nom.min(left / dt_h) } else { 0.0 };
    let pv = hh.pv_kwp * sun(day.date, h) * inverter(day.dip, h) * (1.0 + 0.05 * rng.sym());
    let bat = nominal_of(c, DeviceKind::Storage).min((pv - base).max(0.0));
    let demand = hp + ev + bat;

    // The household guard: the limit binds the SteuVE together, shared in proportion.
    let actual = limit.map_or(demand, |l| demand.min(l.0.max(0.0)));
    let k = if demand > 0.0 { actual / demand } else { 1.0 };
    let (hp_a, ev_a) = (hp * k, ev * k);
    if let Some(d) = phys.hp_debt.get_mut(i) {
        // Half of the heat not delivered is made up later; the rest is comfort lost.
        *d = (*d - catch_up * dt_h + (hp - hp_a) * dt_h * 0.5).max(0.0);
    }
    if let Some(l) = phys.ev_left.get_mut(i) {
        *l = (*l - ev_a * dt_h).max(0.0);
    }
    Draw { net: base + actual - pv, steuve_demand: demand, steuve_actual: actual, base, ev: ev_a }
}

#[cfg(test)]
mod per_unit;
