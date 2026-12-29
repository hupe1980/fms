//! The decision core: allocation, floors, release, dispatch, alarms.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use fms_core::command::Cause;
use fms_core::dispatch::State;
use fms_core::engine::{Alarm, Engine, Input, Output};
use fms_core::grid::{GridSpec, Line, Topology, Transformer};
use fms_core::model::{Connection, ControlMode, Device, DeviceKind};
use fms_core::rules::RuleSet;
use fms_core::state::{Measurement, MeteringSetup, Profile, Reading};
use fms_core::units::Kw;
use jiff::civil::date;
use jiff::{SignedDuration, Timestamp};

fn t(min: i64) -> Timestamp {
    "2026-01-15T17:00:00Z".parse::<Timestamp>().unwrap().saturating_add(SignedDuration::from_mins(min)).unwrap()
}

/// A 100 kVA transformer, one line, `n` EMS households with an 11 kW wallbox each.
fn setup(n: usize, rules: RuleSet) -> (Engine, Vec<Connection>) {
    let grid = GridSpec {
        v_nom_kv: 0.4,
        transformer: Transformer { id: "T1".into(), node: "ONS".into(), rating: Kw(100.0) },
        lines: vec![Line { id: "L1".into(), from: "ONS".into(), to: "N1".into(), rating: Kw(1000.0), r_ohm: 0.0001, x_ohm: 0.0 }],
    };
    let conns: Vec<Connection> = (0..n)
        .map(|i| Connection {
            id: format!("H{i:02}").as_str().into(),
            resource: None,
            node: "N1".into(),
            mode: ControlMode::Ems,
            area: "NB-1".into(),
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
            failsafe: Some(Kw(4.2)),
            failsafe_for: SignedDuration::from_hours(2),
            fuse: Kw(44.0),
        })
        .collect();
    (Engine::new(Topology::new(grid).unwrap(), conns.clone(), rules).unwrap(), conns)
}

/// Every household metered drawing `kw`, all of it the wallbox, plus the transformer.
fn measure(e: &mut Engine, conns: &[Connection], kw: f64, at: Timestamp) -> Vec<Output> {
    measure_at(e, conns, kw, at, at)
}

/// The same, measured at `at` and processed at `now`.
fn measure_at(e: &mut Engine, conns: &[Connection], kw: f64, at: Timestamp, now: Timestamp) -> Vec<Output> {
    let mut ms: Vec<Measurement> = conns
        .iter()
        .map(|c| Measurement {
            source: format!("smgw:{}", c.id),
            at,
            reading: Reading::Connection { connection: c.id.clone(), total: Kw(kw), steuve: Some(Kw(kw)) },
        })
        .collect();
    ms.push(Measurement { source: "rtu:T1".into(), at, reading: Reading::Asset { asset: "T1".into(), total: Kw(kw * conns.len() as f64) } });
    let mut out = e.step(Input::Measurements(ms), now);
    let ps = conns.iter().map(|c| Profile { connection: c.id.clone(), total: Kw(11.0), sigma: Kw(1.0), shared: Kw::ZERO, steuve: Kw(11.0) }).collect();
    out.extend(e.step(Input::Profiles(ps), now));
    out.extend(e.step(Input::Tick, now));
    out
}

fn commands(out: &[Output]) -> Vec<&fms_core::command::Command> {
    out.iter().filter_map(|o| if let Output::Command(c) = o { Some(c) } else { None }).collect()
}

#[test]
fn a_congestion_is_shared_equally_and_never_below_the_floor() {
    let (mut e, conns) = setup(12, RuleSet { max_switch_share: 1.0, ..RuleSet::current() });
    // 12 × 11 kW = 132 kW on a 100 kVA transformer.
    let out = measure(&mut e, &conns, 11.0, t(0));
    let cmds = commands(&out);
    assert_eq!(cmds.len(), 12, "every SteuVE behind the asset takes part");
    let first = cmds[0].limit;
    assert!(cmds.iter().all(|c| c.limit == first), "one depth for all: {:?}", cmds.iter().map(|c| c.limit).collect::<Vec<_>>());
    assert!(cmds.iter().all(|c| c.limit >= c.floor && c.floor == Kw(4.2)));
    // Target: 0,9 · 100 · 0,95 = 85,5 kW → 85,5 / 12 ≈ 7,1 kW each.
    assert!((first.0 * 12.0 - 85.5).abs() < 1.0, "limit {first}");
    let r = &cmds[0].reason;
    assert_eq!(r.cause, Cause::Relieve);
    assert_eq!(r.asset, "T1");
    assert!(r.inputs.iter().any(|i| i.source == "rtu:T1"), "the reason names the measurements");
}

#[test]
fn a_congestion_the_floors_cannot_hold_raises_a_shortfall() {
    let (mut e, conns) = setup(30, RuleSet { max_switch_share: 1.0, ..RuleSet::current() });
    // 30 × 11 = 330 kW; even at 4,2 kW each it is 126 kW — 26 kW above the 100 kVA rating.
    let out = measure(&mut e, &conns, 11.0, t(0));
    assert!(commands(&out).iter().all(|c| c.limit == Kw(4.2)));
    assert!(out.iter().any(|o| matches!(o, Output::Alarm(Alarm::Shortfall { asset, missing }) if asset == "T1" && (missing.0 - 26.0).abs() < 1.0)));
}

#[test]
fn the_return_is_stepwise_then_a_release() {
    let (mut e, conns) = setup(12, RuleSet { max_switch_share: 1.0, ..RuleSet::current() });
    let first = commands(&measure(&mut e, &conns, 11.0, t(0)))[0].limit;
    // Demand falls away: the households now draw 3 kW and the profiles say so.
    let mut limits = vec![first];
    let mut released = false;
    for k in 1..=24 {
        let at = t(5 * k);
        let mut ms: Vec<Measurement> = conns
            .iter()
            .map(|c| Measurement {
                source: format!("smgw:{}", c.id),
                at,
                reading: Reading::Connection { connection: c.id.clone(), total: Kw(3.0), steuve: Some(Kw(3.0)) },
            })
            .collect();
        ms.push(Measurement { source: "rtu:T1".into(), at, reading: Reading::Asset { asset: "T1".into(), total: Kw(36.0) } });
        e.step(Input::Measurements(ms), at);
        e.step(
            Input::Profiles(
                conns.iter().map(|c| Profile { connection: c.id.clone(), total: Kw(3.0), sigma: Kw(0.5), shared: Kw::ZERO, steuve: Kw(3.0) }).collect(),
            ),
            at,
        );
        let out = e.step(Input::Tick, at);
        if let Some(c) = commands(&out).into_iter().find(|c| c.attempt == 1) {
            // Nobody acknowledges anything here: unanswered orders are asked again in between.
            if c.reason.cause == Cause::Renew {
                continue;
            }
            assert_eq!(c.reason.cause, Cause::Restore);
            limits.push(c.limit);
        }
        if out.iter().any(|o| matches!(o, Output::Release(_))) {
            released = true;
            break;
        }
    }
    assert!(limits.len() >= 2, "at least one restore step before the release: {limits:?}");
    assert!(limits.windows(2).all(|w| w[1] > w[0]), "each step restores more: {limits:?}");
    assert!(released, "eventually released");
}

#[test]
fn stale_data_stops_new_reductions_and_says_so() {
    let (mut e, conns) = setup(12, RuleSet::current());
    e.step(
        Input::Profiles(
            conns.iter().map(|c| Profile { connection: c.id.clone(), total: Kw(11.0), sigma: Kw(1.0), shared: Kw::ZERO, steuve: Kw(11.0) }).collect(),
        ),
        t(0),
    );
    let out = e.step(Input::Tick, t(0));
    assert!(commands(&out).is_empty(), "no measurement, no netzorientierte reduction");
    assert!(
        out.iter()
            .any(|o| matches!(o, Output::Alarm(Alarm::NotDeterminable { setup: MeteringSetup::None, share, required }) if *share == 0.0 && *required == 0.7))
    );
}

#[test]
fn an_implausible_transformer_reading_is_refused_and_does_nothing() {
    let (mut e, conns) = setup(12, RuleSet::current());
    let at = t(0);
    let mut ms: Vec<Measurement> = conns
        .iter()
        .map(|c| Measurement {
            source: format!("smgw:{}", c.id),
            at,
            reading: Reading::Connection { connection: c.id.clone(), total: Kw(3.0), steuve: Some(Kw(3.0)) },
        })
        .collect();
    ms.push(Measurement { source: "rtu:T1".into(), at, reading: Reading::Asset { asset: "T1".into(), total: Kw(400.0) } });
    e.step(Input::Measurements(ms), at);
    e.step(
        Input::Profiles(
            conns.iter().map(|c| Profile { connection: c.id.clone(), total: Kw(3.0), sigma: Kw(0.5), shared: Kw::ZERO, steuve: Kw(3.0) }).collect(),
        ),
        at,
    );
    let out = e.step(Input::Tick, at);
    assert!(out.iter().any(|o| matches!(o, Output::Rejected { input, .. } if input.source == "rtu:T1")));
    assert!(commands(&out).is_empty());
    // The same contradiction next cycle is no longer a glitch: someone should look.
    let at = t(5);
    let mut ms: Vec<Measurement> = conns
        .iter()
        .map(|c| Measurement {
            source: format!("smgw:{}", c.id),
            at,
            reading: Reading::Connection { connection: c.id.clone(), total: Kw(3.0), steuve: Some(Kw(3.0)) },
        })
        .collect();
    ms.push(Measurement { source: "rtu:T1".into(), at, reading: Reading::Asset { asset: "T1".into(), total: Kw(400.0) } });
    e.step(Input::Measurements(ms), at);
    let out = e.step(Input::Tick, at);
    assert!(out.iter().any(|o| matches!(o, Output::Alarm(Alarm::Inconsistent { source, cycles: 2 }) if source == "rtu:T1")));
}

#[test]
fn readings_slower_than_the_ticks_still_expose_a_lying_station() {
    let (mut e, conns) = setup(12, RuleSet::current());
    let deliver = |e: &mut Engine, station: f64, minute: i64| {
        let at = t(minute);
        let mut ms: Vec<Measurement> = conns
            .iter()
            .map(|c| Measurement {
                source: format!("smgw:{}", c.id),
                at,
                reading: Reading::Connection { connection: c.id.clone(), total: Kw(3.0), steuve: Some(Kw(3.0)) },
            })
            .collect();
        ms.push(Measurement { source: "rtu:T1".into(), at, reading: Reading::Asset { asset: "T1".into(), total: Kw(station) } });
        e.step(Input::Measurements(ms), at);
        e.step(Input::Tick, at)
    };
    let raised = |out: &[Output]| out.iter().any(|o| matches!(o, Output::Alarm(Alarm::Inconsistent { .. })));
    let cleared = |out: &[Output]| out.iter().any(|o| matches!(o, Output::Alarm(Alarm::InconsistentCleared { source }) if source == "rtu:T1"));
    assert!(!raised(&deliver(&mut e, 400.0, 0)), "once is a glitch");
    for minute in 1..5 {
        let out = e.step(Input::Tick, t(minute));
        assert!(!raised(&out) && !cleared(&out), "a tick without a new reading says nothing");
    }
    assert!(raised(&deliver(&mut e, 400.0, 5)));
    assert!(cleared(&deliver(&mut e, 36.0, 6)));
    assert!(!cleared(&deliver(&mut e, 36.0, 7)), "once");
}

#[test]
fn feed_in_above_the_rating_is_reported_once_until_it_ends() {
    let (mut e, conns) = setup(12, RuleSet::current());
    let mut at_load = |kw: f64, minute| {
        let at = t(minute);
        let mut ms: Vec<Measurement> = conns
            .iter()
            .map(|c| Measurement {
                source: format!("smgw:{}", c.id),
                at,
                reading: Reading::Connection { connection: c.id.clone(), total: Kw(kw), steuve: None },
            })
            .collect();
        ms.push(Measurement { source: "rtu:T1".into(), at, reading: Reading::Asset { asset: "T1".into(), total: Kw(kw * 12.0) } });
        e.step(Input::Measurements(ms), at);
        e.step(Input::Tick, at)
    };
    let feed_in = |out: &[Output]| {
        (
            out.iter().any(|o| matches!(o, Output::Alarm(Alarm::FeedIn { asset }) if asset == "T1")),
            out.iter().any(|o| matches!(o, Output::Alarm(Alarm::FeedInCleared { asset }) if asset == "T1")),
        )
    };
    assert_eq!(feed_in(&at_load(-13.0, 0)), (true, false));
    assert_eq!(feed_in(&at_load(-13.0, 1)), (false, false), "still the same condition");
    assert_eq!(feed_in(&at_load(-2.0, 2)), (false, true));
    assert_eq!(feed_in(&at_load(-13.0, 3)), (true, false));
}

#[test]
fn the_mass_switching_limit_defers_and_reports() {
    let (mut e, conns) = setup(12, RuleSet { max_switch_share: 0.25, ..RuleSet::current() });
    let out = measure(&mut e, &conns, 11.0, t(0));
    assert_eq!(commands(&out).len(), 3);
    assert!(out.iter().any(|o| matches!(o, Output::Alarm(Alarm::Deferred { count: 9 }))));
}

#[test]
fn acknowledgements_retries_and_unknown() {
    let (mut e, conns) = setup(12, RuleSet { max_switch_share: 1.0, ..RuleSet::current() });
    let cmds: Vec<_> = commands(&measure(&mut e, &conns, 11.0, t(0))).into_iter().cloned().collect();
    let (a, b) = (&cmds[0], &cmds[1]);
    e.step(Input::Ack { connection: a.connection.clone(), msg: a.msg }, t(0));
    assert_eq!(e.state_of(&a.connection), State::Confirmed);
    // A stale or foreign acknowledgement is never applied.
    let out = e.step(Input::Ack { connection: b.connection.clone(), msg: a.msg }, t(0));
    assert!(matches!(out[0], Output::IgnoredAck { .. }));
    assert_eq!(e.state_of(&b.connection), State::Commanded);
    // b is never acknowledged: retried, then unknown — and its limit may still be in force.
    let mut retries = 0;
    for k in 1..=12 {
        let out = e.step(Input::Tick, t(k));
        for retry in commands(&out).into_iter().filter(|c| c.connection == b.connection && c.attempt > 1) {
            assert_eq!(retry.decided_at, b.decided_at);
            assert_eq!(retry.valid_until, b.valid_until);
            retries += 1;
        }
    }
    assert_eq!(retries, 2);
    assert_eq!(e.state_of(&b.connection), State::Unknown);
    assert_eq!(e.possible_limit(&b.connection), Some(b.limit));
}

#[test]
fn a_lost_channel_plans_with_the_failsafe_until_it_lapses() {
    let (mut e, conns) = setup(12, RuleSet::current());
    let c = conns[0].id.clone();
    e.step(Input::ChannelLost(c.clone()), t(0));
    assert_eq!(e.state_of(&c), State::Failsafe);
    assert_eq!(e.possible_limit(&c), Some(Kw(4.2)));
    e.step(Input::Tick, t(125));
    assert_eq!(e.possible_limit(&c), None, "after its 2 h the EMS is no longer bound");
    e.step(Input::ChannelRestored(c.clone()), t(130));
    assert_eq!(e.state_of(&c), State::Idle);
}

#[test]
fn an_operator_limit_is_floored_and_attributed() {
    let (mut e, conns) = setup(2, RuleSet::current());
    let out = e.step(Input::Operator { author: "ops:alice".into(), connection: conns[0].id.clone(), limit: Some(Kw(1.0)), note: "test".into() }, t(0));
    let c = commands(&out)[0];
    assert_eq!(c.limit, Kw(4.2));
    assert!(c.at_floor);
    assert_eq!(c.reason.cause, Cause::Operator);
    assert_eq!(c.reason.author.as_deref(), Some("ops:alice"));
}

#[test]
fn a_rule_set_outside_its_validity_commands_nothing() {
    let (mut e, conns) = setup(12, RuleSet::current_praeventiv(date(2020, 1, 1)));
    let out = measure(&mut e, &conns, 11.0, t(0));
    assert!(commands(&out).is_empty());
    assert!(out.iter().any(|o| matches!(o, Output::Alarm(Alarm::RuleSetInactive { .. }))));
}

#[test]
fn old_and_future_measurements_are_not_used() {
    let (mut e, conns) = setup(12, RuleSet::current());
    // Ten minutes old under a five-minute rule set: as good as none.
    let out = measure_at(&mut e, &conns, 11.0, t(-10), t(0));
    assert!(commands(&out).is_empty(), "a stale congestion caused a command");
    assert!(out.iter().any(|o| matches!(o, Output::Alarm(Alarm::NotDeterminable { .. }))));
    // The same values fresh do cause one — so it was the age that stopped it.
    assert!(!commands(&measure(&mut e, &conns, 11.0, t(1))).is_empty());
    // From the future: refused outright.
    let m =
        Measurement { source: "smgw:H00".into(), at: t(10), reading: Reading::Connection { connection: conns[0].id.clone(), total: Kw(3.0), steuve: None } };
    let out = e.step(Input::Measurements(vec![m]), t(0));
    assert!(matches!(&out[0], Output::Rejected { reason: fms_core::state::Rejection::FromTheFuture, .. }));
}

#[test]
fn unknown_connections_are_refused() {
    let (mut e, _) = setup(2, RuleSet::current());
    let m = Measurement { source: "smgw:X".into(), at: t(0), reading: Reading::Connection { connection: "X".into(), total: Kw(3.0), steuve: None } };
    let out = e.step(Input::Measurements(vec![m]), t(0));
    assert!(matches!(&out[0], Output::Rejected { reason: fms_core::state::Rejection::UnknownConnection, .. }));
}

#[test]
fn every_command_ends_by_itself() {
    let (mut e, conns) = setup(12, RuleSet { max_switch_share: 1.0, ..RuleSet::current() });
    let out = measure(&mut e, &conns, 11.0, t(0));
    let duration = RuleSet::current().command_duration;
    assert!(commands(&out).iter().all(|c| c.valid_until == t(0).saturating_add(duration).unwrap()));
}

#[test]
fn an_unknown_asset_is_refused_at_the_door() {
    let (mut e, _) = setup(2, RuleSet::current());
    let m = Measurement { source: "rtu:X".into(), at: t(0), reading: Reading::Asset { asset: "T9".into(), total: Kw(1.0) } };
    let out = e.step(Input::Measurements(vec![m]), t(0));
    assert!(matches!(&out[0], Output::Rejected { reason: fms_core::state::Rejection::UnknownAsset, .. }));
}

#[test]
fn an_undetermined_estimate_does_not_reduce_a_determined_one_does() {
    // No ONS measurement, nine meters in twelve (FNN Table 1: 70 % without a station measurement).
    // With wide profiles the three unmetered connections leave the transformer's σ above FNN 2e
    // although the mean is far above the trigger; with narrow ones the same mean is determined.
    for (sigma, expect) in [(6.0, false), (0.3, true)] {
        let (mut e, conns) = setup(12, RuleSet { max_switch_share: 1.0, ..RuleSet::current() });
        let at = t(0);
        e.step(Input::Measurements(meters(&conns[..9], 11.0, at)), at);
        e.step(
            Input::Profiles(
                conns.iter().map(|c| Profile { connection: c.id.clone(), total: Kw(11.0), sigma: Kw(sigma), shared: Kw::ZERO, steuve: Kw(11.0) }).collect(),
            ),
            at,
        );
        let out = e.step(Input::Tick, at);
        assert_eq!(!commands(&out).is_empty(), expect, "profile σ {sigma} kW");
        assert!(!out.iter().any(|o| matches!(o, Output::Alarm(Alarm::NotDeterminable { .. }))), "75 % meets Table 1");
    }
}

fn meters(conns: &[Connection], kw: f64, at: Timestamp) -> Vec<Measurement> {
    conns
        .iter()
        .map(|c| Measurement {
            source: format!("smgw:{}", c.id),
            at,
            reading: Reading::Connection { connection: c.id.clone(), total: Kw(kw), steuve: Some(Kw(kw)) },
        })
        .collect()
}

fn narrow_profiles(conns: &[Connection]) -> Input {
    Input::Profiles(conns.iter().map(|c| Profile { connection: c.id.clone(), total: Kw(11.0), sigma: Kw(0.3), shared: Kw::ZERO, steuve: Kw(11.0) }).collect())
}

/// FNN Hinweis 2e Table 1 (radial) decides whether a netzorientierte limit may be issued at all —
/// however narrow the estimate's spread looks.
#[test]
fn below_fnn_table_1_nothing_is_limited_and_it_is_said_once() {
    let (mut e, conns) = setup(12, RuleSet { max_switch_share: 1.0, ..RuleSet::current() });
    // One meter in twelve, no station measurement, narrow profiles: not determinable.
    e.step(Input::Measurements(meters(&conns[..1], 11.0, t(0))), t(0));
    e.step(narrow_profiles(&conns), t(0));
    let out = e.step(Input::Tick, t(0));
    assert!(commands(&out).is_empty());
    let alarm = out.iter().find_map(|o| if let Output::Alarm(a @ Alarm::NotDeterminable { .. }) = o { Some(a.clone()) } else { None });
    assert_eq!(alarm, Some(Alarm::NotDeterminable { setup: MeteringSetup::None, share: 0.083, required: 0.7 }));
    assert_eq!(e.view().determination.map(|d| d.met()), Some(false));
    // The next cycle in the same state says nothing new.
    e.step(Input::Measurements(meters(&conns[..1], 11.0, t(1))), t(1));
    let out = e.step(Input::Tick, t(1));
    assert!(!out.iter().any(|o| matches!(o, Output::Alarm(_))), "{out:?}");
    // The transformer and four meters in twelve (33 %, Table 1 asks 30 %): determinable, and acted on.
    let mut ms = meters(&conns[..4], 11.0, t(2));
    ms.push(Measurement { source: "rtu:T1".into(), at: t(2), reading: Reading::Asset { asset: "T1".into(), total: Kw(132.0) } });
    e.step(Input::Measurements(ms), t(2));
    let out = e.step(Input::Tick, t(2));
    assert!(out.iter().any(|o| matches!(o, Output::Alarm(Alarm::Determinable { setup: MeteringSetup::Transformer, .. }))), "{out:?}");
    assert!(!commands(&out).is_empty());
}

#[test]
fn a_refused_transformer_reading_does_not_count_as_a_station_measurement() {
    let (mut e, conns) = setup(12, RuleSet { max_switch_share: 1.0, ..RuleSet::current() });
    // Four meters at 3 kW and a transformer claiming 132 kW: refused as bad data, so the cycle has
    // no station measurement and 33 % is below the 70 % Table 1 asks for then.
    let mut ms = meters(&conns[..4], 3.0, t(0));
    ms.push(Measurement { source: "rtu:T1".into(), at: t(0), reading: Reading::Asset { asset: "T1".into(), total: Kw(132.0) } });
    e.step(Input::Measurements(ms), t(0));
    e.step(
        Input::Profiles(
            conns.iter().map(|c| Profile { connection: c.id.clone(), total: Kw(3.0), sigma: Kw(0.3), shared: Kw::ZERO, steuve: Kw(3.0) }).collect(),
        ),
        t(0),
    );
    let out = e.step(Input::Tick, t(0));
    assert!(out.iter().any(|o| matches!(o, Output::Rejected { .. })));
    assert!(out.iter().any(|o| matches!(o, Output::Alarm(Alarm::NotDeterminable { setup: MeteringSetup::None, .. }))), "{out:?}");
    assert!(commands(&out).is_empty());
}

/// A limit that cannot be renewed because the state became undeterminable ends at its own end
/// time; the next limit is a fresh decision.
#[test]
fn a_missed_renewal_lets_the_limit_expire_and_the_next_is_fresh() {
    let (mut e, conns) = setup(12, RuleSet { max_switch_share: 1.0, ..RuleSet::current() });
    let out = measure(&mut e, &conns, 11.0, t(0));
    let first = commands(&out).into_iter().next().cloned().expect("a limit");
    for c in commands(&out) {
        e.step(Input::Ack { connection: c.connection.clone(), msg: c.msg }, t(0));
    }
    // The station and the meters go silent: every later cycle is below Table 1.
    let mut expired = false;
    let mut minute = 5;
    while t(minute) <= first.valid_until {
        let out = e.step(Input::Tick, t(minute));
        assert!(commands(&out).is_empty(), "renewed without a determined state at minute {minute}");
        expired |= out.iter().any(|o| matches!(o, Output::Transition(tr) if tr.connection == first.connection && tr.why == "expired"));
        minute += 5;
    }
    assert!(expired, "the limit ended by itself");
    assert_eq!(e.state_of(&first.connection), State::Idle);
    let out = measure(&mut e, &conns, 11.0, t(minute));
    let next = commands(&out).into_iter().find(|c| c.connection == first.connection).expect("a fresh limit");
    assert!(next.msg > first.msg && next.decided_at == t(minute) && next.attempt == 1);
}

#[test]
fn an_expired_rule_set_lets_no_operator_command_through() {
    let (mut e, conns) = setup(2, RuleSet::current_praeventiv(date(2020, 1, 1)));
    let out = e.step(Input::Operator { author: "ops:alice".into(), connection: conns[0].id.clone(), limit: Some(Kw(5.0)), note: "test".into() }, t(0));
    assert!(commands(&out).is_empty());
    assert!(out.iter().any(|o| matches!(o, Output::Alarm(Alarm::RuleSetInactive { .. }))));
}

#[test]
fn a_command_during_a_lost_channel_is_recorded_as_held() {
    let (mut e, conns) = setup(12, RuleSet { max_switch_share: 1.0, ..RuleSet::current() });
    e.step(Input::ChannelLost(conns[0].id.clone()), t(0));
    let out = e.step(Input::Operator { author: "ops:alice".into(), connection: conns[0].id.clone(), limit: Some(Kw(5.0)), note: "test".into() }, t(0));
    assert!(out.iter().any(|o| matches!(o, Output::Transition(tr) if tr.why.contains("held"))));
}

/// A tiny deterministic generator for the property tests.
struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }
    fn f(&mut self, max: f64) -> f64 {
        (self.next() % 10_000) as f64 / 10_000.0 * max
    }
}

fn random_inputs(seed: u64, conns: &[Connection]) -> Vec<(Input, Timestamp)> {
    let mut g = Lcg(seed);
    let mut v = Vec::new();
    for k in 0..300i64 {
        let now = t(k);
        let c = &conns[(g.next() as usize) % conns.len()];
        let input = match g.next() % 9 {
            0 | 1 => {
                let mut ms = Vec::new();
                for c in conns {
                    if g.next().is_multiple_of(3) {
                        continue;
                    }
                    let kw = g.f(60.0) - 5.0;
                    let age = (g.next() % 8) as i64;
                    let steuve = if g.next().is_multiple_of(2) { Some(Kw(g.f(kw.max(0.0)))) } else { None };
                    ms.push(Measurement {
                        source: format!("smgw:{}", c.id),
                        at: t(k - age),
                        reading: Reading::Connection { connection: c.id.clone(), total: Kw(kw), steuve },
                    });
                }
                ms.push(Measurement { source: "rtu:T1".into(), at: now, reading: Reading::Asset { asset: "T1".into(), total: Kw(g.f(400.0)) } });
                Input::Measurements(ms)
            }
            2 => {
                let mut ps = Vec::new();
                for c in conns {
                    ps.push(Profile { connection: c.id.clone(), total: Kw(g.f(20.0)), sigma: Kw(g.f(8.0)), shared: Kw::ZERO, steuve: Kw(g.f(15.0)) });
                }
                Input::Profiles(ps)
            }
            3 => Input::Ack { connection: c.id.clone(), msg: fms_core::command::MessageId(g.next() % 400) },
            4 => Input::ChannelLost(c.id.clone()),
            5 => Input::ChannelRestored(c.id.clone()),
            6 => {
                let limit = if !g.next().is_multiple_of(3) { Some(Kw(g.f(30.0) - 5.0)) } else { None };
                Input::Operator { author: "ops:fuzz".into(), connection: c.id.clone(), limit, note: String::new() }
            }
            7 => Input::Refused { connection: c.id.clone(), msg: fms_core::command::MessageId(g.next() % 400), why: "fuzz".into() },
            _ => Input::Tick,
        };
        v.push((input, now));
        v.push((Input::Tick, now));
    }
    v
}

#[test]
fn arbitrary_input_never_panics_and_never_goes_below_a_floor() {
    for seed in 0..40 {
        let (mut e, conns) = setup(12, RuleSet { max_switch_share: 1.0, ..RuleSet::current() });
        for (input, now) in random_inputs(seed, &conns) {
            for o in e.step(input, now) {
                if let Output::Command(c) = o {
                    assert!(c.limit >= c.floor && c.floor >= Kw(4.2), "seed {seed}: {c:?}");
                    assert!(c.valid_until > now);
                }
            }
        }
    }
}

#[test]
fn the_same_inputs_give_the_same_outputs() {
    // Sans-IO means replayable: two engines fed the same sequence agree record for record.
    for seed in 0..10 {
        let (mut a, conns) = setup(12, RuleSet::current());
        let (mut b, _) = setup(12, RuleSet::current());
        for (input, now) in random_inputs(seed, &conns) {
            assert_eq!(a.step(input.clone(), now), b.step(input, now), "seed {seed}");
        }
    }
}

/// Both the left line and its end node have the legal identifier "voltage".
fn voltage_feeder(left_rating: f64) -> Engine {
    let rules = RuleSet { max_switch_share: 1.0, selection: fms_core::rules::Selection::Downstream, ..RuleSet::current() };
    let (_, mut connections) = setup(2, rules.clone());
    connections[0].node = "voltage".into();
    connections[1].node = "west".into();
    let grid = GridSpec {
        v_nom_kv: 0.4,
        transformer: Transformer { id: "T1".into(), node: "root".into(), rating: Kw(1000.0) },
        lines: vec![
            Line { id: "voltage".into(), from: "root".into(), to: "voltage".into(), rating: Kw(left_rating), r_ohm: 1.0, x_ohm: 0.0 },
            Line { id: "L-West".into(), from: "root".into(), to: "west".into(), rating: Kw(1000.0), r_ohm: 1.0, x_ohm: 0.0 },
        ],
    };
    Engine::new(Topology::new(grid).unwrap(), connections, rules).unwrap()
}

fn branch_tick(engine: &mut Engine, minute: i64, left_kw: f64, west_kw: f64) -> Vec<Output> {
    let at = t(minute);
    let meters = [("H00", left_kw), ("H01", west_kw)]
        .into_iter()
        .map(|(id, load)| Measurement {
            source: id.into(),
            at,
            reading: Reading::Connection { connection: id.into(), total: Kw(load), steuve: Some(Kw(load.min(11.0))) },
        })
        .collect();
    engine.step(Input::Measurements(meters), at);
    engine.step(Input::Tick, at)
}

#[test]
fn voltage_evidence_follows_the_selected_node_on_a_branched_feeder() {
    use fms_core::evidence::Log;
    use fms_core::state::CongestionKind;

    let mut engine = voltage_feeder(1000.0);
    // The branches are electrically identical: the stable node order breaks the initial tie.
    let first = branch_tick(&mut engine, 0, 18.0, 18.0);
    let command = commands(&first)[0];
    assert_eq!(command.reason.kind, CongestionKind::Voltage);
    // At first issue there is no load to restore. The voltage controller aims 0.005 p.u. above the trigger.
    assert!((command.reason.needed - (command.reason.limit + 0.005 - command.reason.estimate.mean)).abs() < 1e-12);
    assert_eq!(command.reason.asset, "voltage");
    assert_eq!(command.reason.voltage_node, Some("voltage".into()));
    assert_eq!(command.reason.inputs.len(), 1);
    assert_eq!(command.reason.inputs[0].source, "H00");
    let mut log = Log::new();
    for event in first {
        log.append(t(0), event);
    }

    let second = branch_tick(&mut engine, 1, 3.0, 20.0);
    let west = commands(&second).into_iter().find(|c| c.attempt == 1 && c.connection.0 == "H01").unwrap();
    assert_eq!(west.reason.voltage_node, Some("west".into()));
    assert_eq!(west.reason.inputs.len(), 1);
    assert_eq!(west.reason.inputs[0].source, "H01");
    let congestion = engine.view().congestions.iter().find(|c| c.kind == CongestionKind::Voltage).unwrap();
    assert_eq!(congestion.voltage_node, west.reason.voltage_node);
    assert_eq!(congestion.estimate, west.reason.estimate);
    let released = second
        .iter()
        .find_map(|o| match o {
            Output::Release(r) if r.connection.0 == "H00" => Some(r),
            _ => None,
        })
        .unwrap();
    assert_eq!(released.voltage_node, Some("voltage".into()), "release retains the location of the original order");
    for event in second {
        log.append(t(1), event);
    }

    // A later tie retains the active node, even though it sorts after the other branch.
    for event in branch_tick(&mut engine, 2, 18.0, 18.0) {
        log.append(t(2), event);
    }
    assert_eq!(engine.view().congestions.iter().find(|c| c.kind == CongestionKind::Voltage).unwrap().voltage_node, Some("west".into()));

    let bytes = log.to_jsonl();
    assert_eq!(Log::from_jsonl(&bytes).unwrap().head(), log.head());
    assert!(Log::from_jsonl(&bytes.replacen(r#""voltage_node":"voltage""#, r#""voltage_node":"west""#, 1)).is_err());
}

#[test]
fn a_thermal_asset_named_voltage_has_independent_controller_depth_and_shortfall() {
    use fms_core::state::CongestionKind;

    let mut engine = voltage_feeder(10.0);
    // Only the western node is constrained. Its controller must not activate the left line next tick.
    branch_tick(&mut engine, 0, 3.0, 20.0);
    let repeat = branch_tick(&mut engine, 1, 3.0, 20.0);
    assert!(commands(&repeat).iter().all(|c| c.connection.0 != "H00"));
    assert!(engine.view().congestions.iter().all(|c| c.kind == CongestionKind::Voltage));

    // New worst node on the left. Its line AND its end node now need more relief than is available.
    let out = branch_tick(&mut engine, 2, 22.0, 3.0);
    assert!(out.iter().any(|o| matches!(o, Output::Alarm(Alarm::Shortfall { asset, .. }) if asset == "voltage")));
    assert!(out.iter().any(|o| matches!(o, Output::Alarm(Alarm::VoltageShortfall { node, .. }) if node.0 == "voltage")));
    assert!(out.iter().any(|o| matches!(o, Output::Alarm(Alarm::VoltageShortfallCleared { node }) if node.0 == "west")));
    let thermal = engine.view().congestions.iter().find(|c| c.kind == CongestionKind::Thermal).unwrap();
    assert_eq!(thermal.asset, "voltage");
    assert_eq!(thermal.voltage_node, None);

    let recovered = branch_tick(&mut engine, 3, 3.0, 3.0);
    assert!(recovered.iter().any(|o| matches!(o, Output::Alarm(Alarm::ShortfallCleared { asset }) if asset == "voltage")));
    assert!(recovered.iter().any(|o| matches!(o, Output::Alarm(Alarm::VoltageShortfallCleared { node }) if node.0 == "voltage")));
}

#[test]
fn a_voltage_shortfall_without_controllable_load_records_the_remaining_voltage_deficit() {
    let feeder = voltage_feeder(1000.0);
    let mut connections: Vec<_> = feeder.connections().values().cloned().collect();
    for connection in &mut connections {
        connection.devices.clear();
    }
    let rules = RuleSet::current();
    let min_pu = rules.v_min.0;
    let mut engine = Engine::new(feeder.topology().clone(), connections, rules).unwrap();
    let out = branch_tick(&mut engine, 0, 4.0, 20.0);
    assert!(commands(&out).is_empty());
    let estimate = &engine.view().congestions[0].estimate;
    let missing = out
        .iter()
        .find_map(|o| match o {
            Output::Alarm(Alarm::VoltageShortfall { node, missing_pu }) if node.0 == "west" => Some(*missing_pu),
            _ => None,
        })
        .unwrap();
    assert!((missing.0 - (min_pu - estimate.mean)).abs() < 1e-12);
}

#[test]
fn a_voltage_shortfall_is_only_reported_for_the_area_with_the_matching_voltage_decision() {
    use fms_core::evidence::{Log, Measure, publication};
    use fms_core::state::CongestionKind;
    use fms_core::units::PerUnit;

    let mut engine = voltage_feeder(1000.0);
    let events = branch_tick(&mut engine, 0, 18.0, 18.0);
    let voltage = commands(&events)[0].clone();
    let mut thermal = voltage.clone();
    thermal.connection = "H01".into();
    thermal.reason.kind = CongestionKind::Thermal;
    thermal.reason.voltage_node = None;
    let mut log = Log::new();
    log.append(t(0), Output::Command(voltage));
    log.append(t(0), Output::Command(thermal));
    log.append(t(0), Output::Alarm(Alarm::VoltageShortfall { node: "voltage".into(), missing_pu: PerUnit(0.012) }));
    log.append(t(0), Output::Alarm(Alarm::Shortfall { asset: "voltage".into(), missing: Kw(5.0) }));
    log.append(t(1), Output::Alarm(Alarm::ShortfallCleared { asset: "voltage".into() }));
    log.append(t(70), Output::Alarm(Alarm::VoltageShortfallCleared { node: "voltage".into() }));
    let mut connections: Vec<_> = engine.connections().values().cloned().collect();
    connections[1].area = "thermal-area".into();
    let p = publication(&log, &connections, date(2026, 1, 1), &Default::default());
    assert_eq!(p.rows.len(), 2);
    assert_eq!(p.rows.iter().find(|r| r.area == "NB-1").unwrap().measure, Measure::Netzausbau);
    assert_eq!(p.rows.iter().find(|r| r.area == "thermal-area").unwrap().measure, Measure::KeineMassnahme);
}

#[test]
fn a_historical_voltage_order_keeps_its_original_hash_and_has_no_recorded_node() {
    use fms_core::evidence::Log;
    // Canonical pre-node event and SHA-256 of its unsigned first record.
    let original = concat!(
        r#"{"type":"command","msg":1,"connection":"H00","limit":4.2,"floor":4.2,"at_floor":true,"#,
        r#""decided_at":"2026-01-15T17:00:00Z","valid_until":"2026-01-15T18:00:00Z","regime":"netzorientiert","attempt":1,"#,
        r#""reason":{"cause":"relieve","asset":"voltage","kind":"voltage","limit":0.928,"#,
        r#""estimate":{"mean":0.91,"sd":0.001,"quality":"measured"},"needed":0.023,"#,
        r#""inputs":[{"source":"H00","at":"2026-01-15T17:00:00Z","target":{"connection":"H00"}}],"rule_set":"historical"}}"#,
    );
    let event = Output::from_json(original).unwrap();
    assert!(Output::from_json(&format!("{original} []")).is_err());
    assert!(matches!(&event, Output::Command(c) if c.reason.voltage_node.is_none()));
    let mut log = Log::new();
    log.append(t(0), event);
    assert_eq!(log.head(), "8060cd1b80b0337283154ff19c9e32f15a1291a0253579e225d7f39bb9458bc9");
    assert_eq!(Log::from_jsonl(&log.to_jsonl()).unwrap().head(), log.head());
}

/// Half the households want 11 kW, half 6 kW; both kinds metered, with the transformer.
fn mixed_demand(e: &mut Engine, conns: &[Connection], at: Timestamp) -> Vec<Output> {
    let want = |i: usize| if i < conns.len() / 2 { 11.0 } else { 6.0 };
    let mut ms: Vec<Measurement> = conns
        .iter()
        .enumerate()
        .map(|(i, c)| Measurement {
            source: format!("smgw:{}", c.id),
            at,
            reading: Reading::Connection { connection: c.id.clone(), total: Kw(want(i)), steuve: Some(Kw(want(i))) },
        })
        .collect();
    let sum: f64 = (0..conns.len()).map(want).sum();
    ms.push(Measurement { source: "rtu:T1".into(), at, reading: Reading::Asset { asset: "T1".into(), total: Kw(sum) } });
    let mut out = e.step(Input::Measurements(ms), at);
    let ps = conns
        .iter()
        .enumerate()
        .map(|(i, c)| Profile { connection: c.id.clone(), total: Kw(want(i)), sigma: Kw(0.3), shared: Kw::ZERO, steuve: Kw(want(i)) })
        .collect();
    out.extend(e.step(Input::Profiles(ps), at));
    out.extend(e.step(Input::Tick, at));
    out
}

#[test]
fn a_demand_referenced_rule_keeps_one_lambda_and_names_itself_on_every_limit() {
    use fms_core::curtail::{Curtailment, Utopia};
    let rules = RuleSet { max_switch_share: 1.0, ..RuleSet::current() };
    let rule = Curtailment { utopia: Utopia::Demand, version: "2027-01".into(), ..Curtailment::default() };
    let (e, conns) = setup(16, rules.clone());
    let mut e = e.with_curtailment(rule.clone()).unwrap();
    // 8 × 11 + 8 × 6 = 136 kW on 100 kVA.
    let out = mixed_demand(&mut e, &conns, t(0));
    let cmds = commands(&out);
    assert_eq!(cmds.len(), 16, "everyone shares, the small ones included");
    let want = |id: &fms_core::model::ConnectionId| if conns.iter().position(|c| &c.id == id).unwrap() < 8 { 11.0 } else { 6.0 };
    let lambdas: Vec<f64> = cmds.iter().map(|c| (c.limit.0 - c.floor.0) / (want(&c.connection) - c.floor.0)).collect();
    assert!(lambdas.iter().all(|l| (l - lambdas[0]).abs() < 0.02 && (0.0..1.0).contains(l)), "one λ: {lambdas:?}");
    assert!(cmds.iter().all(|c| c.reason.curtailment.as_deref() == Some(rule.label().as_str())));

    // The default names no rule: the limit already says it is fms's.
    let (mut d, conns) = setup(16, rules);
    let out = mixed_demand(&mut d, &conns, t(0));
    assert!(commands(&out).iter().all(|c| c.reason.curtailment.is_none()));
}

#[test]
fn a_curtailment_rule_with_a_bad_version_is_refused_at_setup() {
    use fms_core::curtail::Curtailment;
    let (e, _) = setup(1, RuleSet::current());
    assert!(e.with_curtailment(Curtailment { version: "a b".into(), ..Curtailment::default() }).is_err());
}

fn busbar(volts: [f64; 3], at: Timestamp) -> Input {
    use fms_core::phases::Phase;
    let one = |(phase, volts)| Measurement { source: "rtu:busbar".into(), at, reading: Reading::Busbar { phase, volts } };
    Input::Measurements(Phase::ALL.into_iter().zip(volts).map(one).collect())
}

fn band(out: &[Output]) -> Vec<&Alarm> {
    out.iter()
        .filter_map(|o| match o {
            Output::Alarm(a @ (Alarm::VoltageBand { .. } | Alarm::VoltageBandCleared { .. })) => Some(a),
            _ => None,
        })
        .collect()
}

#[test]
fn a_low_busbar_alone_is_said_once_and_limits_nobody() {
    use fms_core::engine::BandSide;
    let (mut e, conns) = setup(4, RuleSet::current());
    e.step(busbar([230.0, 205.0, 229.0], t(0)), t(0));
    let out = measure(&mut e, &conns, 1.0, t(0));
    assert!(commands(&out).is_empty());
    let [Alarm::VoltageBand { side: BandSide::Low, phase, estimate, busbar: bus, .. }] = band(&out)[..] else { panic!("{out:?}") };
    assert_eq!(*phase, fms_core::phases::Phase::L2);
    assert!((bus.unwrap().0 - 205.0 / 230.0).abs() < 1e-9);
    assert!((0.87..0.8914).contains(&estimate.mean), "{estimate:?}");

    e.step(busbar([230.0, 205.0, 229.0], t(1)), t(1));
    assert!(band(&measure(&mut e, &conns, 1.0, t(1))).is_empty(), "said once");
    // Just inside is not yet back; nor is silence.
    e.step(busbar([230.0, 208.5, 229.0], t(2)), t(2));
    assert!(band(&measure(&mut e, &conns, 1.0, t(2))).is_empty());
    assert!(band(&measure(&mut e, &conns, 1.0, t(20))).is_empty());
    e.step(busbar([230.0, 226.0, 229.0], t(21)), t(21));
    assert!(matches!(band(&measure(&mut e, &conns, 1.0, t(21)))[..], [Alarm::VoltageBandCleared { side: BandSide::Low }]));

    // Nor does a high one: § 14a limits consumption.
    e.step(busbar([256.0, 230.0, 230.0], t(22)), t(22));
    let out = measure(&mut e, &conns, 1.0, t(22));
    assert!(commands(&out).is_empty());
    assert!(matches!(band(&out)[..], [Alarm::VoltageBand { side: BandSide::High, .. }]));
}

/// The editions published before December 2026 replay as they decided.
#[test]
fn under_the_earlier_editions_a_busbar_reading_changes_no_decision() {
    for volts in [195.0, 230.0, 262.0] {
        let run = |with: bool| {
            let (mut e, conns) = setup(12, RuleSet { max_switch_share: 1.0, ..RuleSet::bk6_22_300_fnn_2025_03() });
            let mut all = Vec::new();
            for m in 0..90 {
                if with {
                    e.step(busbar([volts; 3], t(m)), t(m));
                }
                all.extend(measure(&mut e, &conns, if m < 30 { 11.0 } else { 2.0 }, t(m)));
            }
            all.retain(|o| !matches!(o, Output::Alarm(Alarm::VoltageBand { .. } | Alarm::VoltageBandCleared { .. })));
            all
        };
        let (with, without) = (run(true), run(false));
        assert!(!commands(&without).is_empty(), "the feeder is congested");
        assert_eq!(with, without, "{volts} V");
    }
}

#[test]
fn an_impossible_busbar_voltage_is_refused() {
    let (mut e, _) = setup(1, RuleSet::current());
    for volts in [f64::NAN, f64::INFINITY, -230.0, 0.0, 23.0, 400.0] {
        let out = e.step(busbar([volts; 3], t(0)), t(0));
        assert_eq!(out.iter().filter(|o| matches!(o, Output::Rejected { reason: fms_core::state::Rejection::Implausible, .. })).count(), 3, "{volts}");
    }
}

#[test]
fn a_shared_error_moves_the_unmetered_together_and_no_meter_moves_a_neighbour() {
    let (mut e, conns) = setup(12, RuleSet::current());
    let ps = conns.iter().map(|c| Profile { connection: c.id.clone(), total: Kw(-5.0), sigma: Kw(1.0), shared: Kw(-1.25), steuve: Kw(0.0) }).collect();
    e.step(Input::Profiles(ps), t(0));
    let means = |e: &mut Engine| {
        let mut seen = Vec::new();
        e.tick_with_snapshot(t(0), |s| seen = conns.iter().map(|c| s.unwrap().loads[&c.id].total.mean).collect());
        seen
    };
    // One gateway claims 20 kW of consumption at noon.
    let lie =
        Measurement { source: "smgw:0".into(), at: t(0), reading: Reading::Connection { connection: conns[0].id.clone(), total: Kw(20.0), steuve: None } };
    e.step(Input::Measurements(vec![lie]), t(0));
    let after = means(&mut e);
    assert!(after[1..].iter().all(|m| (m + 5.0).abs() < 1e-9), "{after:?}");
    // The station sees all of them off: every unmetered one follows.
    let station = Measurement { source: "rtu:T1".into(), at: t(0), reading: Reading::Asset { asset: "T1".into(), total: Kw(20.0) } };
    e.step(Input::Measurements(vec![station]), t(0));
    let after = means(&mut e);
    assert!(after[1..].iter().all(|m| m.abs() < 0.6), "{after:?}");
}

/// Every house metered on its own, at `kw` of its index.
fn measure_each(e: &mut Engine, conns: &[Connection], kw: impl Fn(usize) -> f64, now: Timestamp) -> Vec<Output> {
    let each: Vec<f64> = (0..conns.len()).map(kw).collect();
    let mut ms: Vec<Measurement> = conns
        .iter()
        .zip(&each)
        .map(|(c, kw)| Measurement {
            source: format!("smgw:{}", c.id),
            at: now,
            reading: Reading::Connection { connection: c.id.clone(), total: Kw(*kw), steuve: Some(Kw(*kw)) },
        })
        .collect();
    ms.push(Measurement { source: "rtu:T1".into(), at: now, reading: Reading::Asset { asset: "T1".into(), total: Kw(each.iter().sum()) } });
    let mut out = e.step(Input::Measurements(ms), now);
    out.extend(e.step(Input::Tick, now));
    out
}

/// Three of twelve never answer and keep drawing: the others go deeper until the station is relieved.
#[test]
fn silent_resources_are_no_relief_and_the_others_make_up_for_them() {
    let (mut e, conns) = setup(12, RuleSet { max_switch_share: 1.0, ..RuleSet::current() });
    let mut out = measure(&mut e, &conns, 11.0, t(0));
    let mut draws = vec![11.0; 12];
    let mut given_up = false;
    for minute in 1..=30 {
        for c in commands(&out).into_iter().cloned().collect::<Vec<_>>() {
            let k = conns.iter().position(|x| x.id == c.connection).unwrap();
            if k >= 3 {
                draws[k] = c.limit.0;
                e.step(Input::Ack { connection: c.connection, msg: c.msg }, t(minute));
            }
        }
        out = measure_each(&mut e, &conns, |k| draws[k], t(minute));
        given_up |= out.iter().any(|o| matches!(o, Output::Transition(x) if x.connection == conns[0].id && x.to == State::Unknown));
    }
    assert!(given_up, "the silence was noticed");
    let total: f64 = draws.iter().sum();
    assert!(total <= 86.0, "still {total:.1} kW on the station; the target is 85.5");
    assert!(draws[3..].iter().all(|kw| (kw - draws[3]).abs() < 1e-9 && *kw >= 4.2), "{draws:?}");
}

/// Every limit was applied and every confirmation lost: the load that would come back still counts,
/// so nothing is released into the congestion.
#[test]
fn an_unconfirmed_limit_still_counts_the_load_that_comes_back() {
    let (mut e, conns) = setup(12, RuleSet { max_switch_share: 1.0, ..RuleSet::current() });
    let first = measure(&mut e, &conns, 11.0, t(0));
    let limit = commands(&first)[0].limit;
    let mut given_up = false;
    for minute in 1..=44 {
        let out = measure_each(&mut e, &conns, |_| limit.0, t(minute));
        assert!(!out.iter().any(|o| matches!(o, Output::Release(_))), "released at minute {minute}");
        assert!(commands(&out).iter().all(|c| c.limit <= limit), "stepped back at minute {minute}");
        given_up |= out.iter().any(|o| matches!(o, Output::Transition(x) if x.to == State::Unknown));
    }
    assert!(given_up, "the silence was noticed");
}

/// A refusal ends the limit at once; the next order to that resource waits five minutes.
#[test]
fn a_refusing_resource_is_not_asked_on_every_cycle() {
    let (mut e, conns) = setup(12, RuleSet { max_switch_share: 1.0, ..RuleSet::current() });
    let mut out = measure(&mut e, &conns, 11.0, t(0));
    let mut asked = Vec::new();
    for minute in 0..=11 {
        if let Some(c) = commands(&out).into_iter().find(|c| c.connection == conns[0].id).cloned() {
            asked.push(minute);
            e.step(Input::Refused { connection: c.connection.clone(), msg: c.msg, why: "unable".into() }, t(minute));
            assert_eq!(e.state_of(&c.connection), State::Idle);
            assert_eq!(e.possible_limit(&c.connection), None);
        }
        out = measure_each(&mut e, &conns, |_| 11.0, t(minute + 1));
    }
    assert_eq!(asked, [0, 5, 10]);
}

/// A release nobody confirmed leaves its limit possible until the release is confirmed or the limit ends.
#[test]
fn an_unconfirmed_release_leaves_its_limit_possible() {
    let (mut e, conns) = setup(12, RuleSet::current());
    let (a, b) = (&conns[0].id, &conns[1].id);
    let operate = |e: &mut Engine, c: &fms_core::model::ConnectionId, limit| {
        e.step(Input::Operator { author: "op".into(), connection: c.clone(), limit, note: "test".into() }, t(0))
    };
    let mut releases = Vec::new();
    for c in [a, b] {
        operate(&mut e, c, Some(Kw(5.0)));
        let out = operate(&mut e, c, None);
        releases.push(out.iter().find_map(|o| if let Output::Release(r) = o { Some(r.msg) } else { None }).unwrap());
        assert_eq!(e.state_of(c), State::Idle);
        assert_eq!(e.possible_limit(c), Some(Kw(5.0)));
    }
    let out = e.step(Input::Ack { connection: a.clone(), msg: releases[0] }, t(1));
    assert!(out.is_empty(), "{out:?}");
    assert_eq!(e.possible_limit(a), None);
    e.step(Input::Tick, t(59));
    assert_eq!(e.possible_limit(b), Some(Kw(5.0)));
    e.step(Input::Tick, t(60));
    assert_eq!(e.possible_limit(b), None, "the limit's own end time passed");
}

/// An order that is refused or never leaves changes nothing at the home: the limit it was to
/// replace still applies, is counted, stands until the next order may go, and is released.
#[test]
fn the_earlier_limit_survives_a_refused_replacement() {
    let (mut e, conns) = setup(12, RuleSet { max_switch_share: 1.0, ..RuleSet::current() });
    let id = &conns[0].id;
    let out = measure(&mut e, &conns, 11.0, t(0));
    let first = commands(&out)[0].clone();
    for c in commands(&out) {
        e.step(Input::Ack { connection: c.connection.clone(), msg: c.msg }, t(0));
    }
    // By hand, below the automatic limit; refused.
    let refuse = |e: &mut Engine, minute| {
        let out = e.step(Input::Operator { author: "op".into(), connection: id.clone(), limit: Some(Kw(5.0)), note: "test".into() }, t(minute));
        let deeper = commands(&out)[0].msg;
        e.step(Input::Refused { connection: id.clone(), msg: deeper, why: "unable".into() }, t(minute))
    };
    let out = refuse(&mut e, 1);
    assert!(matches!(&out[0], Output::Transition(x) if x.to == State::Confirmed && x.msg == Some(first.msg)), "{out:?}");
    assert_eq!(e.possible_limit(id), Some(first.limit));
    // The home keeps the first limit while the others are asked for more: nothing goes to it yet.
    let out = measure(&mut e, &conns, 8.5, t(2));
    assert!(commands(&out).iter().all(|c| &c.connection != id), "{out:?}");
    // An operator's release reaches it.
    let out = e.step(Input::Operator { author: "op".into(), connection: id.clone(), limit: None, note: "test".into() }, t(3));
    assert!(out.iter().any(|o| matches!(o, Output::Release(r) if &r.connection == id)), "{out:?}");

    // An unanswered limit comes back as unanswered; one past its end does not come back.
    let (mut e, _) = setup(12, RuleSet::current());
    let operate =
        |e: &mut Engine, minute| e.step(Input::Operator { author: "op".into(), connection: id.clone(), limit: Some(Kw(6.0)), note: "test".into() }, t(minute));
    operate(&mut e, 0);
    refuse(&mut e, 1);
    assert_eq!((e.state_of(id), e.possible_limit(id)), (State::Unknown, Some(Kw(6.0))));
    let out = operate(&mut e, 2);
    let msg = commands(&out)[0].msg;
    e.step(Input::Refused { connection: id.clone(), msg, why: "unable".into() }, t(61));
    assert_eq!((e.state_of(id), e.possible_limit(id)), (State::Idle, None));
}
