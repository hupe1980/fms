//! The published tree stands on its own.
//!
//! Nothing published (`src/`, `tests/`, `examples/`, the fuzz targets, the site, the README, the
//! changelog, `Cargo.toml`) cites `concepts/`, `specs/` or `.specify/`, which no reader of the
//! crate can open; and no published crate knows the stack's contracts.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use std::fs;
use std::path::{Path, PathBuf};

/// The published tree stands on its own. A path into the internal notes, the specifications or
/// the Spec Kit machinery renders as a reference and leads nowhere for every reader who is not
/// a maintainer.
#[test]
fn nothing_published_cites_the_internal_tree() {
    fn walk(path: &Path, out: &mut Vec<PathBuf>) {
        if path.is_dir() {
            for entry in fs::read_dir(path).expect("read dir").flatten() {
                walk(&entry.path(), out);
            }
        } else if path.is_file() && path.extension().is_some_and(|e| e == "rs" || e == "md" || e == "toml") {
            out.push(path.to_path_buf());
        }
    }

    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    let mut files = Vec::new();
    for published in ["crates", "services", "examples", "tests", "fuzz/fuzz_targets", "site/content", "README.md", "CHANGELOG.md", "Cargo.toml"] {
        walk(&root.join(published), &mut files);
    }
    // This file is the guard, and has to name what it guards.
    files.retain(|f| !f.ends_with("tests/published.rs"));

    let mut leaks = Vec::new();
    for file in &files {
        let text = fs::read_to_string(file).expect("read published file");
        for (n, line) in text.lines().enumerate() {
            let bytes = line.as_bytes();
            let cites_path = ["concepts/", "specs/", ".specify/"].iter().any(|internal| {
                line.match_indices(internal).any(|(at, _)| {
                    // `specs/` as a path, not the tail of `.specify/`'s `specify/` or `foo-specs/`.
                    !line[..at].chars().next_back().is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                })
            });
            // A decision or risk id (`D12`, `R2`) points into the same notes, just without a path.
            let cites_id = line.match_indices(['D', 'R']).any(|(at, _)| {
                let before = at.checked_sub(1).and_then(|i| bytes.get(i)).copied();
                let digits = bytes[at + 1..].iter().take_while(|b| b.is_ascii_digit()).count();
                let after = bytes.get(at + 1 + digits).copied();
                (1..=2).contains(&digits)
                    && !before.is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_')
                    && !after.is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.')
            });
            // Spec Kit requirement ids (`SR-004`, `FR-012`, `SC-003`) point into the same specs.
            let cites_spec_id = ["SR-", "FR-", "SC-"].iter().any(|prefix| {
                line.match_indices(prefix).any(|(at, _)| {
                    let digits = bytes[at + 3..].iter().take_while(|b| b.is_ascii_digit()).count();
                    digits == 3 && !at.checked_sub(1).and_then(|i| bytes.get(i)).is_some_and(u8::is_ascii_alphanumeric)
                })
            });
            // So does a feature by its number (`spec 012`).
            let cites_feature = line.match_indices("spec ").any(|(at, _)| bytes[at + 5..].iter().take_while(|b| b.is_ascii_digit()).count() == 3);
            if cites_path || cites_id || cites_spec_id || cites_feature {
                let file = file.strip_prefix(root).unwrap_or(file).display();
                leaks.push(format!("{file}:{}", n + 1));
            }
        }
    }
    assert!(leaks.is_empty(), "published files cite a path their reader does not have: {leaks:?}");
}

/// The published crates (`fms`, `fms-adapters`) know no Open Utility Stack contract: no URN,
/// no profile name such as `flex-order@1`. Those live in fmsd (`src/profiles/`), the only
/// place that speaks the stack.
#[test]
fn published_crates_know_no_stack_contract() {
    fn walk(path: &Path, out: &mut Vec<PathBuf>) {
        if path.is_dir() {
            for entry in fs::read_dir(path).expect("read dir").flatten() {
                walk(&entry.path(), out);
            }
        } else if path.is_file() {
            out.push(path.to_path_buf());
        }
    }
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    let mut files = Vec::new();
    for published in ["crates/fms-core", "crates/fms", "crates/fms-adapters", "crates/fms-events", "crates/fms-service"] {
        for shipped in ["src", "examples", "schemas", "fixtures", "README.md", "Cargo.toml"] {
            walk(&root.join(published).join(shipped), &mut files);
        }
    }
    let profile = |text: &str| {
        text.match_indices("@1").any(|(i, _)| {
            let name: String = text[..i].chars().rev().take_while(|c| c.is_ascii_lowercase() || *c == '-').collect();
            let name: String = name.chars().rev().collect();
            ["flex-", "erasure", "appointment", "bill", "order", "collection-terms"].iter().any(|p| name.starts_with(p))
        })
    };
    let leaks: Vec<_> = files
        .iter()
        .filter_map(|f| fs::read_to_string(f).ok().map(|t| (f, t)))
        .filter(|(_, t)| t.contains("urn:open-utility-stack") || t.contains("Open Utility Stack") || profile(t))
        .map(|(f, _)| f.strip_prefix(root).unwrap_or(f).display().to_string())
        .collect();
    assert!(leaks.is_empty(), "published files speak the stack's contracts: {leaks:?}");
}
