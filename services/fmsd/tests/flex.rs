//! `fmsd flex request|order|settle` end to end on the packaged examples: the baseline feeder's
//! transformer (18 kW) with premises H1 forecast at 16 ± 2 kW from 17:00 to 19:00.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

const EXPIRATION: &str = "2026-11-30T12:00:00Z";

fn fmsd(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_fmsd")).current_dir(dir).args(args).output().unwrap()
}

fn json(out: &Output) -> Value {
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap()
}

fn workspace() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (case, file) in [
        ("baseline", "feeder.json"),
        ("flex-forecast", "forecast.json"),
        ("flex-offer", "offer.json"),
        ("flex-d-prognosis", "prognosis.json"),
        ("flex-actual", "actual.json"),
    ] {
        assert!(fmsd(dir.path(), &["example", case, "--out", file]).status.success(), "{case}");
    }
    dir
}

fn ask<'a>(command: &'a str, at: &'a str) -> Vec<&'a str> {
    vec!["flex", command, "feeder.json", "--forecast", "forecast.json", "--expiration", EXPIRATION, "--at", at]
}

#[test]
fn a_forecast_congestion_becomes_a_reproducible_request() {
    let dir = workspace();
    let first = fmsd(dir.path(), &ask("request", "2026-11-30T08:00:00Z"));
    let report = json(&first);
    assert_eq!(report["congested"], json!([{"start": 69, "duration": 8, "expected_kw": 16.0, "sigma_kw": 2.0, "rating_kw": 18.0, "excess_kw": 1.29}]));
    let request = &report["request"];
    for (name, value) in [
        ("type", "de.fms.flex.request.sent"),
        ("dataschema", "urn:open-utility-stack:flex-request:1"),
        ("dataclassification", "internal"),
        ("subject", "ea1.2026-11.dso.example:cp-elm"),
    ] {
        assert_eq!(request[name], value, "{name}");
    }
    let spans: Vec<_> = request["data"]["isps"].as_array().unwrap().iter().map(|i| (i["start"].clone(), i["disposition"].clone())).collect();
    assert_eq!(spans, [(json!(1), json!("available")), (json!(69), json!("requested")), (json!(77), json!("available"))]);
    let requested = &request["data"]["isps"][1];
    assert_eq!((&requested["min_power"], &requested["max_power"]), (&json!(-18_000), &json!(-1_290)), "at least the excess less, at most the rating");
    assert_eq!(first.stdout, fmsd(dir.path(), &ask("request", "2026-11-30T08:00:00Z")).stdout, "the same files give the same request");
    assert!(!String::from_utf8_lossy(&first.stdout).contains("H1"), "no premises reaches the market");
    check(dir.path(), "flex-request@1", &request["data"]);

    let mut quiet: Value = serde_json::from_slice(&fs::read(dir.path().join("forecast.json")).unwrap()).unwrap();
    for isp in quiet["isps"].as_array_mut().unwrap() {
        isp["demand"]["H1"]["kw"] = json!(8.0);
    }
    fs::write(dir.path().join("forecast.json"), serde_json::to_vec(&quiet).unwrap()).unwrap();
    let report = json(&fmsd(dir.path(), &ask("request", "2026-11-30T08:00:00Z")));
    assert_eq!((report["request"].clone(), report["summary"].clone()), (Value::Null, json!("no congestion forecast: nothing to ask")));
}

#[test]
fn the_cheapest_options_cover_the_need_and_are_settled() {
    let dir = workspace();
    let mut args = ask("order", "2026-11-30T11:00:00Z");
    args.extend(["--offer", "offer.json"]);
    let out = fmsd(dir.path(), &args);
    let report = json(&out);
    assert_eq!((report["shortfall"].clone(), report["skipped"].clone()), (json!([]), json!([])));
    let orders = report["orders"].as_array().unwrap();
    let picked: Vec<_> = orders.iter().map(|o| (o["data"]["option_reference"].clone(), o["data"]["activation_factor"].clone())).collect();
    assert_eq!(picked, [(json!("heat-pumps"), json!("1")), (json!("wallboxes"), json!("0.15"))], "1000 W, then 300 of 2000 W for the 290 W left");
    for o in orders {
        assert_eq!(
            (o["type"].clone(), o["dataclassification"].clone(), o["causationid"].clone()),
            (json!("de.fms.flex.order.sent"), json!("confidential"), json!("agr-offer-2026-12-01-elm"))
        );
        assert_eq!(o["subject"], o["data"]["client_reference"]);
        check(dir.path(), "flex-order@1", &o["data"]);
    }
    assert_eq!(out.stdout, fmsd(dir.path(), &args).stdout, "the same offers give the same orders");
    assert!(!String::from_utf8_lossy(&out.stdout).contains("H1"));

    fs::write(dir.path().join("order.json"), serde_json::to_vec(&orders[0]).unwrap()).unwrap();
    let settle = ["flex", "settle", "--order", "order.json", "--d-prognosis", "prognosis.json", "--actual", "actual.json", "--at", "2026-12-02T08:00:00Z"];
    let settled = json(&fmsd(dir.path(), &settle));
    assert_eq!((settled["type"].clone(), settled["causationid"].clone()), (json!("de.fms.flex.settlement.sent"), orders[0]["id"].clone()));
    let isp71 = &settled["data"]["isps"][2];
    assert_eq!((isp71["delivered_flex_power"].clone(), isp71["power_deficiency"].clone()), (json!(-900), json!(100)), "15.1 kW against a 16 kW prognosis");
    assert!(settled["data"]["settlement_digest"].as_str().unwrap().starts_with("sha256:"));

    // One trace from the request through its orders to the settlement, a span each.
    let trace = |e: &Value| e["traceparent"].as_str().unwrap().split('-').nth(1).unwrap().to_owned();
    let request = json(&fmsd(dir.path(), &ask("request", "2026-11-30T11:00:00Z")))["request"].clone();
    let round = trace(&request);
    assert_eq!(round, request["id"].as_str().unwrap().replace('-', ""), "the round's trace id is the request's message id");
    assert!(orders.iter().all(|o| trace(o) == round) && trace(&settled) == round);
    assert_ne!(orders[0]["traceparent"], orders[1]["traceparent"], "each order is a span of its own");
    check(dir.path(), "flex-settlement@1", &settled["data"]);
}

#[test]
fn what_does_not_fit_is_refused_or_skipped() {
    let dir = workspace();
    let forecast: Value = serde_json::from_slice(&fs::read(dir.path().join("forecast.json")).unwrap()).unwrap();
    let refused = |change: &dyn Fn(&mut Value), expected: &str| {
        let mut f = forecast.clone();
        change(&mut f);
        fs::write(dir.path().join("bad.json"), serde_json::to_vec(&f).unwrap()).unwrap();
        let out = fmsd(dir.path(), &["flex", "request", "feeder.json", "--forecast", "bad.json", "--expiration", EXPIRATION]);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && out.stdout.is_empty() && err.contains(expected), "{expected}: {err}");
    };
    refused(&|f| f["isps"][0]["demand"] = json!({"H9": {"kw": 1.0, "sigma": 0.0}}), "connection H9 is not in the export");
    refused(&|f| f["isps"][0]["demand"]["H1"]["sigma"] = json!(-1.0), "a spread is negative");
    refused(&|f| f["isps"][0]["isp"] = json!(97), "ISP 97 is outside");
    refused(&|f| f["asset"] = json!("T9"), "asset T9 is not in the export");

    let mut offer: Value = serde_json::from_slice(&fs::read(dir.path().join("offer.json")).unwrap()).unwrap();
    offer["data"]["flex_request"] = json!("00000000-0000-4000-8000-000000000000");
    offer["data"]["market"]["conversation_id"] = json!("00000000-0000-4000-8000-000000000000");
    fs::write(dir.path().join("other.json"), serde_json::to_vec(&offer).unwrap()).unwrap();
    let mut args = ask("order", "2026-11-30T11:00:00Z");
    args.extend(["--offer", "other.json"]);
    let report = json(&fmsd(dir.path(), &args));
    assert_eq!(report["skipped"][0]["reason"], "answers another request");
    assert_eq!(report["shortfall"].as_array().unwrap().len(), 8, "every congested ISP stays visible");
    assert_eq!(report["shortfall"][0], json!({"isp": 69, "watts": -1290}));

    offer["dataschema"] = json!("urn:open-utility-stack:flex-order:1");
    fs::write(dir.path().join("other.json"), serde_json::to_vec(&offer).unwrap()).unwrap();
    let out = fmsd(dir.path(), &args);
    assert!(!out.status.success() && String::from_utf8_lossy(&out.stderr).contains("dataschema"));
}

/// `check.py <profile>` when the umbrella checkout and `uv` are present.
fn check(dir: &Path, profile: &str, data: &Value) {
    let umbrella =
        std::env::var_os("FMS_UMBRELLA").map_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../open-utility-stack"), PathBuf::from);
    let script = umbrella.join("contracts/check.py");
    if !script.exists() || Command::new("uv").arg("--version").output().is_err() {
        eprintln!("skipped: no umbrella checkout at {} or no uv", umbrella.display());
        return;
    }
    let path = dir.join("document.json");
    fs::write(&path, serde_json::to_vec_pretty(data).unwrap()).unwrap();
    let out = Command::new("uv").args(["run", "--quiet"]).arg(&script).arg(profile).arg(&path).output().unwrap();
    assert!(out.status.success(), "{profile}: {}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
}
