//! The four-wire truth on the reference days: a phase overload the balanced view hides, the
//! observation that would see it, and the negative control.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use fms_core::sim::{self, Unbalance};

fn day() -> sim::Day {
    sim::day("single-phase-evening").expect("the unbalanced reference day")
}

/// Cars on L1 overload a conductor the mean phase keeps within its rating. The FMS reads
/// balanced instruments and does not act; the station's per-phase current or a gateway's phase
/// voltage would have seen every hidden minute; rotating the phases at installation clears them.
#[test]
fn single_phase_charging_hides_an_overload_the_balanced_view_misses() {
    let r = sim::phases(&day(), 1, None).unwrap();
    let p = &r.phases;
    assert!(p.without.hidden_minutes > 0.0, "{:?}", p.without);
    assert_eq!(p.without.balanced_minutes, 0.0, "the balanced view sees nothing: {:?}", p.without);
    assert_eq!(p.with.hidden_minutes, p.without.hidden_minutes, "the FMS did not see it: {:?}", p.with);
    for t in [&p.without, &p.with] {
        assert_eq!(t.station_minutes + t.gateway_minutes + t.unseen_minutes, t.hidden_minutes, "{t:?}");
        assert!(t.peak_conductor_percent > 100.0 && t.peak_balanced_percent < 100.0, "{t:?}");
        assert!(t.peak_neutral_percent > 20.0, "{t:?}");
        assert_eq!(t.unsolved_steps, 0, "{t:?}");
    }
    assert!(p.without.station_minutes > p.without.gateway_minutes, "the station sees most: {:?}", p.without);
    let rotated = p.rotated.as_ref().expect("the rotated run");
    assert_eq!(rotated.four_wire_minutes, 0.0, "{rotated:?}");
    let station = p.with_phase_station.as_ref().expect("the per-phase station run");
    assert!(station.peak_conductor_percent < p.with.peak_conductor_percent, "{station:?}");
}

/// The negative control: every load symmetric. The FMS leaves no hidden minute, and the worst
/// conductor differs from the mean phase only by the cable's own asymmetry (a four-core cable is
/// not transposed).
#[test]
fn the_symmetric_control_hides_nothing_from_the_fms() {
    for seed in 1..=3 {
        let p = sim::phases(&day(), seed, Some(Unbalance::SYMMETRIC)).unwrap().phases;
        assert_eq!(p.with.hidden_minutes, 0.0, "seed {seed}: {:?}", p.with);
        assert!(p.rotated.is_none(), "no car on one phase, nothing to rotate");
        for t in [&p.without, &p.with] {
            assert!(t.peak_conductor_percent - t.peak_balanced_percent < 1.5, "seed {seed}: {t:?}");
            assert!(t.peak_neutral_percent < 2.0, "seed {seed}: {t:?}");
            assert!(t.hidden_minutes <= 5.0, "seed {seed}: at most one step at the limit: {t:?}");
        }
    }
}

/// The result names its fixture: the day, the seed, the unbalance and every household's wiring,
/// all synthetic.
#[test]
fn the_report_carries_its_fixture() {
    let r = sim::phases(&day(), 2, None).unwrap();
    assert_eq!((r.day.as_str(), r.seed), ("single-phase-evening", 2));
    assert_eq!(Some(r.phases.unbalance), day().phases);
    assert_eq!(r.phases.customer_earthing_ohm, sim::CUSTOMER_EARTHING_OHM);
    let json = serde_json::to_value(&r).unwrap();
    for key in ["day", "seed", "unbalance", "customer_earthing_ohm", "membership", "without", "with"] {
        assert!(json.get(key).is_some(), "the export names {key}");
    }
    let feeder = sim::Feeder::generate(2, day().shape, day().metered);
    assert_eq!(r.membership.len(), feeder.connections.len());
    assert!(r.membership.iter().any(|m| m.charging.is_some()));
    assert!(r.membership.iter().all(|m| m.connection.0.starts_with('H')), "synthetic connections only");
}

/// A day without unbalance keeps the balanced truth: no four-wire account in its report.
#[test]
fn balanced_days_keep_the_balanced_truth() {
    for d in sim::days().into_iter().filter(|d| d.phases.is_none()) {
        assert!(sim::run(&d, 1).unwrap().report.phases.is_none(), "{}", d.name);
    }
    let unbalanced = sim::run(&day(), 1).unwrap().report;
    let p = unbalanced.phases.expect("the four-wire account");
    assert_eq!(unbalanced.with.congested_minutes, p.with.four_wire_minutes, "the day is judged phase by phase");
}

/// The plan names chargers that hang on the overloaded phase; carried out on the four-wire truth
/// without control, it leaves no overload only one conductor sees.
#[test]
fn the_planned_rotation_clears_the_overload_on_the_truth() {
    use fms_core::phases::{Phase, Verdict, assess, from_csv, to_csv};
    use fms_core::rotation::{self, Outcome, Step};
    for seed in 1..=2 {
        let r = sim::phases(&day(), seed, None).unwrap();
        assert!(r.station.iter().any(|a| a.verdict == Verdict::Rotate), "seed {seed}: no rotation needed: {:?}", r.station);
        let check = r.rotation.as_ref().unwrap();
        for p in &check.plan {
            let Step::Move { moves, peak_percent_after } = &p.step else { panic!("seed {seed}: every phase is measured: {p:?}") };
            assert!(!moves.is_empty() && *peak_percent_after <= 95.0);
            for m in moves {
                let c = r.chargers.iter().find(|c| c.id == m.charger).unwrap();
                assert_eq!((m.from, c.measured.as_ref().unwrap().phase), (Phase::L1, Phase::L1), "the installers' phase");
                assert!(c.assets.contains(&p.asset), "{c:?}");
            }
        }
        assert!(check.clears(), "seed {seed}: {:?}", check.after);
        // What the station reported reads back as the same assessments and the same plan.
        let again: Vec<_> = r.readings.iter().map(|s| assess(s, 0.9, 0.05)).collect();
        assert_eq!(again, r.station);
        let read = from_csv(&to_csv(&r.readings)).unwrap();
        let chargers = rotation::chargers_from_csv(&rotation::chargers_to_csv(&r.chargers)).unwrap();
        assert_eq!(rotation::plan(&read, &chargers, 0.9, 0.05).unwrap(), check.plan);

        // The same evening a week later, after the move: the check calls it cleared.
        let week = jiff::SignedDuration::from_hours(7 * 24);
        for (before, after) in r.readings.iter().zip(&check.readings) {
            let mut both = before.clone();
            both.readings.extend(after.readings.iter().map(|x| fms_core::phases::Reading { at: x.at + week, amps: x.amps }));
            let moved_at = after.readings[0].at + week;
            let e = rotation::effect(&both, moved_at, 0.9, 0.05).unwrap();
            let rotated = check.plan.iter().any(|p| p.asset == before.asset);
            assert_eq!(e.outcome, if rotated { Outcome::Cleared } else { Outcome::NothingToClear }, "seed {seed}: {e:?}");
        }
    }
}

/// The negative control plans nothing: no conductor is above its rating.
#[test]
fn the_symmetric_control_plans_no_rotation() {
    let r = sim::phases(&day(), 1, Some(Unbalance::SYMMETRIC)).unwrap();
    assert!(r.rotation.is_none() && r.station.iter().all(|a| a.rotation.is_none()), "{:?}", r.station);
}
