//! Offline commissioning acceptance at the CLI and engine boundaries.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use fms_core::{
    commission::{Commissioning, Premises},
    prelude::*,
};
use jiff::{Timestamp, civil::date};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command as Process, Output as ProcessOutput},
};

fn fixture() -> Value {
    serde_json::from_slice(fms_adapters::feeder_export::MIXED_FEEDER).unwrap()
}
fn layout(v: &Value) -> Result<Commissioning, String> {
    layout_by(v, RuleSet::current().grouping)
}

fn layout_by(v: &Value, grouping: Grouping) -> Result<Commissioning, String> {
    let sites: Vec<Premises> = serde_json::from_value(v["connections"].clone()).map_err(|e| e.to_string())?;
    Commissioning::resolve(&sites, grouping)
}
fn engine(v: &Value) -> Engine {
    let topo = Topology::new(serde_json::from_value(v["grid"].clone()).unwrap()).unwrap();
    Engine::commissioned(topo, layout(v).unwrap(), RuleSet::current()).unwrap()
}
fn cli(command: &str, v: &Value, args: &[&str], dir: &Path) -> ProcessOutput {
    let path = dir.join("export.json");
    fs::write(&path, serde_json::to_vec(v).unwrap()).unwrap();
    Process::new(env!("CARGO_BIN_EXE_fmsd")).arg(command).arg(path).args(args).output().unwrap()
}
fn report(v: &Value, on: jiff::civil::Date) -> Value {
    let l = layout(v).unwrap();
    serde_json::to_value(l.preview(&RuleSet::current(), on)).unwrap()
}

#[test]
fn one_meter_two_target_floors_and_isolated_acknowledgements() {
    let mut v = fixture();
    let day = date(2026, 1, 15);
    let original = report(&v, day);
    let targets = &original["targets"];
    assert_eq!(targets[0]["floor"]["total"], 4.2);
    assert_eq!(targets[1]["floor"]["total"], 7.56);
    v["connections"][0]["devices"].as_array_mut().unwrap().reverse();
    v["connections"][0]["targets"].as_array_mut().unwrap().reverse();
    assert_eq!(report(&v, day), original);

    let mut e = engine(&v);
    let at: Timestamp = "2026-01-15T17:00:00Z".parse().unwrap();
    assert_eq!(e.connections().len(), 1);
    assert_eq!(e.targets().len(), 2);
    let mut order = |id: &str| {
        let events = e.step(Input::Operator { author: "test".into(), connection: id.into(), limit: Some(Kw::ZERO), note: "floor".into() }, at);
        events.into_iter().find_map(|event| if let Output::Command(c) = event { Some(c) } else { None }).unwrap()
    };
    let direct = order("bay-1");
    let ems = order("ems-1");
    assert_eq!(direct.limit, Kw(4.2));
    assert_eq!(ems.limit, Kw(7.56));
    assert_eq!(ems.assignment.unwrap().premises, ConnectionId::from("H1"));
    for (target, msg) in [("ems-1", direct.msg), ("H1", ems.msg)] {
        let wrong = e.step(Input::Ack { connection: target.into(), msg }, at);
        assert!(matches!(wrong.as_slice(), [Output::IgnoredAck { .. }]));
    }
    e.step(Input::Ack { connection: "bay-1".into(), msg: direct.msg }, at);
    assert_eq!(e.state_of(&"bay-1".into()), State::Confirmed);
    assert_eq!(e.state_of(&"ems-1".into()), State::Commanded);
}

#[test]
fn commissioned_limit_and_release_keep_their_original_registration() {
    let id = ConnectionId::from("ems-1");
    let at = "2026-01-15T17:00:00Z".parse().unwrap();
    for registered in [true, false] {
        let mut v = fixture();
        if !registered {
            v["connections"][0]["targets"][1].as_object_mut().unwrap().remove("resource");
        }
        let mut engine = engine(&v);
        let mut destination = engine.targets()[&id].clone();
        let body = "C123456789";
        let foreign = SrId::from_base(body).unwrap();
        for limit in [Some(Kw(9.0)), None] {
            let events = engine.step(Input::Operator { author: "test".into(), connection: id.clone(), limit, note: String::new() }, at);
            let event = events.iter().find(|e| matches!(e, Output::Command(_) | Output::Release(_))).unwrap();
            let assignment = match event {
                Output::Command(c) => c.assignment.as_ref(),
                Output::Release(r) => r.assignment.as_ref(),
                _ => None,
            }
            .unwrap();
            assert_eq!(assignment.premises, ConnectionId::from("H1"));
            assert_eq!(assignment.resource, engine.targets()[&id].resource);
            destination.resource.clone_from(&assignment.resource);
            assert_eq!(fms_adapters::msb::Order::new(event, &destination, at).is_ok(), registered);
            destination.resource = Some(foreign.clone());
            assert!(fms_adapters::msb::Order::new(event, &destination, at).is_err());
        }
    }
}

#[test]
fn a_direct_release_cannot_be_routed_as_an_ems_release() {
    let mut v = fixture();
    let id = ConnectionId::from("bay-1");
    v["connections"][0]["targets"][0]["resource"] = v["connections"][0]["targets"][1]["resource"].take();
    let mut engine = engine(&v);
    let mut destination = engine.targets()[&id].clone();
    destination.mode = ControlMode::Ems;
    let at = "2026-01-15T17:00:00Z".parse().unwrap();
    let input = |limit| Input::Operator { author: "test".into(), connection: id.clone(), limit, note: String::new() };
    engine.step(input(Some(Kw(5.0))), at);
    let events = engine.step(input(None), at);
    let release = events.iter().find(|e| matches!(e, Output::Release(_))).unwrap();
    assert!(fms_adapters::msb::Order::new(release, &destination, at).is_err());
}

#[test]
fn grouped_thermal_devices_and_ambiguous_membership() {
    let mut v = fixture();
    let site = &mut v["connections"][0];
    for d in site["devices"].as_array_mut().unwrap().iter_mut().skip(1) {
        d["kind"] = json!("heat-pump");
        d["nominal"] = json!(3);
    }
    let preview = report(&v, date(2026, 1, 15));
    assert_eq!(preview["targets"][1]["units"].as_array().unwrap().len(), 1);
    assert_eq!(preview["targets"][1]["floor"]["total"], 4.2);
    let mut siblings = v.clone();
    siblings["connections"][0]["devices"][2]["operator"] = json!("another-operator");
    // Two operators' 3 kW are two groups under the threshold; earlier editions made them one SteuVE.
    assert!(layout(&siblings).unwrap_err().contains("ineligible"));
    assert!(layout_by(&siblings, Grouping::Connection).is_ok());
    for i in [1, 2] {
        siblings["connections"][0]["devices"][i]["nominal"] = json!(8);
    }
    let preview = report(&siblings, date(2026, 1, 15));
    assert_eq!(preview["targets"][1]["units"].as_array().unwrap().len(), 2);
    assert_eq!(preview["targets"][1]["floor"]["total"], 7.56);
    let mut lone = siblings.clone();
    lone["connections"][0]["devices"][1]["nominal"] = json!(3);
    lone["connections"][0]["devices"].as_array_mut().unwrap().truncate(2);
    lone["connections"][0]["targets"][1]["members"] = json!([lone["connections"][0]["devices"][1]["id"]]);
    // A lone 3 kW heat pump is under the 4.2 kW threshold.
    assert!(layout(&lone).unwrap_err().contains("ineligible"));
    let mut split = v.clone();
    split["connections"][0]["targets"][1]["members"] = json!(["WB-a"]);
    split["connections"][0]["targets"].as_array_mut().unwrap().push(json!({"id":"other","mode":"direct","members":["WB-b"]}));
    assert!(layout(&split).unwrap_err().contains("split across targets"));
    let mut duplicate_resource = fixture();
    duplicate_resource["connections"][0]["targets"][0]["resource"] = json!("C1137355923");
    assert!(layout(&duplicate_resource).unwrap_err().contains("duplicate market resource"));
    let mut direct = fixture();
    direct["connections"][0]["targets"][1]["mode"] = json!("direct");
    assert!(layout(&direct).unwrap_err().contains("exactly one"));

    let dir = tempfile::tempdir().unwrap();
    let mut inventory_only = v.clone();
    inventory_only.as_object_mut().unwrap().remove("rows");
    assert!(cli("commission", &inventory_only, &["--on", "2026-01-15"], dir.path()).status.success());
    assert!(!cli("replay-input", &inventory_only, &[], dir.path()).status.success());
    inventory_only["schema_version"] = json!(1);
    let old = cli("commission", &inventory_only, &["--on", "2026-01-15"], dir.path());
    assert!(String::from_utf8(old.stdout).unwrap().contains("schema_version 2"));
    v["connections"][0]["targets"][1]["members"] = json!(["WB-a", "WB-b", "WB-a"]);
    let res = cli("commission", &v, &["--on", "2026-01-15"], dir.path());
    assert!(!res.status.success());
    let error: Value = serde_json::from_slice(&res.stdout).unwrap();
    assert_eq!(error["status"], "needs-review");
    assert!(error["diagnostic"].as_str().unwrap().contains("duplicate membership"));
    let output = dir.path().join("proposals.jsonl");
    assert!(!cli("replay-input", &v, &["--evidence", output.to_str().unwrap()], dir.path()).status.success());
    assert!(!output.exists());
}

#[test]
fn legacy_eligibility_and_command_expiry_at_a_transfer() {
    let mut v = fixture();
    let d = &mut v["connections"][0]["devices"][1];
    d["commissioned"] = json!("2023-01-01");
    d["participation"] = json!({"basis":"legacy","reduced_charge":true,"evidence":"contract-17"});
    assert_eq!(report(&v, date(2028, 12, 31))["targets"][1]["floor"]["total"], 4.2);
    assert_eq!(report(&v, date(2029, 1, 1))["targets"][1]["floor"]["total"], 7.56);
    let mut e = engine(&v);
    let at = "2028-12-31T22:59:59Z".parse().unwrap();
    let events = e.step(Input::Operator { author: "test".into(), connection: "ems-1".into(), limit: Some(Kw::ZERO), note: "test".into() }, at);
    let command = events.iter().find_map(|x| if let Output::Command(c) = x { Some(c) } else { None }).unwrap();
    assert_eq!(command.valid_until, "2028-12-31T23:00:00Z".parse::<Timestamp>().unwrap());
    assert!(!e.step(Input::Tick, command.valid_until).iter().any(|x| matches!(x, Output::Command(c) if c.floor==Kw(4.2))));

    v["connections"][0]["devices"][1]["participation"]["reduced_charge"] = json!(false);
    v["connections"][0]["targets"][1]["members"] = json!(["WB-b"]);
    assert_eq!(report(&v, date(2029, 1, 1))["targets"][1]["floor"]["total"], 4.2);
    v["connections"][0]["devices"][1]["participation"]["transfer"] = json!({"on":"2026-02-01","evidence":"signed-choice"});
    v["connections"][0]["targets"][1]["members"] = json!(["WB-a", "WB-b"]);
    assert_eq!(report(&v, date(2026, 1, 31))["targets"][1]["floor"]["total"], 4.2);
    assert_eq!(report(&v, date(2026, 2, 1))["targets"][1]["floor"]["total"], 7.56);
    v["connections"][0]["devices"][1]["participation"]["transfer"]["evidence"] = json!("");
    assert!(layout(&v).is_err());
}

#[test]
fn exception_requires_both_findings_and_the_commissioning_cutoff() {
    let mut v = fixture();
    v["connections"][0]["targets"][1]["members"] = json!(["WB-b"]);
    let d = &mut v["connections"][0]["devices"][1];
    d["commissioned"] = json!("2026-12-31");
    d["participation"] = json!({"basis":"technical-exception","cannot_control_evidence":"assessment-A","unreasonable_retrofit_evidence":"assessment-B"});
    assert_eq!(report(&v, date(2029, 1, 1))["targets"][1]["floor"]["total"], 4.2);
    for field in ["cannot_control_evidence", "unreasonable_retrofit_evidence"] {
        let mut missing = v.clone();
        missing["connections"][0]["devices"][1]["participation"][field] = json!("");
        assert!(layout(&missing).is_err());
    }
    v["connections"][0]["devices"][1]["commissioned"] = json!("2027-01-01");
    assert!(layout(&v).is_err());
    v["connections"][0]["devices"][1]["kind"] = json!("night-storage");
    v["connections"][0]["devices"][1]["commissioned"] = json!("2023-01-01");
    v["connections"][0]["devices"][1]["participation"] = json!({"basis":"legacy","reduced_charge":true,"evidence":"old-agreement"});
    let inv = report(&v, date(2030, 1, 1));
    assert!(inv["inventory"]["H1"].as_array().unwrap().iter().any(|d| d["basis"] == "§10.2.b legacy night storage" && d["effective_from"].is_null()));
}

#[test]
fn mixed_replay_accounts_for_the_household_once() {
    let dir = tempfile::tempdir().unwrap();
    let v = fixture();
    let run = cli("replay-input", &v, &[], dir.path());
    assert!(run.status.success());
    let r: Value = serde_json::from_slice(&run.stdout).unwrap();
    let first: Vec<_> = r["proposed_limits"].as_array().unwrap().iter().filter(|p| p["attempt"] == 1).collect();
    assert_eq!(first.len(), 2);
    for p in &first {
        assert_eq!(p["connection"], "H1");
        assert_eq!(p["input_rows"], json!(["m-001", "t-001"]));
        assert!(p["limit_kw"].as_f64().unwrap() >= p["floor_kw"].as_f64().unwrap());
    }
    // 25 kW observed against a 40 kW transformer is quiet; duplicating the
    // meter at each target would make this a spurious overload.
    let mut quiet = v;
    quiet["grid"]["transformer"]["rating"] = json!(40);
    let r: Value = serde_json::from_slice(&cli("replay-input", &quiet, &[], dir.path()).stdout).unwrap();
    assert!(r["proposed_limits"].as_array().unwrap().is_empty());
}

#[test]
fn physical_group_start_date_and_whole_watt_floor() {
    let mut v = fixture();
    let site = &mut v["connections"][0];
    for d in site["devices"].as_array_mut().unwrap().iter_mut().skip(1) {
        d["kind"] = json!("heat-pump");
        d["nominal"] = json!(3);
    }
    site["devices"][2]["commissioned"] = json!("2026-01-16");
    let pre = report(&v, date(2026, 1, 15));
    assert!(pre["targets"][1]["floor"].is_null());
    assert!(pre["inventory"]["H1"].as_array().unwrap().iter().filter(|d| d["device"] != "WB-direct").all(|d| d["effective_from"] == "2026-01-16"));
    assert_eq!(report(&v, date(2026, 1, 16))["targets"][1]["floor"]["total"], 4.2);

    v["connections"][0]["devices"][1]["nominal"] = json!(11.001);
    let floor = &report(&v, date(2026, 1, 15))["targets"][1]["floor"];
    assert_eq!(floor["total"], 4.401);
    assert_eq!(floor["ems"]["units"], 1);
    assert_eq!(floor["ems"]["simultaneity"], 1.0);
    assert!(floor["explanation"].as_str().unwrap().contains("4.401 kW"));
}

#[test]
fn independent_mock_receivers_feed_one_household_meter() {
    let mut engine = engine(&fixture());
    let mut at: Timestamp = "2026-01-15T17:00:00Z".parse().unwrap();
    let mut actual = std::collections::BTreeMap::from([("bay-1".to_owned(), Kw(11.0)), ("ems-1".to_owned(), Kw(14.0))]);
    for _ in 0..2 {
        let metered = actual.values().copied().sum();
        engine.step(
            Input::Measurements(vec![Measurement {
                source: "one-smgw".into(),
                at,
                reading: Reading::Connection { connection: "H1".into(), total: metered, steuve: Some(metered) },
            }]),
            at,
        );
        for event in engine.step(Input::Tick, at) {
            if let Output::Command(c) = event {
                let receiver = actual.get_mut(&c.connection.0).unwrap();
                *receiver = c.limit;
                engine.step(Input::Ack { connection: c.connection, msg: c.msg }, at);
            }
        }
        at = at.checked_add(jiff::SignedDuration::from_secs(1)).unwrap();
    }
    assert!(actual["bay-1"].0 >= 4.2 && actual["ems-1"].0 >= 7.56);
    assert!(actual.values().copied().sum::<Kw>().0 < 25.0);
    assert_eq!(engine.state_of(&"bay-1".into()), State::Confirmed);
    assert_eq!(engine.state_of(&"ems-1".into()), State::Confirmed);
}
