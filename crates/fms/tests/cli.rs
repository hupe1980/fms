//! The `fms` binary, end to end: what a DSO or a reviewer actually types.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use factlog::SigningKey;
use factlog::transparency::{Checkpoint, Tree, Vkey, Witness};
use std::fmt::Write as _;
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

    // The tree head: the cut log does not extend it; one record is proven without the log.
    let o = fms(&["verify", log.to_str().unwrap()]);
    let tree_head = text(&o).lines().find_map(|l| l.trim().strip_prefix("tree head")).unwrap().trim().to_owned();
    assert!(fms(&["verify", log.to_str().unwrap(), "--anchor", &tree_head]).status.success());
    let o = fms(&["verify", cut.to_str().unwrap(), "--anchor", &tree_head]);
    assert!(!o.status.success() && text(&o).contains("removed from its end"), "{}", text(&o));
    let proof = dir.join("proof.json");
    std::fs::write(&proof, fms(&["prove", log.to_str().unwrap(), "--record", "1"]).stdout).unwrap();
    let o = fms(&["check-proof", proof.to_str().unwrap(), "--head", &tree_head]);
    assert!(o.status.success() && text(&o).contains("record 1 is in the log"), "{}", text(&o));
    let other = format!("{}:{}", lines.len() - 2, tree_head.split_once(':').unwrap().1);
    assert_eq!(fms(&["check-proof", proof.to_str().unwrap(), "--head", &other]).status.code(), Some(1));
    let grew = dir.join("grew.json");
    std::fs::write(&grew, fms(&["prove", log.to_str().unwrap(), "--extends", "100"]).stdout).unwrap();
    let old: serde_json::Value = serde_json::from_slice(&std::fs::read(&grew).unwrap()).unwrap();
    let old = format!("100:{}", old["old"]["root"].as_str().unwrap());
    let o = fms(&["check-proof", grew.to_str().unwrap(), "--head", &tree_head, "--old", &old]);
    assert!(o.status.success(), "{}", text(&o));
    let huge = dir.join("huge.json");
    std::fs::write(&huge, vec![b' '; 2 << 20]).unwrap();
    let o = fms(&["check-proof", huge.to_str().unwrap(), "--head", &tree_head]);
    assert!(o.status.code() == Some(2) && text(&o).contains("above the 1 MiB"), "{}", text(&o));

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
        "--transformer-kva",
        "160",
        "--out",
        dir.to_str().unwrap(),
    ]);
    assert!(o.status.success(), "{}", text(&o));
    let summary: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join("summary.json")).unwrap()).unwrap();
    assert_eq!(summary["topology"], "synthetic");
    assert!(summary["load"].as_str().unwrap().contains("CC BY 4.0"));
    assert_eq!(summary["days"], 7);
    assert_eq!(summary["floor_violations"], 0);
    // January 2025 predates the current rule set: the edition of the day controls.
    assert!(summary["commands"].as_u64().unwrap() > 0 && summary["congested_minutes"]["without"].as_f64().unwrap() > 0.0, "{summary}");
    assert_eq!(summary["congested_minutes"]["with"], 0.0, "{summary}");
    let run = std::fs::read_to_string(dir.join("run.jsonl")).unwrap();
    assert_eq!(run.lines().count(), 7 * 288);
    // At night, before the synthetic wallboxes and heat pumps peak, the uncontrolled feeder
    // draws what the feeder head measured.
    for line in run.lines().map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap()).filter(|v| v["t"].as_str().unwrap()[11..13] < *"04") {
        let (head, drawn) = (line["head_kw"].as_f64().unwrap(), line["without_percent"].as_f64().unwrap() / 100.0 * 160.0);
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
    assert_eq!(v["summary"]["source"], "commissioned");

    // The page names where it was measured, and needs that name.
    let o = fms(&["timing", path.to_str().unwrap(), "--page"]);
    assert_eq!(o.status.code(), Some(2), "{}", text(&o));
    let o = fms(&["timing", path.to_str().unwrap(), "--page", "--measured-at", "musterstadt: fms → mako → imsys"]);
    let page = String::from_utf8_lossy(&o.stdout);
    assert!(page.starts_with("+++\ntitle = \"Timing\""), "{page}");
    assert!(page.contains("Measured at **musterstadt: fms → mako → imsys**") && page.contains("| 301.0 s |"), "{page}");
    let head = text(&fms(&["verify", path.to_str().unwrap()]));
    let stated = page.split("head `").nth(1).and_then(|r| r.split('`').next()).expect("the page names the evidence head");
    assert!(head.contains(stated), "verify agrees with the page: {head}");
    let o = fms(&["timing", path.to_str().unwrap(), "--page", "--measured-at", "[x](javascript:alert(1))"]);
    assert_eq!(o.status.code(), Some(2), "markup is refused: {}", text(&o));

    // A log whose limits met only the lab's peer is not the timing.
    let mut lab = Log::new();
    let c = &limits[0];
    lab.append(c.decided_at, Event::Command(c.clone()));
    lab.append(
        plus(c.decided_at, 1),
        Event::DevelopmentMsbReceipt(fms_core::evidence::DevelopmentReceipt {
            connection: c.connection.clone(),
            msg: c.msg,
            resource: fms_core::model::SrId::new("C1137355923").unwrap(),
            order_reference: "0b6c2c1e-0000-4000-8000-000000000002".into(),
            callback_transaction: None,
            peer_certificate_sha256: None,
            refusal_reason: None,
            issue_checked_at: Some(plus(c.decided_at, 0)),
            withheld_reason: None,
            unresolved_reason: None,
            release: false,
            stage: fms_core::evidence::ReceiptStage::Accepted,
        }),
    );
    let lab_path = dir.join("lab.jsonl");
    std::fs::write(&lab_path, lab.to_jsonl()).unwrap();
    let o = fms(&["timing", lab_path.to_str().unwrap(), "--page", "--measured-at", "lab"]);
    assert_eq!(o.status.code(), Some(2), "{}", text(&o));
    assert!(text(&o).contains("not the timing"), "{}", text(&o));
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
fn the_phase_bench_plans_a_rotation_the_truth_confirms() {
    let dir = scratch("phases");
    let o = fms(&["bench", "phases", "--seeds", "1", "--json", "--export", dir.to_str().unwrap()]);
    // The FMS leaves the hidden overload alone (§ 14a cannot reach it); the rotation clears it.
    assert!(o.status.success(), "{}", text(&o));
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert!(v[0]["with"]["hidden_minutes"].as_f64().unwrap() > 0.0, "{v}");
    assert!(v[0]["membership"].as_array().is_some_and(|m| !m.is_empty()));
    let after = v[0]["rotation"]["after"].as_array().unwrap();
    assert!(after.iter().all(|a| a["verdict"] == "within-rating"), "{after:?}");
    for f in ["station-seed1.csv", "moved-seed1.csv", "chargers-seed1.csv"] {
        assert!(dir.join(f).is_file(), "{f}");
    }
    let shown = text(&fms(&["bench", "phases", "--seeds", "1"]));
    assert!(shown.contains("L1→") && shown.contains("0 min phase-only ✓"), "{shown}");

    let control = fms(&["bench", "phases", "--seeds", "1", "--symmetric"]);
    assert!(control.status.success(), "{}", text(&control));
    assert!(text(&control).contains("negative control"), "{}", text(&control));
    assert!(text(&control).contains("10 Ω"), "{}", text(&control));
}

const STATION: &str = "timestamp_utc,station,asset,rated_a,i_l1_a,i_l2_a,i_l3_a\n\
    2026-01-15T17:00:00Z,ONS-7,F2,275,300,120,150\n2026-01-15T17:05:00Z,ONS-7,F2,275,100,100,100\n";
const REGISTER: &str = "charger,station,assets,conductors,amps,phase,measured_by,measured_on,measured_with\n\
    C1,ONS-7,F2,3,16,L1,Netzservice <A&B>,2026-01-20,Phasenfinder\nC2,ONS-7,F2,1,16,L1,Netzservice,2026-01-20,Phasenfinder\n\
    C3,ONS-7,F2,3,16,L1,Netzservice,2026-01-20,Phasenfinder\nC4,ONS-7,F2,3,16,L2,Netzservice,2026-01-20,Phasenfinder\n";

#[test]
fn fms_rotation_counts_names_measures_and_checks() {
    let dir = scratch("rotation");
    let write = |name: &str, s: &str| {
        let f = dir.join(name);
        std::fs::write(&f, s).unwrap();
        f.to_str().unwrap().to_owned()
    };
    let (station, register) = (write("station.csv", STATION), write("chargers.csv", REGISTER));
    let json = |args: &[&str]| -> serde_json::Value { serde_json::from_slice(&fms(&[args, &["--format", "json"]].concat()).stdout).unwrap() };

    // The station's currents alone say how many.
    let o = fms(&["rotation", &station]);
    assert_eq!(o.status.code(), Some(1), "something to do: {}", text(&o));
    let t = text(&o);
    assert!(t.contains("rotate: move 3 single-phase chargers: 2 L1→L2, 1 L1→L3"), "{t}");
    assert!(t.contains("16 A") && t.contains("not the text itself"), "the assumptions are printed: {t}");
    let md = text(&fms(&["rotation", &station, "--format", "markdown"]));
    assert!(md.contains("Ziff. 7.1 c") && md.contains("Netzoptimierung: Phasentausch von 3") && md.contains("16 A"), "{md}");
    assert!(json(&["rotation", &station]).get("plan").is_none());

    // With the register: which, and where to.
    let v = json(&["rotation", &station, "--chargers", &register]);
    let moves = v["plan"][0]["moves"].as_array().unwrap();
    assert_eq!(moves.iter().map(|m| m["charger"].as_str().unwrap()).collect::<Vec<_>>(), ["C1", "C2", "C3"], "C4 hangs on L2: {v}");
    assert!(text(&fms(&["rotation", &station, "--chargers", &register])).contains("terminals L1 ← L"));
    let md = text(&fms(&["rotation", &station, "--chargers", &register, "--format", "markdown"]));
    assert!(md.contains("vor Ort gemessen") && !md.contains("C1"), "the documentation names no charger: {md}");
    let sheet = text(&fms(&["rotation", &station, "--chargers", &register, "--format", "sheet"]));
    assert!(
        sheet.starts_with("<!doctype html>")
            && sheet.contains("fünf Sicherheitsregeln")
            && sheet.contains("Vorher gemessen")
            && sheet.contains("Nachher gemessen")
            && sheet.contains("16 A (3,7 kW")
            && !sheet.contains("<script")
            && sheet.contains("<b>C1</b>"),
        "{sheet}"
    );
    assert!(sheet.contains("Netzservice &lt;A&amp;B&gt;") && !sheet.contains("<A&B>"), "escaped: {sheet}");
    assert!(sheet.contains("der Station") && !sheet.contains("<b>C4</b>"), "{sheet}");

    // Too few measurements: which to measure first.
    let open = write("open.csv", &REGISTER.replace("L1,Netzservice,2026-01-20,Phasenfinder", ",,,"));
    let v = json(&["rotation", &station, "--chargers", &open]);
    assert_eq!(v["plan"][0]["step"], "measure", "{v}");
    assert_eq!(v["plan"][0]["phases"], serde_json::json!([{ "phase": "L1", "needed": 3, "found": 1 }]), "{v}");
    assert_eq!(v["plan"][0]["next"], serde_json::json!(["C2", "C3"]));
    let sheet = text(&fms(&["rotation", &station, "--chargers", &open, "--format", "sheet"]));
    assert!(sheet.contains("Noch nichts umklemmen") && sheet.contains("☐ L1"), "{sheet}");

    // After the move: too early, cleared, not cleared.
    let since = |row: &str| write("since.csv", &format!("{STATION}2026-02-15T17:00:00Z,ONS-7,F2,275,{row}\n2026-02-15T17:05:00Z,ONS-7,F2,275,90,90,90\n"));
    let at = "2026-02-01T00:00:00Z";
    for (row, code, outcome) in [("120,110,115", 1, "too-early"), ("252,152,166", 0, "cleared"), ("290,120,160", 1, "not-cleared")] {
        let file = since(row);
        assert_eq!(json(&["rotation", &file, "--moved-at", at])["effect"][0]["outcome"], outcome, "{row}");
        assert_eq!(fms(&["rotation", &file, "--moved-at", at]).status.code(), Some(code), "{row}");
    }
    let md = text(&fms(&["rotation", &since("252,152,166"), "--moved-at", at, "--format", "markdown"]));
    assert!(md.contains("Wirkung des Phasentauschs vom 01.02.2026, 01:00 Uhr") && md.contains("behoben: 5 min"), "{md}");
}

#[test]
fn fms_rotation_refuses_what_it_cannot_answer() {
    let dir = scratch("rotation-refused");
    let (station, register) = (dir.join("station.csv"), dir.join("chargers.csv"));
    std::fs::write(&station, STATION).unwrap();
    let station = station.to_str().unwrap();
    let register_arg = register.to_str().unwrap();
    let refused = |args: &[&str], why: &str| {
        let o = fms(&[&["rotation", station], args].concat());
        assert_eq!(o.status.code(), Some(2), "{why}: {}", text(&o));
        assert!(text(&o).contains(why), "{why}: {}", text(&o));
    };
    refused(&["--format", "sheet"], "needs --chargers");
    refused(&["--moved-at", "2027-01-01T00:00:00Z"], "readings before and after");
    std::fs::write(&register, REGISTER.replace("C4,ONS-7,F2", "C4,ONS-7,F9")).unwrap();
    refused(&["--chargers", register_arg], "no asset \"F9\"");
    std::fs::write(&register, REGISTER.replace("C4,ONS-7,F2,3", "C4,ONS-7,F2,2")).unwrap();
    refused(&["--chargers", register_arg], "line 5");
    refused(&["--chargers", register_arg, "--moved-at", "2026-02-01T00:00:00Z"], "cannot be used with");
    std::fs::File::create(&register).unwrap().set_len(65 * 1024 * 1024).unwrap();
    refused(&["--chargers", register_arg], "more than 64 MiB");
}

#[test]
fn a_household_file_with_a_mistake_is_refused_by_line() {
    let file = scratch("households-bad").join("w.csv");
    let head = "timestamp_utc,station_l1,station_l2,station_l3";
    for (bad, why) in [
        ("timestamp_utc,M1_l1\n".to_owned(), "station_l1,station_l2,station_l3"),
        (format!("{head},M1_l1,M1_l2\n2026-01-01T00:00:00Z,1,2,3,4,5\n"), "of the three phases"),
        (format!("{head},M1_l1,M1_l2,M1_l3\n2026-01-01T00:00:00Z,1,2,3,x,1,1\n"), ":2: \"x\" is not a number"),
        (format!("{head}\n2026-01-01T00:00:00Z,1,2,3\n2026-01-01T00:15:00Z,1,2,3\n9999-01-01T00:00:00Z,1,2,3\n"), "at most 35136"),
    ] {
        std::fs::write(&file, bad).unwrap();
        let o = fms(&["bench", "households", file.to_str().unwrap(), "--source", "test"]);
        assert_eq!(o.status.code(), Some(2), "{}", text(&o));
        assert!(text(&o).contains(why), "{why}: {}", text(&o));
    }
}

#[test]
fn fms_rotation_refuses_a_malformed_station_file_by_line() {
    let dir = scratch("rotation-bad");
    let f = dir.join("bad.csv");
    std::fs::write(&f, "timestamp_utc,station,asset,rated_a,i_l1_a,i_l2_a,i_l3_a\n2026-01-15T16:00:00Z,ONS,T1,577,abc,0,0\n").unwrap();
    let o = fms(&["rotation", f.to_str().unwrap()]);
    assert_eq!(o.status.code(), Some(2), "{}", text(&o));
    assert!(text(&o).contains("line 2") && text(&o).contains("i_l1_a"), "{}", text(&o));
    std::fs::write(&f, "timestamp_utc,station,asset,rated_a,i_l1_a,i_l2_a,i_l3_a\n2026-01-15T16:00:00Z,ONS,T1,577,-1,0,0\n").unwrap();
    let o = fms(&["rotation", f.to_str().unwrap()]);
    assert_eq!(o.status.code(), Some(2), "{}", text(&o));
    assert!(text(&o).contains("line 2") && text(&o).contains("i_l1_a"), "{}", text(&o));
    // Sparse: the length is checked before a byte is read.
    let big = dir.join("big.csv");
    std::fs::File::create(&big).unwrap().set_len(65 * 1024 * 1024).unwrap();
    let o = fms(&["rotation", big.to_str().unwrap()]);
    assert_eq!(o.status.code(), Some(2), "{}", text(&o));
    assert!(text(&o).contains("more than 64 MiB"), "{}", text(&o));
    let o = fms(&["bench", "forecast", "--load", big.to_str().unwrap()]);
    assert_eq!(o.status.code(), Some(2), "{}", text(&o));
    assert!(text(&o).contains("more than 64 MiB"), "{}", text(&o));
}

#[test]
fn the_accuracy_bench_reports_volts_beside_the_sparse_field_result() {
    let o = fms(&["bench", "accuracy", "--seeds", "1", "--json"]);
    assert!(o.status.success(), "{}", text(&o));
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    let rows = v["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 4, "three FNN configurations and the sparse one");
    let sparse = rows.iter().find(|r| r["configuration"].as_str().unwrap().starts_with("transformer + 12 %")).unwrap();
    for k in ["voltage_mae_v", "voltage_rmse_v", "voltage_max_v"] {
        assert!(sparse[k].as_f64().unwrap() > 0.0, "{k}: {sparse}");
    }
    assert!(sparse["voltage_rmse_v"].as_f64() >= sparse["voltage_mae_v"].as_f64());
    assert!(v["field"]["source"].as_str().unwrap().contains("2609.29315"));
    let t = text(&fms(&["bench", "accuracy", "--seeds", "1"]));
    assert!(t.contains("the synthetic truth flatters fms"), "{t}");
}

fn feederbw(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/feederbw").join(name)
}

#[test]
fn the_forecast_bench_ranks_fms_against_the_baselines_and_says_when_no_open_model_ran() {
    let load = feederbw("F168-15min.csv");
    let o = fms(&["bench", "forecast", "--load", load.to_str().unwrap(), "--json"]);
    assert!(o.status.success(), "{}", text(&o));
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    let models: Vec<&str> = v["ranking"].as_array().unwrap().iter().map(|r| r["model"].as_str().unwrap()).collect();
    for m in ["fms", "fms-profile", "calendar-climatology", "naive-week", "naive-two-day", "climatology"] {
        assert!(models.contains(&m), "{m}: {models:?}");
    }
    assert_eq!(v["open_model"]["given"], false);
    assert_eq!(v["weather"], false);
    // Conformal recalibration on its own last two weeks brings fms's 80 % interval to about 80 %.
    let coverage = |m: &str| v["ranking"].as_array().unwrap().iter().find(|r| r["model"] == m).unwrap()["coverage_80"].as_f64().unwrap();
    assert!((coverage("fms") - 0.8).abs() < 0.05 && coverage("fms-profile") < 0.75, "{}", v["ranking"]);
    assert!(v["peak"].as_array().unwrap().iter().any(|r| r["model"] == "fms"), "the peak is ranked too");
    assert!(v["failures"].as_array().unwrap().iter().all(|f| f["why"].as_str().is_some_and(|w| !w.is_empty())));
    let t = text(&fms(&["bench", "forecast", "--load", load.to_str().unwrap()]));
    assert!(t.contains("the baseline to beat is not run"), "{t}");
}

#[test]
fn an_open_model_that_forecasts_better_makes_the_forecast_bench_exit_1() {
    // A near-perfect open model: its deciles spread ±2 kW around the metered value, issued at the
    // cutoff (a perfect one has no loss to divide by).
    let load = feederbw("F168-15min.csv");
    let dir = scratch("forecast");
    let text_in = std::fs::read_to_string(&load).unwrap();
    let mut out = String::from("issued_at,target_utc,q0.1,q0.2,q0.3,q0.4,q0.5,q0.6,q0.7,q0.8,q0.9\n");
    for line in text_in.lines().skip(1) {
        let (t, p) = line.split_once(',').unwrap();
        let target: jiff::Timestamp = t.parse().unwrap();
        let berlin = fms_core::time::berlin();
        let day = berlin.to_datetime(target).date();
        let issued = berlin.to_timestamp(day.yesterday().unwrap().at(10, 0, 0, 0)).unwrap();
        let p: f64 = p.parse().unwrap();
        let deciles: String = (0..9).map(|i| format!(",{:.3}", p + (f64::from(i) - 4.0) * 0.5)).collect();
        out.push_str(&format!("{issued},{t}{deciles}\n"));
    }
    let open = dir.join("open.csv");
    std::fs::write(&open, out).unwrap();
    let o = fms(&["bench", "forecast", "--load", load.to_str().unwrap(), "--open-model", open.to_str().unwrap()]);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    assert!(text(&o).contains("does not beat the open model: it loses"), "{}", text(&o));
}

/// Peak alarms as Kaas et al. score them, on FeederBW's F184 as metered: an hour window with a
/// missing quarter hour is left out, and the bench says how many.
#[test]
fn alarm_f1_is_scored_and_says_what_it_left_out() {
    let load = feederbw("F184-15min.csv");
    let o = fms(&["bench", "forecast", "--load", load.to_str().unwrap(), "--json"]);
    assert!(o.status.success(), "{}", text(&o));
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert!(v["peak_alarms"]["skipped_windows"].as_u64().unwrap() > 0, "{}", v["peak_alarms"]);
    let fms_alarms = v["peak_alarms"]["models"].as_array().unwrap().iter().find(|m| m["model"] == "fms").unwrap();
    for side in ["median", "q90"] {
        let f1 = fms_alarms[side]["f1"].as_f64().unwrap();
        assert!((0.0..=1.0).contains(&f1), "{fms_alarms}");
    }
    let t = text(&fms(&["bench", "forecast", "--load", load.to_str().unwrap()]));
    assert!(t.contains("alarm F1") && t.contains("hour windows with a missing quarter hour"), "{t}");
}

/// Chronos-3's recorded forecasts are better on WIS, with and without weather. The bench says so
/// and exits 1, as AI20's "beat it, or say it does not" asks.
#[test]
fn chronos3_beats_fms_and_the_bench_says_so() {
    let (load, weather) = (feederbw("F168-15min.csv"), feederbw("weather-day-ahead.csv"));
    let bench = |open: &str, more: &[&str]| {
        let open = feederbw(open);
        let args = ["bench", "forecast", "--load", load.to_str().unwrap(), "--open-model", open.to_str().unwrap(), "--json"];
        let o = fms(&[&args[..], more].concat());
        assert_eq!(o.status.code(), Some(1), "{}", text(&o));
        serde_json::from_slice::<serde_json::Value>(&o.stdout).unwrap()
    };
    let without = bench("F168-chronos3.csv", &[]);
    let with = bench("F168-chronos3-weather.csv", &["--weather", weather.to_str().unwrap()]);
    for v in [&without, &with] {
        assert_eq!(v["open_model"]["fms_beats_it"], false);
        assert_eq!(v["open_model"]["verdict"], "loses", "{}", v["open_model"]);
    }
    assert_eq!((&without["weather"], &with["weather"]), (&serde_json::json!(false), &serde_json::json!(true)));
    // The weather as forecast the day before still makes fms better than its own profile, and
    // Hong's vanilla regression, the weather baseline, forecasts every day despite meter gaps.
    let row = |m: &str| with["ranking"].as_array().unwrap().iter().find(|r| r["model"] == m).unwrap().clone();
    assert!(row("fms")["relative"].as_f64() < row("fms-profile")["relative"].as_f64(), "{}", with["ranking"]);
    assert_eq!(row("pooled-vanilla")["failed"], 0);
}

/// The 80 % interval holds about 80 % of the quarter hours on every bundled feeder, with and
/// without weather. The held-out feeders' figure is on the site (docs/benchmark).
#[test]
fn the_forecast_interval_covers_what_it_says() {
    let weather = feederbw("weather-day-ahead.csv");
    let loads = ["F168-15min.csv", "F184-15min.csv", "F190-15min.csv"].map(feederbw);
    let mut args = vec!["bench", "forecast", "--json"];
    for l in &loads {
        args.extend(["--load", l.to_str().unwrap()]);
    }
    for more in [&[][..], &["--weather", weather.to_str().unwrap()][..]] {
        let o = fms(&[&args[..], more].concat());
        assert!(o.status.success(), "{}", text(&o));
        let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
        let c = v["ranking"].as_array().unwrap().iter().find(|r| r["model"] == "fms").unwrap()["coverage_80"].as_f64().unwrap();
        assert!((c - 0.8).abs() <= 0.02, "{c}");
    }
}

fn wpuq() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/wpuq/households.csv")
}

/// Households somebody measured, under profiles that never saw them: the errors come in volts
/// with their source.
#[test]
fn measured_households_are_estimated_in_volts() {
    let args = ["bench", "households", wpuq().to_str().unwrap(), "--source", "WPuQ, February 2020"].map(str::to_owned);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let o = fms(&[&args[..], &["--json"]].concat());
    assert!(o.status.success(), "{}", text(&o));
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["source"], "WPuQ, February 2020");
    for run in v["runs"].as_array().unwrap() {
        let r = &run["report"];
        assert_eq!(r["steps"], 1344, "every step solved");
        // FNN Hinweis Netzzustandsermittlung §6: 10 % of the rating, 2 % of 230 V.
        assert!(r["current_p99"].as_f64().unwrap() < 0.10, "{r}");
        assert!(r["mean_phase"]["p99_v"].as_f64().unwrap() < 4.6, "{r}");
        // A single phase is harder than the mean, the customer's meter harder still.
        let rmse = |k: &str| r[k]["rmse_v"].as_f64().unwrap();
        assert!(rmse("mean_phase") < rmse("each_phase") && rmse("each_phase") < rmse("at_the_meter"), "{r}");
    }
    let t = text(&fms(&args));
    assert!(t.contains("WPuQ, February 2020") && t.contains("engineering judgement") && t.contains("4100"), "{t}");
}

/// Every envelope is safe, the polytope lets more through than the box, and inside either the
/// rebound after a station's request congests nothing.
#[test]
fn envelopes_are_safe_and_the_polytope_gives_more_than_the_box() {
    let dir = scratch("envelope");
    let o = fms(&["bench", "envelope", "--seeds", "3", "--json", "--export", dir.to_str().unwrap()]);
    assert!(o.status.success(), "{}", text(&o));
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    for r in v.as_array().unwrap() {
        assert_eq!((&r["unsafe_box"], &r["unsafe_polytope"]), (&serde_json::json!(0), &serde_json::json!(0)), "seed {}", r["seed"]);
        assert!(r["served_polytope"].as_f64() > r["served_box"].as_f64(), "seed {}", r["seed"]);
        for d in r["evening"].as_array().unwrap().iter().filter(|d| d["envelope"] == "box" || d["envelope"] == "polytope") {
            assert_eq!(d["congested_minutes"], 0.0, "seed {} {}", r["seed"], d["envelope"]);
            assert!(d["delivery"]["ratio"].as_f64().unwrap() > 0.9, "{d}");
        }
    }
    let handed: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join("envelope-seed1.json")).unwrap()).unwrap();
    assert_eq!(handed["sites"].as_array().unwrap().len(), handed["facets"][0]["per_kw"].as_array().unwrap().len());
}

/// A fault the fuse leaves standing never reads as congestion, and the bench says that fms is no
/// protection.
#[test]
fn a_weak_fault_is_not_taken_for_load() {
    let o = fms(&["bench", "faults", "--json"]);
    assert!(o.status.success(), "{}", text(&o));
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    let rows = v.as_array().unwrap();
    assert!(rows.iter().any(|r| r["fuse_melts"] == false) && rows.iter().any(|r| r["fuse_melts"] == true), "{v}");
    assert!(rows.iter().filter(|r| r["fuse_melts"] == false).all(|r| r["balanced_loading"].as_f64().unwrap() < 0.9), "{v}");
    assert!(text(&fms(&["bench", "faults"])).contains("fms is no protection"));
}

#[test]
fn a_signed_checkpoint_proves_one_record_and_refuses_a_rollback() {
    let dir = scratch("signed");
    assert!(fms(&["sim", "cold-snap", "--seed", "1", "--out", dir.join("day").to_str().unwrap()]).status.success());
    let log = dir.join("day/evidence.jsonl");
    let (key, state, note) = (dir.join("key"), dir.join("state"), dir.join("checkpoint.note"));
    let origin = "fms.example/evidence";
    let vkey = dir.join("key.vkey");
    let keygen = |out: &std::path::Path, origin: &str| fms(&["keygen", "--out", out.to_str().unwrap(), "--origin", origin]);
    let o = keygen(&key, origin);
    assert!(o.status.success() && text(&o).contains("ML-DSA-44"), "{}", text(&o));
    assert!(std::fs::read_to_string(&vkey).unwrap().starts_with("fms.example/evidence+"));
    assert!(!keygen(&key, origin).status.success(), "a key is never overwritten");
    #[cfg(unix)]
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&key).unwrap().permissions()) & 0o777, 0o600);
    let o = fms(&["checkpoint", log.to_str().unwrap(), "--origin", origin, "--key", key.to_str().unwrap(), "--state", state.to_str().unwrap()]);
    assert!(o.status.success(), "{}", text(&o));
    std::fs::write(&note, &o.stdout).unwrap();
    assert!(String::from_utf8_lossy(&o.stdout).starts_with(&format!("{origin}\n1274\n")));

    let proof = dir.join("proof.json");
    let o = fms(&["prove", log.to_str().unwrap(), "--record", "1", "--checkpoint", note.to_str().unwrap(), "--log-key", vkey.to_str().unwrap()]);
    assert!(o.status.success(), "{}", text(&o));
    std::fs::write(&proof, &o.stdout).unwrap();
    let check = |args: &[&std::path::Path]| {
        let mut argv = vec!["check-proof", proof.to_str().unwrap(), "--log-key", args[0].to_str().unwrap()];
        argv.extend(args.get(1).iter().flat_map(|w| ["--witnesses", w.to_str().unwrap()]));
        fms(&argv)
    };
    let o = check(&[&vkey]);
    assert!(o.status.success() && text(&o).contains("record 1 is in fms.example/evidence's log of 1274 records"), "{}", text(&o));

    // Another key, another origin, a witness that never cosigned: refused.
    let made = |name: &str, origin: &str| {
        assert!(keygen(&dir.join(name), origin).status.success());
        dir.join(format!("{name}.vkey"))
    };
    let stranger = made("key2", origin);
    assert_eq!(check(&[&stranger]).status.code(), Some(1));
    assert_eq!(check(&[&made("key3", "other.example/log")]).status.code(), Some(1));
    assert_eq!(check(&[&vkey, &made("key4", "witness.example")]).status.code(), Some(1));
    // Two witnesses with keys of their own cosign the checkpoint; the quorum counts them.
    let lines: Vec<String> = std::fs::read_to_string(&log).unwrap().lines().map(|l| format!("{l}\n")).collect();
    let mut tree = Tree::default();
    lines.iter().for_each(|l| tree.append(l.as_bytes()));
    let log_keys: Vec<Vkey> = vec![std::fs::read_to_string(&vkey).unwrap().trim().parse().unwrap()];
    let signed = std::fs::read_to_string(&note).unwrap();
    let request = tree.witness_request(0, &Checkpoint::verify(&signed, &log_keys).unwrap()).unwrap();
    let mut cosigned = signed.clone();
    let mut names = String::new();
    for name in ["agency.example", "auditor.example"] {
        let mut witness = Witness::create(dir.join(name), name, SigningKey::generate().unwrap(), &log_keys).unwrap();
        cosigned.push_str(witness.cosign(&request).unwrap().trim_end());
        cosigned.push('\n');
        writeln!(names, "{}", witness.vkey()).unwrap();
        assert!(witness.cosign(&request).is_err(), "a witness remembers what it cosigned and refuses to start over");
    }
    let (both, three) = (dir.join("witnesses"), dir.join("three-witnesses"));
    std::fs::write(&both, &names).unwrap();
    std::fs::write(&three, names + &std::fs::read_to_string(dir.join("key4.vkey")).unwrap()).unwrap();
    let cosigned_note = dir.join("cosigned.note");
    std::fs::write(&cosigned_note, cosigned).unwrap();
    let o = fms(&["prove", log.to_str().unwrap(), "--record", "1", "--checkpoint", cosigned_note.to_str().unwrap(), "--log-key", vkey.to_str().unwrap()]);
    assert!(o.status.success(), "{}", text(&o));
    let witnessed = dir.join("witnessed.json");
    std::fs::write(&witnessed, &o.stdout).unwrap();
    let quorum = |keys: &std::path::Path, n: &str| {
        let argv = ["check-proof", witnessed.to_str().unwrap(), "--log-key", vkey.to_str().unwrap(), "--witnesses", keys.to_str().unwrap(), "--quorum", n];
        fms(&argv)
    };
    let o = quorum(&both, "2");
    assert!(o.status.success() && text(&o).contains("cosigned by at least 2 of 2 witnesses"), "{}", text(&o));
    assert!(quorum(&three, "2").status.success());
    assert_eq!(quorum(&three, "3").status.code(), Some(1), "one of the three never cosigned");

    // A file without a key trusts nobody.
    let empty = dir.join("empty.vkey");
    std::fs::write(&empty, "# none yet\n").unwrap();
    let o = check(&[&empty]);
    assert!(!o.status.success() && text(&o).contains("no verifier key"), "{}", text(&o));

    // A shorter copy of the log is not signed again.
    let short = dir.join("short.jsonl");
    std::fs::write(&short, std::fs::read_to_string(&log).unwrap().lines().take(1000).map(|l| format!("{l}\n")).collect::<String>()).unwrap();
    let emptied = dir.join("emptied");
    std::fs::create_dir_all(&emptied).unwrap();
    let o = fms(&["checkpoint", log.to_str().unwrap(), "--origin", origin, "--key", key.to_str().unwrap(), "--state", emptied.to_str().unwrap()]);
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("is empty; restore"), "an emptied state directory hides a rollback");
    let o = fms(&["checkpoint", short.to_str().unwrap(), "--origin", origin, "--key", key.to_str().unwrap(), "--state", state.to_str().unwrap()]);
    assert!(!o.status.success() && text(&o).contains("a shorter log is refused"), "{}", text(&o));
}
