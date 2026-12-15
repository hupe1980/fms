//! The decision reads per-unit values only: a feeder given at another voltage level, with the
//! same per-unit impedances, decides the same (arXiv 2612.16236: normalisation, not topology,
//! made a voltage controller transfer between feeders).

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;
use serde_json::Value;

/// Equal, with numbers equal to nine significant digits: what is recorded is the same decision
/// when only the last bits of a sum differ.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            let (x, y) = (x.as_f64().unwrap_or(f64::NAN), y.as_f64().unwrap_or(f64::NAN));
            (x - y).abs() <= 1e-9 * x.abs().max(y.abs()).max(1.0)
        }
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same(x, y)),
        (Value::Object(x), Value::Object(y)) => x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w))),
        _ => a == b,
    }
}

fn decisions(day: &Day, feeder: &Feeder) -> Vec<(Timestamp, Value)> {
    let sim = simulate(day, feeder, 1, true, Selection::Netzbereich).unwrap();
    sim.log.records().iter().map(|r| (r.at, serde_json::to_value(&r.event).unwrap())).collect()
}

/// The same feeder at `kv`: every ohm scaled with `Z_base = V²/S`.
fn at(feeder: &Feeder, kv: f64) -> Feeder {
    let mut twin = feeder.clone();
    let k = (kv / feeder.grid.v_nom_kv).powi(2);
    twin.grid.v_nom_kv = kv;
    for l in &mut twin.grid.lines {
        l.r_ohm *= k;
        l.x_ohm *= k;
    }
    twin
}

#[test]
fn another_voltage_level_with_the_same_per_unit_impedances_decides_the_same() {
    let mut commands = 0;
    for name in ["cold-snap", "wallbox-evening", "beyond-14a", "single-phase-evening", "pv-noon"] {
        let day = day(name).unwrap();
        let feeder = Feeder::generate(1, day.shape, day.metered);
        let a = decisions(&day, &feeder);
        commands += a.iter().filter(|(_, e)| e["type"] == "command").count();
        for kv in [0.69, 20.0] {
            let b = decisions(&day, &at(&feeder, kv));
            assert_eq!(a.len(), b.len(), "{name} at {kv} kV: a different number of records");
            for ((ta, ea), (tb, eb)) in a.iter().zip(&b) {
                assert!(ta == tb && same(ea, eb), "{name} at {kv} kV differs at {ta}:\n  0.4 kV: {ea}\n  {kv} kV: {eb}");
            }
        }
    }
    assert!(commands > 0, "no command to compare");
}

#[test]
fn the_topology_holds_the_feeder_in_per_unit() {
    let day = day("cold-snap").unwrap();
    let feeder = Feeder::generate(1, day.shape, day.metered);
    let (a, b) = (Topology::new(feeder.grid.clone()).unwrap(), Topology::new(at(&feeder, 20.0).grid).unwrap());
    assert_eq!(a.s_base(), b.s_base());
    for (x, y) in a.z_pu().iter().zip(b.z_pu()) {
        assert!((x - y).abs() <= 1e-12 * x.abs().max(1e-9), "{x} vs {y}");
    }
    for v in [0.0, -0.4, f64::NAN, f64::INFINITY] {
        let mut grid = feeder.grid.clone();
        grid.v_nom_kv = v;
        let err = Topology::new(grid).unwrap_err();
        assert!(matches!(err, crate::grid::TopologyError::NominalVoltage(_)), "{v}: {err}");
    }
}
