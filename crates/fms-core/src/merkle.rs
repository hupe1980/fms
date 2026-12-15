//! An RFC 9162 Merkle tree: tree heads, inclusion and consistency proofs.
//!
//! The same tree as Certificate Transparency ([RFC 9162 § 2.1](https://www.rfc-editor.org/rfc/rfc9162#section-2.1)).
//! A leaf is the SHA-256 of `0x00 ‖ bytes`, an inner node the SHA-256 of `0x01 ‖ left ‖ right`.
//! An inclusion proof shows one leaf is in a tree of a given size and root without the other
//! leaves. A consistency proof shows a larger tree only appended to a smaller one. Both cost
//! O(log n) hashes and verify with nothing but the trusted root.

use sha2::{Digest, Sha256};
use std::fmt;

/// A SHA-256 hash.
pub type Hash = [u8; 32];

/// The hash of a leaf's bytes.
#[must_use]
pub fn leaf_hash(bytes: &[u8]) -> Hash {
    Sha256::new().chain_update([0]).chain_update(bytes).finalize().into()
}

fn node(left: &Hash, right: &Hash) -> Hash {
    Sha256::new().chain_update([1]).chain_update(left).chain_update(right).finalize().into()
}

/// The largest power of two below `n` (n > 1).
fn split(n: usize) -> usize {
    1 << (usize::BITS - 1 - (n - 1).leading_zeros())
}

/// Why a proof was not given or did not verify.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProofError {
    /// A leaf or size outside the tree.
    OutOfRange,
    /// The proof does not lead to the trusted root.
    Mismatch,
}

impl fmt::Display for ProofError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ProofError::OutOfRange => "the position or size is outside the tree",
            ProofError::Mismatch => "the proof does not lead to the trusted root",
        })
    }
}

impl std::error::Error for ProofError {}

/// The leaf hashes of a log, in order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tree {
    leaves: Vec<Hash>,
}

impl Tree {
    /// Append one leaf's bytes.
    pub fn push(&mut self, bytes: &[u8]) {
        self.leaves.push(leaf_hash(bytes));
    }

    /// The number of leaves.
    #[must_use]
    pub fn size(&self) -> u64 {
        self.leaves.len() as u64
    }

    fn prefix(&self, size: u64) -> Result<&[Hash], ProofError> {
        usize::try_from(size).ok().and_then(|n| self.leaves.get(..n)).ok_or(ProofError::OutOfRange)
    }

    /// The root of the first `size` leaves (`SHA-256("")` for none).
    ///
    /// # Errors
    /// [`ProofError::OutOfRange`] past the last leaf.
    pub fn root(&self, size: u64) -> Result<Hash, ProofError> {
        Ok(mth(self.prefix(size)?))
    }

    /// The audit path of leaf `index` (from 0) in the tree of the first `size` leaves.
    ///
    /// # Errors
    /// [`ProofError::OutOfRange`] unless `index < size <= self.size()`.
    pub fn inclusion_proof(&self, index: u64, size: u64) -> Result<Vec<Hash>, ProofError> {
        let leaves = self.prefix(size)?;
        let m = usize::try_from(index).ok().filter(|m| *m < leaves.len()).ok_or(ProofError::OutOfRange)?;
        Ok(path(m, leaves))
    }

    /// The proof that the tree of `new` leaves extends the tree of `old` leaves.
    ///
    /// # Errors
    /// [`ProofError::OutOfRange`] unless `old <= new <= self.size()`.
    pub fn consistency_proof(&self, old: u64, new: u64) -> Result<Vec<Hash>, ProofError> {
        let leaves = self.prefix(new)?;
        let m = usize::try_from(old).ok().filter(|m| *m <= leaves.len()).ok_or(ProofError::OutOfRange)?;
        Ok(if m == 0 || m == leaves.len() { Vec::new() } else { subproof(m, leaves, true) })
    }
}

fn mth(leaves: &[Hash]) -> Hash {
    match leaves {
        [] => Sha256::digest([]).into(),
        [one] => *one,
        _ => {
            let (left, right) = leaves.split_at(split(leaves.len()));
            node(&mth(left), &mth(right))
        }
    }
}

fn path(m: usize, leaves: &[Hash]) -> Vec<Hash> {
    if leaves.len() <= 1 {
        return Vec::new();
    }
    let k = split(leaves.len());
    let (left, right) = leaves.split_at(k);
    let (mut proof, sibling) = if m < k { (path(m, left), mth(right)) } else { (path(m - k, right), mth(left)) };
    proof.push(sibling);
    proof
}

fn subproof(m: usize, leaves: &[Hash], complete: bool) -> Vec<Hash> {
    if m == leaves.len() {
        return if complete { Vec::new() } else { vec![mth(leaves)] };
    }
    let k = split(leaves.len());
    let (left, right) = leaves.split_at(k);
    let (mut proof, sibling) = if m <= k { (subproof(m, left, complete), mth(right)) } else { (subproof(m - k, right, false), mth(left)) };
    proof.push(sibling);
    proof
}

/// Check that `bytes` is leaf `index` (from 0) of the tree with `size` leaves and `root`
/// (RFC 9162 § 2.1.3.2).
///
/// # Errors
/// [`ProofError::OutOfRange`] for `index >= size`, [`ProofError::Mismatch`] otherwise.
pub fn verify_inclusion(bytes: &[u8], index: u64, size: u64, root: &Hash, proof: &[Hash]) -> Result<(), ProofError> {
    if index >= size {
        return Err(ProofError::OutOfRange);
    }
    let (mut fnode, mut snode, mut r) = (index, size - 1, leaf_hash(bytes));
    for p in proof {
        if snode == 0 {
            return Err(ProofError::Mismatch);
        }
        if fnode & 1 == 1 || fnode == snode {
            r = node(p, &r);
            while fnode & 1 == 0 && fnode != 0 {
                fnode >>= 1;
                snode >>= 1;
            }
        } else {
            r = node(&r, p);
        }
        fnode >>= 1;
        snode >>= 1;
    }
    if snode == 0 && r == *root { Ok(()) } else { Err(ProofError::Mismatch) }
}

/// Check that the tree (`new`, `new_root`) only appended to the tree (`old`, `old_root`)
/// (RFC 9162 § 2.1.4.2).
///
/// # Errors
/// [`ProofError::OutOfRange`] for `old > new`, [`ProofError::Mismatch`] otherwise.
pub fn verify_consistency(old: u64, new: u64, old_root: &Hash, new_root: &Hash, proof: &[Hash]) -> Result<(), ProofError> {
    if old > new {
        return Err(ProofError::OutOfRange);
    }
    if old == new {
        return if proof.is_empty() && old_root == new_root { Ok(()) } else { Err(ProofError::Mismatch) };
    }
    if old == 0 {
        // Every tree extends the empty one.
        return if proof.is_empty() { Ok(()) } else { Err(ProofError::Mismatch) };
    }
    let mut path: Vec<Hash> = Vec::with_capacity(proof.len() + 1);
    if old.is_power_of_two() {
        path.push(*old_root);
    }
    path.extend_from_slice(proof);
    let Some((first, rest)) = path.split_first() else { return Err(ProofError::Mismatch) };
    let (mut fnode, mut snode) = (old - 1, new - 1);
    while fnode & 1 == 1 {
        fnode >>= 1;
        snode >>= 1;
    }
    let (mut fr, mut sr) = (*first, *first);
    for c in rest {
        if snode == 0 {
            return Err(ProofError::Mismatch);
        }
        if fnode & 1 == 1 || fnode == snode {
            fr = node(c, &fr);
            sr = node(c, &sr);
            while fnode & 1 == 0 && fnode != 0 {
                fnode >>= 1;
                snode >>= 1;
            }
        } else {
            sr = node(&sr, c);
        }
        fnode >>= 1;
        snode >>= 1;
    }
    if fr == *old_root && sr == *new_root && snode == 0 { Ok(()) } else { Err(ProofError::Mismatch) }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;

    fn tree(n: u64) -> Tree {
        let mut t = Tree::default();
        for i in 0..n {
            t.push(format!("record {i}\n").as_bytes());
        }
        t
    }

    #[test]
    fn the_empty_tree_and_a_single_leaf_have_rfc_roots() {
        let t = tree(1);
        assert_eq!(t.root(0).unwrap(), <Hash>::from(Sha256::digest([])));
        assert_eq!(t.root(1).unwrap(), leaf_hash(b"record 0\n"));
        assert_eq!(t.root(2), Err(ProofError::OutOfRange));
    }

    #[test]
    fn every_leaf_of_every_size_proves_and_no_other_does() {
        let t = tree(33);
        for size in 1..=33 {
            let root = t.root(size).unwrap();
            for index in 0..size {
                let proof = t.inclusion_proof(index, size).unwrap();
                let bytes = format!("record {index}\n");
                verify_inclusion(bytes.as_bytes(), index, size, &root, &proof).unwrap();
                assert!(verify_inclusion(b"forged\n", index, size, &root, &proof).is_err());
                if size > 1 {
                    let wrong = (index + 1) % size;
                    assert!(verify_inclusion(bytes.as_bytes(), wrong, size, &root, &proof).is_err(), "{index} as {wrong} of {size}");
                }
            }
        }
    }

    #[test]
    fn every_pair_of_sizes_is_consistent_only_forwards() {
        let t = tree(33);
        let mut other = tree(33);
        other.leaves[4] = leaf_hash(b"rewritten\n");
        for new in 0..=33 {
            for old in 0..=new {
                let proof = t.consistency_proof(old, new).unwrap();
                let (o, n) = (t.root(old).unwrap(), t.root(new).unwrap());
                verify_consistency(old, new, &o, &n, &proof).unwrap();
                if old > 4 && old < new {
                    // A tree that rewrote an early leaf is not an extension of it.
                    let forged = other.root(new).unwrap();
                    assert!(verify_consistency(old, new, &o, &forged, &proof).is_err(), "{old} → {new}");
                }
            }
        }
        assert_eq!(t.consistency_proof(5, 34), Err(ProofError::OutOfRange));
    }
}
