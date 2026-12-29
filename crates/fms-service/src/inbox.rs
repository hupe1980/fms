//! An append-only inbox: one JSON line per event, `{"received", "sender", "event"}`. The key of
//! an event is (authenticated sender, `source`, `id`) (CloudEvents' uniqueness rule): the same
//! event again is a duplicate, another event under a known key a conflict, and the first
//! stays. Each accepted event is flushed to disk before the answer, so it survives a crash.
//! The file is held by one process; readers use [`read`].
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{File, OpenOptions},
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

type Result<T> = std::result::Result<T, crate::Error>;

/// What [`Inbox::offer`] did with an admitted event.
#[derive(Debug, PartialEq, Eq)]
pub enum Stored {
    /// New: appended and on disk.
    Accepted,
    /// The same event again: nothing written.
    Duplicate,
    /// Another event under a known key: nothing written, the first stays.
    Conflict,
}

type Key = (String, String, String);

struct State {
    file: File,
    keys: BTreeMap<Key, [u8; 32]>,
    /// The length to cut the file back to: a failed append left something behind.
    torn: Option<u64>,
}

/// The inbox file, held by one process.
pub struct Inbox {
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
    pub fn open(path: &Path) -> Result<Inbox> {
        let lock = OpenOptions::new().create(true).truncate(false).write(true).open(path.with_added_extension("lock"))?;
        // Wait up to a second: a restart may overlap the old process's exit, and a process
        // forking elsewhere holds the lock until its child execs.
        let mut tries = 0;
        while lock.try_lock().is_err() {
            tries += 1;
            if tries == 20 {
                return Err(format!("{}: another process holds this inbox", path.display()).into());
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
        Ok(Inbox { path: path.to_owned(), state: Mutex::new(State { file, keys, torn: None }), _lock: lock })
    }

    /// The number of events held.
    pub fn len(&self) -> usize {
        self.state.lock().map(|s| s.keys.len()).unwrap_or(0)
    }

    /// Whether it holds no event.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Keep `event` from `sender` unless its key is known: append it and flush it to disk before
    /// answering, so an accepted event survives a crash.
    pub fn offer(&self, sender: &str, event: &Value, received: jiff::Timestamp) -> Result<Stored> {
        let mut state = self.state.lock().map_err(|_| "the inbox lock is poisoned")?;
        let k = key(sender, event);
        let d = digest(event);
        if let Some(known) = state.keys.get(&k) {
            return Ok(if *known == d { Stored::Duplicate } else { Stored::Conflict });
        }
        let mut line = serde_json::to_vec(&json!({"received": received, "sender": sender, "event": event}))?;
        line.push(b'\n');
        let failed = |e: std::io::Error| format!("{}: {e}", self.path.display());
        let before = state.file.metadata().map_err(failed)?.len();
        if state.torn.is_some_and(|len| state.file.set_len(len).is_ok()) {
            state.torn = None;
        }
        if state.torn.is_some() {
            return Err(format!("{}: the last append failed and could not be taken back", self.path.display()).into());
        }
        let written = state.file.write_all(&line).and_then(|()| state.file.sync_data());
        if let Err(e) = written {
            // The sender was not told 202, so nothing of this event may stay: a partial line would
            // swallow the next event, a whole one would be stored twice.
            state.torn = state.file.set_len(before).is_err().then_some(before);
            return Err(failed(e).into());
        }
        state.keys.insert(k, d);
        Ok(Stored::Accepted)
    }
}

/// The events of `schema` in the inbox at `path`, in the order received. A last line still
/// being written is left for the next read.
pub fn read(path: &Path, schema: &str) -> Result<Vec<Value>> {
    let (entries, _) = lines(path)?;
    Ok(entries.into_iter().map(|(_, e)| e).filter(|e| e.get("dataschema").and_then(Value::as_str) == Some(schema)).collect())
}

#[cfg(test)]
#[allow(clippy::indexing_slicing, reason = "tests index the events they wrote")]
mod tests {
    use super::*;

    type R = std::result::Result<(), crate::Error>;

    fn event(id: &str, n: u32) -> Value {
        json!({"specversion": "1.0", "id": id, "source": "https://agr.example", "type": "t", "dataschema": "urn:x:offer", "data": {"n": n}})
    }

    #[test]
    fn the_inbox_keeps_the_first_event_per_key_across_restarts() -> R {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("inbox.jsonl");
        let at: jiff::Timestamp = "2026-11-30T11:00:03Z".parse()?;
        let (e, changed) = (event("o-1", 1), event("o-1", 2));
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
        let kept = read(&path, "urn:x:offer")?;
        assert_eq!((kept.len(), &kept[0]), (2, &e), "the first stays");
        assert!(read(&path, "urn:x:other")?.is_empty());
        Ok(())
    }

    #[test]
    fn a_failed_append_is_taken_back_before_the_next_event() -> R {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("inbox.jsonl");
        let at: jiff::Timestamp = "2026-11-30T11:00:03Z".parse()?;
        let inbox = Inbox::open(&path)?;
        assert_eq!(inbox.offer("p", &event("o-1", 1), at)?, Stored::Accepted);
        // The disk takes neither the next line nor the cut that would undo it.
        let writable = std::mem::replace(&mut inbox.state.lock().map_err(|_| "lock")?.file, File::open(&path)?);
        assert!(inbox.offer("p", &event("o-2", 2), at).is_err() && inbox.offer("p", &event("o-2", 2), at).is_err());
        {
            let mut state = inbox.state.lock().map_err(|_| "lock")?;
            state.file = writable;
            state.file.write_all(b"{\"received\": \"2026")?;
        }
        assert_eq!(inbox.offer("p", &event("o-2", 2), at)?, Stored::Accepted);
        assert_eq!(read(&path, "urn:x:offer")?.len(), 2, "no partial line between them");
        Ok(())
    }

    #[test]
    fn a_cut_short_line_is_refused_at_start_and_skipped_by_a_reader() -> R {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("inbox.jsonl");
        let line = serde_json::to_string(&json!({"received": "2026-11-30T11:00:03Z", "sender": "p", "event": event("o-1", 1)}))?;
        std::fs::write(&path, format!("{line}\n{{\"received\": \"2026"))?;
        assert!(Inbox::open(&path).err().is_some_and(|e| e.to_string().contains(":2: the last line is incomplete")));
        assert_eq!(read(&path, "urn:x:offer")?.len(), 1);
        std::fs::write(&path, "not json\n")?;
        assert!(read(&path, "urn:x:offer").is_err());
        Ok(())
    }
}
