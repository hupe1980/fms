//! Tree heads and proofs over a simulated day's evidence.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use fms_core::evidence::Log;
use fms_core::merkle::ProofError;
use fms_core::sim;
use fms_core::transparency::{Consistency, Inclusion, TreeHead, head, head_at};

fn day(seed: u64) -> Log {
    sim::run(&sim::day("cold-snap").unwrap(), seed).unwrap().log
}

#[test]
fn the_tree_covers_the_lines_exactly_as_written() {
    let log = day(1);
    let read = Log::from_jsonl(&log.to_jsonl()).unwrap();
    assert_eq!(head(&read), head(&log), "a log read back has the same tree head");
    assert_eq!(head(&log).size, log.records().len() as u64);
    // A proven line is the log's line, byte for byte (every 50th, to keep the test quick).
    for (seq, line) in (1..).zip(log.to_jsonl().lines()).step_by(50) {
        assert_eq!(Inclusion::of(&log, seq).unwrap().line, line);
    }
    let printed = head(&log).to_string();
    assert_eq!(printed.parse::<TreeHead>().unwrap(), head(&log));
}

#[test]
fn one_limit_is_proven_against_the_published_head_and_nothing_else_passes() {
    let log = day(1);
    let published = head(&log);
    let seq = log.records().iter().find(|r| matches!(r.event, fms_core::engine::Output::Command(_))).unwrap().seq;
    let proof = Inclusion::of(&log, seq).unwrap();
    // The proof travels as JSON, alone.
    let proof: Inclusion = serde_json::from_str(&serde_json::to_string(&proof).unwrap()).unwrap();
    assert_eq!(proof.path.len(), 11, "about log2(n) hashes for {} records", published.size);
    let record = proof.verify(&published).unwrap();
    assert!(matches!(record.event, fms_core::engine::Output::Command(_)));

    let mut neighbour = proof.clone();
    neighbour.line = Inclusion::of(&log, seq + 1).unwrap().line;
    assert_eq!(neighbour.verify(&published).unwrap_err(), ProofError::Mismatch);
    let mut edited = proof.clone();
    edited.line = edited.line.replacen("\"seq\"", "\"seq\" ", 1);
    assert!(edited.verify(&published).is_err());
    let other_day = head(&day(2));
    assert!(proof.verify(&other_day).is_err(), "a head of another log refuses it");
    assert_eq!(Inclusion::of(&log, 0).unwrap_err(), ProofError::OutOfRange);
}

#[test]
fn a_later_log_proves_it_only_appended_to_an_anchored_head() {
    let mut log = day(1);
    let anchored = head(&log);
    for r in day(2).records() {
        log.append(r.at, r.event.clone());
    }
    let proof = Consistency::of(&log, anchored.size).unwrap();
    proof.verify(&anchored, &head(&log)).unwrap();
    assert_eq!(head_at(&log, anchored.size).unwrap(), anchored);

    // A log that rewrote one early record cannot prove it extends the anchor.
    let mut rewritten = Log::new();
    for (i, r) in log.records().iter().enumerate() {
        let at = if i == 3 { r.at + jiff::SignedDuration::from_secs(1) } else { r.at };
        rewritten.append(at, r.event.clone());
    }
    let forged = Consistency::of(&rewritten, anchored.size).unwrap();
    assert!(forged.verify(&anchored, &head(&rewritten)).is_err());
}
