//! The `fms` binary, end to end: what a DSO or a reviewer actually types.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use std::path::PathBuf;
use std::process::{Command, Output};

fn fms(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_fms")).args(args).env("NO_COLOR", "1").output().unwrap()
}

fn text(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("fms-cli-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn a_day_its_log_its_verification_and_its_publication() {
    let dir = scratch("day");
    let o = fms(&["sim", "cold-snap", "--out", dir.to_str().unwrap()]);
    assert!(o.status.success(), "{}", text(&o));
    let out = text(&o);
    assert!(out.contains("below the floor 0 ✓"), "{out}");
    assert!(out.contains("congested"), "{out}");

    let log = dir.join("evidence.jsonl");
    let o = fms(&["verify", log.to_str().unwrap()]);
    assert!(o.status.success(), "{}", text(&o));
    let report: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join("report.json")).unwrap()).unwrap();
    let telemetry = std::fs::read_to_string(dir.join("telemetry.lp")).unwrap();
    let mut totals = [0_u64; 3];
    let start: jiff::Timestamp = "2026-01-14T23:00:00Z".parse().unwrap();
    assert_eq!(telemetry.lines().count(), 288);
    for (i, row) in telemetry.lines().enumerate() {
        let parts: Vec<_> = row.split(' ').collect();
        assert_eq!(parts.len(), 3);
        assert_eq!(parts[0], "fms_reference,day=cold-snap,seed=1,selection=netzbereich");
        assert_eq!(parts[2].parse::<i128>().unwrap(), start.as_nanosecond() + i as i128 * 300_000_000_000);
        let fields: std::collections::BTreeMap<_, _> = parts[1].split(',').map(|pair| pair.split_once('=').unwrap()).collect();
        assert_eq!(fields.len(), 7);
        for name in ["baseline_loading_pct", "controlled_loading_pct", "baseline_min_pu", "controlled_min_pu"] {
            assert!(fields[name].parse::<f64>().unwrap().is_finite());
        }
        for (total, name) in totals.iter_mut().zip(["baseline_congested", "controlled_congested", "commands"]) {
            *total += fields[name].strip_suffix('i').unwrap().parse::<u64>().unwrap();
        }
    }
    assert_eq!((totals[0] * 5) as f64, report["without"]["congested_minutes"].as_f64().unwrap());
    assert_eq!((totals[1] * 5) as f64, report["with"]["congested_minutes"].as_f64().unwrap());
    let commands: u64 = report["commands"].as_object().unwrap().values().map(|n| n.as_u64().unwrap()).sum();
    assert_eq!(totals[2], commands + report["retries"].as_u64().unwrap());
    let head = report["head"].as_str().unwrap();
    assert!(fms(&["verify", log.to_str().unwrap(), "--expect-head", head]).status.success());

    // Cut the tail: the chain still verifies, the anchor does not.
    let lines: Vec<String> = std::fs::read_to_string(&log).unwrap().lines().map(str::to_owned).collect();
    let cut = dir.join("cut.jsonl");
    std::fs::write(&cut, lines[..lines.len() - 2].join("\n")).unwrap();
    assert!(fms(&["verify", cut.to_str().unwrap()]).status.success());
    let o = fms(&["verify", cut.to_str().unwrap(), "--expect-head", head]);
    assert!(!o.status.success());
    assert!(text(&o).contains("not in this log"), "{}", text(&o));

    let manifest = dir.join("reporting-month.json");
    let o = fms(&["publish", "review", "--manifest", manifest.to_str().unwrap(), "--json"]);
    assert!(o.status.success(), "{}", text(&o));
    let review: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(review["origin"], "synthetic");
    assert_eq!(review["counts"]["registered_peak"], report["steuve"]);
    assert_eq!(review["field_handoff_eligible"], false);

    let first = report["series"].as_array().unwrap().len();
    assert_eq!(first, 96, "a chart point every 15 minutes");
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn floors_are_explained_with_their_clause() {
    let o = fms(&["floor", "heat-pump:9", "wallbox:11", "cooling:3"]);
    assert!(o.status.success());
    let t = text(&o);
    assert!(t.contains("7.56 kW"), "{t}");
    assert!(t.contains("Ziff. 4.5.2"), "{t}");
    assert!(t.contains("not a SteuVE"), "{t}");
    assert!(text(&fms(&["floor", "--mode", "direct", "heat-pump:15"])).contains("6.00 kW"));
    assert!(!fms(&["floor", "sauna:9"]).status.success());
}

#[test]
fn sr_ids_are_checked_and_completed() {
    assert_eq!(String::from_utf8_lossy(&fms(&["sr-id", "C113735592"]).stdout).trim(), "C1137355923");
    assert!(fms(&["sr-id", "C1137355923"]).status.success());
    assert!(!fms(&["sr-id", "C1137355924"]).status.success());
}

#[test]
fn unknown_days_and_oversized_inputs_are_errors_not_panics() {
    let o = fms(&["sim", "no-such-day"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(text(&o).contains("fms days"));
    // A sparse 2 GiB file costs nothing on disk and must be refused before it is read.
    let dir = scratch("big");
    let big = dir.join("big.jsonl");
    std::fs::File::create(&big).unwrap().set_len(2 << 30).unwrap();
    let o = fms(&["verify", big.to_str().unwrap()]);
    assert_eq!(o.status.code(), Some(2));
    assert!(text(&o).contains("1 GiB"), "{}", text(&o));
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn explain_preserves_a_recorded_limit_when_the_capture_ends_at_its_decision() {
    use fms::engine::Output;
    use fms::evidence::Log;

    let legacy = Log::from_jsonl(include_str!("../../../services/fmsd/tests/fixtures/legacy-voltage.jsonl")).unwrap();
    let dir = scratch("explain-last-decision");
    let path = dir.join("capture.jsonl");
    for (node, expected) in [(None, "voltage at unrecorded node"), (Some("West"), "voltage at node West")] {
        let mut log = Log::new();
        for r in legacy.records() {
            let mut event = r.event.clone();
            if let Output::Command(command) = &mut event {
                command.reason.voltage_node = node.map(Into::into);
            }
            log.append(r.at, event);
        }
        std::fs::write(&path, log.to_jsonl()).unwrap();
        let o = fms(&["explain", path.to_str().unwrap(), "ems-west"]);
        let out = text(&o);
        assert!(o.status.success(), "{out}");
        for field in ["no positive-duration interval", "Record #1", "ceiling 13.517 kW", "floor 4.200 kW", expected] {
            assert!(out.contains(field), "missing {field:?} in {out}");
        }
    }
    let o = fms(&["explain", path.to_str().unwrap(), "unknown-resource"]);
    assert!(o.status.success());
    assert!(text(&o).contains("No original limit is recorded"));
    std::fs::remove_dir_all(dir).unwrap();
}
