//! Product contract for paired, read-only feeder replays.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

const MIXED: &str = include_str!("../../../crates/fms-adapters/fixtures/mixed-feeder.json");

fn invoke(a: &str, b: &str, json: bool) -> Output {
    let temp = tempfile::tempdir().unwrap();
    let (l, r) = (temp.path().join("left"), temp.path().join("right"));
    fs::write(&l, a).unwrap();
    fs::write(&r, b).unwrap();
    let mut c = Command::new(env!("CARGO_BIN_EXE_fmsd"));
    c.arg("compare").arg(l).arg(r);
    if json {
        c.arg("--json");
    }
    c.output().unwrap()
}
fn compare(a: &Value, b: &Value, code: i32) -> Value {
    let o = invoke(&a.to_string(), &b.to_string(), true);
    assert_eq!(o.status.code(), Some(code), "{} {}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    serde_json::from_slice(&o.stdout).unwrap()
}
fn mixed() -> Value {
    serde_json::from_str(MIXED).unwrap()
}

#[test]
fn moving_the_voltage_node_changes_an_otherwise_identical_decision() {
    let original: Value = serde_json::from_str(include_str!("../fixtures/voltage-drop.json")).unwrap();
    let mut renamed = original.clone();
    renamed["grid"]["lines"][0]["to"] = json!("voltage");
    renamed["connections"][0]["node"] = json!("voltage");
    let result = compare(&original, &renamed, 1);
    let change = &result["first_difference"]["changes"][0];
    assert_eq!(change["id"], "ems-west");
    assert_eq!(change["changed_fields"], json!(["voltage_node"]));
    assert_eq!(change["baseline"][0]["decision"]["voltage_node"], "west-end");
    assert_eq!(change["candidate"][0]["decision"]["voltage_node"], "voltage");
}
#[test]
fn same_semantics_keep_material_and_evidence_identity() {
    let a = mixed();
    let compact = a.to_string();
    let o = invoke(MIXED, &compact, true);
    assert_eq!(o.status.code(), Some(0));
    assert_eq!(o.stdout, invoke(MIXED, &compact, true).stdout);
    let r: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(r["same_input"], false);
    assert_eq!(r["same_evidence"], true);
    assert_eq!(r["first_difference"], Value::Null);
    assert_eq!(compare(&a, &a, 0)["same_input"], true);
    let replay = Command::new(env!("CARGO_BIN_EXE_fmsd"))
        .arg("replay-input")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/fms-adapters/fixtures/mixed-feeder.json"))
        .output()
        .unwrap();
    let single: Value = serde_json::from_slice(&replay.stdout).unwrap();
    assert_eq!(single["evidence_head"], r["baseline"]["evidence_head"]);
}
#[test]
fn missing_or_shifted_clock_and_remapped_targets_are_incomparable() {
    let a = mixed();
    let mut b = a.clone();
    b["rows"][3]["arrived_at"] = json!("2026-01-15T17:00:03Z");
    let r = compare(&a, &b, 2);
    assert_eq!(r["diagnostic"]["tick"], 1);
    assert!(r.get("counts").is_none());
    b = a.clone();
    b["connections"][0]["targets"][0]["members"] = json!(["WB-a"]);
    b["connections"][0]["targets"][1]["members"] = json!(["WB-direct", "WB-b"]);
    assert_eq!(compare(&a, &b, 2)["diagnostic"]["target"], "bay-1");
    b = a.clone();
    b["feeder"] = json!("East");
    for row in b["rows"].as_array_mut().unwrap() {
        row["feeder"] = json!("East");
    }
    assert_eq!(compare(&a, &b, 2)["diagnostic"]["reason"], "different feeders");
}
#[test]
fn quiet_coverage_changes_on_a_tick_without_a_command() {
    let mut a = mixed();
    a["grid"]["transformer"]["rating"] = json!(200);
    let mut b = a.clone();
    b["rows"].as_array_mut().unwrap().retain(|r| r["id"] != "m-001");
    let second = a["rows"][3].clone();
    for side in [&mut a, &mut b] {
        let mut repeated = second.clone();
        repeated["id"] = json!("another-tick-at-same-time");
        let rows = side["rows"].as_array_mut().unwrap();
        let first = rows.iter().position(|r| r["id"] == "cycle-1").unwrap();
        rows.insert(first + 1, repeated);
    }
    let r = compare(&a, &b, 1);
    assert_eq!(r["first_difference"]["occurrence"], 1);
    assert_eq!(r["first_difference"]["changes"].as_array().unwrap().len(), 1);
    assert_eq!(r["counts"]["target_actions"], 0);
    assert!(r["counts"]["observations"].as_u64().unwrap() >= 2);
    let first = &r["first_difference"];
    assert_eq!(first["baseline_row"], "cycle-1");
    assert_eq!(first["candidate_row"], "cycle-1");
    assert_eq!(first["changes"][0]["baseline"], "measured");
    assert_eq!(first["changes"][0]["candidate"], "reconciled");
}
#[test]
fn all_entities_tied_at_the_first_tick_have_both_sides() {
    let a = mixed();
    let mut b = a.clone();
    b["grid"]["transformer"]["rating"] = json!(200);
    b["rows"].as_array_mut().unwrap().retain(|r| r["id"] != "m-001");
    let report = compare(&a, &b, 1);
    let changes = report["first_difference"]["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 2);
    assert_eq!(changes[0]["id"], "H1");
    assert_eq!(changes[1]["id"], "bay-1");
    assert_eq!(changes[1]["changed_fields"], json!(["action_count"]));
    assert!(changes[1]["baseline"].is_array());
    assert!(changes[1]["candidate"].is_null());
}

#[test]
fn changed_limits_and_shifted_source_lines_keep_independent_locators() {
    let a = mixed();
    let mut b = a.clone();
    // An invalid meter reading is rejected by the engine before the unchanged observations arrive.
    let mut extra = b["rows"][0].clone();
    extra["id"] = json!("prior-rejection");
    extra["event"]["source"] = json!("test-meter");
    extra["event"]["reading"]["total"] = json!(99999);
    b["rows"].as_array_mut().unwrap().insert(0, extra);
    let equal = compare(&a, &b, 0);
    assert_eq!(equal["same_evidence"], false);
    b["grid"]["transformer"]["rating"] = json!(17);
    let result = compare(&a, &b, 1);
    let d = &result["first_difference"];
    assert_eq!(d["tick"], 1);
    let actions = d["changes"].as_array().unwrap().iter().filter(|e| e["entity"] == "target").collect::<Vec<_>>();
    assert_eq!(actions.len(), 1);
    let item = actions[0];
    assert_eq!(item["id"], "bay-1");
    assert_eq!(item["changed_fields"], json!(["limit_kw"]));
    assert_eq!(item["baseline"][0]["decision"]["limit_kw"], 6.065);
    assert_eq!(item["candidate"][0]["decision"]["limit_kw"], 5.626, "1 kW less, of which bay-1 carries its 11 of 25 kW");
    assert_ne!(item["baseline"][0]["seq"], item["candidate"][0]["seq"]);
    assert!(item["baseline"][0]["input_rows"].as_array().unwrap().contains(&json!("m-001")));
}
#[test]
fn comparison_keeps_invalid_rows_private_and_control_characters_inert() {
    let marker = "PRIVATE-RAW-ROW";
    let mut invalid = mixed();
    invalid["rows"][0]["event"]["reading"]["kind"] = json!(marker);
    let o = invoke(MIXED, &invalid.to_string(), true);
    assert_eq!(o.status.code(), Some(2));
    assert!(o.stdout.is_empty());
    assert!(!String::from_utf8_lossy(&o.stderr).contains(marker));
    let mut a = mixed();
    a["connections"][0]["targets"][0]["id"] = json!("bay\u{1b}[1m\u{009b}\u{202e}");
    let mut b = a.clone();
    b["connections"][0]["targets"][0]["id"] = json!("other");
    let o = invoke(&a.to_string(), &b.to_string(), false);
    assert_eq!(o.status.code(), Some(2));
    assert!(!o.stdout.contains(&0x1b));
    let human = String::from_utf8(o.stdout).unwrap();
    assert!(!human.contains(['\u{009b}', '\u{202e}']));
    assert_eq!(compare(&a, &b, 2)["diagnostic"]["target"], "bay\u{1b}[1m\u{009b}\u{202e}");
}

#[test]
fn both_comparison_inputs_obey_the_intake_byte_limit() {
    let oversized = " ".repeat(8 * 1024 * 1024 + 1);
    for (a, b, side) in [(MIXED, oversized.as_str(), "candidate"), (oversized.as_str(), MIXED, "baseline")] {
        let result = invoke(a, b, true);
        assert_eq!(result.status.code(), Some(2));
        assert!(result.stdout.is_empty());
        assert!(String::from_utf8_lossy(&result.stderr).contains(side));
    }
}

/// Constitution IV: a recording made under an earlier edition gives the evidence it always gave.
#[test]
fn recordings_of_an_earlier_edition_replay_byte_for_byte() {
    for (recording, head) in [
        (MIXED, "34f6a2282ae6ac6df5cce03435a0b00d4e532b8c528540b74ea0d20ecf3484ff"),
        (include_str!("../fixtures/voltage-drop.json"), "25a696a98db3ab198f6f9d10352ae5434923162218f15f00fe9acf28755f8fe4"),
        (include_str!("../fixtures/feeder-trends.json"), "da87904abcd145266500deb25f000af3ea40b360245ac8f98c67ac207a054fb9"),
    ] {
        let mut old: Value = serde_json::from_str(recording).unwrap();
        old["rule_set"] = json!("bk6-22-300/netzorientiert/fnn-2025-03");
        assert_eq!(compare(&old, &old, 0)["baseline"]["evidence_head"], head);
    }
}

#[test]
fn both_sides_are_decided_under_their_own_curtailment_rule() {
    let default = mixed();
    let mut demand = default.clone();
    demand["curtailment"] = json!({"utopia": "demand", "version": "2026-12-demand"});
    let report = compare(&default, &demand, 0);
    let replayed = |export: &Value| -> Value {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("export.json");
        fs::write(&path, export.to_string()).unwrap();
        let o = Command::new(env!("CARGO_BIN_EXE_fmsd")).arg("replay-input").arg(path).output().unwrap();
        serde_json::from_slice(&o.stdout).unwrap()
    };
    assert_eq!(report["baseline"]["evidence_head"], replayed(&default)["evidence_head"]);
    assert_eq!(report["candidate"]["evidence_head"], replayed(&demand)["evidence_head"]);
    assert_ne!(report["baseline"]["evidence_head"], report["candidate"]["evidence_head"]);
}
