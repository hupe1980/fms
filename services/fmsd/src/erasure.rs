//! Answer an `erasure@1` event with what fms still holds (spec 039). Reads the event first,
//! then each export and each verified evidence log; changes neither. It prints the
//! confirmation to forward: the final one, or, while a person must act, a `pending` one with the
//! date the final one follows by, and the actions on stderr. Run it again once they are done.
use crate::profiles::erasure::{self, Answer, Holding};
use crate::{intake, review::events};
use clap::Args;
use fms_core::{evidence::Log, model::ConnectionId};
use jiff::{Timestamp, civil::Date};
use serde_json::json;
use std::{
    collections::BTreeSet,
    fs::File,
    io::{Read, Write},
    path::PathBuf,
    process::ExitCode,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// The largest erasure event fms reads.
const MAX_EVENT_BYTES: u64 = 64 * 1024;
/// Exit status when a person must act before the final answer.
const ACTION_REQUIRED: u8 = 3;

#[derive(Args)]
pub(super) struct Options {
    /// The erasure@1 CloudEvent, structured mode JSON.
    event: PathBuf,
    /// A commissioning or replay export to search; repeat for each.
    #[arg(long = "export", value_name = "FILE")]
    exports: Vec<PathBuf>,
    /// A hash-chained evidence log to search; repeat for each.
    #[arg(long = "evidence", value_name = "FILE")]
    logs: Vec<PathBuf>,
    /// This system's name in the confirmation (`consumer`).
    #[arg(long, default_value = "fms")]
    consumer: String,
    /// The confirmation event's `source`.
    #[arg(long, default_value = "urn:fms")]
    source: String,
    /// When a person must act: the date the final answer follows by. Default: a month from today.
    #[arg(long, value_name = "DATE")]
    expected_by: Option<Date>,
    #[command(flatten)]
    actor: events::ActorArg,
}

pub(super) fn run(o: &Options) -> Result<ExitCode> {
    let mut bytes = Vec::new();
    File::open(&o.event).map_err(|e| format!("{}: {e}", o.event.display()))?.take(MAX_EVENT_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_EVENT_BYTES {
        return Err(format!("{}: an erasure event may have at most 64 KiB", o.event.display()).into());
    }
    let event = events::accept(&serde_json::from_slice(&bytes)?, "urn:open-utility-stack:erasure:1")?;
    let document = erasure::read(event.data).map_err(|e| format!("erasure@1 {e}"))?;
    let ids: BTreeSet<&str> = document.references().map(|r| r.id.as_str()).collect();
    let now = Timestamp::from_second(Timestamp::now().as_second())?;
    let mut holds = Vec::new();
    for path in &o.exports {
        let held = intake::identities(path).map_err(|e| format!("{}: {e}", path.display()))?;
        for premises in ids.iter().filter_map(|id| held.get(*id)).collect::<BTreeSet<_>>() {
            holds.push(Holding::Export { export: path.display().to_string(), premises: premises.clone() });
        }
    }
    for path in &o.logs {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let log = Log::from_jsonl(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        for id in &ids {
            let quoted = serde_json::to_string(id)?;
            let mut ended: Vec<Timestamp> = fms_core::evidence::documentation(&log, &ConnectionId((*id).to_owned()), now).iter().map(|i| i.end).collect();
            // Every record naming the connection is part of its documentation, not only reductions.
            for r in log.records() {
                if serde_json::to_string(&r.event)?.contains(&quoted) {
                    ended.push(r.at);
                }
            }
            holds.extend(ended.into_iter().map(|ended| Holding::Evidence { log: path.display().to_string(), connection: (*id).to_owned(), ended }));
        }
    }
    let correlation = event.correlation_id.as_deref().unwrap_or(&event.id);
    let cause = events::Cause { correlation_id: correlation, causation_id: &event.id };
    let emit = |c: erasure::Confirmation, id: String| -> Result<()> {
        let subject = c.subject.id.clone();
        let confirmed =
            events::envelope("de.fms.erasure.confirmed", &id, &o.source, &subject, c.done_at, serde_json::to_value(c)?, Some(&cause), &o.actor.actor)?;
        let confirmed = events::traced(confirmed, event.trace.as_ref().map(|t| t.child(&format!("erasure-confirmation/{id}"))).as_ref());
        writeln!(std::io::stdout().lock(), "{}", serde_json::to_string_pretty(&confirmed)?)?;
        Ok(())
    };
    let id = format!("{}/{}", event.id, o.consumer);
    match erasure::answer(&document, &event.id, &holds, &o.consumer, now).map_err(|e| format!("erasure@1 {e}"))? {
        Answer::Confirm(c) => {
            emit(c, id)?;
            Ok(ExitCode::SUCCESS)
        }
        Answer::Act { mut pending, actions } => {
            if let Some(by) = o.expected_by {
                if by < fms_core::time::local_date(now) {
                    return Err(format!("--expected-by {by} is in the past").into());
                }
                pending.expected_by = Some(by);
            }
            // Its own id: the final confirmation for the same erasure follows under `id`.
            emit(pending, format!("{id}/pending"))?;
            writeln!(
                std::io::stderr().lock(),
                "{}",
                serde_json::to_string_pretty(&json!({"status": "action-required", "erasure": event.id, "actions": actions}))?
            )?;
            Ok(ExitCode::from(ACTION_REQUIRED))
        }
    }
}
