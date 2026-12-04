//! The market inbox (spec 044): the events aggregators delivered to `fmsd market`, one JSON
//! line each, `{"received", "sender", "event"}`, only ever appended. The key of an event is
//! (authenticated sender, `source`, `id`) (CE-1): the same event again is a duplicate, another
//! event under a known key a conflict, and the first stays. The planner's `fmsd flex order` and
//! `fmsd flex settle` read the same file with [`read`].
use crate::profiles::flex;
use crate::review::events;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{File, OpenOptions},
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// `flex-offer@1`, consumed by `fmsd flex order`.
pub(crate) const OFFER: &str = "urn:open-utility-stack:flex-offer:1";
/// `flex-prognosis@1`, consumed by `fmsd flex settle`.
pub(crate) const PROGNOSIS: &str = "urn:open-utility-stack:flex-prognosis:1";

/// What [`admit`] decided about a delivered event.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Admission {
    /// A profile fms consumes, checked: keep it.
    Consumed,
    /// Another `dataschema`: acknowledge it, keep nothing.
    Ignored,
}

/// Why an event cannot be kept: the field and what is wrong, never a secret.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Refusal(pub String);

/// Select `event` by `dataschema` alone (G2, CE-3). An offer or a prognosis must be a CloudEvent
/// with a known classification (CE-6), read as its profile, and come from `uftp_domain`, the
/// UFTP domain the register gives the provider whose secret signed it.
pub(crate) fn admit(event: &Value, uftp_domain: &str) -> std::result::Result<Admission, Refusal> {
    let schema = event.get("dataschema").and_then(Value::as_str).unwrap_or_default();
    if schema != OFFER && schema != PROGNOSIS {
        return Ok(Admission::Ignored);
    }
    let inbound = events::accept(event, schema).map_err(Refusal)?;
    if event.get("source").and_then(Value::as_str).is_none_or(|s| s.trim().is_empty()) {
        return Err(Refusal("source: the event has no source".into()));
    }
    if event.get("time").and_then(Value::as_str).and_then(|t| t.parse::<jiff::Timestamp>().ok()).is_none() {
        return Err(Refusal("time: the event has no RFC 3339 time".into()));
    }
    let time = event.get("time").and_then(Value::as_str).and_then(|t| t.parse::<jiff::Timestamp>().ok()).unwrap_or_default();
    let sender = if schema == OFFER {
        // Read as the profile and convert under UFTP's rules now, so the sender hears of a
        // broken offer and the planner never meets one.
        flex::read_offer(inbound.data).and_then(|d| flex::offer(&d, time, None).map(|_| d.market.sender))
    } else {
        flex::read_prognosis(inbound.data).map(|d| d.market.sender)
    }
    .map_err(|e| Refusal(format!("data.{e}")))?;
    if sender != uftp_domain {
        return Err(Refusal(format!("data.market.sender: {sender} is not the signing provider's UFTP domain")));
    }
    Ok(Admission::Consumed)
}

/// What [`Inbox::offer`] did with an admitted event.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Stored {
    Accepted,
    Duplicate,
    Conflict,
}

type Key = (String, String, String);

struct State {
    file: File,
    keys: BTreeMap<Key, [u8; 32]>,
}

/// The inbox file, held by one process.
pub(crate) struct Inbox {
    path: PathBuf,
    state: Mutex<State>,
    _lock: File,
}

fn key(sender: &str, event: &Value) -> Key {
    let text = |name: &str| match event.get(name) {
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
        None => String::new(),
    };
    (sender.to_owned(), text("source"), text("id"))
}

fn digest(event: &Value) -> [u8; 32] {
    // serde_json's maps are ordered by key, so the same event gives the same bytes.
    Sha256::digest(serde_json::to_vec(event).unwrap_or_default()).into()
}

/// Each complete line, raw and parsed, and the number of a final line without its newline.
type Lines = (Vec<(String, Value)>, Option<usize>);

/// The lines of an inbox file: each complete line parsed, a final line without its newline
/// (an append in progress, or one cut short by a crash) reported apart.
fn lines(path: &Path) -> Result<Lines> {
    let file = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((Vec::new(), None)),
        Err(e) => return Err(format!("{}: {e}", path.display()).into()),
    };
    let mut entries = Vec::new();
    let mut reader = BufReader::new(file);
    let mut line = String::new();
    let mut number = 0;
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            return Ok((entries, None));
        }
        number += 1;
        if !line.ends_with('\n') {
            return Ok((entries, Some(number)));
        }
        let entry: Value = serde_json::from_str(&line).map_err(|e| format!("{}:{number}: {e}", path.display()))?;
        let sender = entry.get("sender").and_then(Value::as_str).ok_or_else(|| format!("{}:{number}: no sender", path.display()))?;
        let event = entry.get("event").cloned().ok_or_else(|| format!("{}:{number}: no event", path.display()))?;
        entries.push((sender.to_owned(), event));
    }
}

impl Inbox {
    /// Open `path` for this process alone and rebuild the keys. A line that does not parse, or a
    /// last line cut short, is refused with its number: truncate it, and the sender redelivers.
    pub(crate) fn open(path: &Path) -> Result<Inbox> {
        let lock = OpenOptions::new().create(true).truncate(false).write(true).open(path.with_added_extension("lock"))?;
        // Wait up to a second: a restart may overlap the old process's exit, and a process
        // forking elsewhere holds the lock until its child execs.
        let mut tries = 0;
        while lock.try_lock().is_err() {
            tries += 1;
            if tries == 20 {
                return Err(format!("{}: another fmsd market holds this inbox", path.display()).into());
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let (entries, cut) = lines(path)?;
        if let Some(n) = cut {
            return Err(format!("{}:{n}: the last line is incomplete; remove it and the sender will redeliver", path.display()).into());
        }
        let mut keys = BTreeMap::new();
        for (sender, event) in entries {
            keys.entry(key(&sender, &event)).or_insert_with(|| digest(&event));
        }
        let file = OpenOptions::new().create(true).append(true).open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(Inbox { path: path.to_owned(), state: Mutex::new(State { file, keys }), _lock: lock })
    }

    /// The number of events held.
    pub(crate) fn len(&self) -> usize {
        self.state.lock().map(|s| s.keys.len()).unwrap_or(0)
    }

    /// Keep `event` from `sender` unless its key is known: append it and flush it to disk before
    /// answering, so an accepted event survives a crash.
    pub(crate) fn offer(&self, sender: &str, event: &Value, received: jiff::Timestamp) -> Result<Stored> {
        let mut state = self.state.lock().map_err(|_| "the inbox lock is poisoned")?;
        let k = key(sender, event);
        let d = digest(event);
        if let Some(known) = state.keys.get(&k) {
            return Ok(if *known == d { Stored::Duplicate } else { Stored::Conflict });
        }
        let mut line = serde_json::to_vec(&json!({"received": received, "sender": sender, "event": event}))?;
        line.push(b'\n');
        state.file.write_all(&line).map_err(|e| format!("{}: {e}", self.path.display()))?;
        state.file.sync_data().map_err(|e| format!("{}: {e}", self.path.display()))?;
        state.keys.insert(k, d);
        Ok(Stored::Accepted)
    }
}

/// The events of `schema` in the inbox at `path`, in the order received. A last line still
/// being written is left for the next read.
pub(crate) fn read(path: &Path, schema: &str) -> Result<Vec<Value>> {
    let (entries, _) = lines(path)?;
    Ok(entries.into_iter().map(|(_, e)| e).filter(|e| e.get("dataschema").and_then(Value::as_str) == Some(schema)).collect())
}

#[cfg(test)]
#[allow(clippy::indexing_slicing, reason = "tests edit fixture events by path")]
mod tests {
    use super::*;

    type R = std::result::Result<(), Box<dyn std::error::Error>>;

    fn offer() -> Value {
        let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/profiles/flex/flex-offer@1.example.json");
        let data: Value = serde_json::from_slice(&std::fs::read(fixtures).unwrap_or_default()).unwrap_or_default();
        json!({"specversion": "1.0", "id": "o-1", "source": "https://agr.example", "type": "anything", "dataschema": OFFER,
            "time": "2026-11-30T11:00:00Z", "dataclassification": "confidential", "data": data})
    }

    fn domain(event: &Value) -> String {
        event["data"]["market"]["sender"].as_str().unwrap_or_default().to_owned()
    }

    #[test]
    fn events_are_admitted_by_dataschema_and_the_signing_providers_domain() {
        let e = offer();
        assert_eq!(admit(&e, &domain(&e)), Ok(Admission::Consumed));
        assert!(admit(&e, "other.example").is_err_and(|r| r.0.starts_with("data.market.sender")));
        let mut erasure = e.clone();
        erasure["dataschema"] = json!("urn:open-utility-stack:erasure:1#/$defs/Confirmation");
        assert_eq!(admit(&erasure, "other.example"), Ok(Admission::Ignored), "not consumed, not refused");
        let mut secret = e.clone();
        secret["dataclassification"] = json!("secret");
        assert!(admit(&secret, &domain(&e)).is_err_and(|r| r.0.starts_with("dataclassification")));
        let mut broken = e.clone();
        broken["data"]["profile"] = json!("flex-order@1");
        assert!(admit(&broken, &domain(&e)).is_err_and(|r| r.0.starts_with("data.")));
        let mut open = e.clone();
        open["data"]["future_field"] = json!({"minor": "addition"});
        assert_eq!(admit(&open, &domain(&e)), Ok(Admission::Consumed), "profiles are open for reading");
    }

    #[test]
    fn the_inbox_keeps_the_first_event_per_key_across_restarts() -> R {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("inbox.jsonl");
        let at: jiff::Timestamp = "2026-11-30T11:00:03Z".parse()?;
        let e = offer();
        let mut changed = e.clone();
        changed["data"]["options"][0]["price"] = json!("1.00");
        {
            let inbox = Inbox::open(&path)?;
            assert!(Inbox::open(&path).is_err(), "one process per inbox");
            assert_eq!(inbox.offer("p", &e, at)?, Stored::Accepted);
            assert_eq!(inbox.offer("p", &e, at)?, Stored::Duplicate);
            assert_eq!(inbox.offer("p", &changed, at)?, Stored::Conflict);
            assert_eq!(inbox.offer("q", &changed, at)?, Stored::Accepted, "the key includes the sender");
        }
        let inbox = Inbox::open(&path)?;
        assert_eq!((inbox.len(), inbox.offer("p", &changed, at)?), (2, Stored::Conflict), "keys survive a restart");
        let kept = read(&path, OFFER)?;
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0], e, "the first stays");
        assert!(read(&path, PROGNOSIS)?.is_empty());
        Ok(())
    }

    #[test]
    fn a_cut_short_line_is_refused_at_start_and_skipped_by_a_reader() -> R {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("inbox.jsonl");
        let line = serde_json::to_string(&json!({"received": "2026-11-30T11:00:03Z", "sender": "p", "event": offer()}))?;
        std::fs::write(&path, format!("{line}\n{{\"received\": \"2026"))?;
        assert!(Inbox::open(&path).err().is_some_and(|e| e.to_string().contains(":2: the last line is incomplete")));
        assert_eq!(read(&path, OFFER)?.len(), 1);
        std::fs::write(&path, "not json\n")?;
        assert!(read(&path, OFFER).is_err());
        Ok(())
    }
}
