//! The engine against homes that react: what it orders changes what it measures next.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use fms_core::command::{Cause, Command};
use fms_core::commission::Commissioning;
use fms_core::curtail::{Curtailment, Utopia};
use fms_core::engine::{Alarm, Engine, Input, Output};
use fms_core::grid::{GridSpec, Line, Topology, Transformer};
use fms_core::model::{Connection, ConnectionId, ControlMode, Device, DeviceKind};
use fms_core::rules::RuleSet;
use fms_core::state::{Measurement, Profile, Reading, Rejection};
use fms_core::units::Kw;
use jiff::civil::date;
use jiff::{SignedDuration, Timestamp};
use std::collections::BTreeMap;

/// 18:00 local time on 15 January 2026, plus minutes.
fn t(min: i64) -> Timestamp {
    "2026-01-15T17:00:00Z".parse::<Timestamp>().unwrap().saturating_add(SignedDuration::from_mins(min)).unwrap()
}

#[derive(Clone)]
struct Home {
    base: f64,
    ev: f64,
    /// Has a smart meter; `share`: which also splits off the SteuVE.
    metered: bool,
    share: bool,
    /// Acknowledges its limits and ignores them.
    ignores: bool,
    /// Total, sigma, SteuVE.
    profile: Option<(f64, f64, f64)>,
}

impl Home {
    fn new(base: f64, ev: f64) -> Home {
        Home { base, ev, metered: true, share: true, ignores: false, profile: Some((base + ev, 1.0, ev)) }
    }
}

struct World {
    engine: Engine,
    homes: BTreeMap<ConnectionId, Home>,
}

fn line(id: &str, to: &str, rating: f64) -> Line {
    Line { id: id.into(), from: "ONS".into(), to: to.into(), rating: Kw(rating), r_ohm: 0.0001, x_ohm: 0.0 }
}

fn grid(rating: f64, lines: Vec<Line>) -> Topology {
    Topology::new(GridSpec { v_nom_kv: 0.4, transformer: Transformer { id: "T1".into(), node: "ONS".into(), rating: Kw(rating) }, lines }).unwrap()
}

fn connection(id: &str, node: &str) -> Connection {
    Connection {
        id: id.into(),
        resource: None,
        node: node.into(),
        mode: ControlMode::Ems,
        area: node.into(),
        postcode: "34117".into(),
        devices: vec![Device {
            participates_from: None,
            operator: String::new(),
            id: "wb".into(),
            kind: DeviceKind::ChargingPoint,
            nominal: Kw(11.0),
            commissioned: date(2025, 1, 1),
            opted_in: false,
            exempt: false,
        }],
        relay_only: false,
        failsafe: None,
        failsafe_for: SignedDuration::from_hours(2),
        fuse: Kw(44.0),
    }
}

fn rules() -> RuleSet {
    RuleSet { max_switch_share: 1.0, ..RuleSet::current() }
}

impl World {
    fn new(n: usize, rating: f64, rules: RuleSet, home: impl Fn(usize) -> Home) -> World {
        let conns: Vec<_> = (0..n).map(|i| connection(&format!("H{i:03}"), "N1")).collect();
        let homes = conns.iter().enumerate().map(|(i, c)| (c.id.clone(), home(i))).collect();
        World { engine: Engine::new(grid(rating, vec![line("L1", "N1", 10_000.0)]), conns, rules).unwrap(), homes }
    }

    /// What a home draws now: in total, and its SteuVE.
    fn load(&self, id: &ConnectionId) -> (f64, f64) {
        let h = &self.homes[id];
        let limit = self.engine.possible_limit(id).filter(|_| !h.ignores).map_or(f64::INFINITY, |k| k.0);
        let ev = h.ev.min(limit);
        (h.base + ev, ev)
    }

    fn flow(&self) -> f64 {
        self.homes.keys().map(|id| self.load(id).0).sum()
    }

    fn limit(&self, id: &str) -> Option<Kw> {
        self.engine.possible_limit(&id.into())
    }

    /// Measure everything, decide, acknowledge every order.
    fn tick(&mut self, at: Timestamp) -> Vec<Output> {
        let flow = self.flow();
        self.tick_reading(at, at, flow)
    }

    /// The same with the homes measured at `homes_at` and `flow` at the station.
    fn tick_reading(&mut self, at: Timestamp, homes_at: Timestamp, flow: f64) -> Vec<Output> {
        let mut readings: Vec<_> = self
            .homes
            .iter()
            .filter(|(_, h)| h.metered)
            .map(|(id, h)| {
                let (total, ev) = self.load(id);
                Measurement {
                    source: format!("smgw:{id}"),
                    at: homes_at,
                    reading: Reading::Connection { connection: id.clone(), total: Kw(total), steuve: h.share.then_some(Kw(ev)) },
                }
            })
            .collect();
        readings.push(Measurement { source: "rtu".into(), at, reading: Reading::Asset { asset: "T1".into(), total: Kw(flow) } });
        let mut out = self.engine.step(Input::Measurements(readings), at);
        let profiles = self
            .homes
            .iter()
            .filter_map(|(id, h)| {
                h.profile.map(|(total, sigma, steuve)| Profile {
                    connection: id.clone(),
                    total: Kw(total),
                    sigma: Kw(sigma),
                    shared: Kw::ZERO,
                    steuve: Kw(steuve),
                })
            })
            .collect();
        out.extend(self.engine.step(Input::Profiles(profiles), at));
        out.extend(self.decide(at));
        out
    }

    fn decide(&mut self, at: Timestamp) -> Vec<Output> {
        // No scenario may depend on the process that began it.
        restart(&mut self.engine);
        let mut out = self.engine.step(Input::Tick, at);
        for (connection, msg) in commands(&out).iter().map(|c| (c.connection.clone(), c.msg)).collect::<Vec<_>>() {
            out.extend(self.engine.step(Input::Ack { connection, msg }, at));
        }
        out
    }

    fn operator(&mut self, id: &str, limit: Option<f64>, at: Timestamp) -> Vec<Output> {
        self.engine.step(Input::Operator { author: "a".into(), connection: id.into(), limit: limit.map(Kw), note: String::new() }, at)
    }
}

/// Carry the engine's state through JSON, as a process that starts again does.
fn restart(engine: &mut Engine) {
    let state: fms_core::engine::EngineState = serde_json::from_str(&serde_json::to_string(engine.state()).unwrap()).unwrap();
    assert_eq!(&state, engine.state());
    engine.resume(state).unwrap();
}

fn commands(out: &[Output]) -> Vec<&Command> {
    out.iter().filter_map(|o| if let Output::Command(c) = o { Some(c) } else { None }).collect()
}

fn bad_data(out: &[Output]) -> Vec<&str> {
    out.iter()
        .filter_map(|o| match o {
            Output::Rejected { input, reason: Rejection::BadData { .. } } => Some(input.source.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_meter_that_shows_only_the_total_holds_the_asset_too() {
    let home = Home { share: false, ..Home::new(4.0, 11.0) };
    let mut w = World::new(10, 100.0, rules(), |_| home.clone());
    w.tick(t(0));
    for k in 1..48 {
        assert!(w.flow() <= 91.0, "after {} min: {:.1} kW", 5 * k, w.flow());
        assert!(bad_data(&w.tick(t(5 * k))).is_empty());
    }
}

#[test]
fn our_own_reduction_is_no_bad_data() {
    for sigma in [0.5, 1.0, 3.0, 6.0] {
        // Six of twenty have a meter; the station sees what the limits do to the rest.
        let mut w = World::new(20, 200.0, rules(), |i| Home { metered: i < 6, profile: Some((15.0, sigma, 11.0)), ..Home::new(4.0, 11.0) });
        assert!(!commands(&w.tick(t(0))).is_empty());
        for k in 1..130 {
            // Once a minute, with the homes' values up to four minutes old: some from before the order.
            let flow = w.flow();
            let out = w.tick_reading(t(k), t(k - k % 5), flow);
            assert!(bad_data(&out).is_empty(), "sigma {sigma}, minute {k}: {out:?}");
            assert!(flow <= 181.0, "sigma {sigma}, minute {k}: {flow:.1} kW");
        }
    }
}

#[test]
fn a_household_that_ignores_its_limit_is_no_relief() {
    let mut w = World::new(12, 100.0, rules(), |i| Home { ignores: i % 2 == 0, ..Home::new(0.0, 11.0) });
    w.tick(t(0));
    let out = w.tick(t(5));
    let named: Vec<_> =
        out.iter().filter_map(|o| if let Output::Alarm(Alarm::LimitNotKept { connection, .. }) = o { Some(connection.to_string()) } else { None }).collect();
    assert_eq!(named, ["H000", "H002", "H004", "H006", "H008", "H010"]);
    // The others make up for them, as far as their floors allow: 6 × 11 + 6 × 4,2 kW.
    assert!((w.flow() - 91.2).abs() < 0.1, "{:.1} kW", w.flow());
    for k in 2..24 {
        let out = w.tick(t(5 * k));
        assert!(!out.iter().any(|o| matches!(o, Output::Alarm(Alarm::LimitNotKept { .. }))), "said once");
        assert!((w.flow() - 91.2).abs() < 0.1, "and it stays that way: {:.1} kW", w.flow());
    }
    // They come to their senses.
    w.homes.values_mut().for_each(|h| h.ignores = false);
    let out = w.tick(t(125));
    assert_eq!(out.iter().filter(|o| matches!(o, Output::Alarm(Alarm::LimitKept { .. }))).count(), 6);
}

#[test]
fn a_reduction_that_does_not_arrive_is_asked_of_the_others() {
    for (name, metered, share) in [("total only", 12, false), ("a third metered", 4, false)] {
        let mut w = World::new(12, 100.0, rules(), |i| Home { ignores: i % 2 == 0, metered: i < metered, share, ..Home::new(0.0, 11.0) });
        w.tick(t(0));
        for k in 1..24 {
            w.tick(t(5 * k));
            assert!(k < 3 || w.flow() < 97.0, "{name}, after {} min: {:.1} kW", 5 * k, w.flow());
        }
    }
}

#[test]
fn a_gap_in_the_data_leaves_no_limit_behind() {
    let mut w = World::new(12, 100.0, rules(), |_| Home::new(0.0, 11.0));
    assert!(!commands(&w.tick(t(0))).is_empty());
    for k in 1..40 {
        w.decide(t(5 * k));
    }
    assert_eq!(w.limit("H000"), None);
    w.homes.values_mut().for_each(|h| *h = Home::new(0.0, 1.0));
    assert!(commands(&w.tick(t(200))).is_empty(), "nothing is congested");
}

#[test]
fn a_home_with_solar_power_may_draw_more_than_its_total() {
    let mut w = World::new(1, 100.0, rules(), |_| Home::new(-8.0, 11.0));
    assert!(!w.tick(t(0)).iter().any(|o| matches!(o, Output::Rejected { .. })));
    let at = t(1);
    let reading = Reading::Connection { connection: "H000".into(), total: Kw(30.0), steuve: Some(Kw(20.0)) };
    let out = w.engine.step(Input::Measurements(vec![Measurement { source: "m".into(), at, reading }]), at);
    assert!(matches!(&out[..], [Output::Rejected { reason: Rejection::InconsistentShare, .. }]), "20 kW from an 11 kW wallbox");
}

#[test]
fn an_operators_hold_ends_with_its_order() {
    let mut w = World::new(12, 100.0, rules(), |_| Home::new(0.0, 11.0));
    let order = commands(&w.operator("H000", Some(5.0), t(0)))[0].clone();
    w.engine.step(Input::Ack { connection: "H000".into(), msg: order.msg }, t(0));
    let mut k = 1;
    while t(k) < order.valid_until {
        w.tick(t(k));
        assert_eq!(w.limit("H000"), Some(Kw(5.0)));
        k += 1;
    }
    w.tick(t(k));
    w.tick(t(k + 5));
    let [own, other] = ["H000", "H001"].map(|id| w.limit(id).unwrap().0);
    assert!(own > 6.5 && (own - other).abs() < 0.5, "back among the others: {own} and {other} kW");
}

#[test]
fn no_limit_outlives_its_budget_or_its_rule_set() {
    let plan = RuleSet { max_switch_share: 1.0, ..RuleSet::current_praeventiv(date(2026, 1, 1)) };
    let mut w = World::new(12, 100.0, plan.clone(), |_| Home::new(0.0, 11.0));
    for k in 0..48 {
        for c in commands(&w.tick(t(5 * k))) {
            assert!(c.valid_until <= t(120), "two hours a day (Ziff. 10.5 c): {} at +{}", c.valid_until, 5 * k);
        }
    }
    assert_eq!(w.limit("H000"), None);
    let out = w.operator("H000", Some(4.2), t(240));
    assert!(commands(&out).is_empty() && out.iter().any(|o| matches!(o, Output::Alarm(Alarm::Refused { .. }))), "nor by hand");

    // The last day ends at midnight, 360 minutes from the start.
    let mut w = World::new(12, 100.0, RuleSet { valid_until: Some(date(2026, 1, 15)), ..plan }, |_| Home::new(0.0, 11.0));
    let out = w.tick(t(350));
    assert!(!commands(&out).is_empty() && commands(&out).iter().all(|c| c.valid_until == t(360)));
    w.tick(t(361));
    assert_eq!(w.limit("H000"), None);
}

#[test]
fn a_small_step_down_does_not_wait_while_the_asset_is_congested() {
    let mut w = World::new(20, 130.0, rules(), |_| Home::new(0.9, 11.0));
    w.tick(t(0));
    w.tick(t(5));
    // The households draw a little more: a change below what is otherwise worth an order.
    w.homes.values_mut().for_each(|h| *h = Home::new(1.25, 11.0));
    for k in 2..8 {
        w.tick(t(5 * k));
    }
    assert!(w.flow() <= 0.9 * 130.0, "{:.1} kW", w.flow());
}

#[test]
fn a_limit_eased_too_far_waits_for_the_trigger() {
    // Three cars and a base load that moves; the trigger is at 117 kW.
    let home = |base: f64| move |i: usize| Home::new(base / 12.0, if i < 3 { 11.0 } else { 0.0 });
    let mut w = World::new(12, 130.0, rules(), home(95.0));
    let mut minute = 0;
    let mut hold = |w: &mut World, base: f64, ticks: i64| -> usize {
        for (i, h) in w.homes.values_mut().enumerate() {
            *h = home(base)(i);
        }
        (0..ticks)
            .map(|_| {
                minute += 5;
                commands(&w.tick(t(minute))).iter().filter(|c| c.reason.cause != Cause::Renew).count()
            })
            .sum()
    };
    assert!(hold(&mut w, 95.0, 6) > 0);
    let limited = w.limit("H000").unwrap();
    assert!(hold(&mut w, 75.0, 12) > 0, "less load: the limits ease");
    let eased = w.limit("H000").unwrap();
    assert!(eased > limited, "{limited} to {eased}");
    // The load rises to just below the trigger: above the aim, but nothing is congested.
    let room = 116.0 - 3.0 * eased.0;
    assert_eq!(hold(&mut w, room, 6), 0, "{:.1} kW", w.flow());
    assert!(hold(&mut w, room + 3.0, 1) > 0, "past the trigger they act at once");
}

#[test]
fn a_household_has_five_minutes_to_follow() {
    let mut w = World::new(12, 100.0, rules(), |_| Home { ignores: true, ..Home::new(0.0, 11.0) });
    let not_kept = |out: &[Output]| out.iter().filter(|o| matches!(o, Output::Alarm(Alarm::LimitNotKept { .. }))).count();
    assert!(!commands(&w.tick(t(0))).is_empty());
    for k in 1..5 {
        assert_eq!(not_kept(&w.tick(t(k))), 0, "minute {k}");
    }
    assert_eq!(not_kept(&w.tick(t(6))), 12);
}

#[test]
fn the_others_give_what_is_missing_and_no_more() {
    let mut w = World::new(12, 110.0, rules(), |i| Home { ignores: i % 3 == 0, ..Home::new(0.0, 11.0) });
    for k in 0..24 {
        w.tick(t(5 * k));
    }
    // The aim is 5 % below the trigger of 99 kW.
    assert!((93.0..=99.0).contains(&w.flow()), "{:.1} kW", w.flow());
}

#[test]
fn of_two_readings_that_contradict_each_other_neither_counts() {
    let conns: Vec<_> = (0..20).map(|i| connection(&format!("H{i:03}"), "N1")).collect();
    let mut e = Engine::new(grid(150.0, vec![line("L1", "N1", 150.0)]), conns.clone(), rules()).unwrap();
    let profile = |c: &Connection| Profile { connection: c.id.clone(), total: Kw(6.0), sigma: Kw(12.0), shared: Kw::ZERO, steuve: Kw(5.0) };
    e.step(Input::Profiles(conns.iter().map(profile).collect()), t(0));
    let reading = |asset: &str, kw| Measurement { source: format!("rtu-{asset}"), at: t(0), reading: Reading::Asset { asset: asset.into(), total: Kw(kw) } };
    e.step(Input::Measurements(vec![reading("L1", 90.0), reading("T1", 145.0)]), t(0));
    let out = e.step(Input::Tick, t(0));
    assert_eq!(bad_data(&out).len(), 2, "{out:?}");
    assert!(commands(&out).is_empty());
}

#[test]
fn a_right_station_reading_is_not_refused_for_a_wrong_one() {
    let conns: Vec<_> = (0..20).map(|i| connection(&format!("H{i:03}"), if i % 2 == 0 { "N1" } else { "N2" })).collect();
    // Truly 60 kW on each line; L1 says something else and comes first in every order.
    for (says, named) in [(98.0, "rtu-L1"), (90.0, "rtu-L1")] {
        let mut e = Engine::new(grid(150.0, vec![line("L1", "N1", 90.0), line("L2", "N2", 90.0)]), conns.clone(), rules()).unwrap();
        let profile = |c: &Connection| Profile { connection: c.id.clone(), total: Kw(6.0), sigma: Kw(3.0), shared: Kw::ZERO, steuve: Kw(5.0) };
        e.step(Input::Profiles(conns.iter().map(profile).collect()), t(0));
        let mut readings: Vec<_> = conns
            .iter()
            .step_by(3)
            .map(|c| Measurement {
                source: format!("smgw:{}", c.id),
                at: t(0),
                reading: Reading::Connection { connection: c.id.clone(), total: Kw(6.0), steuve: None },
            })
            .collect();
        for (asset, kw) in [("L1", says), ("L2", 60.0), ("T1", 120.0)] {
            readings.push(Measurement { source: format!("rtu-{asset}"), at: t(0), reading: Reading::Asset { asset: asset.into(), total: Kw(kw) } });
        }
        e.step(Input::Measurements(readings), t(0));
        let out = e.step(Input::Tick, t(0));
        assert!(bad_data(&out).contains(&named), "L1 says {says}: {out:?}");
        assert!(commands(&out).is_empty(), "one lying sensor causes no reduction");
    }
}

#[test]
fn the_transformer_counts_on_the_relief_a_line_already_brings() {
    let conns: Vec<_> = (0..20).map(|i| connection(&format!("H{i:03}"), if i < 10 { "N1" } else { "N2" })).collect();
    let homes: BTreeMap<_, _> = conns.iter().map(|c| (c.id.clone(), Home::new(0.0, 11.0))).collect();
    let alone = World {
        engine: Engine::new(grid(200.0, vec![line("L1", "N1", 1000.0), line("L2", "N2", 1000.0)]), conns.clone(), rules()).unwrap(),
        homes: homes.clone(),
    };
    let behind = World { engine: Engine::new(grid(200.0, vec![line("L1", "N1", 50.0), line("L2", "N2", 1000.0)]), conns, rules()).unwrap(), homes };
    let [alone, behind] = [alone, behind].map(|mut w| {
        w.tick(t(0));
        w
    });
    // 10 × 4,3 kW behind the line leave the others 171 − 43 kW: nobody else is limited.
    assert!(alone.limit("H010").is_some());
    assert!(behind.limit("H000").unwrap() < Kw(4.5));
    assert_eq!(behind.limit("H010"), None);
}

#[test]
fn an_order_is_renewed_only_if_that_makes_it_last_longer() {
    let last_day = RuleSet { valid_until: Some(date(2026, 1, 15)), ..rules() };
    let mut w = World::new(12, 100.0, last_day, |_| Home::new(0.0, 11.0));
    w.tick(t(345));
    let renewed: usize = (346..360).map(|k| commands(&w.tick(t(k))).iter().filter(|c| c.reason.cause == Cause::Renew).count()).sum();
    assert_eq!(renewed, 0, "every order ends at midnight anyway");
}

#[test]
fn two_wallboxes_behind_one_meter_are_relief() {
    let devices = |ids: &[&str]| -> Vec<serde_json::Value> {
        ids.iter()
            .map(|id| {
                serde_json::json!({"id": id, "operator": "op", "kind": "charging-point", "nominal": 11.0, "commissioned": "2025-01-01",
                "participation": {"basis": "standard"}})
            })
            .collect()
    };
    let premises: Vec<_> = (0..10)
        .map(|i| {
            let ids: &[&str] = if i < 5 { &["a", "b"] } else { &["a"] };
            let targets: Vec<_> = ids.iter().map(|d| serde_json::json!({"id": format!("P{i}-{d}"), "mode": "direct", "resource": null, "members": [d]})).collect();
            serde_json::json!({"id": format!("P{i}"), "node": "N1", "area": "A", "postcode": "34117", "fuse": 44.0, "devices": devices(ids), "targets": targets})
        })
        .collect();
    for utopia in [Utopia::Installed, Utopia::Demand] {
        let commissioning = Commissioning::resolve(&serde_json::from_value::<Vec<_>>(serde_json::json!(premises)).unwrap(), rules().grouping).unwrap();
        let mut e = Engine::commissioned(grid(105.0, vec![line("L1", "N1", 1000.0)]), commissioning, rules())
            .unwrap()
            .with_curtailment(Curtailment { utopia, version: "1".into(), ..Default::default() })
            .unwrap();
        let ids: Vec<_> = e.connections().keys().cloned().collect();
        // Every home charges one car at 11 kW.
        e.step(
            Input::Profiles(
                ids.iter().map(|c| Profile { connection: c.clone(), total: Kw(11.0), sigma: Kw(1.0), shared: Kw::ZERO, steuve: Kw(11.0) }).collect(),
            ),
            t(0),
        );
        let mut readings: Vec<_> = ids
            .iter()
            .map(|c| Measurement {
                source: format!("smgw:{c}"),
                at: t(0),
                reading: Reading::Connection { connection: c.clone(), total: Kw(11.0), steuve: Some(Kw(11.0)) },
            })
            .collect();
        readings.push(Measurement { source: "rtu".into(), at: t(0), reading: Reading::Asset { asset: "T1".into(), total: Kw(110.0) } });
        e.step(Input::Measurements(readings), t(0));
        let out = e.step(Input::Tick, t(0));
        assert!(!out.iter().any(|o| matches!(o, Output::Alarm(Alarm::Shortfall { .. }))));
        let limit = |id: &str| e.possible_limit(&id.into()).unwrap_or(Kw(11.0));
        // Whichever of the two charges, it takes its part of the reduction.
        assert!(limit("P0-a") < Kw(11.0) && limit("P0-a") >= Kw(4.2), "{utopia:?}: {}", limit("P0-a"));
        assert_eq!(limit("P0-a"), limit("P9-a"), "{utopia:?}");
    }
}

/// A state follows its own feeder only.
#[test]
fn the_state_of_another_feeder_is_refused() {
    let world = |n| World::new(n, 60.0, rules(), |_| Home::new(1.0, 11.0));
    let state = world(3).engine.state().clone();
    assert!(world(3).engine.resume(state.clone()).is_ok());
    assert!(world(4).engine.resume(state).unwrap_err().to_string().contains("another feeder"));
}
