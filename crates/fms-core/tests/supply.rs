//! Voltage decided on the supply customers get: the measured busbar less the feeder's drop.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use fms_core::command::{Command, ReadingTarget};
use fms_core::engine::{Alarm, Engine, Input, Output};
use fms_core::grid::{GridSpec, Line, Topology, Transformer};
use fms_core::model::{Connection, ConnectionId, ControlMode, Device, DeviceKind};
use fms_core::phases::Phase;
use fms_core::rules::RuleSet;
use fms_core::state::{Measurement, Reading};
use fms_core::units::Kw;
use jiff::civil::date;
use jiff::{SignedDuration, Timestamp};

const HOMES: usize = 10;
/// Ω. Ten homes at 10 kW lower the voltage at their node by 10 % of nominal, at 4,2 kW by 4,2 %.
const R_OHM: f64 = 0.16;
/// One phase-to-neutral volt in p.u.
const PU: f64 = 230.0;

fn t(min: i64) -> Timestamp {
    "2026-01-15T17:00:00Z".parse::<Timestamp>().unwrap().saturating_add(SignedDuration::from_mins(min)).unwrap()
}

/// Ten metered homes at the end of one line, each with an 11 kW wallbox that keeps its limit.
struct Feeder {
    engine: Engine,
    ids: Vec<ConnectionId>,
    kw: f64,
}

impl Feeder {
    fn new(rules: RuleSet, kw: f64) -> Feeder {
        let grid = GridSpec {
            v_nom_kv: 0.4,
            transformer: Transformer { id: "T1".into(), node: "ONS".into(), rating: Kw(1000.0) },
            lines: vec![Line { id: "L1".into(), from: "ONS".into(), to: "end".into(), rating: Kw(1000.0), r_ohm: R_OHM, x_ohm: 0.0 }],
        };
        let conns: Vec<_> = (0..HOMES)
            .map(|i| Connection {
                id: format!("H{i:02}").as_str().into(),
                resource: None,
                node: "end".into(),
                mode: ControlMode::Ems,
                area: "NB-1".into(),
                postcode: "34117".into(),
                devices: vec![Device {
                    participates_from: None,
                    operator: "op".into(),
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
            })
            .collect();
        let ids = conns.iter().map(|c| c.id.clone()).collect();
        let rules = RuleSet { max_switch_share: 1.0, ..rules };
        Feeder { engine: Engine::new(Topology::new(grid).unwrap(), conns, rules).unwrap(), ids, kw }
    }

    fn draws(&self, id: &ConnectionId) -> f64 {
        self.engine.possible_limit(id).map_or(self.kw, |l| self.kw.min(l.0))
    }

    /// What the homes get from a busbar at `bus` p.u.: the exact flow over one resistance.
    fn supply(&self, bus: f64) -> f64 {
        Self::drop(bus, self.ids.iter().map(|id| self.draws(id)).sum())
    }

    fn drop(bus: f64, kw: f64) -> f64 {
        (0..50).fold(bus, |v, _| bus - R_OHM * kw * 1000.0 / 160_000.0 / v)
    }

    /// One cycle; `bus` in p.u. per phase, when the station reports it. Every order is acknowledged.
    fn tick(&mut self, minute: i64, bus: Option<[f64; 3]>) -> Vec<Output> {
        let at = t(minute);
        let mut readings: Vec<_> = self
            .ids
            .iter()
            .map(|id| {
                let kw = Kw(self.draws(id));
                Measurement { source: format!("smgw:{id}"), at, reading: Reading::Connection { connection: id.clone(), total: kw, steuve: Some(kw) } }
            })
            .collect();
        for (phase, pu) in Phase::ALL.into_iter().zip(bus.into_iter().flatten()) {
            readings.push(Measurement { source: "rtu:busbar".into(), at, reading: Reading::Busbar { phase, volts: pu * PU } });
        }
        let mut out = self.engine.step(Input::Measurements(readings), at);
        restart(&mut self.engine);
        out.extend(self.engine.step(Input::Tick, at));
        for (connection, msg) in commands(&out).iter().map(|c| (c.connection.clone(), c.msg)).collect::<Vec<_>>() {
            self.engine.step(Input::Ack { connection, msg }, at);
        }
        out
    }

    fn limit(&self) -> Option<Kw> {
        self.engine.possible_limit(&self.ids[0])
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

fn before() -> RuleSet {
    RuleSet::bk6_22_300_fnn_2025_03()
}

/// Kilowatts per home that lower a nominal supply to `pu`.
fn load_for(pu: f64) -> f64 {
    (1.0 - pu) * 160.0 / R_OHM / HOMES as f64
}

/// At a station above nominal the feeder's drop alone limits customers who have enough voltage.
#[test]
fn a_high_station_spares_customers_a_limit() {
    let kw = load_for(0.90);
    let mut old = Feeder::new(before(), kw);
    let out = old.tick(0, Some([1.02; 3]));
    assert!(!commands(&out).is_empty(), "the feeder's drop alone crosses −9 %");
    let mut now = Feeder::new(RuleSet::current(), kw);
    for k in 0..12 {
        assert!(commands(&now.tick(5 * k, Some([1.02; 3]))).is_empty());
    }
    assert!(now.supply(1.02) > 0.91, "{}", now.supply(1.02));
    assert!(!commands(&Feeder::new(RuleSet::current(), kw).tick(0, None)).is_empty(), "without a reading, as before");
    assert!(!commands(&Feeder::new(RuleSet::current(), kw).tick(0, Some([0.0, 1.02, 1.02]))).is_empty(), "nor with only two phases");
}

/// At a station below nominal the drop alone leaves customers under the band.
#[test]
fn a_low_station_is_limited_in_time_and_only_as_far_as_needed() {
    let kw = load_for(0.93);
    let bus = [0.99, 0.965, 0.98];
    let mut old = Feeder::new(before(), kw);
    assert!(commands(&old.tick(0, Some(bus))).is_empty());
    assert!(old.supply(0.965) < 0.90, "a customer below the band: {}", old.supply(0.965));

    let mut now = Feeder::new(RuleSet::current(), kw);
    let out = now.tick(0, Some(bus));
    let c = commands(&out)[0];
    let b = c.reason.busbar.unwrap();
    assert_eq!((b.phase, c.reason.voltage_node.as_ref().unwrap().0.as_str()), (Phase::L2, "end"));
    assert!((b.pu - 0.965).abs() < 1e-9 && (c.reason.estimate.mean - Feeder::drop(0.965, kw * HOMES as f64)).abs() < 0.004, "{:?}", c.reason);
    let busbars = c.reason.inputs.iter().filter(|i| matches!(i.target, ReadingTarget::Busbar(_))).count();
    assert_eq!((busbars, c.reason.inputs.len()), (3, 3 + HOMES), "the reason names every reading it rests on");
    for k in 1..24 {
        now.tick(5 * k, Some(bus));
        let v = now.supply(0.965);
        assert!((0.905..0.925).contains(&v), "minute {}: {v}", 5 * k);
    }
    assert!(now.limit().unwrap() > Kw(4.2), "no deeper than needed: {:?}", now.limit());
    // The station recovers: stepwise back, then a release.
    for k in 24..60 {
        now.tick(5 * k, Some([1.01; 3]));
    }
    assert_eq!(now.limit(), None);
}

/// A busbar at the trigger by itself: even an unloaded feeder would not help, so only the drop
/// the feeder adds justifies a limit. The operator is told where the cause lies.
#[test]
fn a_cause_above_the_feeder_limits_nobody() {
    let mut f = Feeder::new(RuleSet::current(), load_for(0.95));
    let out = f.tick(0, Some([0.905; 3]));
    assert!(commands(&out).is_empty());
    let told = out.iter().find_map(|o| if let Output::Alarm(Alarm::VoltageBand { busbar, .. }) = o { *busbar } else { None });
    assert!((told.unwrap().0 - 0.905).abs() < 1e-9);
    // Barely above: still not. Clearly above: the feeder can help, and does.
    assert!(commands(&f.tick(5, Some([0.915; 3]))).is_empty());
    assert!(!commands(&f.tick(10, Some([0.925; 3]))).is_empty());

    // Where the feeder's own drop is too much, the limit is the one it always was.
    let (mut low, mut none) = (Feeder::new(RuleSet::current(), 11.0), Feeder::new(RuleSet::current(), 11.0));
    let (a, b) = (low.tick(0, Some([0.905; 3])), none.tick(0, None));
    assert!(!commands(&a).is_empty());
    assert_eq!(commands(&a), commands(&b));
}

/// A reading that goes missing while its limit holds: nothing changes, nothing is renewed, and
/// after the orders' end the feeder's own drop decides again.
#[test]
fn a_lost_reading_leaves_the_limits_to_their_end() {
    let bus = Some([0.965; 3]);
    let mut f = Feeder::new(RuleSet::current(), load_for(0.93));
    f.tick(0, bus);
    let held = f.limit();
    assert!(held.is_some());
    for minute in 6..60 {
        let out = f.tick(minute, None);
        assert!(commands(&out).is_empty() && !out.iter().any(|o| matches!(o, Output::Release(_))), "minute {minute}: {out:?}");
        assert_eq!(f.limit(), held, "minute {minute}");
    }
    for minute in 60..70 {
        assert!(commands(&f.tick(minute, None)).is_empty());
        assert_eq!(f.limit(), None);
    }
    // Back in time, it goes on as before.
    let mut f = Feeder::new(RuleSet::current(), load_for(0.93));
    f.tick(0, bus);
    for minute in 6..20 {
        f.tick(minute, None);
    }
    f.tick(20, bus);
    assert_eq!(f.limit(), held);
}

/// A tap changer that hunts: the limit follows it down at once and comes back at most once in a
/// quarter of an hour (Ziff. 4.3, FNN Hinweis 2c), however often the busbar moves.
#[test]
fn a_hunting_tap_does_not_make_limits_flutter() {
    let mut f = Feeder::new(RuleSet::current(), load_for(0.93));
    let (mut back, mut before) = (Vec::new(), None);
    for minute in 0..240 {
        let bus = if (minute / 3) % 2 == 0 { 0.965 } else { 0.985 };
        f.tick(minute, Some([bus; 3]));
        if f.limit().map_or(f64::INFINITY, |l| l.0) > before.unwrap_or(f64::INFINITY) {
            back.push(minute);
        }
        before = f.limit().map(|l| l.0);
        assert!(f.supply(bus) > 0.90, "minute {minute}: {}", f.supply(bus));
    }
    assert!(back.windows(2).all(|w| w[1] - w[0] >= 15), "stepped back at {back:?}");
}
