//! The § 14a rules as tests, one per clause they come from.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use fms_core::model::{Connection, ControlMode, Device, DeviceKind, Grouping, SrId};
use fms_core::rules::{RuleSet, V_EARLIEST, VoltageReference};
use fms_core::units::{Kw, PerUnit};
use jiff::SignedDuration;
use jiff::civil::{Date, date};

const ON: Date = date(2026, 1, 15);

fn dev(id: &str, kind: DeviceKind, kw: f64) -> Device {
    Device {
        participates_from: None,
        operator: String::new(),
        id: id.into(),
        kind,
        nominal: Kw(kw),
        commissioned: date(2025, 1, 1),
        opted_in: false,
        exempt: false,
    }
}

fn conn(mode: ControlMode, devices: Vec<Device>) -> Connection {
    Connection {
        id: "H1".into(),
        resource: None,
        node: "N1".into(),
        mode,
        area: "NB-1".into(),
        postcode: "34117".into(),
        devices,
        relay_only: false,
        failsafe: None,
        failsafe_for: SignedDuration::from_hours(2),
        fuse: Kw(44.0),
    }
}

fn floor(c: &Connection) -> f64 {
    RuleSet::current().floor(c, ON).map(|f| f.total.round_w().0).unwrap_or(-1.0)
}

#[test]
fn steuve_threshold_is_strictly_above_4_2_kw() {
    // Ziff. 2.4.1: Netzanschlussleistung > 4,2 kW.
    assert!(conn(ControlMode::Ems, vec![dev("hp", DeviceKind::HeatPump, 4.2)]).steuve(ON, Grouping::Operator).is_empty());
    assert_eq!(conn(ControlMode::Ems, vec![dev("hp", DeviceKind::HeatPump, 4.3)]).steuve(ON, Grouping::Operator).len(), 1);
}

#[test]
fn heat_pumps_and_cooling_are_grouped_per_connection() {
    // Ziff. 2.4.2: several heat pumps (or cooling units) count as one SteuVE if their sum is above 4,2 kW.
    let c = conn(ControlMode::Ems, vec![dev("hp1", DeviceKind::HeatPump, 3.0), dev("hp2", DeviceKind::HeatPump, 3.0), dev("k1", DeviceKind::Cooling, 2.0)]);
    let s = c.steuve(ON, Grouping::Operator);
    assert_eq!(s.len(), 1, "two heat pumps are one SteuVE; 2 kW of cooling is none");
    assert_eq!(s[0].id, "hp1+hp2");
    assert_eq!(s[0].nominal, Kw(6.0));
}

#[test]
fn only_new_or_opted_in_and_not_exempt_devices_take_part() {
    // Ziff. 3.1.b: commissioned after 31.12.2023; older ones by choice; aa/bb exemptions.
    let mut old = dev("wb", DeviceKind::ChargingPoint, 11.0);
    old.commissioned = date(2023, 12, 31);
    assert!(conn(ControlMode::Ems, vec![old.clone()]).steuve(ON, Grouping::Operator).is_empty());
    old.opted_in = true;
    assert_eq!(conn(ControlMode::Ems, vec![old]).steuve(ON, Grouping::Operator).len(), 1);
    let mut exempt = dev("hp", DeviceKind::HeatPump, 9.0);
    exempt.exempt = true;
    assert!(conn(ControlMode::Ems, vec![exempt]).steuve(ON, Grouping::Operator).is_empty());
}

#[test]
fn direct_floor_is_4_2_kw_or_40_percent_above_11_kw() {
    // Ziff. 4.5.1.
    assert_eq!(floor(&conn(ControlMode::Direct, vec![dev("wb", DeviceKind::ChargingPoint, 11.0)])), 4.2);
    assert_eq!(floor(&conn(ControlMode::Direct, vec![dev("hp", DeviceKind::HeatPump, 15.0)])), 6.0);
    assert_eq!(floor(&conn(ControlMode::Direct, vec![dev("hp", DeviceKind::HeatPump, 15.0), dev("wb", DeviceKind::ChargingPoint, 11.0)])), 10.2);
}

#[test]
fn ems_floor_follows_the_gzf_table() {
    // Ziff. 4.5.2: P_min = 4,2 + (n − 1) · GZF(n) · 4,2.
    let gzf = [(1, 1.0), (2, 0.8), (3, 0.75), (4, 0.7), (5, 0.65), (6, 0.6), (7, 0.55), (8, 0.5), (9, 0.45), (10, 0.45)];
    for (n, g) in gzf {
        let devices = (0..n).map(|i| dev(&format!("wb{i}"), DeviceKind::ChargingPoint, 11.0)).collect();
        let expected = ((4.2 + f64::from(n - 1) * g * 4.2) * 1000.0).round() / 1000.0;
        assert_eq!(floor(&conn(ControlMode::Ems, devices)), expected, "n = {n}");
    }
}

#[test]
fn ems_floor_with_a_large_heat_pump() {
    // Ziff. 4.5.2 Satz 3: max(0,4·ΣP_WP; 0,4·ΣP_Klima) + (n − 1)·GZF·4,2.
    let c = conn(ControlMode::Ems, vec![dev("hp", DeviceKind::HeatPump, 15.0), dev("wb", DeviceKind::ChargingPoint, 11.0)]);
    assert_eq!(floor(&c), 6.0 + 0.8 * 4.2);
    let c = conn(ControlMode::Ems, vec![dev("hp", DeviceKind::HeatPump, 9.0), dev("wb", DeviceKind::ChargingPoint, 11.0)]);
    assert_eq!(floor(&c), 7.56);
}

#[test]
fn no_limit_below_the_floor_for_any_request() {
    let rules = RuleSet::current();
    let mut x: u64 = 7;
    for _ in 0..2000 {
        x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        let n = 1 + (x >> 60) as usize % 5;
        let kinds = [DeviceKind::ChargingPoint, DeviceKind::HeatPump, DeviceKind::Cooling, DeviceKind::Storage];
        let devices = (0..n).map(|i| dev(&format!("d{i}"), kinds[(x >> (i * 3)) as usize % 4], 1.0 + ((x >> (i * 5 + 8)) % 200) as f64 / 10.0)).collect();
        let mode = if x & 1 == 0 { ControlMode::Ems } else { ControlMode::Direct };
        let mut c = conn(mode, devices);
        c.relay_only = x & 2 == 0;
        let requested = Kw(((x >> 20) % 300) as f64 / 10.0 - 5.0);
        if let (Some(f), Some(l)) = (rules.floor(&c, ON), rules.limit(&c, requested, ON)) {
            assert!(l.value() >= f.total.round_w(), "{l:?} below {f:?}");
            assert!(f.total <= c.steuve_nominal(ON, rules.grouping) + Kw(1e-9), "a floor above the installed power: {f:?}");
        }
    }
}

#[test]
fn a_relay_has_one_reduced_state_its_floor() {
    let mut c = conn(ControlMode::Ems, vec![dev("hp", DeviceKind::HeatPump, 9.0), dev("wb", DeviceKind::ChargingPoint, 11.0)]);
    c.relay_only = true;
    let l = RuleSet::current().limit(&c, Kw(15.0), ON).unwrap();
    assert_eq!(l.value(), Kw(7.56));
}

#[test]
fn praeventiv_lasts_24_months_and_never_past_2028() {
    // Ziff. 10.5 a: at most 24 months from first use, and not after 31.12.2028.
    let r = RuleSet::current_praeventiv(date(2026, 3, 1));
    assert!(r.valid_on(date(2028, 2, 29)));
    assert!(!r.valid_on(date(2028, 3, 1)));
    let late = RuleSet::current_praeventiv(date(2028, 1, 1));
    assert!(late.valid_on(date(2028, 12, 31)));
    assert!(!late.valid_on(date(2029, 1, 1)));
    assert_eq!(r.daily_budget, Some(SignedDuration::from_hours(2)));
}

#[test]
fn sr_id_check_digit_matches_the_bdew_example() {
    // BDEW Bildungsvorschrift Ressourcen-ID, checked by rubo4e: the same body as the
    // Bildungsvorschrift's example A113735592 (check digit 5), as an SR-ID with Codetyp C.
    let body = "C113735592";
    let d = SrId::check_digit(body).unwrap();
    assert_eq!(d, 3);
    assert!(format!("{body}{d}").parse::<SrId>().is_ok());
    assert!(format!("{body}{}", (d + 1) % 10).parse::<SrId>().is_err());
    assert!("A1137355925".parse::<SrId>().is_err(), "an SR-ID starts with C");
}

/// FNN Hinweis 2c v1.0, Bild 1: the permitted drop is 10 % of nominal (DIN EN 50160), and control
/// may act from 80 % of it, −8 %.
#[test]
fn voltage_control_never_acts_before_minus_8_percent() {
    let now = RuleSet::current();
    assert!((now.v_trigger() - 0.91).abs() < 1e-12, "90 % of the permitted 10 %");
    let earliest = RuleSet { trigger: 0.8, ..RuleSet::current() };
    assert!((earliest.v_trigger() - V_EARLIEST.0).abs() < 1e-12 && earliest.validate().is_ok());
    let early = RuleSet { v_min: PerUnit(0.93), ..RuleSet::current() };
    assert!(early.validate().unwrap_err().iter().any(|e| e.contains("−8 %")));
    let outside = RuleSet { v_min: PerUnit(0.88), ..RuleSet::current() };
    assert!(outside.validate().unwrap_err().iter().any(|e| e.contains("EN 50160")));
}

/// Constitution IV: a published edition is never edited, and a log finds the edition it names.
#[test]
fn the_published_editions_stay_beside_the_current_one() {
    let first = RuleSet::bk6_22_300();
    assert_eq!((first.name.as_str(), first.valid_from, first.v_min), ("bk6-22-300/netzorientiert", date(2024, 1, 1), PerUnit(0.92)));
    assert_eq!((first.grouping, first.voltage_reference), (Grouping::Connection, VoltageReference::Nominal));
    assert!((first.v_trigger() - 0.928).abs() < 1e-12 && first.validate().is_ok());
    let second = RuleSet::bk6_22_300_fnn_2025_03();
    assert_eq!((second.name.as_str(), second.valid_from), ("bk6-22-300/netzorientiert/fnn-2025-03", date(2025, 3, 1)));
    let like = |of: &RuleSet, r: &RuleSet| RuleSet { name: r.name.clone(), source: r.source.clone(), valid_from: r.valid_from, ..of.clone() };
    assert_eq!(RuleSet { v_min: first.v_min, ..like(&second, &first) }, first, "only the voltage band differs");
    let now = RuleSet::current();
    assert_eq!((now.name.as_str(), now.valid_from), ("bk6-22-300/netzorientiert/2026-12", date(2025, 3, 1)));
    let back = RuleSet { grouping: Grouping::Connection, voltage_reference: VoltageReference::Nominal, ..like(&now, &second) };
    assert_eq!(back, second, "only the grouping and the voltage reference differ");

    let praeventiv = RuleSet::current_praeventiv(date(2026, 1, 1));
    assert!(praeventiv.validate().is_ok());
    assert_eq!((praeventiv.v_min, praeventiv.grouping, praeventiv.voltage_reference), (now.v_min, now.grouping, now.voltage_reference));
    assert_eq!(RuleSet::bk6_22_300_praeventiv(date(2026, 1, 1)).v_min, PerUnit(0.92));
    for r in [&first, &second, &now] {
        assert_eq!(RuleSet::named(&r.name).as_ref(), Some(r));
        assert_eq!(RuleSet::grouping_of(&r.name), r.grouping);
    }
    assert_eq!(RuleSet::named("unknown"), None);
    assert_eq!(RuleSet::grouping_of(&praeventiv.name), Grouping::Operator);
    assert_eq!(RuleSet::grouping_of("bk6-22-300/praeventiv/fnn-2025-03"), Grouping::Connection);
}

#[test]
fn an_unlawful_rule_set_is_refused() {
    assert!(RuleSet::current().validate().is_ok());
    assert!(RuleSet::current_praeventiv(date(2026, 1, 1)).validate().is_ok());
    let low = RuleSet { min_per_device: Kw(0.0), ..RuleSet::current() };
    assert!(low.validate().unwrap_err().iter().any(|e| e.contains("4.5.1")));
    let gzf = RuleSet { gzf: vec![(1, 1.0), (2, 0.1)], ..RuleSet::current() };
    assert!(gzf.validate().is_err());
    let early = RuleSet { trigger: 0.5, ..RuleSet::current() };
    assert!(early.validate().is_err());
    let long = RuleSet { daily_budget: Some(SignedDuration::from_hours(3)), ..RuleSet::current_praeventiv(date(2026, 1, 1)) };
    assert!(long.validate().unwrap_err().iter().any(|e| e.contains("10.5 c")));
    let late = RuleSet { valid_until: Some(date(2029, 6, 30)), ..RuleSet::current_praeventiv(date(2028, 1, 1)) };
    assert!(late.validate().is_err());
    let blind = RuleSet { require_determined: false, ..RuleSet::current() };
    assert!(blind.validate().is_err(), "netzorientiert without a determined state");
}

/// A DSO's more generous floor cannot be computed by metering yet, so it is refused rather
/// than silently reduced to 4,2 kW.
#[test]
fn an_edition_metering_cannot_compute_is_refused() {
    let generous = RuleSet { min_per_device: Kw(5.0), ..RuleSet::current() };
    assert!(generous.validate().unwrap_err().iter().any(|e| e.contains("metering") && e.contains("4.5.1")));
    let threshold = RuleSet { large_thermal: Kw(10.0), ..RuleSet::current() };
    assert!(threshold.validate().unwrap_err().iter().any(|e| e.contains("metering")));
    let share = RuleSet { large_thermal_share: 0.5, ..RuleSet::current() };
    assert!(share.validate().is_ok(), "a higher scaling factor is metering configuration");
}

/// BNetzA on Ziff. 2.4.2: "Bei der Zusammenlegung erfolgt eine betreiberspezifische Betrachtung",
/// for the Mindestbezugsleistung too. Worked by hand from Ziff. 4.5.1 and 4.5.2.
#[test]
fn heat_pumps_are_grouped_by_operator_since_december_2026() {
    let by = |operator: &str, id: &str, kind, kw| Device { operator: operator.into(), ..dev(id, kind, kw) };
    let hp = |operator: &str, kw: f64| by(operator, &format!("{operator}{kw}"), DeviceKind::HeatPump, kw);
    let both = |rules: &RuleSet, devices: &[Device]| {
        [ControlMode::Direct, ControlMode::Ems].map(|m| rules.floor(&conn(m, devices.to_vec()), ON).map(|f| f.total.round_w().0))
    };
    let (now, before) = (RuleSet::current(), RuleSet::bk6_22_300_fnn_2025_03());
    let cooled = |operator, kw| by(operator, "cool", DeviceKind::Cooling, kw);
    for (devices, per_connection, per_operator) in [
        (vec![hp("a", 8.0), hp("b", 8.0)], [Some(6.4), Some(6.4)], [Some(8.4), Some(7.56)]),
        (vec![hp("a", 8.0), hp("a", 8.5)], [Some(6.6), Some(6.6)], [Some(6.6), Some(6.6)]),
        // Two small ones are none; spelled with a space, still one operator.
        (vec![hp("a", 3.0), hp("b", 3.0)], [Some(4.2), Some(4.2)], [None, None]),
        (vec![hp("a", 3.0), hp("a ", 3.0)], [Some(4.2), Some(4.2)], [Some(4.2), Some(4.2)]),
        // Above 11 kW: 0,4 of the larger, and the other with its simultaneity.
        (vec![hp("a", 15.0), hp("b", 12.0)], [Some(10.8), Some(10.8)], [Some(10.8), Some(9.36)]),
        (vec![hp("a", 15.0), hp("b", 12.0), hp("c", 20.0)], [Some(18.8), Some(18.8)], [Some(18.8), Some(14.3)]),
        (vec![hp("a", 15.0), hp("b", 12.0), cooled("a", 20.0)], [Some(18.8), Some(14.16)], [Some(18.8), Some(14.3)]),
    ] {
        let named: Vec<_> = devices.iter().map(|d| (&d.id, d.nominal)).collect();
        assert_eq!(both(&before, &devices), per_connection, "per connection {named:?}");
        assert_eq!(both(&now, &devices), per_operator, "per operator {named:?}");
    }
    let c = conn(ControlMode::Ems, vec![hp("a", 15.0), hp("b", 12.0)]);
    assert!(now.floor(&c, ON).unwrap().explanation.contains("0.4 · 15"), "{:?}", now.floor(&c, ON));
}

/// One computation per rule (umbrella F49): for every mix of up to two devices of each kind
/// across the 4,2 kW and 11 kW edges, of one operator and of two, fms's floor equals metering's,
/// which groups the raw Anlagen itself. Ziff. 4.5 is still checked independently by the clause tests above.
#[test]
fn floors_agree_with_metering() {
    use metering::grid::para14a::{
        Anlage, Para14aConfig, SteuVeFallgruppe as F, mindestleistung_direktansteuerung, mindestleistung_ems, steuerbare_verbrauchseinrichtungen,
    };
    use metering::rust_decimal::Decimal;
    let sizes = [3.0, 4.2, 4.21, 11.0, 11.01, 22.0];
    let kinds = [
        (DeviceKind::HeatPump, F::Waermepumpe),
        (DeviceKind::Cooling, F::Raumkuehlung),
        (DeviceKind::ChargingPoint, F::Ladepunkt),
        (DeviceKind::Storage, F::Stromspeicher),
    ];
    let mut mixes: Vec<Vec<(usize, f64)>> = vec![vec![]];
    for (k, _) in kinds.iter().enumerate() {
        let mut next = Vec::new();
        for mix in &mixes {
            next.push(mix.clone());
            for a in sizes {
                let mut one = mix.clone();
                one.push((k, a));
                next.push(one.clone());
                // A second device of the same kind: 3 kW, under the threshold alone.
                let mut two = one;
                two.push((k, 3.0));
                next.push(two);
            }
        }
        mixes = next;
    }
    let config = Para14aConfig::bk6_22_300();
    let mut compared = 0;
    for (mix, operators) in mixes.iter().flat_map(|m| [(m, 1), (m, 2)]) {
        let devices: Vec<Device> =
            mix.iter().enumerate().map(|(i, (k, kw))| Device { operator: format!("o{}", i % operators), ..dev(&format!("d{i}"), kinds[*k].0, *kw) }).collect();
        let anlagen: Vec<Anlage> =
            (0..).zip(mix).map(|(i, (k, kw))| Anlage::new(kinds[*k].1, Decimal::new((kw * 1000.0) as i64, 3)).with_betreiber(i % operators as u32)).collect();
        let watts = |w: Option<u64>| w.map_or(-1.0, |w| w as f64 / 1000.0);
        let ems = watts(mindestleistung_ems(&anlagen, &config).and_then(|m| m.watts()));
        assert_eq!(floor(&conn(ControlMode::Ems, devices.clone())), ems, "EMS {mix:?}");
        let steuve = steuerbare_verbrauchseinrichtungen(&anlagen).unwrap();
        let direct = if steuve.is_empty() {
            -1.0
        } else {
            steuve.iter().map(|s| watts(mindestleistung_direktansteuerung(s, &config).and_then(|m| m.watts()))).sum::<f64>()
        };
        assert!((floor(&conn(ControlMode::Direct, devices)) - direct).abs() < 1e-9, "direct {mix:?}");
        compared += 1;
    }
    assert!(compared > 10_000, "{compared} mixes");
}
