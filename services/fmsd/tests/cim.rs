//! Exercise the installed CIM commissioning workflow without a checkout or a running station.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, path::Path, process::Command};

fn run(directory: &Path, args: &[&str], success: bool) -> Vec<u8> {
    let result = Command::new(env!("CARGO_BIN_EXE_fmsd")).current_dir(directory).args(args).output().unwrap();
    assert_eq!(result.status.success(), success, "{args:?}: {}\n{}", String::from_utf8_lossy(&result.stdout), String::from_utf8_lossy(&result.stderr));
    result.stdout
}

fn examples(directory: &Path) {
    run(directory, &["example", "cim-feeder", "--out", "model.xml"], true);
    run(directory, &["example", "cim-bindings", "--out", "bindings.json"], true);
}

fn import(directory: &Path, extra: &[&str], success: bool) -> Value {
    let mut args = vec!["import-cim", "--model", "model.xml", "--bindings", "bindings.json"];
    args.extend_from_slice(extra);
    serde_json::from_slice(&run(directory, &args, success)).unwrap()
}

fn digest(path: &Path) -> String {
    hex(&Sha256::digest(fs::read(path).unwrap()))
}

#[test]
fn preview_and_commission_use_the_same_bytes_and_never_manufacture_observations() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    examples(cwd);
    let mut preview = import(cwd, &[], true);
    assert_eq!(fs::read_dir(cwd).unwrap().count(), 2);
    assert_eq!(preview["status"], "ready");
    assert_eq!(preview["profile"], "cgmes3-eq-radial-v1");
    assert_eq!(preview["written"], false);
    assert_eq!(preview["feeder"], "Elm");
    assert_eq!(preview["model_sha256"], digest(&cwd.join("model.xml")));
    assert_eq!(preview["bindings_sha256"], digest(&cwd.join("bindings.json")));
    preview["written"] = json!(true);
    let report = import(cwd, &["--out", "feeder.json"], true);
    assert_eq!(preview, report);
    assert_eq!(report["export_sha256"], digest(&cwd.join("feeder.json")));
    let model: Value = serde_json::from_slice(&fs::read(cwd.join("feeder.json")).unwrap()).unwrap();
    assert_eq!(model["grid"], report["grid"]);
    assert_eq!(model["asset_names"], report["asset_names"]);
    assert_eq!(model["assignments_revision"], "unassigned");
    assert_eq!(model["connections"], json!([]));
    assert_eq!(model["rows"], json!([]));
    let commission: Value = serde_json::from_slice(&run(cwd, &["commission", "feeder.json", "--on", "2026-01-15"], true)).unwrap();
    assert_eq!(commission["input_sha256"], report["export_sha256"]);
    assert_eq!(commission["commissioning"]["targets"], json!([]));
    run(cwd, &["replay-input", "feeder.json", "--evidence", "evidence.jsonl"], false);
    assert!(!cwd.join("evidence.jsonl").exists());

    let protected = import(cwd, &["--out", "model.xml"], false);
    assert_eq!(protected["written"], false);
    assert_eq!(protected["diagnostic"]["code"], "output-create");
    assert_eq!(digest(&cwd.join("model.xml")), report["model_sha256"]);
}

#[test]
fn commissioning_errors_return_actionable_json_without_publishing_any_file() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    examples(cwd);
    let binding_path = cwd.join("bindings.json");
    let mut bindings: Value = serde_json::from_slice(&fs::read(&binding_path).unwrap()).unwrap();
    let removed = bindings["grid"]["ratings_kw"].as_array_mut().unwrap().pop().unwrap();
    fs::write(&binding_path, bindings.to_string()).unwrap();
    let rejected = import(cwd, &["--out", "feeder.json"], false);
    assert_eq!(rejected["status"], "needs-review");
    assert_eq!(rejected["diagnostic"]["object"], removed["equipment_mrid"]);
    assert_eq!(rejected["written"], false);
    assert!(!cwd.join("feeder.json").exists());
    assert!(rejected["diagnostic"].get("position").is_none(), "a binding finding has no model position");

    let model_path = cwd.join("model.xml");
    let model = fs::read(&model_path).unwrap();
    fs::write(&model_path, &model[..model.len() / 2]).unwrap();
    let cut = import(cwd, &["--out", "feeder.json"], false);
    assert_eq!(cut["diagnostic"]["code"], "truncated");
    assert!(cut["diagnostic"]["position"]["line"].as_u64().is_some_and(|line| line > 1), "{cut}");
    assert!(!cwd.join("feeder.json").exists());
    fs::write(&model_path, &model).unwrap();

    for contents in [format!("{bindings} null"), " ".repeat(128 * 1024 + 1)] {
        fs::write(&binding_path, contents).unwrap();
        let bad = import(cwd, &["--out", "feeder.json"], false);
        assert_eq!(bad["diagnostic"]["object"], "bindings");
        assert!(!cwd.join("feeder.json").exists());
    }
    fs::remove_file(cwd.join("model.xml")).unwrap();
    fs::create_dir(cwd.join("model.xml")).unwrap();
    let bad = import(cwd, &[], false);
    assert_eq!(bad["diagnostic"]["code"], "model-read");
}

/// Lowercase hex of a digest.
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn locations_reach_the_model_and_a_partial_geography_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    examples(cwd);
    run(cwd, &["example", "cim-locations", "--out", "gl.xml"], true);
    let report = import(cwd, &["--locations", "gl.xml", "--out", "feeder.json"], true);
    assert_eq!(report["placed"], 3);
    assert_eq!(report["locations_sha256"], digest(&cwd.join("gl.xml")));
    let model: Value = serde_json::from_slice(&fs::read(cwd.join("feeder.json")).unwrap()).unwrap();
    let transformer = report["grid"]["transformer"]["id"].as_str().unwrap();
    assert_eq!(model["locations"][transformer], json!([[9.9312, 53.5518]]));
    run(cwd, &["commission", "feeder.json", "--on", "2026-01-15"], true);

    // A model without locations has no locations field at all.
    let plain = import(cwd, &[], true);
    assert_eq!(plain["placed"], 0);
    assert!(plain.get("locations_sha256").is_none());

    let gl = fs::read_to_string(cwd.join("gl.xml")).unwrap();
    fs::write(cwd.join("utm.xml"), gl.replace("EPSG::4326", "EPSG::25832")).unwrap();
    let refused = import(cwd, &["--locations", "utm.xml", "--out", "utm.json"], false);
    assert_eq!(refused["diagnostic"]["code"], "location-crs");
    assert!(!cwd.join("utm.json").exists());

    // Hand-written geography is checked as the import checks it: equipment only, complete.
    let mut edited = model.clone();
    edited["locations"]["Elm LV bus"] = json!([[9.93, 53.55]]);
    fs::write(cwd.join("node.json"), serde_json::to_vec(&edited).unwrap()).unwrap();
    run(cwd, &["commission", "node.json", "--on", "2026-01-15"], false);
    let mut partial = model;
    partial["locations"].as_object_mut().unwrap().remove(transformer);
    fs::write(cwd.join("partial.json"), serde_json::to_vec(&partial).unwrap()).unwrap();
    run(cwd, &["commission", "partial.json", "--on", "2026-01-15"], false);
}
