//! Tree heads and proofs over an evidence log, without changing it.
//!
//! An RFC 9162 Merkle tree ([`crate::merkle`]) over the log's lines, each with its newline,
//! exactly as [`Log::to_jsonl`] writes them. The records and their hash chain stay as they are.
//! The tree adds what a chain cannot give:
//!
//! - a [`TreeHead`] (size and root) to publish, anchor or sign;
//! - an [`Inclusion`] proof that shows one record to its customer or the regulator without
//!   any other record;
//! - a [`Consistency`] proof that a later log only appended to an anchored head.

use crate::evidence::{Log, Record};
use crate::merkle::{self, Hash, ProofError, Tree};
use serde::{Deserialize, Serialize};
use std::fmt;

/// The size and RFC 9162 root of a log: what to publish, anchor or sign.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TreeHead {
    /// The number of records.
    pub size: u64,
    /// The Merkle root, hex.
    pub root: String,
}

impl fmt::Display for TreeHead {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.size, self.root)
    }
}

impl std::str::FromStr for TreeHead {
    type Err = String;

    /// `SIZE:ROOT`, as printed.
    fn from_str(s: &str) -> Result<Self, String> {
        let (size, root) = s.trim().split_once(':').ok_or("a tree head is SIZE:ROOT")?;
        let size = size.parse().map_err(|_| format!("{size:?} is not a size"))?;
        unhex(root).ok_or("the root is 64 hex digits")?;
        Ok(TreeHead { size, root: root.to_ascii_lowercase() })
    }
}

fn hex(bytes: &Hash) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<Hash> {
    let bytes = s.as_bytes();
    if bytes.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    let (pairs, _) = bytes.as_chunks::<2>();
    for (o, pair) in out.iter_mut().zip(pairs) {
        *o = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(out)
}

fn unhex_all(path: &[String]) -> Result<Vec<Hash>, ProofError> {
    path.iter().map(|h| unhex(h).ok_or(ProofError::Mismatch)).collect()
}

fn line(record: &Record) -> String {
    serde_json::to_string(record).unwrap_or_default()
}

/// The Merkle tree over a log's lines, each with its newline.
#[must_use]
pub fn tree(log: &Log) -> Tree {
    let mut tree = Tree::default();
    for r in log.records() {
        tree.push(format!("{}\n", line(r)).as_bytes());
    }
    tree
}

/// The tree head of the first `size` records.
///
/// # Errors
/// [`ProofError::OutOfRange`] past the last record.
pub fn head_at(log: &Log, size: u64) -> Result<TreeHead, ProofError> {
    Ok(TreeHead { size, root: hex(&tree(log).root(size)?) })
}

/// The tree head of the whole log.
#[must_use]
pub fn head(log: &Log) -> TreeHead {
    let tree = tree(log);
    TreeHead { size: tree.size(), root: tree.root(tree.size()).map(|r| hex(&r)).unwrap_or_default() }
}

/// One record proven in a tree head, without any other record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Inclusion {
    /// The tree head it is proven in.
    pub head: TreeHead,
    /// The record's position, from 1.
    pub seq: u64,
    /// The record's line, exactly as in the log (without its newline).
    pub line: String,
    /// The audit path, hex.
    pub path: Vec<String>,
}

impl Inclusion {
    /// Prove record `seq` (from 1) in the whole log.
    ///
    /// # Errors
    /// [`ProofError::OutOfRange`] for a record that is not in the log.
    pub fn of(log: &Log, seq: u64) -> Result<Inclusion, ProofError> {
        let index = seq.checked_sub(1).ok_or(ProofError::OutOfRange)?;
        let record = usize::try_from(index).ok().and_then(|i| log.records().get(i)).ok_or(ProofError::OutOfRange)?;
        let tree = tree(log);
        let path = tree.inclusion_proof(index, tree.size())?;
        Ok(Inclusion { head: head(log), seq, line: line(record), path: path.iter().map(hex).collect() })
    }

    /// Check the proof against a tree head obtained elsewhere (published, anchored or signed),
    /// and return the record.
    ///
    /// # Errors
    /// [`ProofError`] if the heads differ, the path does not lead to the root or the line
    /// is not the record at `seq`.
    pub fn verify(&self, trusted: &TreeHead) -> Result<Record, ProofError> {
        if self.head != *trusted {
            return Err(ProofError::Mismatch);
        }
        let root = unhex(&trusted.root).ok_or(ProofError::Mismatch)?;
        let index = self.seq.checked_sub(1).ok_or(ProofError::OutOfRange)?;
        merkle::verify_inclusion(format!("{}\n", self.line).as_bytes(), index, trusted.size, &root, &unhex_all(&self.path)?)?;
        let record: Record = serde_json::from_str(&self.line).map_err(|_| ProofError::Mismatch)?;
        if record.seq != self.seq || line(&record) != self.line {
            return Err(ProofError::Mismatch);
        }
        Ok(record)
    }
}

/// Proof that a later tree head only appended to an earlier one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Consistency {
    /// The earlier head.
    pub old: TreeHead,
    /// The later head.
    pub new: TreeHead,
    /// The consistency path, hex.
    pub path: Vec<String>,
}

impl Consistency {
    /// Prove the whole log extends its first `old` records.
    ///
    /// # Errors
    /// [`ProofError::OutOfRange`] past the last record.
    pub fn of(log: &Log, old: u64) -> Result<Consistency, ProofError> {
        let tree = tree(log);
        let path = tree.consistency_proof(old, tree.size())?;
        Ok(Consistency { old: head_at(log, old)?, new: head(log), path: path.iter().map(hex).collect() })
    }

    /// Check the proof given both heads from elsewhere.
    ///
    /// # Errors
    /// [`ProofError`] if a head differs or the later one does not extend the earlier.
    pub fn verify(&self, old: &TreeHead, new: &TreeHead) -> Result<(), ProofError> {
        if self.old != *old || self.new != *new {
            return Err(ProofError::Mismatch);
        }
        let (o, n) = (unhex(&old.root).ok_or(ProofError::Mismatch)?, unhex(&new.root).ok_or(ProofError::Mismatch)?);
        merkle::verify_consistency(old.size, new.size, &o, &n, &unhex_all(&self.path)?)
    }
}
