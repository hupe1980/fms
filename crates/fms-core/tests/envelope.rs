//! gridflow's exact operating envelope against the same envelope from fms's LinDistFlow, on the
//! reference feeders: the linear model the engine decides with must not promise more (or much
//! less) than the AC physics allows.
#![cfg(feature = "sim")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use fms_core::grid::{AssetRef, Topology};
use fms_core::model::NodeId;
use fms_core::rules::RuleSet;
use fms_core::sim::{self, AcTruth, Feeder};
use std::collections::{BTreeMap, BTreeSet};

/// The largest equal import per node that LinDistFlow finds feasible: lines within rating and
/// every node at or above `u_min`.
fn lindistflow_envelope(topo: &Topology, nodes: &[NodeId], u_min: f64) -> f64 {
    let feasible = |p: f64| {
        let loads: BTreeMap<NodeId, f64> = nodes.iter().map(|n| (n.clone(), p)).collect();
        let f = topo.flows(&loads);
        let lines_ok =
            topo.assets().filter_map(|a| if let AssetRef::Line(i) = a { Some((i, topo.rating(a).0)) } else { None }).all(|(i, r)| f.line[i].abs() <= r);
        lines_ok && f.voltage.values().all(|v| *v >= u_min)
    };
    let (mut lo, mut hi) = (0.0, 1000.0);
    while hi - lo > 1e-3 {
        let mid = 0.5 * (lo + hi);
        if feasible(mid) { lo = mid } else { hi = mid }
    }
    lo
}

/// On every distinct reference feeder (three seeds), at the rule set's band (thermal limits
/// bind) and at 0.95 p.u. (voltage binds, where a linear model drifts first).
#[test]
fn gridflow_and_lindistflow_envelopes_agree_within_three_percent() {
    let mut grids = BTreeSet::new();
    let mut worst: f64 = 0.0;
    for seed in 1..=3 {
        for day in sim::days() {
            let feeder = Feeder::generate(seed, day.shape, day.metered);
            if !grids.insert(format!("{:?}", feeder.grid)) {
                continue;
            }
            let topo = Topology::new(feeder.grid.clone()).unwrap();
            let nodes: Vec<NodeId> = feeder.connections.iter().map(|c| c.node.clone()).collect::<BTreeSet<_>>().into_iter().collect();
            for u_min in [RuleSet::bk6_22_300().v_min.0, 0.95] {
                let exact = AcTruth::new(&topo, 1.0).import_envelope(&nodes, u_min).unwrap();
                let linear = lindistflow_envelope(&topo, &nodes, u_min);
                let gap = (linear - exact).abs() / exact;
                worst = worst.max(gap);
                eprintln!("seed {seed} {:<16} u_min {u_min:.2} · gridflow {exact:.2} kW · LinDistFlow {linear:.2} kW · {:.2} %", day.name, gap * 100.0);
                assert!(gap <= 0.03, "seed {seed} {} at {u_min}: gridflow {exact:.2} kW vs LinDistFlow {linear:.2} kW", day.name);
            }
        }
    }
    assert!(grids.len() >= 3, "only {} distinct feeders", grids.len());
    eprintln!("{} feeders, worst gap {:.2} %", grids.len(), worst * 100.0);
}
