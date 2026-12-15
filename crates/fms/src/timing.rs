//! `fms timing LOG`: how long each limit took from the grid result to the MSB, read from the log.
//!
//! BK6-22-300 Anlage 1 Ziff. 4.2 presumes a limit "unverzüglich" when the time from the grid
//! state determination to the order does not exceed five minutes. The log records the decision
//! (`decided_at`) and every receipt (development or commissioned) with its first issue, so the
//! figure is a reading, not an estimate.

use fms_core::command::MessageId;
use fms_core::engine::Output;
use fms_core::evidence::{Log, ReceiptStage as Stage};
use fms_core::model::ConnectionId;
use jiff::Timestamp;
use serde::Serialize;
use std::collections::BTreeMap;

/// The Ziff. 4.2 bound in seconds.
pub(crate) const FIVE_MINUTES: f64 = 300.0;

/// One limit's way to the MSB.
#[derive(Debug, Serialize)]
pub(crate) struct Row {
    target: ConnectionId,
    msg: MessageId,
    decided_at: Timestamp,
    first_issue_at: Option<Timestamp>,
    accepted_at: Option<Timestamp>,
    answered_at: Option<Timestamp>,
    issue_s: Option<f64>,
    accept_s: Option<f64>,
    answer_s: Option<f64>,
    outcome: &'static str,
    attempts: u32,
    /// `commissioned` (an MSB over Control Measures) or `development` (the lab's peer).
    via: &'static str,
}

/// The figures over all limits.
#[derive(Debug, Serialize)]
pub(crate) struct Summary {
    limits: usize,
    issued: usize,
    median_issue_s: Option<f64>,
    p95_issue_s: Option<f64>,
    max_issue_s: Option<f64>,
    over_five_minutes: usize,
    median_answer_s: Option<f64>,
    p95_answer_s: Option<f64>,
    max_answer_s: Option<f64>,
    withheld: usize,
    unresolved: usize,
    /// `commissioned`, `development`, `mixed`, or `none`.
    source: &'static str,
}

#[derive(Debug, Serialize)]
pub(crate) struct Timing {
    summary: Summary,
    limits: Vec<Row>,
}

impl Timing {
    /// First issues over five minutes.
    pub(crate) fn summary_over(&self) -> usize {
        self.summary.over_five_minutes
    }
}

fn label(stage: Stage) -> &'static str {
    match stage {
        Stage::Submission => "submitted",
        Stage::Accepted => "accepted",
        Stage::Preliminary => "preliminary",
        Stage::ReportedSuccess => "confirmed",
        Stage::ReportedFailure => "refused",
        Stage::Withheld => "withheld",
        Stage::Unresolved => "unresolved",
    }
}

fn secs(from: Timestamp, to: Option<Timestamp>) -> Option<f64> {
    to.map(|t| t.duration_since(from).as_secs_f64())
}

/// Nearest-rank percentile of sorted values.
fn rank(sorted: &[f64], p: f64) -> Option<f64> {
    let n = sorted.len();
    if n == 0 {
        return None;
    }
    let i = ((p * n as f64).ceil() as usize).clamp(1, n) - 1;
    sorted.get(i).copied()
}

/// Read every first limit that met an MSB, in log order.
pub(crate) fn timing(log: &Log) -> Timing {
    let mut order: Vec<(ConnectionId, MessageId)> = Vec::new();
    let mut rows: BTreeMap<(ConnectionId, MessageId), Row> = BTreeMap::new();
    for r in log.records() {
        // (target, message, release, stage, first issue, observed, attempt, via)
        let seen = match &r.event {
            Output::Command(c) if c.attempt == 1 => {
                let key = (c.connection.clone(), c.msg);
                order.push(key.clone());
                rows.insert(
                    key,
                    Row {
                        target: c.connection.clone(),
                        msg: c.msg,
                        decided_at: c.decided_at,
                        first_issue_at: None,
                        accepted_at: None,
                        answered_at: None,
                        issue_s: None,
                        accept_s: None,
                        answer_s: None,
                        outcome: "not sent",
                        attempts: 0,
                        via: "none",
                    },
                );
                continue;
            }
            Output::Dispatch(d) => (&d.connection, d.msg, d.release, d.stage, d.first_issue_at, d.observed_at, d.attempt, "commissioned"),
            Output::DevelopmentMsbReceipt(d) => (&d.connection, d.msg, d.release, d.stage, d.issue_checked_at, r.at, 1, "development"),
            _ => continue,
        };
        let (connection, msg, release, stage, first_issue, observed, attempt, via) = seen;
        if release {
            continue;
        }
        let Some(row) = rows.get_mut(&(connection.clone(), msg)) else { continue };
        row.first_issue_at = row.first_issue_at.or(first_issue);
        row.via = via;
        row.attempts = row.attempts.max(attempt);
        match stage {
            Stage::Accepted => row.accepted_at = row.accepted_at.or(Some(observed)),
            Stage::ReportedSuccess | Stage::ReportedFailure => row.answered_at = row.answered_at.or(Some(observed)),
            _ => {}
        }
        if stage != Stage::Submission || row.outcome == "not sent" {
            row.outcome = label(stage);
        }
    }
    let limits: Vec<Row> = order
        .into_iter()
        .filter_map(|k| rows.remove(&k))
        .filter(|r| r.outcome != "not sent")
        .map(|mut r| {
            r.issue_s = secs(r.decided_at, r.first_issue_at);
            r.accept_s = r.first_issue_at.and_then(|f| secs(f, r.accepted_at));
            r.answer_s = r.first_issue_at.and_then(|f| secs(f, r.answered_at));
            r
        })
        .collect();
    let sorted = |f: fn(&Row) -> Option<f64>| {
        let mut v: Vec<f64> = limits.iter().filter_map(f).collect();
        v.sort_by(f64::total_cmp);
        v
    };
    let issue = sorted(|r| r.issue_s);
    let answer = sorted(|r| r.answer_s);
    let summary = Summary {
        limits: limits.len(),
        issued: issue.len(),
        median_issue_s: rank(&issue, 0.5),
        p95_issue_s: rank(&issue, 0.95),
        max_issue_s: issue.last().copied(),
        over_five_minutes: issue.iter().filter(|s| **s > FIVE_MINUTES).count(),
        median_answer_s: rank(&answer, 0.5),
        p95_answer_s: rank(&answer, 0.95),
        max_answer_s: answer.last().copied(),
        withheld: limits.iter().filter(|r| r.outcome == "withheld").count(),
        unresolved: limits.iter().filter(|r| r.outcome == "unresolved").count(),
        source: match (limits.iter().any(|r| r.via == "commissioned"), limits.iter().any(|r| r.via == "development")) {
            (true, true) => "mixed",
            (true, false) => "commissioned",
            (false, true) => "development",
            (false, false) => "none",
        },
    };
    Timing { summary, limits }
}

fn s(v: Option<f64>) -> String {
    v.map_or_else(|| "–".into(), |v| if v < 10.0 { format!("{v:.2} s") } else { format!("{v:.1} s") })
}

/// The human view.
pub(crate) fn print(t: &Timing, st: &crate::Style) {
    let m = &t.summary;
    if m.limits == 0 {
        println!("No limit in this log met an MSB: nothing to time. Send with `fmsd monitor --msb` or rehearse with `fms-lab msb dispatch`.");
        return;
    }
    println!("{} limits handed to an MSB · {} issued · {} withheld · {} unresolved", st.bold(&m.limits.to_string()), m.issued, m.withheld, m.unresolved);
    let verdict = if m.over_five_minutes == 0 { st.good("✓ none over 300 s") } else { st.bad(&format!("✗ {} over 300 s", m.over_five_minutes)) };
    println!("Grid result → first issue   median {} · p95 {} · max {}   {verdict} (Ziff. 4.2)", s(m.median_issue_s), s(m.p95_issue_s), s(m.max_issue_s));
    println!("First issue → MSB answer    median {} · p95 {} · max {}", s(m.median_answer_s), s(m.p95_answer_s), s(m.max_answer_s));
    println!();
    println!("{}", st.dim(&format!("{:<14} {:>6}  {:<20} {:>9} {:>9} {:>9}  {}", "target", "msg", "decided", "issue", "accept", "answer", "outcome")));
    for r in &t.limits {
        let issue = s(r.issue_s);
        let issue = if r.issue_s.is_some_and(|v| v > FIVE_MINUTES) { st.bad(&format!("{issue:>9}")) } else { format!("{issue:>9}") };
        let retry = if r.attempts > 1 { format!(" ({} attempts)", r.attempts) } else { String::new() };
        println!(
            "{:<14} {:>6}  {:<20} {issue} {:>9} {:>9}  {}{retry}",
            r.target.0,
            r.msg.0,
            r.decided_at.strftime("%Y-%m-%d %H:%M:%S"),
            s(r.accept_s),
            s(r.answer_s),
            r.outcome
        );
    }
}

/// The timing page: Markdown with Zola front matter, the figures of one recorded run and where
/// they were measured. Only a log whose every limit met a commissioned MSB becomes the page; the
/// lab's loopback peer answers in a fraction of a second and would mislead.
///
/// # Errors
/// A log without a commissioned limit, or with a development receipt among them.
pub(crate) fn page(t: &Timing, measured_at: &str, records: usize, head: &str) -> Result<String, String> {
    let m = &t.summary;
    match m.source {
        "commissioned" => {}
        "development" => {
            return Err("every limit in this log met the development peer (the lab's loopback): that is not the timing. Record a run over a commissioned chain with `fmsd monitor --msb`".into());
        }
        "mixed" => return Err("this log mixes commissioned and development receipts: record the chain on its own".into()),
        _ => return Err("no limit in this log met an MSB: nothing to time".into()),
    }
    let measured_at = measured_at.trim();
    if measured_at.is_empty() {
        return Err("--measured-at must name where the run was recorded".into());
    }
    if measured_at.chars().count() > 120 || measured_at.chars().any(|c| c.is_control() || matches!(c, '<' | '>' | '[' | ']' | '`' | '*' | '|')) {
        return Err("--measured-at must be one line of at most 120 characters without markup (<, >, [, ], `, *, |)".into());
    }
    let first = t.limits.iter().map(|r| r.decided_at).min();
    let last = t.limits.iter().map(|r| r.decided_at).max();
    let day = |x: Option<Timestamp>| x.map_or_else(|| "–".into(), |t| t.strftime("%Y-%m-%d %H:%M UTC").to_string());
    let mut p = String::new();
    p.push_str("+++\ntitle = \"Timing\"\ndescription = \"How long a § 14a limit takes from the grid result to the metering operator and back, from one recorded run.\"\n\n[extra]\ngroup = \"reference\"\n+++\n\n");
    p.push_str(&format!(
        "Measured at **{}**, {} to {}. {} limits handed to the metering operator; {} issued, {} withheld, {} unresolved.\n\n",
        measured_at,
        day(first),
        day(last),
        m.limits,
        m.issued,
        m.withheld,
        m.unresolved
    ));
    p.push_str("| Step | Median | p95 | Max |\n|---|---|---|---|\n");
    p.push_str(&format!("| Grid result → first issue (Ziff. 4.2: at most 300 s) | {} | {} | {} |\n", s(m.median_issue_s), s(m.p95_issue_s), s(m.max_issue_s)));
    p.push_str(&format!("| First issue → the metering operator's answer | {} | {} | {} |\n\n", s(m.median_answer_s), s(m.p95_answer_s), s(m.max_answer_s)));
    p.push_str(&if m.over_five_minutes == 0 {
        "No first issue took longer than five minutes.\n\n".to_owned()
    } else {
        format!("{} first issues took longer than five minutes.\n\n", m.over_five_minutes)
    });
    p.push_str("The figures come from fms's evidence log, read by `fms timing LOG`: the grid result is the decision's time, the first issue the moment the order left fms, the answer the metering operator's signed callback. What happens behind the metering operator (the gateway, the control box, the device) is in its own records.\n\n");
    p.push_str(&format!("Evidence: {records} records, head `{head}`. `fms verify LOG --expect-head {head}` checks a copy of the log against it.\n"));
    Ok(p)
}
