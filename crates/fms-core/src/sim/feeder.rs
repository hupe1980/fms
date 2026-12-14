//! A deterministic, SimBench-like low-voltage feeder with households behind it.

use super::Prng;
use crate::grid::{GridSpec, Line, Transformer};
use crate::model::{Connection, ConnectionId, ControlMode, Device, DeviceKind, NodeId};
use crate::units::Kw;
use jiff::SignedDuration;
use jiff::civil::{Date, date};
use serde::{Deserialize, Serialize};

/// What the feeder looks like.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Shape {
    /// Transformer rating, kVA.
    pub transformer_kva: f64,
    /// Nodes per branch, one entry per branch.
    pub branches: [usize; 4],
    /// Households per node.
    pub per_node: usize,
    /// Share of households with a heat pump.
    pub heat_pumps: f64,
    /// Share of households with a wallbox.
    pub wallboxes: f64,
    /// Share of households with a wallbox on the last branch (the new estate).
    pub wallboxes_last_branch: f64,
    /// Share with PV (and, of those, half with storage).
    pub pv: f64,
}

impl Shape {
    /// A feeder of `housing_units` households (three per node, over four branches) whose heat
    /// pumps, charging points and PV add up to the installed kW a feeder's master data names (as
    /// FeederBW publishes them), behind a `transformer_kva` station. The topology is synthetic.
    #[must_use]
    pub fn from_metadata(housing_units: usize, heat_pumps_kw: f64, charging_kw: f64, pv_kwp: f64, transformer_kva: f64) -> Shape {
        let nodes = housing_units.div_ceil(3).max(4);
        let branches = std::array::from_fn(|b| nodes / 4 + usize::from(b < nodes % 4));
        let households = (nodes * 3) as f64;
        // The generator's mean sizes: heat pump 7 kW, wallbox 11 kW, PV 8 kWp.
        let share = |kw: f64, mean: f64| (kw / (households * mean)).clamp(0.0, 1.0);
        let wallboxes = share(charging_kw, 11.0);
        Shape {
            transformer_kva,
            branches,
            per_node: 3,
            heat_pumps: share(heat_pumps_kw, 7.0),
            wallboxes,
            wallboxes_last_branch: wallboxes,
            pv: share(pv_kwp, 8.0),
        }
    }
}

/// One household's physical equipment, beyond the master data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Household {
    /// The connection.
    pub id: ConnectionId,
    /// Branch index (0..4).
    pub branch: usize,
    /// Scales the base load.
    pub base_scale: f64,
    /// PV peak power, kWp.
    pub pv_kwp: f64,
    /// EV arrival, hours after midnight.
    pub ev_arrival: f64,
    /// EV energy needed, kWh.
    pub ev_need: f64,
    /// Smart meter gateway reporting TAF 10 values.
    pub metered: bool,
}

/// The grid, the master data, and the households.
#[derive(Debug, Clone)]
pub struct Feeder {
    /// Topology.
    pub grid: GridSpec,
    /// Master data.
    pub connections: Vec<Connection>,
    /// Physics.
    pub households: Vec<Household>,
    /// Each line's length in metres, in the specification's order (the four-wire truth needs it).
    pub lengths_m: Vec<f64>,
}

/// Rating of NAYY 4×150 SE at 0,4 kV (≈ 275 A).
const CABLE_150_KW: f64 = 190.0;
/// Rating of NAYY 4×95 SE (≈ 215 A).
const CABLE_95_KW: f64 = 149.0;

impl Feeder {
    /// Generate a feeder from a seed. `metered` is the share of households with a smart meter gateway.
    #[must_use]
    pub fn generate(seed: u64, shape: Shape, metered: f64) -> Feeder {
        Feeder::generate_commissioned(seed, shape, metered, date(2025, 4, 1))
    }

    /// [`Feeder::generate`] with every device commissioned on `commissioned`.
    #[must_use]
    pub fn generate_commissioned(seed: u64, shape: Shape, metered: f64, commissioned: Date) -> Feeder {
        let mut rng = Prng::new(seed);
        let root = NodeId::from("ONS");
        let mut lengths_m = Vec::new();
        let grid_lines = {
            let mut lines = Vec::new();
            for (b, &n) in shape.branches.iter().enumerate() {
                let mut from = root.clone();
                for k in 0..n {
                    let to = NodeId(format!("B{}N{:02}", b + 1, k + 1));
                    let thick = k < n / 2;
                    // NAYY 4×150 SE and 4×95 SE: R and X per km at 20 °C.
                    let (rating, r_per_km, x_per_km) = if thick { (CABLE_150_KW, 0.206, 0.080) } else { (CABLE_95_KW, 0.320, 0.082) };
                    let len_km = 0.03 + rng.uniform() * 0.02;
                    lengths_m.push(len_km * 1000.0);
                    lines.push(Line {
                        id: format!("L{}-{:02}", b + 1, k + 1),
                        from: from.clone(),
                        to: to.clone(),
                        rating: Kw(rating),
                        r_ohm: r_per_km * len_km,
                        x_ohm: x_per_km * len_km,
                    });
                    from = to;
                }
            }
            lines
        };
        let grid = GridSpec { v_nom_kv: 0.4, transformer: Transformer { id: "T1".into(), node: root, rating: Kw(shape.transformer_kva) }, lines: grid_lines };

        let mut connections = Vec::new();
        let mut households = Vec::new();
        let mut gateway_draws = Vec::new();
        for (b, &n) in shape.branches.iter().enumerate() {
            for k in 0..n {
                for h in 0..shape.per_node {
                    let id = ConnectionId(format!("H{}{:02}{}", b + 1, k + 1, (b'a' + h as u8) as char));
                    let mut devices = Vec::new();
                    if rng.uniform() < shape.heat_pumps {
                        // Compressor plus Heizstab, as the Netzanschlussleistung the DSO registers.
                        let nominal = 5.0 + (rng.uniform() * 4.0).round();
                        devices.push(Device {
                            participates_from: None,
                            operator: String::new(),
                            id: "hp".into(),
                            kind: DeviceKind::HeatPump,
                            nominal: Kw(nominal),
                            commissioned,
                            opted_in: false,
                            exempt: false,
                        });
                    }
                    let ev_share = if b == shape.branches.len() - 1 { shape.wallboxes_last_branch } else { shape.wallboxes };
                    let has_ev = rng.uniform() < ev_share;
                    if has_ev {
                        devices.push(Device {
                            participates_from: None,
                            operator: String::new(),
                            id: "wb".into(),
                            kind: DeviceKind::ChargingPoint,
                            nominal: Kw(11.0),
                            commissioned,
                            opted_in: false,
                            exempt: false,
                        });
                    }
                    let pv = rng.uniform() < shape.pv;
                    if pv && rng.uniform() < 0.5 {
                        devices.push(Device {
                            participates_from: None,
                            operator: String::new(),
                            id: "bat".into(),
                            kind: DeviceKind::Storage,
                            nominal: Kw(5.0),
                            commissioned,
                            opted_in: false,
                            exempt: false,
                        });
                    }
                    let roll = rng.uniform();
                    let mode = if roll < 0.7 { ControlMode::Ems } else { ControlMode::Direct };
                    let relay_only = roll > 0.95;
                    connections.push(Connection {
                        id: id.clone(),
                        resource: None,
                        node: NodeId(format!("B{}N{:02}", b + 1, k + 1)),
                        mode,
                        area: "NB-34117-0042".into(),
                        postcode: if b < 2 { "34117".into() } else { "34119".into() },
                        devices,
                        relay_only,
                        failsafe: None,
                        failsafe_for: SignedDuration::from_hours(2),
                        fuse: Kw(44.0),
                    });
                    households.push(Household {
                        id,
                        branch: b,
                        base_scale: 0.6 + rng.uniform() * 0.9,
                        pv_kwp: if pv { 5.0 + (rng.uniform() * 6.0).round() } else { 0.0 },
                        ev_arrival: 16.5 + rng.uniform() * 3.5,
                        ev_need: if has_ev { 10.0 + rng.uniform() * 22.0 } else { 0.0 },
                        metered: false,
                    });
                    gateway_draws.push(rng.uniform());
                }
            }
        }
        // Exactly ⌈share · n⌉ households have a gateway — the households with the lowest draws — so
        // a feeder said to be 30 % metered meets FNN Table 1's 30 % on every seed.
        let gateways = (metered.clamp(0.0, 1.0) * households.len() as f64 - 1e-9).ceil().max(0.0) as usize;
        let mut ranked: Vec<usize> = (0..households.len()).collect();
        ranked.sort_by(|a, b| gateway_draws.get(*a).unwrap_or(&1.0).total_cmp(gateway_draws.get(*b).unwrap_or(&1.0)));
        for i in ranked.into_iter().take(gateways) {
            if let Some(h) = households.get_mut(i) {
                h.metered = true;
            }
        }
        // The Steuerbox hands the EMS the Mindestleistung as its failsafe value.
        let rules = crate::rules::RuleSet::bk6_22_300();
        for c in &mut connections {
            c.failsafe = rules.floor(c, commissioned).map(|f| f.total.round_w());
        }
        Feeder { grid, connections, households, lengths_m }
    }
}
