//! The simulator's physical truth: an AC power flow of the feeder (gridflow), so the
//! estimator's linear model is checked against physics, not against itself. The busbar is held
//! at nominal voltage, as the engine assumes; loads are balanced, at the given power factor.

use crate::grid::{Flows, GridSpec, Topology};
use crate::model::NodeId;
use gridflow::{Grid, Options, Terminal};
use serde_json::{Value, json};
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
    /// The feeder without loads, as gridflow JSON.
    template: Value,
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
        let node_rows: Vec<Value> = nodes.values().map(|id| json!({"id": id, "u_rated_v": u})).collect();
        let lines: Vec<Value> = spec
            .lines
            .iter()
            .zip(LINES..)
            .map(|(l, id)| {
                let (r, x) = (l.r_ohm, l.x_ohm);
                json!({
                    "id": id, "from": nodes.get(&l.from), "to": nodes.get(&l.to),
                    "i_rated_a": l.rating.0 * 1000.0 / (3f64.sqrt() * u),
                    "sequence": {"r1_ohm": r, "x1_ohm": x, "r0_ohm": 4.0 * r, "x0_ohm": 4.0 * x},
                })
            })
            .collect();
        let template = json!({
            "nodes": node_rows,
            "sources": [{"id": SOURCE, "node": nodes.get(&spec.transformer.node)}],
            "lines": lines,
        });
        AcTruth { spec, nodes, template, power_factor: power_factor.clamp(0.1, 1.0) }
    }

    /// Flows (kW at each line's sending end and through the transformer) and node voltages
    /// (p.u.) for the net load per node in kW, generation negative.
    pub fn flows(&self, node_loads: &BTreeMap<NodeId, f64>) -> Result<Flows, gridflow::Error> {
        let tan = (1.0 - self.power_factor.powi(2)).sqrt() / self.power_factor;
        let loads: Vec<Value> = node_loads
            .iter()
            .filter_map(|(n, p)| self.nodes.get(n).map(|id| (id, p)))
            .zip(LOADS..)
            .map(|((node, p), id)| json!({"id": id, "node": node, "p_w": p * 1000.0, "q_var": p * 1000.0 * tan}))
            .collect();
        let mut model = self.template.clone();
        if let Some(m) = model.as_object_mut() {
            m.insert("loads".into(), Value::Array(loads));
        }
        let solution = Grid::from_json(&model.to_string())?.solve(&Options::default())?;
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
}
