//! Signed checkpoints and proofs over the evidence log, checked without the log.
//!
//! `fms keygen` makes a signing key; `fms checkpoint` signs the log's RFC 9162 tree head as a
//! C2SP checkpoint through factlog's `Publisher`, which refuses a shorter or rewritten log;
//! `fms prove` writes a proof of one record (C2SP detached proof when signed) or of growth;
//! `fms check-proof` checks one offline against the log's origin and public key, or a tree head.

use crate::{Style, read};
use factlog::SigningKey;
use factlog::transparency::{Checkpoint, Publisher, Tree, proof_note};
use fms_core::evidence::{Log, Record};
use fms_core::transparency::{self, Consistency, Inclusion, TreeHead};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::ExitCode;

/// A proof is one record and at most 64 hashes; anything larger is refused unread.
const MAX_PROOF: u64 = 1 << 20;

/// A proof as it travels: JSON, tagged by kind.
#[derive(Serialize, Deserialize)]
#[serde(tag = "proof", rename_all = "kebab-case")]
enum Proof {
    /// One record against a tree head the recipient got elsewhere.
    Inclusion(Inclusion),
    /// One record against a signed checkpoint: a C2SP detached proof, the checkpoint inside it.
    Signed { seq: u64, line: String, tlog_proof: String },
    /// The log only grew since an earlier tree head.
    Consistency(Consistency),
}

/// What the recipient trusts, obtained apart from the proof.
pub(crate) struct Trust {
    /// A tree head `SIZE:ROOT`.
    pub head: Option<TreeHead>,
    /// The earlier tree head, for a consistency proof.
    pub old: Option<TreeHead>,
    /// The log's checkpoint origin.
    pub origin: Option<String>,
    /// The log's public key, hex.
    pub public_key: Option<String>,
    /// Witnesses as `NAME=PUBLIC_KEY`.
    pub witnesses: Vec<String>,
    /// How many witnesses must have cosigned (default: all).
    pub quorum: Option<usize>,
}

fn log_at(path: &Path) -> Result<Log, String> {
    Log::from_jsonl(&read(path)?).map_err(|b| format!("evidence log broken at {b}"))
}

/// The log's lines in factlog's tree: the same RFC 9162 leaves as `fms_core::transparency`.
fn tree(log: &Log) -> Tree {
    let mut tree = Tree::default();
    for line in log.to_jsonl().lines() {
        tree.append(format!("{line}\n").as_bytes());
    }
    tree
}

fn public_key(hex: &str) -> Result<factlog::PublicKey, String> {
    hex.trim().parse().map_err(|e| format!("--public-key: {e}"))
}

/// Write a new signing key to `out` (never overwriting) and print its public key.
pub(crate) fn keygen(out: &Path, st: &Style) -> Result<ExitCode, String> {
    let key = SigningKey::generate().map_err(|e| e.to_string())?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(out).map_err(|e| format!("{}: {e}", out.display()))?;
    std::io::Write::write_all(&mut file, format!("{}\n", key.to_hex()).as_bytes()).map_err(|e| format!("{}: {e}", out.display()))?;
    println!("{} wrote the signing key to {}; keep it off the log's backups", st.good("✓"), out.display());
    println!("  public key  {}", key.public_key());
    Ok(ExitCode::SUCCESS)
}

/// Sign the log's tree head as a C2SP checkpoint and print it. The publisher's state directory
/// remembers the last checkpoint and refuses a log that is shorter or differs from it.
pub(crate) fn checkpoint(log: &Path, origin: &str, key: &Path, state: &Path, st: &Style) -> Result<ExitCode, String> {
    let l = log_at(log)?;
    let key: SigningKey = read(key)?.trim().parse().map_err(|e| format!("{}: {e}", key.display()))?;
    let fresh = !state.exists();
    let mut publisher =
        if fresh { Publisher::create(state, origin, key) } else { Publisher::open(state, origin, key) }.map_err(|e| format!("{}: {e}", state.display()))?;
    let (signed, size) = (publisher.latest().size(), l.records().len() as u64);
    let note = publisher.checkpoint(&tree(&l)).map_err(|e| {
        if size < signed {
            format!("not signed: the log has {size} records, the last checkpoint {signed}; a shorter log is refused")
        } else {
            format!("not signed: {e}; the first {signed} records differ from the last checkpoint, or it is another log")
        }
    })?;
    print!("{}", note.as_str());
    eprintln!("{} signed {} records as {origin}{}", st.good("✓"), note.size(), if fresh { " (new publisher state)" } else { "" });
    Ok(ExitCode::SUCCESS)
}

/// Write a proof of record `seq` (against `signed`: a checkpoint, its origin and public key),
/// or of the log extending its first `extends` records.
pub(crate) fn prove(log: &Path, record: Option<u64>, extends: Option<u64>, signed: Option<(&Path, &str, &str)>) -> Result<ExitCode, String> {
    let l = log_at(log)?;
    let size = l.records().len();
    let missing = |seq: u64| format!("record {seq} is not in this log of {size} records");
    let proof = match (record, extends, signed) {
        (Some(seq), None, Some((note, origin, key))) => {
            let checkpoint = Checkpoint::verify(&read(note)?, origin, public_key(key)?).map_err(|e| format!("{}: {e}", note.display()))?;
            let line = Inclusion::of(&l, seq).map_err(|_| missing(seq))?.line;
            let tlog_proof =
                tree(&l).tlog_proof(seq, &checkpoint).map_err(|e| format!("record {seq} in the checkpoint of {} records: {e}", checkpoint.size()))?;
            Proof::Signed { seq, line, tlog_proof }
        }
        (Some(seq), None, None) => Proof::Inclusion(Inclusion::of(&l, seq).map_err(|_| missing(seq))?),
        (None, Some(old), None) => Proof::Consistency(Consistency::of(&l, old).map_err(|_| format!("the log has {size} records, fewer than {old}"))?),
        (None, Some(_), Some(_)) => return Err("--checkpoint proves a record (--record), not growth".into()),
        _ => return Err("give --record SEQ or --extends SIZE".into()),
    };
    println!("{}", serde_json::to_string_pretty(&proof).map_err(|e| e.to_string())?);
    Ok(ExitCode::SUCCESS)
}

/// The record behind a proven line: it must re-encode to itself at its position.
fn record_of(line: &str, seq: u64) -> Option<Record> {
    let record: Record = serde_json::from_str(line).ok()?;
    (record.seq == seq && serde_json::to_string(&record).ok()? == line).then_some(record)
}

fn show(record: &Record, st: &Style) -> Result<(), String> {
    let event = serde_json::to_value(&record.event).map_err(|e| e.to_string())?;
    let kind = event.get("type").and_then(|t| t.as_str()).unwrap_or("record");
    // The record's own fields; its reasons and inputs are in the proof's `line`.
    let fields: Vec<String> = event
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, v)| *k != "type" && !v.is_object() && !v.is_array())
        .map(|(k, v)| format!("{k}={}", v.as_str().map_or_else(|| v.to_string(), str::to_owned)))
        .collect();
    println!("  {} {}  {}", st.bold(kind), record.at, st.dim(&fields.join("  ")));
    Ok(())
}

/// Authenticate a checkpoint against the trusted origin, key and witnesses.
fn authenticate(note: &str, origin: &str, key: &str, trust: &Trust) -> Result<Checkpoint, String> {
    let key = public_key(key)?;
    if trust.witnesses.is_empty() {
        return Checkpoint::verify(note, origin, key).map_err(|e| e.to_string());
    }
    let witnesses = trust
        .witnesses
        .iter()
        .map(|w| {
            let (name, hex) = w.split_once('=').ok_or_else(|| format!("--witness {w:?}: NAME=PUBLIC_KEY"))?;
            Ok((name, hex.trim().parse().map_err(|e| format!("--witness {name}: {e}"))?))
        })
        .collect::<Result<Vec<(&str, factlog::PublicKey)>, String>>()?;
    let quorum = trust.quorum.unwrap_or(witnesses.len());
    Checkpoint::verify_witnessed(note, origin, key, &witnesses, quorum).map_err(|e| e.to_string())
}

/// Check a proof against what the recipient trusts; exit 1 if it fails.
pub(crate) fn check(file: &Path, trust: &Trust, st: &Style) -> Result<ExitCode, String> {
    let len = std::fs::metadata(file).map_err(|e| format!("{}: {e}", file.display()))?.len();
    if len > MAX_PROOF {
        return Err(format!("{}: {len} bytes is above the 1 MiB a proof needs", file.display()));
    }
    let proof: Proof = serde_json::from_str(&read(file)?).map_err(|e| format!("{}: not a proof: {e}", file.display()))?;
    let fail = |why: String| {
        println!("{} {why}", st.bad("✗"));
        Ok(ExitCode::FAILURE)
    };
    match proof {
        Proof::Signed { seq, line, tlog_proof } => {
            let (Some(origin), Some(key)) = (&trust.origin, &trust.public_key) else {
                return Err("a signed proof is checked against the log's --origin and --public-key".into());
            };
            let note = proof_note(&tlog_proof).map_err(|e| format!("{}: {e}", file.display()))?;
            let checkpoint = match authenticate(note, origin, key, trust) {
                Ok(c) => c,
                Err(e) => return fail(format!("the checkpoint is not signed as trusted: {e}")),
            };
            match (checkpoint.verify_leaf_proof(seq, format!("{line}\n").as_bytes(), &tlog_proof), record_of(&line, seq)) {
                (Ok(()), Some(record)) => {
                    let witnessed = if trust.witnesses.is_empty() { "" } else { " and cosigned" };
                    println!("{} record {seq} is in {origin}'s log of {} records, as signed{witnessed}", st.good("✓"), checkpoint.size());
                    show(&record, st)?;
                    Ok(ExitCode::SUCCESS)
                }
                (Ok(()), None) => fail(format!("the proven line is not evidence record {seq}")),
                (Err(e), _) => fail(format!("record {seq} is not proven in the signed checkpoint: {e}")),
            }
        }
        Proof::Inclusion(p) => {
            let Some(head) = &trust.head else { return Err("an unsigned proof is checked against a tree head: --head SIZE:ROOT".into()) };
            match p.verify(head) {
                Ok(record) => {
                    println!("{} record {} is in the log of {} records with root {}", st.good("✓"), record.seq, head.size, st.dim(&head.root));
                    show(&record, st)?;
                    Ok(ExitCode::SUCCESS)
                }
                Err(e) if p.head != *head => fail(format!("the proof is for tree head {}, not {head} ({e})", p.head)),
                Err(e) => fail(format!("record {} is not proven in {head}: {e}", p.seq)),
            }
        }
        Proof::Consistency(p) => {
            let (Some(old), Some(head)) = (&trust.old, &trust.head) else {
                return Err("a consistency proof needs both heads: --old SIZE:ROOT --head SIZE:ROOT".into());
            };
            match p.verify(old, head) {
                Ok(()) => {
                    println!("{} the log of {} records extends the anchored first {}: none of them changed", st.good("✓"), head.size, old.size);
                    Ok(ExitCode::SUCCESS)
                }
                Err(e) => fail(format!("{head} is not proven to extend {old}: {e}")),
            }
        }
    }
}

/// `fms verify --anchor`: does the log extend a tree head recorded elsewhere?
pub(crate) fn anchor(l: &Log, anchor: &TreeHead, st: &Style) -> bool {
    let size = l.records().len() as u64;
    match transparency::head_at(l, anchor.size) {
        Ok(h) if h == *anchor => {
            let after = size - anchor.size;
            if after == 0 {
                println!("{} matches the anchored tree head", st.good("✓"));
            } else {
                println!("{} extends the anchored tree head; {after} records after it are not covered by the anchor", st.good("✓"));
            }
            true
        }
        Ok(_) => {
            println!("{} the first {} records differ from the anchored tree head — rewritten, or another log", st.bad("✗"), anchor.size);
            false
        }
        Err(_) => {
            println!("{} the log has {size} records; the anchor covers {} — records were removed from its end", st.bad("✗"), anchor.size);
            false
        }
    }
}
