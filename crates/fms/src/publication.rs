//! Local reporting review and owner-approved aggregate handoff.
#[path = "publication/calculate.rs"]
mod calculate;
#[path = "publication/document.rs"]
mod document;

use clap::Subcommand;
use fms_core::{
    evidence::{AreaPlan, Log, Measure, Publication, PublicationRow, publication_csv},
    sim,
    time::berlin,
};
use jiff::{Timestamp, civil::Date};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    error::Error,
    fs::{self, File},
    io::{Read, Write},
    path::{Component, Path, PathBuf},
    process::ExitCode,
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const REGISTER_BYTES: u64 = 16 * 1024 * 1024;
const MAX_SPANS: usize = 100_000;

#[derive(Subcommand)]
pub(super) enum Command {
    /// Inspect the field values, source identities and missing evidence.
    Review {
        #[arg(long)]
        manifest: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Document the month's measures (BK6-22-300 Anlage 1 Ziff. 7.1): each measure with its
    /// trigger, addressees, depth and duration, the register's daily count and the plan; and check
    /// präventive Steuerung against Ziff. 10.5. German Markdown, or JSON. Exit 1 with findings.
    Document {
        #[arg(long)]
        manifest: PathBuf,
        /// Print JSON instead of Markdown.
        #[arg(long)]
        json: bool,
        /// Write to this new file (never overwritten) instead of standard output.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Write only the approved aggregate to a new local CSV.
    Export {
        #[arg(long)]
        manifest: PathBuf,
        /// Filename in the deployment's FMS_REPORT_APPROVAL_DIR.
        #[arg(long)]
        approval: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
}

#[derive(Serialize, Deserialize, Copy, Clone, PartialEq)]
#[serde(rename_all = "kebab-case")]
enum Origin {
    Synthetic,
    Shadow,
    Field,
}

#[derive(Serialize, Deserialize, Clone, Copy)]
#[serde(deny_unknown_fields)]
struct Window {
    from: Timestamp,
    until: Timestamp,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RegisterSpan {
    unit: String,
    target: String,
    area: String,
    postcode: String,
    installed_kw: f64,
    from: Timestamp,
    until: Timestamp,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "kebab-case", deny_unknown_fields)]
enum Outcome {
    NotExecuted,
    Executed { from: Timestamp, until: Timestamp },
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Execution {
    command_seq: u64,
    reference: String,
    outcome: Outcome,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema_version: u32,
    dso: String,
    area: String,
    month: String,
    origin: Origin,
    evidence: PathBuf,
    expected_head: String,
    register: PathBuf,
    register_complete: bool,
    coverage: Vec<Window>,
    plan: Option<AreaPlan>,
    count_policy: String,
    execution_profile: String,
    #[serde(default)]
    executions: Vec<Execution>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Approval {
    reviewer: String,
    review_sha256: String,
    reference_month_check: String,
}

#[derive(Serialize)]
struct Document {
    schema_version: u32,
    status: &'static str,
    origin: Origin,
    month: String,
    dso: String,
    area: String,
    review_sha256: String,
    counts: calculate::Counts,
    execution_profile: String,
    sources: Value,
    fields: Vec<Value>,
    blockers: BTreeSet<String>,
    summary: &'static str,
    field_handoff_eligible: bool,
}
struct Review {
    document: Document,
    digest: String,
    eligible: bool,
    publication: Publication,
}

fn hash(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn bounded(path: &Path, max: u64) -> Result<Vec<u8>> {
    let file = File::open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err("expected a regular input file".into());
    }
    if meta.len() > max {
        return Err(format!("file exceeds {max} bytes").into());
    }
    let mut bytes = Vec::new();
    file.take(max + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        return Err(format!("file exceeds {max} bytes").into());
    }
    Ok(bytes)
}

fn workspace_file(base: &Path, name: &Path) -> Result<PathBuf> {
    if name.components().any(|c| !matches!(c, Component::Normal(_))) {
        return Err("manifest references must be relative workspace file names".into());
    }
    let path = base.join(name).canonicalize()?;
    if !path.starts_with(base) {
        return Err("manifest reference leaves its workspace".into());
    }
    Ok(path)
}

fn month_bounds(month: &str) -> Result<(Date, Window)> {
    if month.len() != 7 {
        return Err("expected month YYYY-MM".into());
    }
    let first: Date = format!("{month}-01").parse()?;
    Ok((
        first,
        Window { from: first.to_zoned_datetime(berlin())?.timestamp(), until: first.last_of_month().tomorrow()?.to_zoned_datetime(berlin())?.timestamp() },
    ))
}

fn missing_coverage(windows: &mut [Window], month: Window) -> Result<Option<Timestamp>> {
    if windows.iter().any(|w| w.until <= w.from) {
        return Err("invalid coverage interval".into());
    }
    windows.sort_by_key(|w| w.from);
    let mut cursor = month.from;
    for w in windows {
        if cursor >= month.until {
            break;
        }
        if w.from > cursor {
            return Ok(Some(cursor));
        }
        cursor = cursor.max(w.until);
    }
    Ok((cursor < month.until).then_some(cursor))
}

fn validate_plan(plan: Option<&AreaPlan>) -> bool {
    match plan {
        Some(AreaPlan { measure: Measure::KeineMassnahme, completion: None }) => true,
        Some(AreaPlan { measure, completion: Some(s) }) if *measure != Measure::KeineMassnahme => {
            s.len() == 7 && (s.starts_with("H1 ") || s.starts_with("H2 ")) && s.get(3..).is_some_and(|y| y.bytes().all(|b| b.is_ascii_digit()))
        }
        _ => false,
    }
}

fn valid_area(area: &str) -> bool {
    rubo4e::identifiers::NebeId::new(area).is_ok()
}

/// A manifest and what it names, read and checked once: the workspace-relative paths, the size
/// bounds, the evidence chain against its expected head, time order and the register.
struct Inputs {
    m: Manifest,
    first: Date,
    month: Window,
    log: Log,
    spans: Vec<RegisterSpan>,
    manifest_sha256: String,
    register_sha256: String,
    evidence_sha256: String,
}

fn inputs(path: &Path) -> Result<Inputs> {
    let path = path.canonicalize()?;
    let base = path.parent().ok_or("manifest has no workspace")?;
    let bytes = bounded(&path, REGISTER_BYTES)?;
    let m: Manifest = serde_json::from_slice(&bytes)?;
    if m.schema_version != 1 || m.dso.trim().is_empty() || m.area.trim().is_empty() {
        return Err("expected schema_version 1 and named DSO and area".into());
    }
    let (first, month) = month_bounds(&m.month)?;
    let evidence = bounded(&workspace_file(base, &m.evidence)?, super::MAX_INPUT)?;
    let log = Log::from_jsonl(std::str::from_utf8(&evidence)?)?;
    if log.head() != m.expected_head {
        return Err("evidence head differs from manifest".into());
    }
    if log.records().windows(2).any(|pair| matches!(pair,[a,b] if a.at>b.at)) {
        return Err("evidence records are out of time order".into());
    }
    let register = bounded(&workspace_file(base, &m.register)?, REGISTER_BYTES)?;
    let spans: Vec<RegisterSpan> = serde_json::from_slice(&register)?;
    if spans.len() > MAX_SPANS {
        return Err("register exceeds 100000 spans".into());
    }
    Ok(Inputs { m, first, month, log, spans, manifest_sha256: hash(&bytes), register_sha256: hash(&register), evidence_sha256: hash(&evidence) })
}

fn load(path: &Path) -> Result<Review> {
    let Inputs { mut m, first, month, log, spans, manifest_sha256, register_sha256, evidence_sha256 } = inputs(path)?;
    let mut blockers = BTreeSet::new();
    if m.origin == Origin::Field
        && log
            .records()
            .iter()
            .any(|r| matches!(r.event, fms_core::engine::Output::DevelopmentMsbReceipt(_) | fms_core::engine::Output::DevelopmentFeederTick(_)))
    {
        blockers.insert("development MSB evidence cannot be published as field execution".into());
    }
    if let Some(at) = missing_coverage(&mut m.coverage, month)? {
        blockers.insert(format!("missing source coverage beginning {at}"));
    }
    if !m.register_complete {
        blockers.insert("dated register is incomplete".into());
    }
    if !valid_area(&m.area) {
        blockers.insert("supply a valid F-prefixed NeBe-ID with its check digit".into());
    }
    if !validate_plan(m.plan.as_ref()) {
        blockers.insert("supply the area measure and its applicable H1/H2 completion year".into());
    }
    if m.count_policy != "bdew-2025-05-registered-peak" {
        blockers.insert("resolve field 4 against the BDEW May 2025 registered maximum".into());
    }
    if m.origin == Origin::Field && (m.execution_profile.trim().is_empty() || m.execution_profile == "issued-preview") {
        blockers.insert("supply the DSO's qualified execution profile".into());
    }
    let (counts, stats) = calculate::aggregate(&m, &spans, &log, month, f64::from(first.days_in_month()), &mut blockers)?;
    let row = stats.as_ref().zip(m.plan.as_ref()).map(|(s, plan)| PublicationRow {
        area: m.area.clone(),
        postcodes: s.postcodes.clone(),
        regime: s.regime,
        steuve: counts.registered_peak,
        hours: s.hours,
        intensity_percent: s.intensity_percent,
        measure: plan.measure,
        completion: plan.completion.clone(),
    });
    let publication = Publication { month: first, rows: row.into_iter().collect(), warnings: vec![] };
    let sources = json!({"manifest_sha256":manifest_sha256,"register_sha256":register_sha256,"evidence_sha256":evidence_sha256,"evidence_head":log.head(),"contributing_commands":stats.as_ref().map(|s| &s.contributing_commands).into_iter().flatten().collect::<Vec<_>>()});
    let eligible = m.origin == Origin::Field && blockers.is_empty();
    let status = if !blockers.is_empty() {
        "blocked"
    } else if eligible {
        "ready-for-review"
    } else {
        "draft"
    };
    let fields = vec![
        json!({"field":"NeBe-ID","value":m.area,"source":"manifest","unit":"identifier"}),
        json!({"field":"PLZ","value":stats.as_ref().map(|s|&s.postcodes),"source":"dated register","unit":"postal codes"}),
        json!({"field":"Art der Steuerung","value":stats.as_ref().map(|s|s.regime.label()),"source":"evidence","unit":"category"}),
        json!({"field":"Anzahl betroffener SteuVE","value":counts.registered_peak,"source":"BDEW May 2025 §2.4, dated register","unit":"regulatory units"}),
        json!({"field":"Eingriffsdauer","value":stats.as_ref().map(|s|s.hours),"source":"union of area restriction intervals","unit":"hours","decimals":2}),
        json!({"field":"Eingriffsintensität","value":stats.as_ref().map(|s|s.intensity_percent),"source":"dated installed kW and restriction intervals","unit":"percent","decimals":2}),
        json!({"field":"Maßnahme","value":m.plan.as_ref().map(|p|p.measure.label()),"source":"DSO area plan","unit":"category"}),
        json!({"field":"Voraussichtlicher Abschluss","value":m.plan.as_ref().map(|p|p.completion.as_deref().unwrap_or("-")),"source":"DSO area plan","unit":"half-year"}),
    ];
    let digest = hash(&serde_json::to_vec(&json!(["fms-month-review-v1", sources, fields, eligible, counts, publication]))?);
    let note = if stats.is_some() {
        "restriction intervals found"
    } else if blockers.is_empty() {
        "complete area without a reportable intervention; zero rows"
    } else {
        "no reconciled intervention; review blockers"
    };
    let document = Document {
        schema_version: 1,
        status,
        origin: m.origin,
        month: m.month,
        dso: m.dso,
        area: m.area,
        review_sha256: digest.clone(),
        counts,
        execution_profile: m.execution_profile,
        sources,
        fields,
        blockers,
        summary: note,
        field_handoff_eligible: eligible,
    };
    Ok(Review { document, digest, eligible, publication })
}

fn approval(name: &Path, manifest: &Path) -> Result<Approval> {
    if name.components().count() != 1 || !matches!(name.components().next(), Some(Component::Normal(_))) {
        return Err("approval must be a filename in FMS_REPORT_APPROVAL_DIR".into());
    }
    let root = PathBuf::from(std::env::var_os("FMS_REPORT_APPROVAL_DIR").ok_or("deployment must configure FMS_REPORT_APPROVAL_DIR")?).canonicalize()?;
    let workspace = manifest.canonicalize()?;
    let base = workspace.parent().ok_or("missing workspace")?;
    if root.starts_with(base) || base.starts_with(&root) {
        return Err("approval storage must be separate from the input workspace".into());
    }
    let path = root.join(name);
    if fs::symlink_metadata(&path)?.file_type().is_symlink() {
        return Err("approval must be a regular reviewer-owned file".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if [fs::metadata(&root)?, fs::metadata(&path)?].iter().any(|m| m.permissions().mode() & 0o022 != 0) {
            return Err("approval storage must not be group- or world-writable".into());
        }
    }
    Ok(serde_json::from_slice(&bounded(&path, 65536)?)?)
}

pub(super) fn run(command: Command) -> Result<ExitCode> {
    match command {
        Command::Review { manifest, json } => {
            let r = load(&manifest)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&r.document)?)
            } else {
                let d = &r.document;
                println!("Monthly reporting review · {} · {:?}\nOrigin {} · {}\n{}", d.month, d.area, serde_json::to_value(d.origin)?, d.status, d.summary);
                println!(
                    "Registered peak {} · distinct controlled {} · concurrent peak {}",
                    d.counts.registered_peak, d.counts.distinct_controlled, d.counts.concurrent_peak
                );
                for f in &d.fields {
                    println!(
                        "{:<30} {} ({}) · {}",
                        f.get("field").and_then(Value::as_str).unwrap_or(""),
                        f.get("value").unwrap_or(&Value::Null),
                        f.get("unit").and_then(Value::as_str).unwrap_or(""),
                        f.get("source").unwrap_or(&Value::Null)
                    );
                }
                println!("Evidence head   {}", d.sources.get("evidence_head").unwrap_or(&Value::Null));
                for blocker in &d.blockers {
                    println!("Requires review: {blocker}");
                }
                println!("Review SHA-256  {}", r.digest);
            }
        }
        Command::Document { manifest, json, out } => {
            let d = document::document(&inputs(&manifest)?)?;
            let text = if json { serde_json::to_string_pretty(&d)? + "\n" } else { document::markdown(&d) };
            match out {
                Some(out) => {
                    let mut tmp = tempfile::NamedTempFile::new_in(out.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")))?;
                    tmp.write_all(text.as_bytes())?;
                    tmp.as_file().sync_all()?;
                    tmp.persist_noclobber(&out).map_err(|e| format!("{}: {}", out.display(), e.error))?;
                    eprintln!("Documentation · {} · SHA-256 {}", out.display(), hash(text.as_bytes()));
                }
                None => print!("{text}"),
            }
            if d.findings() > 0 {
                return Ok(ExitCode::FAILURE);
            }
        }
        Command::Export { manifest, approval: name, out } => {
            let r = load(&manifest)?;
            if !r.eligible {
                return Err("handoff blocked: review the field origin, coverage and reporting blockers".into());
            }
            let approval = approval(&name, &manifest)?;
            if approval.reviewer.trim().is_empty() || approval.reference_month_check.trim().is_empty() || approval.review_sha256 != r.digest {
                return Err("owner approval does not qualify this exact review".into());
            }
            let csv = publication_csv(&r.publication);
            let mut tmp = tempfile::NamedTempFile::new_in(out.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")))?;
            tmp.write_all(csv.as_bytes())?;
            tmp.as_file().sync_all()?;
            tmp.persist_noclobber(out)?;
            println!("Approved aggregate · {} rows · SHA-256 {}", r.publication.rows.len(), hash(csv.as_bytes()));
        }
    }
    Ok(ExitCode::SUCCESS)
}

pub(super) fn write_simulation_inputs(dir: &Path, run: &sim::Run) -> Result<()> {
    let day = run.report.date;
    let from = day.to_zoned_datetime(berlin())?.timestamp();
    let until = day.tomorrow()?.to_zoned_datetime(berlin())?.timestamp();
    let mut register = Vec::new();
    let by = run.rules.grouping;
    for c in &run.connections {
        for unit in c.steuve(day, by) {
            register.push(RegisterSpan {
                unit: serde_json::to_string(&(&c.id, unit.members))?,
                target: c.id.0.clone(),
                area: c.area.clone(),
                postcode: c.postcode.clone(),
                installed_kw: unit.nominal.0,
                from,
                until,
            });
        }
    }
    let first = run.connections.first().ok_or("empty reference feeder")?;
    let manifest = Manifest {
        schema_version: 1,
        dso: "reference simulator".into(),
        area: first.area.clone(),
        month: format!("{:04}-{:02}", day.year(), day.month()),
        origin: Origin::Synthetic,
        evidence: "evidence.jsonl".into(),
        expected_head: run.log.head().into(),
        register: "register.json".into(),
        register_complete: false,
        coverage: vec![Window { from, until }],
        plan: None,
        count_policy: "bdew-2025-05-registered-peak".into(),
        execution_profile: "issued-preview".into(),
        executions: vec![],
    };
    fs::write(dir.join("register.json"), serde_json::to_vec_pretty(&register)?)?;
    fs::write(dir.join("reporting-month.json"), serde_json::to_vec_pretty(&manifest)?)?;
    Ok(())
}

/// Lowercase hex of a digest.
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
