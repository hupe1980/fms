//! A monitor's recording: a directory that grows for as long as the feeder is watched.
//!
//! ```text
//! 000001.jsonl     the feeder model, then one input row a line
//! 000002.jsonl     the model and the state 000001 ended in, then the rows that follow
//! evidence.jsonl   what the engine derived from them: one hash chain from record 1
//! ```
//!
//! Files are only appended to. A row is on disk before anything it caused leaves the house, and a
//! record only after its row. A full file is closed and the next one begins with the engine's
//! state, so a monitor starts again from the last file alone, however long the recording is. The
//! state is no evidence: [`read`] derives it again and refuses a file that begins with another one.

use crate::hex;
use crate::intake::{MAX_BYTES, MAX_ROWS};
use fms_adapters::feeder_export::{Event, Row};
use fms_core::{
    engine::EngineState,
    evidence::{EvidenceHead, GENESIS, Log, Record},
};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, value::RawValue};
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    fs::{File, OpenOptions},
    io::{BufRead, BufReader, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const EVIDENCE: &str = "evidence.jsonl";
/// The model and the state may each be as large as a file's rows.
const MAX_FILE: u64 = 4 * MAX_BYTES;
/// What one replay holds in memory: about two months at five-second ticks.
const MAX_WINDOW: usize = 1_000_000;

/// A place in the recording: what lies before it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Position {
    /// Input rows.
    pub rows: u64,
    /// Decision ticks among them.
    pub ticks: u64,
    /// Evidence records.
    pub records: u64,
    /// The hash of the last record.
    pub head: String,
}

impl Default for Position {
    fn default() -> Self {
        Self { rows: 0, ticks: 0, records: 0, head: GENESIS.into() }
    }
}

/// What a file continues from.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Start {
    pub position: Position,
    /// When the last row before it arrived.
    pub at: Timestamp,
    /// SHA-256 of the file before.
    previous_sha256: String,
    #[serde(deserialize_with = "fms_core::replay_json::event")]
    pub state: EngineState,
}

/// The first line of a file.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    fmsd: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    start: Option<Start>,
    model: Map<String, Value>,
}

fn name(number: u32) -> String {
    format!("{number:06}.jsonl")
}

fn at<E: std::fmt::Display>(path: &Path) -> impl Fn(E) -> String + '_ {
    move |e| format!("{}: {e}", path.display())
}

/// The numbers of the recording's files, which must follow one another.
fn files(dir: &Path) -> Result<Vec<u32>> {
    let mut numbers = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(at(dir))? {
        let file = entry?.file_name();
        if let Some(n) = file.to_str().and_then(|f| f.strip_suffix(".jsonl")).filter(|n| n.len() == 6).and_then(|n| n.parse().ok()) {
            numbers.push(n);
        }
    }
    numbers.sort_unstable();
    if let Some((_, missing)) = numbers.iter().zip(1..).find(|(have, expected)| *have != expected) {
        return Err(format!("{}: {} is missing", dir.display(), name(missing)).into());
    }
    Ok(numbers)
}

/// The decisions a version makes may differ from those of another minor version.
fn same_decisions(a: &str, b: &str) -> bool {
    a.rsplit_once('.').map(|(minor, _)| minor) == b.rsplit_once('.').map(|(minor, _)| minor)
}

/// The version that decides here.
const FMSD: &str = env!("CARGO_PKG_VERSION");

/// Refuse to continue what another version began, unless both decide alike.
pub(crate) fn check_version(recorded_with: &str) -> std::result::Result<(), String> {
    if same_decisions(recorded_with, FMSD) {
        return Ok(());
    }
    Err(format!("recorded with fmsd {recorded_with}, and this is {FMSD}, which may decide otherwise"))
}

/// One file, read whole.
struct Part {
    header: Header,
    rows: Vec<Box<RawValue>>,
    sha256: String,
    /// The bytes up to and including the last complete line.
    bytes: Vec<u8>,
}

impl Part {
    /// Read file `number`. Only the last file may end in the middle of a line: the monitor writes
    /// it, or was stopped while it did.
    fn read(dir: &Path, number: u32, last: bool) -> Result<Self> {
        let path = dir.join(name(number));
        let mut bytes = Vec::new();
        File::open(&path).map_err(at(&path))?.take(MAX_FILE + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_FILE {
            return Err(format!("{} is larger than a file of a recording", path.display()).into());
        }
        let complete = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        if complete < bytes.len() && !last {
            return Err(format!("{} ends in the middle of a line", path.display()).into());
        }
        bytes.truncate(complete);
        let mut lines = bytes.split_inclusive(|b| *b == b'\n').enumerate();
        let line = |(i, l): (usize, &[u8])| serde_json::from_slice(l).map_err(|e| format!("{} line {}: {e}", path.display(), i + 1));
        let first = lines.next().ok_or_else(|| format!("{} is empty", path.display()))?;
        let header = serde_json::from_slice(first.1).map_err(|e| format!("{} line 1: {e}", path.display()))?;
        let rows = lines.map(line).collect::<std::result::Result<_, _>>()?;
        Ok(Self { header, rows, sha256: hex(&Sha256::digest(&bytes)), bytes })
    }
}

fn private(options: &mut OpenOptions) -> &mut OpenOptions {
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(options, 0o600);
    options
}

/// The recording as the monitor writes it.
pub(crate) struct Recording {
    dir: PathBuf,
    /// Held as long as this process records.
    _lock: File,
    model: Map<String, Value>,
    number: u32,
    rows: File,
    evidence: File,
    /// The open file's rows, their bytes, and the digest of everything in it.
    count: usize,
    bytes: usize,
    digest: Sha256,
    new_rows: Vec<u8>,
    new_records: Vec<u8>,
    /// Hashes of records on disk that the last file's rows have yet to derive again.
    recorded: VecDeque<String>,
    /// When the last row arrived.
    last: Option<Timestamp>,
    pub(crate) position: Position,
}

/// What a monitor continues from.
pub(crate) struct Resumed {
    pub start: Option<Start>,
    /// The rows recorded after it.
    pub rows: Vec<Row>,
}

impl Recording {
    /// Begin a recording of `model` in `dir`, or continue the one that is there.
    pub(crate) fn open(dir: &Path, model: Map<String, Value>) -> Result<(Self, Resumed)> {
        let mut create = std::fs::DirBuilder::new();
        create.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut create, 0o700);
        create.create(dir).map_err(at(dir))?;
        let lock = private(OpenOptions::new().create(true).truncate(false).write(true)).open(dir.join("lock")).map_err(at(dir))?;
        lock.try_lock().map_err(|_| format!("{}: another monitor records here", dir.display()))?;
        let numbers = files(dir)?;
        let evidence_path = dir.join(EVIDENCE);
        let Some(&number) = numbers.last() else {
            if evidence_path.exists() {
                return Err(format!("{}: {EVIDENCE} is here without its input files", dir.display()).into());
            }
            create_file(dir, 1, &Header { fmsd: FMSD.into(), start: None, model: model.clone() })?;
            return Self::open_last(dir, lock, model, 1);
        };
        Self::open_last(dir, lock, model, number)
    }

    fn open_last(dir: &Path, lock: File, model: Map<String, Value>, number: u32) -> Result<(Self, Resumed)> {
        let path = dir.join(name(number));
        let mut part = Part::read(dir, number, true)?;
        if part.header.model != model {
            return Err(format!("{} records another feeder model; a changed model begins a new recording", dir.display()).into());
        }
        if part.rows.is_empty() {
            // Whatever version closed the file before: this one continues from its state.
            if part.header.fmsd != FMSD {
                part.header.fmsd = FMSD.into();
                create_file(dir, number, &part.header)?;
                part = Part::read(dir, number, true)?;
            }
        } else {
            check_version(&part.header.fmsd)
                .map_err(|e| format!("{}: {e}. Start fmsd {} once more and stop it with SIGTERM: that closes the file", path.display(), part.header.fmsd))?;
        }
        if let Some(start) = &part.header.start {
            let before = Part::read(dir, number - 1, false)?;
            if before.sha256 != start.previous_sha256 {
                return Err(format!("{} was changed after it was closed", dir.join(name(number - 1)).display()).into());
            }
        }
        let rows: Vec<Row> = part.rows.iter().map(|r| serde_json::from_str(r.get())).collect::<std::result::Result<_, _>>().map_err(at(&path))?;
        let mut file = OpenOptions::new().write(true).open(&path).map_err(at(&path))?;
        let complete = part.bytes.len() as u64;
        if file.metadata()?.len() != complete {
            eprintln!("{}: the last line was cut off when the monitor stopped; it is removed", path.display());
            file.set_len(complete)?;
            file.sync_all()?;
        }
        file.seek(SeekFrom::End(0))?;
        let evidence_path = dir.join(EVIDENCE);
        let evidence = private(OpenOptions::new().create(true).truncate(false).read(true).write(true)).open(&evidence_path).map_err(at(&evidence_path))?;
        sync_dir(dir)?;
        let first = part.bytes.iter().position(|b| *b == b'\n').map_or(0, |i| i + 1);
        let recording = Self {
            dir: dir.to_owned(),
            _lock: lock,
            model,
            number,
            rows: file,
            evidence,
            count: 0,
            bytes: part.bytes.len() - first,
            digest: Sha256::new_with_prefix(&part.bytes),
            new_rows: Vec::new(),
            new_records: Vec::new(),
            recorded: VecDeque::new(),
            last: part.header.start.as_ref().map(|s| s.at),
            position: part.header.start.as_ref().map(|s| s.position.clone()).unwrap_or_default(),
        };
        Ok((recording, Resumed { start: part.header.start, rows }))
    }

    /// Read the evidence on disk and verify its chain. `note` sees every record before the open
    /// file; those after it are kept to compare with what its rows derive. The end of the chain
    /// at the open file's start.
    pub(crate) fn history(&mut self, mut note: impl FnMut(Record)) -> Result<EvidenceHead> {
        let path = self.dir.join(EVIDENCE);
        let mut reader = BufReader::new(&self.evidence);
        let (mut line, mut complete) = (Vec::new(), 0);
        let mut head = EvidenceHead::default();
        let mut start = (self.position.records == 0).then(|| head.clone());
        loop {
            line.clear();
            let read = reader.read_until(b'\n', &mut line)?;
            if line.last() != Some(&b'\n') {
                break;
            }
            complete += read as u64;
            let record: Record = serde_json::from_slice(&line).map_err(|e| format!("{} record {}: {e}", path.display(), head.seq() + 1))?;
            head.follow(&record).map_err(|why| format!("{} record {}: {why}", path.display(), record.seq))?;
            if start.is_some() {
                self.recorded.push_back(record.hash);
                continue;
            }
            if record.seq == self.position.records {
                start = Some(head.clone());
            }
            note(record);
        }
        self.evidence.set_len(complete)?;
        self.evidence.seek(SeekFrom::End(0))?;
        let start = start.ok_or_else(|| {
            format!(
                "{} ends at record {}, and {} continues from record {}; write it again with `fmsd replay-input {} --evidence NEW.jsonl`",
                path.display(),
                head.seq(),
                name(self.number),
                self.position.records,
                self.dir.display()
            )
        })?;
        if start.hash() != self.position.head {
            return Err(format!("{} is not the evidence {} continues from", path.display(), name(self.number)).into());
        }
        Ok(start)
    }

    /// Whether the next row belongs in a new file.
    pub(crate) fn full(&self) -> bool {
        self.count == MAX_ROWS || self.bytes >= MAX_BYTES as usize
    }

    fn count(&mut self, row: &Row) {
        self.count += 1;
        self.last = Some(row.arrived_at);
        self.position.rows += 1;
        self.position.ticks += u64::from(matches!(row.event, Event::Tick));
    }

    /// Take the next row; it is on disk after [`Self::sync`].
    pub(crate) fn append(&mut self, row: &Row) -> Result<()> {
        let from = self.new_rows.len();
        serde_json::to_writer(&mut self.new_rows, row)?;
        self.new_rows.push(b'\n');
        let line = self.new_rows.get(from..).unwrap_or_default();
        self.bytes += line.len();
        self.digest.update(line);
        self.count(row);
        Ok(())
    }

    /// A row read back from the open file.
    pub(crate) fn replayed(&mut self, row: &Row) {
        self.count(row);
    }

    /// Take a record the last row derived.
    pub(crate) fn record(&mut self, record: &Record) -> Result<()> {
        self.position.records = record.seq;
        self.position.head.clone_from(&record.hash);
        match self.recorded.pop_front() {
            Some(hash) if hash == record.hash => {}
            Some(_) => return Err(format!("record {} on disk is not what {} derives", record.seq, name(self.number)).into()),
            None => {
                serde_json::to_writer(&mut self.new_records, record)?;
                self.new_records.push(b'\n');
            }
        }
        Ok(())
    }

    /// Whether the rows read back have derived every record on disk.
    pub(crate) fn resumed(&self) -> Result<()> {
        match self.recorded.len() {
            0 => Ok(()),
            n => Err(format!("{} holds {n} records that no recorded row derives", self.dir.join(EVIDENCE).display()).into()),
        }
    }

    /// Put every row on disk, then every record.
    pub(crate) fn sync(&mut self) -> Result<()> {
        for (file, new, what) in [(&mut self.rows, &mut self.new_rows, name(self.number)), (&mut self.evidence, &mut self.new_records, EVIDENCE.to_owned())] {
            if !new.is_empty() {
                file.write_all(new).and_then(|()| file.sync_data()).map_err(|e| format!("{}: {e}", self.dir.join(what).display()))?;
                new.clear();
            }
        }
        Ok(())
    }

    /// Close the open file and begin the next one from the engine's `state`.
    pub(crate) fn close(&mut self, state: &EngineState) -> Result<()> {
        self.sync()?;
        let Some(at) = self.last.filter(|_| self.count > 0) else { return Ok(()) };
        let previous_sha256 = hex(&self.digest.finalize_reset());
        let start = Start { position: self.position.clone(), at, previous_sha256, state: state.clone() };
        let header = Header { fmsd: FMSD.into(), start: Some(start), model: std::mem::take(&mut self.model) };
        let number = self.number + 1;
        let (file, line) = create_file(&self.dir, number, &header)?;
        (self.number, self.rows, self.model) = (number, file, header.model);
        self.digest.update(&line);
        (self.count, self.bytes) = (0, 0);
        Ok(())
    }
}

/// Put a file with this header in place, whole or not at all.
fn create_file(dir: &Path, number: u32, header: &Header) -> Result<(File, Vec<u8>)> {
    let mut line = serde_json::to_vec(header)?;
    line.push(b'\n');
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(&line)?;
    tmp.as_file().sync_all()?;
    let file = tmp.persist(dir.join(name(number)))?;
    sync_dir(dir)?;
    Ok((file, line))
}

fn sync_dir(dir: &Path) -> Result<()> {
    #[cfg(unix)]
    File::open(dir)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}

/// A recording, or the end of one, to replay.
pub(crate) struct Window {
    pub model: Map<String, Value>,
    pub rows: Vec<Box<RawValue>>,
    /// SHA-256 over the files read, one after the other.
    pub sha256: String,
    /// Where each file after the first begins: the row, and what it says it continues from.
    pub starts: Vec<(usize, Start)>,
    /// What the first file continues from, and the evidence up to there.
    pub base: Option<(Start, Log)>,
    /// The first file read, and how many there are.
    pub first: u32,
    pub files: usize,
    /// The hashes of the records on disk after the base.
    pub recorded: Vec<String>,
}

/// Read the recording in `dir`: all of it, or from the file that holds the instant `since`.
pub(crate) fn read(dir: &Path, since: Option<Timestamp>) -> Result<Window> {
    // Before the rows: a running monitor writes them first, so they derive at least this much.
    let evidence = {
        let path = dir.join(EVIDENCE);
        let mut text = std::fs::read_to_string(&path).map_err(at(&path))?;
        text.truncate(text.rfind('\n').map_or(0, |i| i + 1));
        Log::from_jsonl(&text).map_err(at(&path))?
    };
    let numbers = files(dir)?;
    let last = *numbers.last().ok_or_else(|| format!("{}: no recording", dir.display()))?;
    let first = match since {
        None => 1,
        Some(since) => first_with(dir, &numbers, since)?,
    };
    let mut digest = Sha256::new();
    let mut window: Option<Window> = None;
    let mut previous = if first > 1 { Some(Part::read(dir, first - 1, false)?.sha256) } else { None };
    for number in first..=last {
        let part = Part::read(dir, number, number == last)?;
        let file = dir.join(name(number));
        if part.header.start.as_ref().map(|s| &s.previous_sha256) != previous.as_ref() {
            return Err(format!("{}: it does not continue {}", file.display(), name(number.saturating_sub(1))).into());
        }
        digest.update(&part.bytes);
        previous = Some(part.sha256);
        let Header { model, start, .. } = part.header;
        match &mut window {
            None => {
                let base = start.map(|s| base(s, &evidence, &file)).transpose()?;
                let known = base.as_ref().map_or(0, |(_, log)| log.records().len());
                let recorded = evidence.records().iter().skip(known).map(|r| r.hash.clone()).collect();
                window = Some(Window { model, rows: part.rows, sha256: String::new(), starts: Vec::new(), base, first, files: numbers.len(), recorded });
            }
            Some(w) => {
                if w.model != model {
                    return Err(format!("{}: another feeder model than the file before", file.display()).into());
                }
                if let Some(start) = start {
                    w.starts.push((w.rows.len(), start));
                }
                w.rows.extend(part.rows);
                if w.rows.len() > MAX_WINDOW {
                    return Err(format!("{}: more than {MAX_WINDOW} rows; replay it from a later instant with --since", dir.display()).into());
                }
            }
        }
    }
    let mut window = window.ok_or("no recording")?;
    window.sha256 = hex(&digest.finalize());
    Ok(window)
}

fn base(start: Start, evidence: &Log, file: &Path) -> Result<(Start, Log)> {
    let mut log = Log::new();
    let known = usize::try_from(start.position.records)?;
    for record in evidence.records().iter().take(known) {
        log.push(record.clone()).map_err(|(seq, why)| format!("record {seq}: {why}"))?;
    }
    if log.records().len() != known || log.head() != start.position.head {
        return Err(format!("{}: {EVIDENCE} is not the evidence it continues from", file.display()).into());
    }
    Ok((start, log))
}

/// The last file whose first row arrived at `since` or before.
fn first_with(dir: &Path, numbers: &[u32], since: Timestamp) -> Result<u32> {
    #[derive(Deserialize)]
    struct Arrival {
        arrived_at: Timestamp,
    }
    let arrival = |number: u32| -> Result<Option<Timestamp>> {
        let path = dir.join(name(number));
        let mut lines = BufReader::new(File::open(&path).map_err(at(&path))?.take(MAX_FILE)).split(b'\n').skip(1);
        let row = lines.next().transpose()?.filter(|l| !l.is_empty());
        Ok(row.map(|l| serde_json::from_slice::<Arrival>(&l)).transpose().map_err(at(&path))?.map(|a| a.arrived_at))
    };
    let mut found = 1;
    let (mut low, mut high) = (1, numbers.len());
    while low < high {
        let middle = (low + high) / 2;
        let number = u32::try_from(middle + 1)?;
        if arrival(number)?.is_some_and(|a| a <= since) {
            found = number;
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    Ok(found)
}
