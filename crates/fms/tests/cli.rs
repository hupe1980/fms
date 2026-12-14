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
    use fms_core::engine::Output;
    use fms_core::evidence::Log;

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

#[test]
fn a_measured_feeder_head_drives_a_synthetic_feeder_with_and_without_control() {
    let data = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/feederbw");
    let dir = scratch("feederbw");
    let o = fms(&[
        "bench",
        "feeder",
        "--load",
        data.join("F168.csv").to_str().unwrap(),
        "--meta",
        data.join("metadata.csv").to_str().unwrap(),
        "--out",
        dir.to_str().unwrap(),
    ]);
    assert!(o.status.success(), "{}", text(&o));
    let summary: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join("summary.json")).unwrap()).unwrap();
    assert_eq!(summary["topology"], "synthetic");
    assert!(summary["load"].as_str().unwrap().contains("CC BY 4.0"));
    assert_eq!(summary["days"], 7);
    assert_eq!(summary["floor_violations"], 0);
    let run = std::fs::read_to_string(dir.join("run.jsonl")).unwrap();
    assert_eq!(run.lines().count(), 7 * 288);
    // At night, before the synthetic wallboxes and heat pumps peak, the uncontrolled feeder
    // draws what the feeder head measured.
    for line in run.lines().map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap()).filter(|v| v["t"].as_str().unwrap()[11..13] < *"04") {
        let (head, drawn) = (line["head_kw"].as_f64().unwrap(), line["without_percent"].as_f64().unwrap() / 100.0 * 250.0);
        assert!((drawn - head).abs() <= 0.03 * head + 0.5, "{line}");
    }
    assert!(summary["uncontrolled_energy_ratio"].as_f64().unwrap() >= 0.95);
}

#[test]
fn a_feeder_load_file_is_refused_at_its_first_bad_line() {
    let dir = scratch("feederbw-bad");
    let meta = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/feederbw/metadata.csv");
    for (body, why) in [
        ("t,p\n", ":1: expected the header"),
        ("timestamp_utc,p_kw\n2025-01-12T23:00:00Z,1.0\n2025-01-12T23:00:00Z,2.0\n", ":3: timestamps must increase"),
        ("timestamp_utc,p_kw\n2025-01-12T23:00:00Z,NaN\n", ":2: p_kw must be finite"),
        ("timestamp_utc,p_kw\n2025-01-13 00:00,1\n", ":2: timestamp"),
    ] {
        let load = dir.join("F168.csv");
        std::fs::write(&load, body).unwrap();
        let o = fms(&["bench", "feeder", "--load", load.to_str().unwrap(), "--meta", meta.to_str().unwrap(), "--out", dir.to_str().unwrap()]);
        assert_eq!(o.status.code(), Some(2), "{why}");
        assert!(text(&o).contains(why), "{why}: {}", text(&o));
    }
    let load = dir.join("F168.csv");
    std::fs::File::create(&load).unwrap().set_len(64 * 1024 * 1024 + 1).unwrap();
    let o = fms(&["bench", "feeder", "--load", load.to_str().unwrap(), "--meta", meta.to_str().unwrap(), "--out", dir.to_str().unwrap()]);
    assert_eq!(o.status.code(), Some(2));
    assert!(text(&o).contains("more than 64 MiB"), "{}", text(&o));
}

#[test]
fn timing_reads_five_minutes_from_the_log_and_fails_past_them() {
    use fms_core::engine::Output as Event;
    use fms_core::evidence::Log;
    use fms_core::receipt::{Receipt, Stage};
    let dir = scratch("timing");
    let o = fms(&["sim", "cold-snap", "--out", dir.to_str().unwrap()]);
    assert!(o.status.success(), "{}", text(&o));
    let path = dir.join("evidence.jsonl");
    let o = fms(&["timing", path.to_str().unwrap()]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(text(&o).contains("nothing to time"), "{}", text(&o));

    let mut log = Log::from_jsonl(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let limits: Vec<_> =
        log.records().iter().filter_map(|r| if let Event::Command(c) = &r.event { (c.attempt == 1).then(|| c.clone()) } else { None }).take(2).collect();
    let at = log.records().last().unwrap().at;
    let plus = |t: jiff::Timestamp, s: i64| t.checked_add(jiff::SignedDuration::from_secs(s)).unwrap();
    for (c, issue) in limits.iter().zip([40, 301]) {
        let receipt = |stage, observed| Receipt {
            connection: c.connection.clone(),
            resource: fms_core::model::SrId::new("C1137355923").unwrap(),
            msg: c.msg,
            release: false,
            order_reference: "0b6c2c1e-0000-4000-8000-000000000001".into(),
            attempt: 1,
            stage,
            decided_at: Some(c.decided_at),
            first_issue_at: Some(plus(c.decided_at, issue)),
            observed_at: plus(c.decided_at, observed),
            callback_transaction: None,
            detail: None,
        };
        log.append(at, Event::Dispatch(receipt(Stage::Accepted, issue + 1)));
        log.append(at, Event::Dispatch(receipt(Stage::ReportedSuccess, issue + 20)));
    }
    std::fs::write(&path, log.to_jsonl()).unwrap();
    let o = fms(&["timing", path.to_str().unwrap()]);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    assert!(text(&o).contains("1 over 300 s"), "{}", text(&o));
    let o = fms(&["timing", path.to_str().unwrap(), "--json"]);
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["summary"]["limits"], 2);
    assert_eq!(v["summary"]["max_issue_s"], 301.0);
    assert_eq!(v["limits"][0]["answer_s"], 20.0);
    assert_eq!(v["limits"][0]["outcome"], "confirmed");
}

#[test]
fn the_baseline_bench_puts_the_grid_first() {
    let o = fms(&["bench", "baseline", "--day", "wallbox-evening", "--json"]);
    assert!(o.status.success(), "{}", text(&o));
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    let day = &v[0];
    assert_eq!(day["verdict"], "fms", "{day}");
    assert!(day["fms"]["congested_minutes"].as_f64() < day["voltage_feedback"]["congested_minutes"].as_f64());
    assert!(day["voltage_feedback"]["curtailed_kwh"].as_f64().unwrap() > 0.0, "VFBR acted on the sagging branch");
}

#[test]
fn the_phase_bench_exits_1_when_the_balanced_view_hides_an_overload() {
    let o = fms(&["bench", "phases", "--seeds", "1", "--json"]);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert!(v[0]["with"]["hidden_minutes"].as_f64().unwrap() > 0.0, "{v}");
    assert!(v[0]["membership"].as_array().is_some_and(|m| !m.is_empty()));
    let control = fms(&["bench", "phases", "--seeds", "1", "--symmetric"]);
    assert!(control.status.success(), "{}", text(&control));
    assert!(text(&control).contains("negative control"), "{}", text(&control));
}
