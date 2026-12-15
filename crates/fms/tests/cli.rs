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
fn the_phase_bench_proposes_a_rotation_the_truth_confirms_and_fms_rotation_reads_the_station() {
    let dir = scratch("phases");
    let o = fms(&["bench", "phases", "--seeds", "1", "--json", "--export", dir.to_str().unwrap()]);
    // The FMS leaves the hidden overload alone (§ 14a cannot reach it); the rotation clears it.
    assert!(o.status.success(), "{}", text(&o));
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert!(v[0]["with"]["hidden_minutes"].as_f64().unwrap() > 0.0, "{v}");
    assert!(v[0]["membership"].as_array().is_some_and(|m| !m.is_empty()));
    let rotate = v[0]["station"].as_array().unwrap().iter().find(|p| p["verdict"] == "rotate").expect("a rotation");
    assert_eq!(rotate["check"]["after"]["verdict"], "within-rating", "{rotate}");

    let csv = dir.join("station-seed1.csv");
    let o = fms(&["rotation", csv.to_str().unwrap()]);
    assert_eq!(o.status.code(), Some(1), "an asset needs a measure: {}", text(&o));
    let t = text(&o);
    assert!(t.contains(&format!("rotate: move {}", rotate["rotation"]["to"].as_array().unwrap().iter().map(|x| x[1].as_u64().unwrap()).sum::<u64>())), "{t}");
    assert!(t.contains("16 A") && t.contains("2026 edition is unchecked"), "the assumptions are printed: {t}");
    let md = text(&fms(&["rotation", csv.to_str().unwrap(), "--format", "markdown"]));
    assert!(md.contains("Ziff. 7.1 c") && md.contains("Netzoptimierung: Phasentausch"), "{md}");
    assert!(md.contains("16 A") && md.contains("Ausgabe 2026 ist ungeprüft"), "{md}");
    let json: serde_json::Value = serde_json::from_slice(&fms(&["rotation", csv.to_str().unwrap(), "--format", "json"]).stdout).unwrap();
    let assumptions = json["assumptions"].to_string();
    assert!(assumptions.contains("16 A") && assumptions.contains("2026 edition is unchecked"), "{json}");

    let control = fms(&["bench", "phases", "--seeds", "1", "--symmetric"]);
    assert!(control.status.success(), "{}", text(&control));
    assert!(text(&control).contains("negative control"), "{}", text(&control));
    assert!(text(&control).contains("10 Ω"), "{}", text(&control));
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

/// Chronos-2's recorded forecasts (no weather): on WIS and at the daily peak the two cannot be
/// told apart. The bench says fms does not beat it and exits 1, as AI20's "beat it, or say it does
/// not" asks.
#[test]
fn fms_does_not_beat_chronos2_on_wis_and_the_bench_says_so() {
    let (load, open) = (feederbw("F168-15min.csv"), feederbw("F168-chronos2.csv"));
    let o = fms(&["bench", "forecast", "--load", load.to_str().unwrap(), "--open-model", open.to_str().unwrap(), "--json"]);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["open_model"]["fms_beats_it"], false);
    assert_eq!(v["open_model"]["verdict"], "no-significant-difference", "{}", v["open_model"]);
    assert_eq!(v["open_model"]["peak_verdict"], "no-significant-difference", "{}", v["open_model"]);
    let peak = &v["open_model"]["relative_peak"];
    assert!(peak["low"].as_f64().unwrap() < 1.0 && peak["high"].as_f64().unwrap() > 1.0, "{peak}");
}

/// With FeederBW's weather for both, Chronos-2 is the state of the art (arXiv 2607.01966) and fms
/// loses on WIS; the weather still makes fms better than its own profile, and the bench says
/// that the weather is an upper bound.
#[test]
fn with_the_same_weather_chronos2_wins_and_fms_improves_on_its_profile() {
    let (load, weather, open) = (feederbw("F168-15min.csv"), feederbw("F168-weather.csv"), feederbw("F168-chronos2-weather.csv"));
    let args = ["bench", "forecast", "--load", load.to_str().unwrap(), "--weather", weather.to_str().unwrap(), "--open-model", open.to_str().unwrap()];
    let o = fms(&[&args[..], &["--json"]].concat());
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["weather"], true);
    assert_eq!(v["open_model"]["verdict"], "loses", "{}", v["open_model"]);
    let relative = |m: &str| v["ranking"].as_array().unwrap().iter().find(|r| r["model"] == m).unwrap()["relative"].as_f64().unwrap();
    assert!(relative("fms") < relative("fms-profile"), "{}", v["ranking"]);
    // Hong's vanilla regression is the weather baseline: pooled across months on nine weeks of
    // history, it forecasts every day, gaps in the meter's history notwithstanding.
    let hong = v["ranking"].as_array().unwrap().iter().find(|r| r["model"] == "pooled-vanilla").unwrap();
    assert_eq!(hong["failed"], 0, "{hong}");
    let t = text(&fms(&args));
    assert!(t.contains("an upper bound"), "{t}");
    let o = fms(&["bench", "forecast", "--load", load.to_str().unwrap(), "--weather", weather.to_str().unwrap(), "--weather", weather.to_str().unwrap()]);
    assert_eq!(o.status.code(), Some(2), "one weather file per load: {}", text(&o));
}

#[test]
fn a_signed_checkpoint_proves_one_record_and_refuses_a_rollback() {
    let dir = scratch("signed");
    assert!(fms(&["sim", "cold-snap", "--seed", "1", "--out", dir.join("day").to_str().unwrap()]).status.success());
    let log = dir.join("day/evidence.jsonl");
    let (key, state, note) = (dir.join("key"), dir.join("state"), dir.join("checkpoint.note"));
    let o = fms(&["keygen", "--out", key.to_str().unwrap()]);
    let public = text(&o).lines().find_map(|l| l.trim().strip_prefix("public key")).unwrap().trim().to_owned();
    assert!(!fms(&["keygen", "--out", key.to_str().unwrap()]).status.success(), "a key is never overwritten");
    #[cfg(unix)]
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&key).unwrap().permissions()) & 0o777, 0o600);
    let origin = "fms.example/evidence";
    let o = fms(&["checkpoint", log.to_str().unwrap(), "--origin", origin, "--key", key.to_str().unwrap(), "--state", state.to_str().unwrap()]);
    assert!(o.status.success(), "{}", text(&o));
    std::fs::write(&note, &o.stdout).unwrap();
    assert!(String::from_utf8_lossy(&o.stdout).starts_with(&format!("{origin}\n1351\n")));

    let proof = dir.join("proof.json");
    let o = fms(&["prove", log.to_str().unwrap(), "--record", "1", "--checkpoint", note.to_str().unwrap(), "--origin", origin, "--public-key", &public]);
    assert!(o.status.success(), "{}", text(&o));
    std::fs::write(&proof, &o.stdout).unwrap();
    let o = fms(&["check-proof", proof.to_str().unwrap(), "--origin", origin, "--public-key", &public]);
    assert!(o.status.success() && text(&o).contains("record 1 is in fms.example/evidence's log of 1351 records"), "{}", text(&o));

    // Another key, another origin, a witness that never cosigned: refused.
    let stranger = text(&fms(&["keygen", "--out", dir.join("key2").to_str().unwrap()]))
        .lines()
        .find_map(|l| l.trim().strip_prefix("public key"))
        .unwrap()
        .trim()
        .to_owned();
    assert_eq!(fms(&["check-proof", proof.to_str().unwrap(), "--origin", origin, "--public-key", &stranger]).status.code(), Some(1));
    assert_eq!(fms(&["check-proof", proof.to_str().unwrap(), "--origin", "other.example/log", "--public-key", &public]).status.code(), Some(1));
    let witness = format!("witness.example={stranger}");
    assert_eq!(fms(&["check-proof", proof.to_str().unwrap(), "--origin", origin, "--public-key", &public, "--witness", &witness]).status.code(), Some(1));

    // A shorter copy of the log is not signed again.
    let short = dir.join("short.jsonl");
    std::fs::write(&short, std::fs::read_to_string(&log).unwrap().lines().take(1000).map(|l| format!("{l}\n")).collect::<String>()).unwrap();
    let o = fms(&["checkpoint", short.to_str().unwrap(), "--origin", origin, "--key", key.to_str().unwrap(), "--state", state.to_str().unwrap()]);
    assert!(!o.status.success() && text(&o).contains("a shorter log is refused"), "{}", text(&o));
}
