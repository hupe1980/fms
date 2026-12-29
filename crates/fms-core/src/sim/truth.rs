//! The simulator's physical truth: an AC power flow of the feeder (gridflow), so the
//! estimator's linear model is checked against physics, not against itself. The busbar is held
//! at nominal voltage, as the engine assumes. [`AcTruth`] takes loads as balanced, at the given
//! power factor; [`PhaseTruth`] builds the feeder four-wire (TN-C-S) and takes each load on the
//! phases it is wired to.

use crate::grid::{Flows, GridSpec, Topology};
use crate::model::NodeId;
use gridflow::model::{Impedance, Line, Load, Model, Node, PowerSpec, SequenceParameters, Source};
use gridflow::units::{Amperes, Meters, Ohms, Vars, VoltAmperes, Volts, Watts};
use gridflow::{Complex64, EnvelopeOptions, FaultCase, FaultKind, FourWire, Grid, Options, ShortCircuitOptions, Side, Terminal};
use serde::Serialize;
use std::collections::BTreeMap;

/// The id of the busbar source; nodes are numbered from 1 in the topology's order.
const SOURCE: i64 = 1_000_000;
/// Line ids start here, in the specification's order.
const LINES: i64 = 100_000;
/// Load ids start here, one per loaded node.
const LOADS: i64 = 2_000_000;

/// An AC power flow of one feeder.
#[derive(Debug, Clone)]
pub struct AcTruth {
    spec: GridSpec,
    nodes: BTreeMap<NodeId, i64>,
    /// The feeder without loads.
    template: Model,
    /// cos φ of every load, inductive.
    power_factor: f64,
}

impl AcTruth {
    /// The feeder of `topo`, its loads at `power_factor` (1.0 for none reactive).
    #[must_use]
    pub fn new(topo: &Topology, power_factor: f64) -> AcTruth {
        let spec = topo.spec().clone();
        let nodes: BTreeMap<NodeId, i64> = topo.nodes().cloned().zip(1..).collect();
        let u = spec.v_nom_kv * 1000.0;
        let id = |n: &NodeId| nodes.get(n).copied().unwrap_or_default();
        let lines = spec
            .lines
            .iter()
            .zip(LINES..)
            .map(|(l, line)| {
                let (r, x) = (l.r_ohm, l.x_ohm);
                let sequence =
                    SequenceParameters { r1: Ohms(r), x1: Ohms(x), r0: Some(Ohms(4.0 * r)), x0: Some(Ohms(4.0 * x)), ..SequenceParameters::default() };
                Line { i_rated: Some(Amperes(l.rating.0 * 1000.0 / (3f64.sqrt() * u))), ..Line::with_sequence(line, id(&l.from), id(&l.to), sequence) }
            })
            .collect();
        let template = Model {
            nodes: nodes.values().map(|n| Node::new(*n, Volts(u))).collect(),
            sources: vec![Source::new(SOURCE, id(&spec.transformer.node))],
            lines,
            ..Model::default()
        };
        AcTruth { spec, nodes, template, power_factor: power_factor.clamp(0.1, 1.0) }
    }

    /// Flows (kW at each line's sending end and through the transformer) and node voltages
    /// (p.u.) for the net load per node in kW, generation negative.
    pub fn flows(&self, node_loads: &BTreeMap<NodeId, f64>) -> Result<Flows, gridflow::Error> {
        let tan = (1.0 - self.power_factor.powi(2)).sqrt() / self.power_factor;
        let loads = node_loads
            .iter()
            .filter_map(|(n, p)| self.nodes.get(n).map(|id| (*id, *p)))
            .zip(LOADS..)
            .map(|((node, p), id)| Load::new(id, node, Watts(p * 1000.0), Vars(p * 1000.0 * tan)))
            .collect();
        let solution = Grid::new(Model { loads, ..self.template.clone() })?.solve(&Options::default())?;
        let branches = solution.branches();
        let line: Vec<f64> = (LINES..)
            .take(self.spec.lines.len())
            .map(|id| branches.id.iter().position(|b| *b == id).and_then(|i| branches.p_from.get(i)).map_or(0.0, |p| p / 1000.0))
            .collect();
        let bus = &self.spec.transformer.node;
        let leaving: f64 = self.spec.lines.iter().zip(&line).filter(|(l, _)| l.from == *bus).map(|(_, f)| f).sum();
        let transformer = node_loads.get(bus).copied().unwrap_or(0.0) + leaving;
        let voltage = self.nodes.iter().map(|(n, id)| (n.clone(), solution.u_pu(*id, Terminal::A).unwrap_or(1.0))).collect();
        Ok(Flows { line, transformer, voltage })
    }
}

impl AcTruth {
    /// gridflow's import envelope on the empty feeder: the largest power, kW, that each of
    /// `nodes` can draw at once, the same for each, with every node at or above `u_min_pu` and
    /// every line within its rating (at nominal voltage). The transformer is the busbar source
    /// here; its rating bounds the sum and is applied by the caller.
    ///
    /// # Errors
    /// If gridflow refuses the model or the options.
    pub fn import_envelope(&self, nodes: &[NodeId], u_min_pu: f64) -> Result<f64, gridflow::Error> {
        let ids = nodes.iter().filter_map(|n| self.nodes.get(n).copied()).collect();
        let options = EnvelopeOptions { nodes: Some(ids), u_min_pu, cos_phi: self.power_factor, ..EnvelopeOptions::default() };
        let table = Grid::new(self.template.clone())?.envelopes(None, &options)?;
        Ok(table.import_w.first().copied().unwrap_or(0.0) / 1000.0)
    }
}

/// The neutral's earthing at each customer, Ω: a foundation earth electrode (DIN 18014) through
/// the house installation, an assumption of the truth. Solid at the substation.
pub const CUSTOMER_EARTHING_OHM: f64 = 10.0;

/// A four-wire line's conductors, the neutral last.
const CONDUCTORS: [Terminal; 4] = [Terminal::A, Terminal::B, Terminal::C, Terminal::N];
/// Its phases.
pub use crate::phases::Phase;

const PHASES: [Terminal; 3] = [Terminal::A, Terminal::B, Terminal::C];

/// How a load is wired.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub enum Wiring {
    /// On all three phases, evenly.
    Three,
    /// On one phase, against the neutral.
    One(Phase),
    /// Spread over the phases in these shares (summing to 1), like a house's circuits.
    Shares([f64; 3]),
}

/// A load on the four-wire feeder: kW drawn (negative fed in), and the phases it is wired to;
/// `None` when nobody knows.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PhaseLoad {
    /// What draws, for a refusal to name.
    pub device: String,
    /// Where.
    pub node: NodeId,
    /// kW.
    pub kw: f64,
    /// Its phases.
    pub wiring: Option<Wiring>,
}

/// Why the four-wire truth has no answer.
#[derive(Debug)]
pub enum PhaseError {
    /// These loads have no phase assignment: no phase can be judged.
    Unassigned(Vec<String>),
    /// The loads or the feeder do not fit together.
    Input(&'static str),
    /// gridflow refused the model or did not converge.
    Solve(gridflow::Error),
}

impl std::fmt::Display for PhaseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PhaseError::Unassigned(d) => write!(f, "unknown: no phase assignment for {}", d.join(", ")),
            PhaseError::Input(why) => f.write_str(why),
            PhaseError::Solve(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for PhaseError {}

impl From<gridflow::Error> for PhaseError {
    fn from(e: gridflow::Error) -> PhaseError {
        PhaseError::Solve(e)
    }
}

/// One step of the four-wire truth, two ways.
#[derive(Debug, Clone, PartialEq)]
pub struct PhaseFlows {
    /// What balanced instruments see: per asset the mean phase current as kW at the three-phase
    /// rating (signed as the total power), per node the mean phase-to-neutral voltage.
    pub seen: Flows,
    /// What heats and sags: per asset its most loaded conductor, neutral included, as kW at the
    /// three-phase rating (signed as the total); per node its lowest phase-to-neutral voltage.
    pub worst: Flows,
    /// The most loaded neutral of any line, per cent of its rating.
    pub neutral_percent: f64,
    /// The largest voltage unbalance of any node (negative over positive sequence), per cent;
    /// EN 50160 allows 2 %.
    pub unbalance_percent: f64,
    /// Per node each phase's voltage to neutral, p.u. of a busbar held at nominal: what a
    /// customer's meter reads, less the busbar's own movement.
    pub phase_voltage: BTreeMap<NodeId, [f64; 3]>,
    /// What a per-phase station RTU reports: each phase current, A, of the transformer and of
    /// each feeder head, in the order of [`PhaseTruth::station_assets`].
    pub station: Vec<[f64; 3]>,
}

/// An AC power flow of one feeder built four-wire: TN-C-S, the busbar's star point solidly
/// earthed, the neutral earthed at each customer through [`CUSTOMER_EARTHING_OHM`], each line's
/// neutral as large as a phase (a four-core cable) by Carson's equations over its length.
#[derive(Debug, Clone)]
pub struct PhaseTruth {
    balanced: AcTruth,
    /// Line ids, in the specification's order.
    lines: Vec<i64>,
    /// The transformer's rated current, A.
    transformer_rated: f64,
    /// Feeder heads: index into the lines and rated current, A.
    heads: Vec<(usize, f64)>,
}

impl PhaseTruth {
    /// The feeder of `topo` with each line `lengths_m` long, in the specification's order, its
    /// loads at `power_factor`.
    #[must_use]
    pub fn new(topo: &Topology, lengths_m: &[f64], power_factor: f64) -> PhaseTruth {
        let mut balanced = AcTruth::new(topo, power_factor);
        for (line, len) in balanced.template.lines.iter_mut().zip(lengths_m) {
            line.length = Some(Meters(*len));
        }
        let u = balanced.spec.v_nom_kv * 1000.0;
        let lines = balanced.template.lines.iter().map(|l| l.id).collect();
        let transformer_rated = balanced.spec.transformer.rating.0 * 1000.0 / (3f64.sqrt() * u);
        let bus = &balanced.spec.transformer.node;
        let heads = balanced.spec.lines.iter().enumerate().filter(|(_, l)| l.from == *bus).map(|(i, l)| (i, l.rating.0 * 1000.0 / (3f64.sqrt() * u))).collect();
        PhaseTruth { balanced, lines, transformer_rated, heads }
    }

    /// What the station measures per phase: the transformer, then each feeder head, with its
    /// rated current per conductor, A.
    #[must_use]
    pub fn station_assets(&self) -> Vec<(String, f64)> {
        let spec = &self.balanced.spec;
        std::iter::once((spec.transformer.id.clone(), self.transformer_rated))
            .chain(self.heads.iter().map(|(i, rated)| (spec.lines.get(*i).map_or_else(String::new, |l| l.id.clone()), *rated)))
            .collect()
    }

    /// The four-wire grid carrying `loads`, for gridflow to solve.
    ///
    /// # Errors
    /// [`PhaseError::Unassigned`] naming every load without a phase assignment, or gridflow's
    /// refusal.
    pub(crate) fn grid(&self, loads: &[PhaseLoad]) -> Result<Grid, PhaseError> {
        let unassigned: Vec<String> = loads.iter().filter(|l| l.wiring.is_none()).map(|l| l.device.clone()).collect();
        if !unassigned.is_empty() {
            return Err(PhaseError::Unassigned(unassigned));
        }
        let b = &self.balanced;
        let tan = (1.0 - b.power_factor.powi(2)).sqrt() / b.power_factor;
        // Every node of the feeder but the busbar carries a load, so the earthing stays the same.
        let mut per_node: BTreeMap<i64, [f64; 3]> = b.nodes.iter().filter(|(n, _)| **n != b.spec.transformer.node).map(|(_, id)| (*id, [0.0; 3])).collect();
        for l in loads {
            let (Some(id), Some(w)) = (b.nodes.get(&l.node), l.wiring) else { continue };
            let p = per_node.entry(*id).or_insert([0.0; 3]);
            let shares = match w {
                Wiring::Three => [1.0 / 3.0; 3],
                Wiring::One(ph) => {
                    let mut s = [0.0; 3];
                    s[ph.index()] = 1.0;
                    s
                }
                Wiring::Shares(s) => s,
            };
            for (k, share) in shares.iter().enumerate() {
                p[k] += l.kw * 1000.0 * share;
            }
        }
        let model = Model {
            loads: per_node
                .iter()
                .zip(LOADS..)
                .map(|((node, p), id)| Load {
                    p: PowerSpec::PerPhase(p.to_vec()),
                    q: PowerSpec::PerPhase(p.iter().map(|w| w * tan).collect()),
                    ..Load::new(id, *node, Watts(0.0), Vars(0.0))
                })
                .collect(),
            ..b.template.clone()
        };
        Ok(Grid::new(model)?.four_wire(&FourWire::new(Some(Impedance::ohm(CUSTOMER_EARTHING_OHM))))?)
    }

    /// gridflow's id of `node`.
    pub(crate) fn id_of(&self, node: &NodeId) -> Option<i64> {
        self.balanced.nodes.get(node).copied()
    }

    /// gridflow's id of each line, in the specification's order.
    pub(crate) fn line_ids(&self) -> &[i64] {
        &self.lines
    }

    /// cos φ of every load.
    pub(crate) fn power_factor(&self) -> f64 {
        self.balanced.power_factor
    }

    /// The feeder's specification.
    pub(crate) fn spec(&self) -> &GridSpec {
        &self.balanced.spec
    }

    /// The smallest current of a phase-to-neutral fault at the end of each branch, A, by
    /// IEC 60909-0 (gridflow; c = 0.90, conductors at 80 °C), behind a source of `sk_va` with
    /// `fault_ohm` between the conductors: the fault a fuse is slowest to clear.
    ///
    /// # Errors
    /// If gridflow refuses the model.
    pub fn weakest_faults(&self, sk_va: f64, fault_ohm: f64) -> Result<Vec<(NodeId, f64)>, PhaseError> {
        let mut weak = self.clone();
        for s in &mut weak.balanced.template.sources {
            // A distribution transformer's impedance ratio; the zero sequence of a Dyn one is
            // about its positive sequence.
            (s.sk, s.rx_ratio) = (VoltAmperes(sk_va), 0.3);
        }
        let spec = self.spec();
        let ends: BTreeMap<i64, &NodeId> =
            spec.lines.iter().map(|l| &l.to).filter(|n| !spec.lines.iter().any(|l| l.from == **n)).filter_map(|n| Some((self.id_of(n)?, n))).collect();
        let options = ShortCircuitOptions {
            case: FaultCase::Min,
            kinds: vec![FaultKind::PhaseNeutral],
            nodes: Some(ends.keys().copied().collect()),
            temperature_c: Some(80.0),
            fault_r_ohm: fault_ohm,
            ..ShortCircuitOptions::default()
        };
        let table = weak.grid(&[])?.short_circuit(&options)?;
        Ok(table.node.iter().zip(&table.ik).filter_map(|(id, ik)| Some(((*ends.get(id)?).clone(), *ik))).collect())
    }

    /// The step's flows for `loads`.
    ///
    /// # Errors
    /// [`PhaseError::Unassigned`] naming every load without a phase assignment, or gridflow's
    /// refusal.
    pub fn flows(&self, loads: &[PhaseLoad]) -> Result<PhaseFlows, PhaseError> {
        let solution = self.grid(loads)?.solve(&Options::default())?;
        let b = &self.balanced;
        let branches = solution.branches();
        let rating = |i: usize| b.spec.lines.get(i).map_or(0.0, |l| l.rating.0);
        let sign = |p: f64| if p < 0.0 { -1.0 } else { 1.0 };
        let (mut seen_line, mut worst_line) = (Vec::new(), Vec::new());
        let mut neutral_percent: f64 = 0.0;
        let mut trafo = [Complex64::new(0.0, 0.0); 4];
        let mut leaving = 0.0;
        let mut heads = Vec::with_capacity(self.heads.len());
        for (i, id) in self.lines.iter().enumerate() {
            let p = branches.id.iter().position(|x| x == id).and_then(|k| branches.p_from.get(k)).map_or(0.0, |p| p / 1000.0);
            // Each conductor's current over the line's rating, neutral last.
            let loading = CONDUCTORS.map(|t| solution.loading(*id, Side::From, t).unwrap_or(0.0));
            neutral_percent = neutral_percent.max(loading[3] * 100.0);
            if b.spec.lines.get(i).is_some_and(|l| l.from == b.spec.transformer.node) {
                leaving += p;
                for (sum, t) in trafo.iter_mut().zip(CONDUCTORS) {
                    *sum += solution.current(*id, Side::From, t).unwrap_or_default();
                }
                heads.push(PHASES.map(|t| solution.current(*id, Side::From, t).unwrap_or_default().norm()));
            }
            // Loading is current: the mean phase is what a balanced current measurement shows.
            let mean = loading.iter().take(3).sum::<f64>() / 3.0;
            let max = loading.iter().copied().fold(0.0, f64::max);
            seen_line.push(mean * rating(i) * sign(p));
            worst_line.push(max * rating(i) * sign(p));
        }
        let kva = b.spec.transformer.rating.0;
        let trafo_mean = trafo.iter().take(3).map(|c| c.norm()).sum::<f64>() / 3.0;
        let trafo_max = trafo.iter().map(|c| c.norm()).fold(0.0, f64::max);
        let seen_trafo = trafo_mean / self.transformer_rated * kva * sign(leaving);
        let worst_trafo = trafo_max / self.transformer_rated * kva * sign(leaving);

        let (mut seen_v, mut worst_v, mut phase_voltage) = (BTreeMap::new(), BTreeMap::new(), BTreeMap::new());
        let mut unbalance_percent: f64 = 0.0;
        let a = Complex64::from_polar(1.0, 2.0 * std::f64::consts::PI / 3.0);
        for (n, id) in &b.nodes {
            let pu = PHASES.map(|t| solution.u_neutral_pu(*id, t).unwrap_or(0.0));
            phase_voltage.insert(n.clone(), pu);
            // The unbalance needs the phasors: each phase against the node's neutral.
            let neutral = solution.voltage(*id, Terminal::N).unwrap_or_default();
            let v: Vec<Complex64> = PHASES.iter().map(|t| solution.voltage(*id, *t).unwrap_or_default() - neutral).collect();
            seen_v.insert(n.clone(), pu.iter().sum::<f64>() / 3.0);
            worst_v.insert(n.clone(), pu.iter().copied().fold(f64::INFINITY, f64::min));
            if let [va, vb, vc] = v[..] {
                let positive = (va + a * vb + a * a * vc) / 3.0;
                let negative = (va + a * a * vb + a * vc) / 3.0;
                if positive.norm() > 0.0 {
                    unbalance_percent = unbalance_percent.max(negative.norm() / positive.norm() * 100.0);
                }
            }
        }
        Ok(PhaseFlows {
            seen: Flows { line: seen_line, transformer: seen_trafo, voltage: seen_v },
            worst: Flows { line: worst_line, transformer: worst_trafo, voltage: worst_v },
            neutral_percent,
            unbalance_percent,
            phase_voltage,
            station: std::iter::once([trafo[0].norm(), trafo[1].norm(), trafo[2].norm()]).chain(heads).collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grid::{Line, Transformer};
    use crate::units::Kw;

    fn feeder() -> Topology {
        let line =
            |id: &str, from: &str, to: &str, r: f64| Line { id: id.into(), from: from.into(), to: to.into(), rating: Kw(150.0), r_ohm: r, x_ohm: 0.4 * r };
        let spec = GridSpec {
            v_nom_kv: 0.4,
            transformer: Transformer { id: "T1".into(), node: "bus".into(), rating: Kw(250.0) },
            lines: vec![line("L1", "bus", "n1", 0.05), line("L2", "n1", "n2", 0.08), line("L3", "n1", "n3", 0.06)],
        };
        Topology::new(spec).unwrap_or_else(|e| unreachable!("{e}"))
    }

    /// At unity power factor the loss-corrected LinDistFlow is within a fraction of a per cent of
    /// the AC power flow: the claim the engine's estimator rests on.
    #[test]
    fn lindistflow_agrees_with_the_ac_power_flow_at_unity_power_factor() -> Result<(), gridflow::Error> {
        let topo = feeder();
        let loads: BTreeMap<NodeId, f64> = [("n1".into(), 40.0), ("n2".into(), 60.0), ("n3".into(), -15.0)].into_iter().collect();
        let ac = AcTruth::new(&topo, 1.0).flows(&loads)?;
        let lin = topo.flows(&loads);
        for (a, l) in ac.line.iter().zip(&lin.line) {
            assert!((a - l).abs() / 150.0 < 0.002, "line flow {a} vs {l}");
        }
        assert!((ac.transformer - lin.transformer).abs() / 250.0 < 0.002, "{} vs {}", ac.transformer, lin.transformer);
        for (n, v) in &ac.voltage {
            let l = lin.voltage.get(n).copied().unwrap_or(1.0);
            assert!((v - l).abs() < 0.002, "{n}: {v} vs {l}");
        }
        Ok(())
    }

    /// Reactive power drops more voltage than the unity-power-factor model sees.
    #[test]
    fn reactive_load_sags_the_voltage_further() -> Result<(), gridflow::Error> {
        let topo = feeder();
        let loads: BTreeMap<NodeId, f64> = [("n2".into(), 80.0)].into_iter().collect();
        let unity = AcTruth::new(&topo, 1.0).flows(&loads)?;
        let lagging = AcTruth::new(&topo, 0.9).flows(&loads)?;
        let n2 = NodeId::from("n2");
        assert!(lagging.voltage.get(&n2) < unity.voltage.get(&n2));
        Ok(())
    }

    /// The test feeder's lines in metres (NAYY 4×150 SE, 0.206 Ω/km).
    fn lengths() -> Vec<f64> {
        feeder().spec().lines.iter().map(|l| l.r_ohm / 0.206 * 1000.0).collect()
    }

    fn at(node: &str, kw: f64, wiring: Wiring) -> PhaseLoad {
        PhaseLoad { device: format!("{node}/{kw}"), node: node.into(), kw, wiring: Some(wiring) }
    }

    /// The negative control: every load symmetric. The balanced view of the four-wire truth is
    /// the balanced truth; the worst conductor differs only by the cable's own asymmetry (a
    /// four-core cable is not transposed), and the neutral carries almost nothing.
    #[test]
    fn a_symmetric_load_is_the_balanced_truth() -> Result<(), Box<dyn std::error::Error>> {
        let topo = feeder();
        let loads = [at("n1", 40.0, Wiring::Three), at("n2", 30.0, Wiring::Three), at("n3", -15.0, Wiring::Three)];
        let four = PhaseTruth::new(&topo, &lengths(), 1.0).flows(&loads)?;
        let node_loads: BTreeMap<NodeId, f64> = loads.iter().map(|l| (l.node.clone(), l.kw)).collect();
        let balanced = AcTruth::new(&topo, 1.0).flows(&node_loads)?;
        for ((s, w), b) in four.seen.line.iter().zip(&four.worst.line).zip(&balanced.line) {
            // Current against power at nominal voltage: the sag makes the current a little larger.
            assert!((s - b).abs() / 150.0 < 0.01, "seen {s} vs balanced {b}");
            assert!((w - s).abs() / 150.0 < 0.01, "worst {w} vs seen {s}");
        }
        for (n, v) in &balanced.voltage {
            let seen = four.seen.voltage.get(n).copied().unwrap_or(0.0);
            let worst = four.worst.voltage.get(n).copied().unwrap_or(0.0);
            assert!((seen - v).abs() < 0.002, "{n}: seen {seen} vs {v}");
            assert!((worst - v).abs() < 0.015, "{n}: worst {worst} vs {v}");
        }
        assert!(four.neutral_percent < 1.0, "neutral {}", four.neutral_percent);
        assert!(four.unbalance_percent < 1.0, "unbalance {}", four.unbalance_percent);
        Ok(())
    }

    /// The same 30 kW at n2, spread evenly and then on L1 alone. Evenly, every conductor is within
    /// its rating; on L1 the phase carries three times its share and the neutral returns it, while
    /// the balanced view of the same total sees nothing wrong.
    #[test]
    fn the_same_load_on_one_phase_breaches_what_the_balanced_view_keeps_within() -> Result<(), Box<dyn std::error::Error>> {
        let topo = feeder();
        let truth = PhaseTruth::new(&topo, &lengths(), 1.0);
        let even = truth.flows(&[at("n2", 30.0, Wiring::Three)])?;
        let one = truth.flows(&[at("n2", 30.0, Wiring::One(Phase::L1))])?;
        let within = |f: &Flows| f.line.iter().all(|p| p.abs() <= 150.0) && f.voltage.values().all(|v| *v >= 0.9);
        assert!(within(&even.worst), "control breached: {:?}", even.worst);
        assert!(within(&one.seen), "the balanced view already sees it: {:?}", one.seen);
        assert!(!within(&one.worst), "no phase-only breach: {:?}", one.worst);
        // L2 (line 2, bus → n1 → n2) carries the phase: three times the balanced share.
        let (seen, worst) = (one.seen.line[1], one.worst.line[1]);
        assert!(worst > 2.5 * seen, "{worst} vs {seen}");
        assert!(one.neutral_percent > 50.0, "neutral {}", one.neutral_percent);
        assert!(one.unbalance_percent > 2.0, "unbalance {}", one.unbalance_percent);
        Ok(())
    }

    /// A load nobody assigned to a phase makes the step unknown, naming it.
    #[test]
    fn a_load_without_a_phase_is_refused_by_name() {
        let topo = feeder();
        let loads = [at("n1", 10.0, Wiring::Three), PhaseLoad { device: "H102b/wallbox".into(), node: "n2".into(), kw: 11.0, wiring: None }];
        let refused = PhaseTruth::new(&topo, &lengths(), 1.0).flows(&loads);
        assert!(matches!(&refused, Err(PhaseError::Unassigned(d)) if d == &["H102b/wallbox".to_owned()]), "{refused:?}");
    }
}
