//! `fmsd erasure` end to end: a real export and evidence log from the baseline example.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

const ERASURE: &str = "0193a1b2-7c3d-7e4f-8a9b-0c1d2e3f4a5b";

fn fmsd(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_fmsd")).current_dir(dir).env("FMS_ACTOR", "dpo.weber").args(args).output().unwrap()
}

/// The baseline export (premises `H1`, targets `bay-1` and `ems-1`, operator `customer-01`)
/// and the evidence its replay writes.
fn workspace() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    assert!(fmsd(dir.path(), &["example", "baseline", "--out", "feeder.json"]).status.success());
    assert!(fmsd(dir.path(), &["replay-input", "feeder.json", "--evidence", "evidence.jsonl"]).status.success());
    dir
}

fn event(ids: &[&str]) -> Value {
    // An EMS target or market resource is a `unit`, a premises a `metering-point`.
    let kind = |id: &str| if id.starts_with("ems-") || id.starts_with('C') { "unit" } else { "metering-point" };
    let aka: Vec<Value> = ids.iter().map(|id| json!({"kind": kind(id), "id": id, "scheme": "msb"})).collect();
    json!({
        "specversion": "1.0", "id": ERASURE, "source": "urn:msb:erasure", "type": "de.msb.party.erased",
        "dataschema": "urn:open-utility-stack:erasure:1", "time": "2026-11-29T09:30:00Z",
        "dataclassification": "confidential", "dataregulation": "GDPR", "datacategory": "standard",
        "data": {"profile": "erasure@1", "subject": {"kind": "party", "id": "p-1"}, "also_known_as": aka,
            "basis": "request", "erased_at": "2026-11-29T09:30:00Z"},
    })
}

fn erase(dir: &Path, event: &Value, args: &[&str]) -> (Option<i32>, String, String) {
    fs::write(dir.join("erasure.json"), serde_json::to_vec(event).unwrap()).unwrap();
    let out = fmsd(dir, &[&["erasure", "erasure.json"], args].concat());
    (out.status.code(), String::from_utf8(out.stdout).unwrap(), String::from_utf8(out.stderr).unwrap())
}

fn digest(path: PathBuf) -> String {
    hex(&Sha256::digest(fs::read(path).unwrap()))
}

#[test]
fn a_commissioned_premises_is_pending_and_nothing_is_changed() {
    let dir = workspace();
    let before = (digest(dir.path().join("feeder.json")), digest(dir.path().join("evidence.jsonl")));
    let both = ["--export", "feeder.json", "--evidence", "evidence.jsonl"];
    for name in ["ems-1", "customer-01", "C1137355923"] {
        let (code, out, err) = erase(dir.path(), &event(&[name]), &both);
        assert_eq!(code, Some(3), "{name}: {err}");
        let answer: Value = serde_json::from_str(&err).unwrap();
        assert_eq!(answer["status"], "action-required");
        assert_eq!(answer["actions"], json!([{"action": "remove-from-export", "export": "feeder.json", "premises": "H1"}]), "{name}");
        // At once, the pending answer to forward; its own id, so the final one can follow.
        let pending: Value = serde_json::from_str(&out).unwrap();
        assert_eq!((pending["type"].clone(), pending["id"].clone()), (json!("de.fms.erasure.confirmed"), json!(format!("{ERASURE}/fms/pending"))));
        assert_eq!((pending["data"]["outcome"].clone(), pending["data"]["erasure"].clone()), (json!("pending"), json!(ERASURE)));
        let by: jiff::civil::Date = pending["data"]["expected_by"].as_str().unwrap().parse().unwrap();
        let today: jiff::civil::Date = jiff::Timestamp::now().to_string()[..10].parse().unwrap();
        assert!(by > today, "{by}");
        check(dir.path(), &pending["data"]);
    }
    let (_, out, _) = erase(dir.path(), &event(&["ems-1"]), &[&both[..], &["--expected-by", "2030-01-31"]].concat());
    assert_eq!(serde_json::from_str::<Value>(&out).unwrap()["data"]["expected_by"], "2030-01-31");
    let (code, out, err) = erase(dir.path(), &event(&["ems-1"]), &[&both[..], &["--expected-by", "2020-01-31"]].concat());
    assert!(code == Some(1) && out.is_empty() && err.contains("in the past"), "{err}");
    assert_eq!(before, (digest(dir.path().join("feeder.json")), digest(dir.path().join("evidence.jsonl"))));

    // Once the person has acted (here: the answer without the export), the final answer for
    // the same erasure, under the id the pending one left free.
    let (code, out, err) = erase(dir.path(), &event(&["ems-1"]), &["--evidence", "evidence.jsonl"]);
    assert_eq!(code, Some(0), "{err}");
    let last: Value = serde_json::from_str(&out).unwrap();
    assert_eq!((last["id"].clone(), last["data"]["erasure"].clone()), (json!(format!("{ERASURE}/fms")), json!(ERASURE)));
    assert_ne!(last["data"]["outcome"], "pending");
}

#[test]
fn evidence_alone_is_retained_and_nothing_held_is_none_held() {
    let dir = workspace();
    let before = (digest(dir.path().join("feeder.json")), digest(dir.path().join("evidence.jsonl")));
    let (code, out, err) = erase(dir.path(), &event(&["ems-1"]), &["--evidence", "evidence.jsonl", "--source", "urn:fms:feeder:elm"]);
    assert_eq!(code, Some(0), "{err}");
    let confirmed: Value = serde_json::from_str(&out).unwrap();
    for (name, value) in [
        ("type", "de.fms.erasure.confirmed"),
        ("dataschema", "urn:open-utility-stack:erasure:1#/$defs/Confirmation"),
        ("id", &format!("{ERASURE}/fms")),
        ("source", "urn:fms:feeder:elm"),
        ("subject", "p-1"),
        ("causationid", ERASURE),
        ("dataclassification", "confidential"),
        ("dataregulation", "GDPR"),
        ("datacategory", "standard"),
    ] {
        assert_eq!(confirmed[name], value, "{name}");
    }
    assert_eq!((&confirmed["authtype"], &confirmed["authid"]), (&json!("user"), &json!("dpo.weber")), "the officer who answered is named");
    // The baseline's last reduction of ems-1 ended on 15 Jan 2026.
    let still_kept = jiff::Timestamp::now() < "2028-01-15T23:00:00Z".parse().unwrap();
    let data = &confirmed["data"];
    assert_eq!(data["outcome"], if still_kept { "retained" } else { "anonymised" });
    if still_kept {
        assert_eq!(data["retained"][0]["until"], "2028-01-15");
    }
    assert_eq!(data["subject"], json!({"kind": "party", "id": "p-1"}), "only the erasure's subject, nothing fms holds");
    check(dir.path(), data);

    let (code, out, _) = erase(dir.path(), &event(&["H9"]), &["--export", "feeder.json", "--evidence", "evidence.jsonl"]);
    assert_eq!(code, Some(0));
    let data = &serde_json::from_str::<Value>(&out).unwrap()["data"];
    assert_eq!((&data["outcome"], data.get("retained")), (&json!("none-held"), None));
    check(dir.path(), data);
    assert_eq!(before, (digest(dir.path().join("feeder.json")), digest(dir.path().join("evidence.jsonl"))), "a confirming run changes nothing");
}

#[test]
fn the_event_is_refused_before_any_export_or_log_is_opened() {
    let dir = workspace();
    let missing = ["--export", "absent.json", "--evidence", "absent.jsonl"];
    let mut other = event(&["ems-1"]);
    other["dataschema"] = json!("urn:open-utility-stack:flex-offer:1");
    let mut unclassified = event(&["ems-1"]);
    unclassified.as_object_mut().unwrap().remove("dataclassification");
    let mut secret = event(&["ems-1"]);
    secret["dataclassification"] = json!("secret");
    for (e, expected) in [(other, "dataschema"), (unclassified, "dataclassification"), (secret, "dataclassification")] {
        let (code, _, err) = erase(dir.path(), &e, &missing);
        assert_eq!(code, Some(1));
        assert!(err.contains(expected) && !err.contains("absent"), "{err}");
    }
    fs::write(dir.path().join("big.json"), vec![b' '; 64 * 1024 + 1]).unwrap();
    let out = fmsd(dir.path(), &["erasure", "big.json"]);
    assert!(String::from_utf8_lossy(&out.stderr).contains("64 KiB"));
}

#[test]
fn a_rewritten_log_is_refused() {
    let dir = workspace();
    let path = dir.path().join("evidence.jsonl");
    let tampered = fs::read_to_string(&path).unwrap().replacen("\"ems-1\"", "\"ems-2\"", 1);
    fs::write(dir.path().join("tampered.jsonl"), tampered).unwrap();
    let (code, out, err) = erase(dir.path(), &event(&["ems-1"]), &["--evidence", "tampered.jsonl"]);
    assert_eq!((code, out.as_str()), (Some(1), ""), "{err}");
    assert!(err.contains("tampered.jsonl"), "{err}");
}

/// `check.py 'erasure@1#Confirmation'` when the umbrella checkout and `uv` are present.
fn check(dir: &Path, data: &Value) {
    let umbrella =
        std::env::var_os("FMS_UMBRELLA").map_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../open-utility-stack"), PathBuf::from);
    let script = umbrella.join("contracts/check.py");
    if !script.exists() || Command::new("uv").arg("--version").output().is_err() {
        eprintln!("skipped: no umbrella checkout at {} or no uv", umbrella.display());
        return;
    }
    let path = dir.join("confirmation.json");
    fs::write(&path, serde_json::to_vec_pretty(data).unwrap()).unwrap();
    let out = Command::new("uv").args(["run", "--quiet"]).arg(&script).arg("erasure@1#Confirmation").arg(&path).output().unwrap();
    assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
}

/// Lowercase hex of a digest.
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
