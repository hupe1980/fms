//! Offline reconciliation of a controller chain and a receiver's admission transcript.
use crate::hex;
use fms_adapters::ingress::{MAX_BYTES, MAX_LINE, MAX_ROWS, Observation, Operation};

use clap::Args;
use fms_core::{
    engine::Output,
    evidence::{Log, ReceiptStage},
};
use jiff::Timestamp;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};
use uuid::Uuid;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Args)]
pub(super) struct Options {
    /// Hash-chained controller evidence.
    log: PathBuf,
    /// Version 1 receiver JSON Lines, one accepted order per line.
    transcript: PathBuf,
    /// Independently retained controller chain head.
    #[arg(long)]
    expect_head: Option<String>,
    /// Independently retained SHA-256 of the exact transcript bytes.
    #[arg(long)]
    expect_sha256: Option<String>,
    /// How far the receiver's clock may run behind the controller's before an observation
    /// counts as clock-reversed. The two clocks are different hosts' (or processes'); use 0
    /// only where both read one clock.
    #[arg(long, default_value_t = 1000, value_parser = clap::value_parser!(u64).range(0..=60_000))]
    clock_tolerance_ms: u64,
    /// Emit the structured reconciliation report.
    #[arg(long)]
    json: bool,
}

#[derive(Serialize)]
struct Expected {
    evidence_seq: u64,
    operation: Operation,
    resource: Option<String>,
    issue_checked_at: Option<Timestamp>,
    stage: Option<ReceiptStage>,
    #[serde(skip)]
    reference: Option<Uuid>,
}

#[derive(Serialize)]
struct OrderResult {
    order_reference: Option<Uuid>,
    status: &'static str,
    expected: Option<Expected>,
    observations: Vec<Observation>,
    receiver_minus_controller_seconds: Option<f64>,
}

#[derive(Serialize)]
struct Report {
    outcome: &'static str,
    controller_head: String,
    transcript_sha256: String,
    clock_tolerance_seconds: f64,
    orders: Vec<OrderResult>,
}

fn read_input(path: &Path, limit: usize, role: &str) -> Result<String> {
    if !std::fs::metadata(path)?.is_file() {
        return Err(format!("{role} must be a regular file").into());
    }
    let mut bytes = Vec::new();
    File::open(path)?.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(format!("{role} exceeds {limit} bytes").into());
    }
    String::from_utf8(bytes).map_err(|_| format!("{role} must be UTF-8").into())
}

fn observations(text: &str) -> Result<BTreeMap<Uuid, Vec<Observation>>> {
    if !text.is_empty() && !text.ends_with('\n') {
        return Err("transcript ends in an uncommitted row".into());
    }
    let mut rows: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for (i, line) in text.lines().enumerate() {
        if i >= MAX_ROWS || line.len() > MAX_LINE {
            return Err(format!("transcript bound exceeded at row {}", i + 1).into());
        }
        let row: Observation = serde_json::from_str(line).ok().filter(Observation::valid).ok_or_else(|| format!("invalid transcript row {}", i + 1))?;
        rows.entry(row.order_reference).or_default().push(row);
    }
    Ok(rows)
}

fn controller(log: &Log) -> Result<Vec<Expected>> {
    let mut commands = BTreeMap::new();
    let mut references = BTreeSet::new();
    for record in log.records() {
        let (id, msg, assignment, operation) = match &record.event {
            Output::Command(c) => {
                if c.limit != c.limit.round_w() || !(0.0..1_000_000.0).contains(&c.limit.0) {
                    return Err("unsupported controller ceiling".into());
                }
                (&c.connection, c.msg, &c.assignment, Operation::Limit { watts: (c.limit.0 * 1000.0).round() as u32 })
            }
            Output::Release(r) => (&r.connection, r.msg, &r.assignment, Operation::Release {}),
            Output::DevelopmentMsbReceipt(r) => {
                let reference = Uuid::parse_str(&r.order_reference).map_err(|_| "invalid controller order reference")?;
                let key = (&r.connection, r.msg);
                let order: &mut Expected = commands.get_mut(&key).ok_or("receipt without a preceding engine order")?;
                if matches!(order.operation, Operation::Release {}) != r.release || order.resource.as_deref() != Some(r.resource.as_ref()) {
                    return Err("controller receipt differs from the commissioned order".into());
                }
                if r.stage == ReceiptStage::Submission {
                    if order.reference.replace(reference).is_some() || !references.insert(reference) {
                        return Err("ambiguous controller submission".into());
                    }
                } else if order.reference != Some(reference) {
                    return Err("receipt differs from its submission reference".into());
                }
                if order.issue_checked_at.is_some() && order.issue_checked_at != r.issue_checked_at {
                    return Err("controller pre-send instant changed".into());
                }
                if matches!(
                    order.stage,
                    Some(ReceiptStage::Withheld | ReceiptStage::ReportedSuccess | ReceiptStage::ReportedFailure | ReceiptStage::Unresolved)
                ) || (r.stage == ReceiptStage::Withheld && order.stage != Some(ReceiptStage::Submission))
                {
                    return Err("contradictory controller stages".into());
                }
                order.stage = Some(r.stage);
                order.issue_checked_at = r.issue_checked_at;
                continue;
            }
            Output::Dispatch(_) => {
                return Err("this evidence comes from `fmsd monitor --msb`; reconcile-ingress compares the lab's rehearsal (`fms-lab msb-dispatch`). `fms timing` reads the orders of a monitor".into());
            }
            _ => continue,
        };
        if commands.len() >= MAX_ROWS {
            return Err("controller order bound exceeded".into());
        }
        let expected = Expected {
            evidence_seq: record.seq,
            operation,
            resource: assignment.as_ref().and_then(|a| a.resource.as_ref()).map(|s| s.as_ref().to_owned()),
            stage: None,
            issue_checked_at: None,
            reference: None,
        };
        if commands.insert((id, msg), expected).is_some() {
            return Err("ambiguous controller order".into());
        }
    }
    if commands.is_empty() {
        return Err("controller log contains no dispatch orders".into());
    }
    let mut orders: Vec<_> = commands.into_values().collect();
    orders.sort_by_key(|o| o.evidence_seq);
    Ok(orders)
}

fn compare(options: &Options) -> Result<Report> {
    let text = read_input(&options.log, 128 * 1024 * 1024, "controller log")?;
    let log = Log::from_jsonl(&text).map_err(|err| format!("invalid controller evidence at line {}", err.line))?;
    crate::check_anchor(log.head(), options.expect_head.as_deref(), "controller head")?;
    let text = read_input(&options.transcript, MAX_BYTES, "transcript")?;
    let digest = hex(&Sha256::digest(text.as_bytes()));
    crate::check_anchor(&digest, options.expect_sha256.as_deref(), "transcript SHA-256")?;
    let mut receiver = observations(&text)?;
    let tolerance = options.clock_tolerance_ms as f64 / 1000.0;
    let mut orders = Vec::new();
    for order in controller(&log)? {
        let rows = order.reference.and_then(|r| receiver.remove(&r)).unwrap_or_default();
        let pair = order.issue_checked_at.zip(rows.first()).filter(|_| rows.len() == 1);
        let delta = pair.map(|(issued, row)| row.received_at.duration_since(issued).as_secs_f64());
        let status = if order.stage == Some(ReceiptStage::Withheld) && !rows.is_empty() {
            "withheld-observed"
        } else if order.issue_checked_at.is_none() || order.stage.is_none() || order.stage == Some(ReceiptStage::Submission) {
            "incomplete"
        } else if order.stage == Some(ReceiptStage::Withheld) {
            "withheld"
        } else {
            match rows.as_slice() {
                [] => "missing",
                [row] if row.operation != order.operation || Some(row.resource.as_str()) != order.resource.as_deref() => "mismatch",
                [_] if delta.is_some_and(|d| d < -tolerance) => "clock-reversed",
                [_] => "matched",
                _ => "duplicate",
            }
        };
        orders.push(OrderResult {
            order_reference: order.reference,
            status,
            expected: Some(order),
            observations: rows,
            receiver_minus_controller_seconds: delta,
        });
    }
    for (reference, rows) in receiver {
        orders.push(OrderResult {
            order_reference: Some(reference),
            status: "unexpected",
            expected: None,
            observations: rows,
            receiver_minus_controller_seconds: None,
        });
    }
    let outcome = if orders.iter().all(|o| matches!(o.status, "matched" | "withheld")) { "reconciled" } else { "discrepancy" };
    Ok(Report { outcome, controller_head: log.head().into(), transcript_sha256: digest, clock_tolerance_seconds: tolerance, orders })
}

fn render(report: &Report, json: bool) -> Result<()> {
    let mut out = std::io::stdout().lock();
    if json {
        serde_json::to_writer_pretty(&mut out, report)?;
        writeln!(out)?;
    } else {
        writeln!(
            out,
            "MSB ingress · {}\nController head   {}\nTranscript SHA-256 {}\nClock tolerance   {} s",
            report.outcome, report.controller_head, report.transcript_sha256, report.clock_tolerance_seconds
        )?;
        for entry in &report.orders {
            let reference = entry.order_reference.map_or_else(|| "unrecorded".into(), |r| r.to_string());
            writeln!(out, "{}  {}", entry.status, reference)?;
            if let Some(order) = &entry.expected {
                writeln!(
                    out,
                    "  Controller #{}  {}  {}  {}",
                    order.evidence_seq,
                    order.resource.as_deref().unwrap_or("unassigned"),
                    order.operation,
                    order.stage.map_or_else(|| "no receipt".into(), |stage| serde_json::json!(stage).as_str().unwrap_or_default().to_owned())
                )?;
            }
            if let Some(at) = entry.expected.as_ref().and_then(|e| e.issue_checked_at) {
                writeln!(out, "  Pre-send check  {at}")?;
            }
            for observation in &entry.observations {
                writeln!(out, "  Receiver        {}  {}  {}", observation.resource, observation.operation, observation.received_at)?;
            }
            if let Some(seconds) = entry.receiver_minus_controller_seconds {
                writeln!(out, "  Receiver minus controller clock  {seconds:+.9} s")?;
            }
        }
    }
    Ok(())
}

pub(super) fn run(options: Options) -> ExitCode {
    match compare(&options).and_then(|r| {
        render(&r, options.json)?;
        Ok(r.outcome)
    }) {
        Ok("reconciled") => ExitCode::SUCCESS,
        Ok(_) => ExitCode::FAILURE,
        Err(err) => {
            eprintln!("Ingress reconciliation: {err}");
            ExitCode::from(2)
        }
    }
}
