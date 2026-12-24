//! Rehearsal: fms's evidence lines in a factlog transparency log (RFC 9162).
//!
//! Outside fmsd and the evidence log itself: each line of a simulated day is a fact in a
//! factlog journal, so one record can be proven to its customer or the regulator with a
//! signed checkpoint and an inclusion proof, without disclosing any other record.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use factlog::transparency::{Checkpoint, Publisher, log_vkeys};
use factlog::{Fact, Journal, SigningKey};
use fms_core::evidence::Log;
use fms_core::sim;

const ORIGIN: &str = "fms.example/evidence";

/// A journal holding one simulated day's evidence, one fact per line, and each line's seq.
fn day_in_journal(dir: &std::path::Path) -> (Journal, Log, Vec<u64>) {
    let log = sim::run(&sim::day("cold-snap").unwrap(), 1).unwrap().log;
    let mut journal = Journal::create(dir.join("journal")).unwrap();
    let seqs = log.to_jsonl().lines().map(|line| journal.append(Fact::raw_json("fms.evidence", line.as_bytes().to_vec()).unwrap()).unwrap().seq).collect();
    (journal, log, seqs)
}

#[test]
fn one_intervention_is_proven_offline_without_the_rest_of_the_log() {
    let dir = tempfile::tempdir().unwrap();
    let (journal, log, seqs) = day_in_journal(dir.path());
    let key = SigningKey::generate().unwrap();
    let mut publisher = Publisher::create(dir.path().join("publisher"), ORIGIN, key.clone()).unwrap();
    let note = journal.checkpoint(&mut publisher).unwrap();

    // The record a customer asks about: a commanded limit.
    let at = log.to_jsonl().lines().position(|l| l.contains("\"type\":\"command\"")).unwrap();
    let seq = seqs[at];
    let proof = journal.tree().tlog_proof(seq, &note).unwrap();
    let line = journal.record(seq).unwrap().into_line().unwrap();

    // The recipient holds only the log's verifier keys, the line and the proof.
    let trusted = Checkpoint::verify(note.as_str(), &log_vkeys(ORIGIN, &key).unwrap()).unwrap();
    trusted.verify_proof(seq, &line, &proof).unwrap();
    assert!(String::from_utf8_lossy(&line).contains("command"), "the disclosed line is the limit");

    // The same proof does not pass for a neighbour's record or an edited one.
    let other = journal.record(seqs[at + 1]).unwrap().into_line().unwrap();
    assert!(trusted.verify_proof(seq, &other, &proof).is_err());
    let mut edited = line.clone();
    let digit = edited.iter().rposition(u8::is_ascii_digit).unwrap();
    edited[digit] = if edited[digit] == b'9' { b'8' } else { b'9' };
    assert!(trusted.verify_proof(seq, &edited, &proof).is_err());
    // Nor under another log's key.
    let stranger = SigningKey::generate().unwrap();
    assert!(Checkpoint::verify(note.as_str(), &log_vkeys(ORIGIN, &stranger).unwrap()).is_err());
}

#[test]
fn a_later_checkpoint_proves_the_log_only_grew() {
    let dir = tempfile::tempdir().unwrap();
    let (mut journal, _, _) = day_in_journal(dir.path());
    let key = SigningKey::generate().unwrap();
    let mut publisher = Publisher::create(dir.path().join("publisher"), ORIGIN, key.clone()).unwrap();
    let old = journal.checkpoint(&mut publisher).unwrap();

    let next = sim::run(&sim::day("cold-snap").unwrap(), 2).unwrap().log;
    for line in next.to_jsonl().lines() {
        journal.append(Fact::raw_json("fms.evidence", line.as_bytes().to_vec()).unwrap()).unwrap();
    }
    let new = journal.checkpoint(&mut publisher).unwrap();
    let proof = journal.consistency_proof(old.size(), new.size()).unwrap();

    let (old, new) = (
        Checkpoint::verify(old.as_str(), &log_vkeys(ORIGIN, &key).unwrap()).unwrap(),
        Checkpoint::verify(new.as_str(), &log_vkeys(ORIGIN, &key).unwrap()).unwrap(),
    );
    assert!(new.size() > old.size());
    new.verify_extension(&old, &proof).unwrap();
    // Read backwards, the same proof shows nothing.
    assert!(old.verify_extension(&new, &proof).is_err());
}

#[test]
fn the_evidence_chain_survives_the_journal_byte_for_byte() {
    let dir = tempfile::tempdir().unwrap();
    let (journal, log, _) = day_in_journal(dir.path());
    let mut text = String::new();
    for record in journal.records().unwrap() {
        text.push_str(std::str::from_utf8(record.unwrap().body()).unwrap());
        text.push('\n');
    }
    assert_eq!(text, log.to_jsonl());
    assert_eq!(Log::from_jsonl(&text).unwrap().head(), log.head());
}

#[test]
fn fms_and_factlog_compute_the_same_rfc_9162_root() {
    let log = sim::run(&sim::day("cold-snap").unwrap(), 1).unwrap().log;
    let mut theirs = factlog::transparency::Tree::default();
    for line in log.to_jsonl().lines() {
        theirs.append(format!("{line}\n").as_bytes());
    }
    let ours = fms_core::transparency::head(&log);
    assert_eq!(ours.size, theirs.size());
    for size in [0, 1, 2, 3, 7, 64, ours.size] {
        assert_eq!(fms_core::transparency::head_at(&log, size).unwrap().root, theirs.root(size).unwrap().to_string(), "size {size}");
    }
}
