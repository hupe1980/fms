//! Exercise the reporting owner's private review and the public CSV boundary.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use fms_core::{prelude::*, sim};
use jiff::{SignedDuration, Timestamp};
use serde_json::{Value, json};
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output as ProcessOutput},
    sync::OnceLock,
};

const START: &str = "2026-04-01T00:00:00+02:00";
const END: &str = "2026-05-01T00:00:00+02:00";
const AREA: &str = "F0000000000";

fn span(unit: &str, target: &str, from: &str, until: &str) -> Value {
    json!({"unit":unit,"target":target,"area":AREA,"postcode":"01234","installed_kw":11,"from":from,"until":until})
}

fn sample_log(orders: &[(&str, &str)]) -> (Log, Vec<Value>) {
    static EXAMPLE: OnceLock<fms_core::command::Command> = OnceLock::new();
    let template = EXAMPLE.get_or_init(|| {
        let run = sim::run(&sim::day("cold-snap").unwrap(), 1).unwrap();
        run.log
            .records()
            .iter()
            .find_map(|r| match &r.event {
                Output::Command(c) => Some(c.clone()),
                _ => None,
            })
            .unwrap()
    });
    let mut log = Log::new();
    let mut attestations = vec![];
    for (i, (target, start)) in orders.iter().enumerate() {
        let mut c = template.clone();
        let at: Timestamp = start.parse().unwrap();
        c.connection = ConnectionId((*target).into());
        c.assignment = None;
        c.msg = MessageId(i as u64 + 1);
        c.limit = Kw(4.2);
        c.decided_at = at;
        c.valid_until = at + SignedDuration::from_hours(1);
        attestations.push(json!({"command_seq":i+1,"reference":format!("dso-receipt-{i}"),"outcome":{"status":"executed","from":at,"until":c.valid_until}}));
        log.append(at, Output::Command(c));
    }
    (log, attestations)
}

struct Case {
    _root: tempfile::TempDir,
    workspace: PathBuf,
    approvals: PathBuf,
    manifest: Value,
}
impl Case {
    fn new(orders: &[(&str, &str)], register: Vec<Value>) -> Self {
        let root = tempfile::tempdir().unwrap();
        let workspace = root.path().join("data");
        let approvals = root.path().join("owners");
        fs::create_dir(&workspace).unwrap();
        fs::create_dir(&approvals).unwrap();
        let (log, executions) = sample_log(orders);
        fs::write(workspace.join("evidence"), log.to_jsonl()).unwrap();
        fs::write(workspace.join("register"), serde_json::to_vec(&register).unwrap()).unwrap();
        let manifest = json!({"schema_version":1,"month":"2026-04","area":AREA,"dso":"test-only","origin":"field","expected_head":log.head(),"register":"register","evidence":"evidence","register_complete":true,"coverage":[{"from":START,"until":END}],"plan":{"measure":"keine-massnahme","completion":null},"count_policy":"bdew-2025-05-registered-peak","execution_profile":"fixture-execution-profile","executions":executions});
        Self { _root: root, workspace, approvals, manifest }
    }
    fn write(&self) {
        fs::write(self.workspace.join("manifest"), serde_json::to_vec(&self.manifest).unwrap()).unwrap();
    }
    fn invoke(&self, args: &[&str]) -> ProcessOutput {
        self.write();
        Command::new(env!("CARGO_BIN_EXE_fms"))
            .current_dir(&self.workspace)
            .env("FMS_REPORT_APPROVAL_DIR", &self.approvals)
            .arg("publish")
            .args(args)
            .output()
            .unwrap()
    }
    fn review(&self) -> Value {
        let o = self.invoke(&["review", "--manifest", "manifest", "--json"]);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        serde_json::from_slice(&o.stdout).unwrap()
    }
    fn approve(&self, digest: &Value) {
        fs::write(
            self.approvals.join("record"),
            json!({"reviewer":"test owner","reference_month_check":"independent test worksheet","review_sha256":digest}).to_string(),
        )
        .unwrap();
    }
    fn export(&self) -> ProcessOutput {
        self.invoke(&["export", "--manifest", "manifest", "--approval", "record", "--out", "public.csv"])
    }
    fn rows(&self) -> PathBuf {
        self.workspace.join("public.csv")
    }
}

#[test]
fn dated_population_and_area_membership_are_separate_from_commands() {
    let day2 = "2026-04-02T00:00:00+02:00";
    let day3 = "2026-04-03T00:00:00+02:00";
    let mut moved = span("private-C", "C", day3, END);
    moved["area"] = json!("other");
    let case = Case::new(
        &[("A", "2026-04-01T06:00:00Z"), ("B", "2026-04-01T07:00:00Z")],
        vec![
            span("private-A", "A", START, END),
            span("private-B", "B", START, END),
            span("private-C", "C", day2, day3),
            moved,
            span("private-D", "D", day3, END),
        ],
    );
    let r = case.review();
    assert_eq!(r["counts"], json!({"registered_peak":3,"distinct_controlled":2,"concurrent_peak":1}));
    assert_eq!(r["status"], "ready-for-review");
}

#[test]
fn approved_overlap_matches_independent_worksheet_and_exports_once() {
    let mut b = span("private-B", "B", START, END);
    b["postcode"] = json!("34117");
    let mut case = Case::new(&[("A", "2026-04-01T06:00:00Z"), ("B", "2026-04-01T06:30:00Z")], vec![span("private-A", "A", START, END), b]);
    let r = case.review();
    assert_eq!(r["sources"]["contributing_commands"].as_array().unwrap().len(), 2);
    assert_eq!(r["fields"][4]["value"], 1.50);
    assert_eq!(r["fields"][5]["value"], 0.09);
    assert!(!case.export().status.success());
    assert!(!case.rows().exists());
    case.approve(&r["review_sha256"]);
    let out = case.export();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let csv = fs::read_to_string(case.rows()).unwrap();
    assert_eq!(csv.lines().count(), 2);
    assert_eq!(csv.lines().next().unwrap().split(';').count(), 8);
    assert!(csv.contains("F0000000000;\"01234;34117\";netzorientiert;2;1,50;0,09;Keine Maßnahme;-"));
    assert!(!csv.contains("private"));
    assert!(!case.export().status.success());
    assert_eq!(fs::read_to_string(case.rows()).unwrap(), csv);
    fs::remove_file(case.rows()).unwrap();
    case.manifest["plan"] = json!({"measure":"netzausbau","completion":"H2 2027"});
    assert!(!case.export().status.success());
    assert!(!case.rows().exists());
    // A byte-only register change also invalidates the owner's digest.
    case.manifest["plan"] = json!({"measure":"keine-massnahme","completion":null});
    let path = case.workspace.join("register");
    let mut bytes = fs::read(&path).unwrap();
    bytes.push(b' ');
    fs::write(path, bytes).unwrap();
    assert!(!case.export().status.success());
    assert!(!case.rows().exists());
}

#[test]
fn incomplete_coverage_unknown_targets_and_unattested_execution_block_handoff() {
    let mut case = Case::new(&[("absent", "2026-04-01T06:00:00Z")], vec![span("private-A", "A", START, END)]);
    assert!(case.review()["blockers"].to_string().contains("no registration"));
    case.manifest["executions"] = json!([]);
    assert!(case.review()["blockers"].to_string().contains("execution evidence missing"));
    let mut quiet = Case::new(&[], vec![]);
    assert_eq!(quiet.review()["status"], "ready-for-review");
    quiet.manifest["coverage"] = json!([]);
    assert!(quiet.review()["blockers"].to_string().contains("missing source coverage"));
    quiet.manifest["coverage"] = json!([{"from":START,"until":END}]);
    quiet.manifest["origin"] = json!("synthetic");
    quiet.approve(&quiet.review()["review_sha256"]);
    assert!(!quiet.export().status.success());
    quiet.manifest["origin"] = json!("field");
    quiet.manifest["area"] = json!("=unsafe");
    quiet.manifest["plan"] = json!({"measure":"netzausbau","completion":"=unexpected"});
    let r = quiet.review();
    assert_eq!(r["blockers"].as_array().unwrap().len(), 2);
    quiet.approve(&r["review_sha256"]);
    assert!(!quiet.export().status.success());
    assert!(!quiet.rows().exists());
    quiet.manifest["approved"] = json!(true);
    assert!(!quiet.invoke(&["review", "--manifest", "manifest"]).status.success());
}

#[test]
fn berlin_month_clips_carry_in_and_counts_elapsed_dst_time() {
    let start = "2026-03-01T00:00:00+01:00";
    let end = "2026-04-01T00:00:00+02:00";
    let mut case = Case::new(&[("A", "2026-02-28T22:30:00Z"), ("A", "2026-03-29T00:30:00Z")], vec![span("A", "A", start, end)]);
    case.manifest["month"] = json!("2026-03");
    case.manifest["coverage"] = json!([{"from":start,"until":end}]);
    let r = case.review();
    assert_eq!(r["status"], "ready-for-review");
    assert_eq!(r["fields"][4]["value"], 1.5);
}

#[test]
fn register_bounds_apply_before_aggregation() {
    let case = Case::new(&[], vec![]);
    let row = span("A", "A", START, END).to_string();
    let data = format!("[{}]", vec![row; 100001].join(","));
    let path = case.workspace.join("register");
    fs::write(&path, data).unwrap();
    let check = |s: &str| {
        let o = case.invoke(&["review", "--manifest", "manifest"]);
        assert!(!o.status.success());
        assert!(String::from_utf8_lossy(&o.stderr).contains(s), "{}", String::from_utf8_lossy(&o.stderr));
    };
    check("100000 spans");
    fs::File::create(&path).unwrap().set_len(16 * 1024 * 1024 + 1).unwrap();
    check("16777216 bytes");
    assert!(!case.rows().exists());
}

#[test]
fn reviewer_record_must_be_separate_from_imported_inputs() {
    let case = Case::new(&[], vec![]);
    case.approve(&case.review()["review_sha256"]);
    fs::copy(case.approvals.join("record"), case.workspace.join("local-record")).unwrap();
    for name in ["../record", "local-record"] {
        let out = case.invoke(&["export", "--manifest", "manifest", "--approval", name, "--out", "public.csv"]);
        assert!(!out.status.success());
        assert!(!case.rows().exists());
    }
    let out = Command::new(env!("CARGO_BIN_EXE_fms"))
        .current_dir(&case.workspace)
        .env("FMS_REPORT_APPROVAL_DIR", &case.workspace)
        .args(["publish", "export", "--manifest", "manifest", "--approval", "local-record", "--out", "public.csv"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(!case.rows().exists());
}

#[test]
fn field_dispositions_determine_duration_and_a_quiet_handoff() {
    let mut case = Case::new(&[("A", "2026-04-01T06:00:00Z")], vec![span("A", "A", START, END)]);
    case.manifest["executions"][0]["outcome"]["until"] = json!("2026-04-01T06:15:00Z");
    let review = case.review();
    assert_eq!(review["fields"][4]["value"], 0.25);
    case.manifest["executions"][0]["outcome"] = json!({"status":"not-executed"});
    let quiet = case.review();
    assert_eq!(quiet["counts"]["registered_peak"], 1);
    assert_eq!(quiet["counts"]["distinct_controlled"], 0);
    assert_eq!(quiet["sources"]["contributing_commands"], json!([]));
    case.approve(&quiet["review_sha256"]);
    assert!(case.export().status.success());
    assert_eq!(fs::read_to_string(case.rows()).unwrap().lines().count(), 1);
}

impl Case {
    fn document(&self, extra: &[&str]) -> ProcessOutput {
        let mut args = vec!["document", "--manifest", "manifest"];
        args.extend_from_slice(extra);
        self.invoke(&args)
    }
    /// Rebuild the evidence with every command changed by `f`, and anchor the new head.
    fn rewrite(&mut self, f: impl Fn(&mut fms_core::command::Command)) {
        let old = Log::from_jsonl(&fs::read_to_string(self.workspace.join("evidence")).unwrap()).unwrap();
        let mut log = Log::new();
        for r in old.records() {
            let mut event = r.event.clone();
            if let Output::Command(c) = &mut event {
                f(c);
            }
            log.append(r.at, event);
        }
        fs::write(self.workspace.join("evidence"), log.to_jsonl()).unwrap();
        self.manifest["expected_head"] = json!(log.head());
    }
}

#[test]
fn overlapping_limits_on_one_constraint_are_one_measure_and_the_document_is_deterministic() {
    let case = Case::new(
        &[("A", "2026-04-01T06:00:00Z"), ("B", "2026-04-01T06:30:00Z"), ("C", "2026-04-01T12:00:00Z")],
        vec![span("u-A", "A", START, END), span("u-B", "B", START, END), span("u-C", "C", START, END)],
    );
    let o = case.document(&["--json"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let d: Value = serde_json::from_slice(&o.stdout).unwrap();
    let measures = d["measures"].as_array().unwrap();
    assert_eq!(measures.len(), 2, "{d:#}");
    let targets = |m: &Value| m["addressees"].as_array().unwrap().iter().map(|a| a["target"].as_str().unwrap().to_owned()).collect::<Vec<_>>();
    assert_eq!(targets(&measures[0]), ["A", "B"]);
    assert_eq!(targets(&measures[1]), ["C"]);
    assert_eq!(measures[0]["addressees"][0]["intensity_percent"], json!(61.8), "11 kW held at 4.2 kW");
    assert_eq!(d["keep_until"], json!("2028-04-01"), "Ziff. 7.3: two years after the end");
    assert_eq!(d["register"][0]["units"], json!(3));
    assert_eq!(d["sources"]["evidence_head"], case.manifest["expected_head"]);
    let first = case.document(&[]);
    let second = case.document(&[]);
    assert!(first.status.success());
    assert_eq!(first.stdout, second.stdout, "same inputs, same bytes");
    let md = String::from_utf8(first.stdout).unwrap();
    assert!(md.contains("## b) Maßnahmen (2)") && md.contains("Aufzubewahren bis 01.04.2028"), "{md}");
}

#[test]
fn a_document_refuses_a_foreign_head_an_escaping_path_and_an_existing_file() {
    let mut case = Case::new(&[("A", "2026-04-01T06:00:00Z")], vec![span("u-A", "A", START, END)]);
    let o = case.document(&["--out", "doc.md"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(case.workspace.join("doc.md")).unwrap().permissions().mode() & 0o777, 0o600);
    }
    let written = fs::read(case.workspace.join("doc.md")).unwrap();
    fs::write(case.workspace.join("doc.md"), b"kept").unwrap();
    assert_eq!(case.document(&["--out", "doc.md"]).status.code(), Some(2), "never overwritten");
    assert_eq!(fs::read(case.workspace.join("doc.md")).unwrap(), b"kept");
    assert!(!written.is_empty());
    case.manifest["expected_head"] = json!("0".repeat(64));
    assert_eq!(case.document(&[]).status.code(), Some(2));
    case.manifest["evidence"] = json!("../evidence");
    assert_eq!(case.document(&[]).status.code(), Some(2));
}

#[test]
fn praeventiv_past_two_hours_or_outside_the_register_is_a_finding() {
    let mut case = Case::new(&[("A", "2026-04-01T06:00:00Z"), ("Z", "2026-04-01T09:00:00Z")], vec![span("u-A", "A", START, END)]);
    case.rewrite(|c| {
        c.regime = fms_core::rules::Regime::Praeventiv;
        c.valid_until = c.decided_at + SignedDuration::from_hours(3);
    });
    let o = case.document(&["--json"]);
    assert_eq!(o.status.code(), Some(1), "{}", String::from_utf8_lossy(&o.stderr));
    let d: Value = serde_json::from_slice(&o.stdout).unwrap();
    let kinds: Vec<&str> = d["findings"].as_array().unwrap().iter().map(|f| f["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["not-in-register", "over-two-hours"], "{d:#}");
    assert_eq!(d["praeventiv"][0]["window_end"], json!("2028-03-31"), "24 months from first use");
    assert_eq!(d["praeventiv"][0]["max_hours_per_day"], json!(3.0));
}

#[test]
fn praeventiv_control_after_2028_is_a_finding() {
    let (from, until) = ("2029-01-01T00:00:00+01:00", "2029-02-01T00:00:00+01:00");
    let mut case = Case::new(&[("A", "2029-01-02T06:00:00Z")], vec![span("u-A", "A", from, until)]);
    case.manifest["month"] = json!("2029-01");
    case.manifest["coverage"] = json!([{"from": from, "until": until}]);
    case.rewrite(|c| c.regime = fms_core::rules::Regime::Praeventiv);
    let o = case.document(&["--json"]);
    assert_eq!(o.status.code(), Some(1), "{}", String::from_utf8_lossy(&o.stderr));
    let d: Value = serde_json::from_slice(&o.stdout).unwrap();
    let kinds: Vec<&str> = d["findings"].as_array().unwrap().iter().map(|f| f["kind"].as_str().unwrap()).collect();
    assert!(kinds.contains(&"after-2028"), "{d:#}");
    assert_eq!(d["praeventiv"][0]["window_end"], json!("2028-12-31"), "Ziff. 10.5 ends with 2028");
}

/// A refusal in the log is its own evidence: the order stays in the documentation, limits nobody
/// in the figures, and cannot be attested as carried out.
#[test]
fn a_refused_order_is_documented_and_not_counted() {
    let mut case = Case::new(
        &[("A", "2026-04-01T06:00:00Z"), ("B", "2026-04-01T06:00:00Z")],
        vec![span("private-A", "A", START, END), span("private-B", "B", START, END)],
    );
    let path = case.workspace.join("evidence");
    let mut log = Log::from_jsonl(&fs::read_to_string(&path).unwrap()).unwrap();
    let refused = fms_core::dispatch::Transition {
        connection: ConnectionId("B".into()),
        from: fms_core::dispatch::State::Commanded,
        to: fms_core::dispatch::State::Idle,
        msg: Some(MessageId(2)),
        why: "refused".into(),
    };
    log.append("2026-04-01T06:01:00Z".parse().unwrap(), Output::Transition(refused));
    fs::write(&path, log.to_jsonl()).unwrap();
    case.manifest["expected_head"] = json!(log.head());

    let r = case.review();
    assert!(r["blockers"].to_string().contains("command 2 was refused"), "{r:#}");
    case.manifest["executions"].as_array_mut().unwrap().pop();
    let r = case.review();
    assert_eq!((&r["blockers"], &r["counts"]["distinct_controlled"]), (&json!([]), &json!(1)), "{r:#}");

    let d: Value = serde_json::from_slice(&case.document(&["--json"]).stdout).unwrap();
    let a = &d["measures"][0]["addressees"];
    assert_eq!((&a[0]["outcome"], &a[0]["refused"]), (&json!("sent"), &json!(0)));
    assert_eq!((&a[1]["outcome"], &a[1]["refused"], &a[1]["hours"]), (&json!("refused"), &json!(1), &json!(0.0)));
    let page = String::from_utf8(case.document(&[]).stdout).unwrap();
    assert!(page.contains("| abgelehnt |") && page.contains("| ohne Antwort |"), "{page}");
}
