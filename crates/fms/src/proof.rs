//! Signed checkpoints and proofs over the evidence log, checked without the log.
//!
//! `fms keygen` makes a signing key and the C2SP verifier key to publish; `fms checkpoint` signs
//! the log's RFC 9162 tree head as a C2SP checkpoint (ML-DSA-44 beside Ed25519) through
//! factlog's `Publisher`, which refuses a shorter or rewritten log;
//! `fms prove` writes a proof of one record (C2SP detached proof when signed) or of growth;
//! `fms check-proof` checks one offline against the log's verifier key, or a tree head.

use crate::{Style, read};
use factlog::SigningKey;
use factlog::transparency::{Checkpoint, Publisher, Tree, Vkey, log_vkeys, proof_note};
use fms_core::evidence::{Log, Record};
use fms_core::transparency::{self, Consistency, Inclusion, TreeHead};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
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
    /// The log's verifier keys, one C2SP vkey a line; each must have signed.
    pub log_key: Option<PathBuf>,
    /// The witnesses' verifier keys, one C2SP vkey a line.
    pub witnesses: Option<PathBuf>,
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

/// A file of C2SP verifier keys, one a line; `#` starts a comment line.
fn vkeys(path: &Path) -> Result<Vec<Vkey>, String> {
    let keys = read(path)?
        .lines()
        .enumerate()
        .map(|(i, l)| (i + 1, l.trim()))
        .filter(|(_, l)| !l.is_empty() && !l.starts_with('#'))
        .map(|(i, l)| l.parse().map_err(|e| format!("{}:{i}: {e}; expected a C2SP verifier key NAME+ID+KEY", path.display())))
        .collect::<Result<Vec<Vkey>, String>>()?;
    if keys.is_empty() { Err(format!("{}: no verifier key", path.display())) } else { Ok(keys) }
}

fn write_new(path: &Path, text: &str, secret: bool) -> Result<(), String> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, if secret { 0o600 } else { 0o644 });
    #[cfg(not(unix))]
    let _ = secret;
    let at = |e: std::io::Error| format!("{}: {e}", path.display());
    std::io::Write::write_all(&mut options.open(path).map_err(at)?, text.as_bytes()).map_err(at)
}

/// Write a new signing key to `out` and, beside it as `OUT.vkey`, the verifier key to publish:
/// the post-quantum one alone, as factlog advises. Neither file is ever overwritten.
pub(crate) fn keygen(out: &Path, origin: &str, st: &Style) -> Result<ExitCode, String> {
    let key = SigningKey::generate().map_err(|e| e.to_string())?;
    let [post_quantum, classical] = log_vkeys(origin, &key).map_err(|e| format!("--origin {origin:?}: {e}"))?;
    let mut public = out.as_os_str().to_owned();
    public.push(".vkey");
    let public = PathBuf::from(public);
    if public.exists() {
        return Err(format!("{}: exists; a published verifier key is never overwritten", public.display()));
    }
    write_new(out, &format!("{}\n", key.to_hex()), true)?;
    write_new(&public, &format!("{post_quantum}\n"), false)?;
    println!("{} signing key   {}  {}", st.good("✓"), out.display(), st.dim("secret; keep it off the log's backups"));
    println!("{} verifier key  {}  {}", st.good("✓"), public.display(), st.dim("ML-DSA-44; publish it"));
    println!("  {}", st.dim("For a verifier that cannot check ML-DSA-44 yet, the Ed25519 key of the same log:"));
    println!("  {classical}");
    Ok(ExitCode::SUCCESS)
}

/// Sign the log's tree head as a C2SP checkpoint and print it. The publisher's state directory
/// remembers the last checkpoint and refuses a log that is shorter or differs from it.
pub(crate) fn checkpoint(log: &Path, origin: &str, key: &Path, state: &Path, st: &Style) -> Result<ExitCode, String> {
    let l = log_at(log)?;
    let key: SigningKey = read(key)?.trim().parse().map_err(|e| format!("{}: {e}", key.display()))?;
    let fresh = !state.exists();
    // An emptied directory has forgotten the last checkpoint; signing on would hide a rollback.
    if std::fs::read_dir(state).is_ok_and(|mut d| d.next().is_none()) {
        return Err(format!("{}: is empty; restore the publisher's state, or name a directory that does not exist to start anew", state.display()));
    }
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

/// Write a proof of record `seq` (against `signed`: a checkpoint and the log's verifier keys),
/// or of the log extending its first `extends` records.
pub(crate) fn prove(log: &Path, record: Option<u64>, extends: Option<u64>, signed: Option<(&Path, &Path)>) -> Result<ExitCode, String> {
    let l = log_at(log)?;
    let size = l.records().len();
    let missing = |seq: u64| format!("record {seq} is not in this log of {size} records");
    let proof = match (record, extends, signed) {
        (Some(seq), None, Some((note, key))) => {
            let checkpoint = Checkpoint::verify(&read(note)?, &vkeys(key)?).map_err(|e| format!("{}: {e}", note.display()))?;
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

/// Authenticate a checkpoint against the log's and the witnesses' verifier keys.
fn authenticate(note: &str, log: &[Vkey], witnesses: Option<(&[Vkey], usize)>) -> Result<Checkpoint, String> {
    match witnesses {
        None => Checkpoint::verify(note, log),
        Some((w, quorum)) => Checkpoint::verify_witnessed(note, log, w, quorum),
    }
    .map_err(|e| e.to_string())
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
    // Whoever wrote the proof chose its kind. Trust the caller asked for and this kind cannot give
    // must not pass in silence.
    let kind = match &proof {
        Proof::Signed { .. } => "signed",
        Proof::Inclusion(_) => "unsigned",
        Proof::Consistency(_) => "consistency",
    };
    let unused = [
        ("--head", trust.head.is_some() && kind == "signed"),
        ("--old", trust.old.is_some() && kind != "consistency"),
        ("--log-key", trust.log_key.is_some() && kind != "signed"),
    ];
    if let Some((flag, _)) = unused.iter().find(|(_, given)| *given) {
        return Err(format!("{}: this is {} {kind} proof, and {flag} says nothing about one", file.display(), if kind == "unsigned" { "an" } else { "a" }));
    }
    match proof {
        Proof::Signed { seq, line, tlog_proof } => {
            let Some(key) = &trust.log_key else {
                return Err("a signed proof is checked against the log's verifier key: --log-key FILE".into());
            };
            let log = vkeys(key)?;
            let witnesses = trust.witnesses.as_deref().map(vkeys).transpose()?;
            let witnesses = witnesses.as_deref().map(|w| (w, trust.quorum.unwrap_or(w.len())));
            let note = proof_note(&tlog_proof).map_err(|e| format!("{}: {e}", file.display()))?;
            let checkpoint = match authenticate(note, &log, witnesses) {
                Ok(c) => c,
                Err(e) => return fail(format!("the checkpoint is not signed as trusted: {e}")),
            };
            match (checkpoint.verify_leaf_proof(seq, format!("{line}\n").as_bytes(), &tlog_proof), record_of(&line, seq)) {
                (Ok(()), Some(record)) => {
                    let witnessed = witnesses.map_or_else(String::new, |(w, quorum)| format!(" and cosigned by at least {quorum} of {} witnesses", w.len()));
                    println!("{} record {seq} is in {}'s log of {} records, as signed{witnessed}", st.good("✓"), checkpoint.origin(), checkpoint.size());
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
