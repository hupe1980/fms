//! Every open item of the maintainers' roadmap owns one specification folder, and finished folders
//! are archived. These notes are not in git; where they are absent, there is nothing to check.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use std::{collections::BTreeSet, fs, path::Path};

fn root() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

/// The folder names under `dir`, none when it is absent.
fn folders(dir: &str) -> BTreeSet<String> {
    let Ok(entries) = fs::read_dir(root().join(dir)) else { return BTreeSet::new() };
    entries
        .map(Result::unwrap)
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().into_string().unwrap())
        .filter(|n| n.starts_with(|c: char| c.is_ascii_digit()))
        .collect()
}

#[test]
fn every_open_item_owns_one_folder() {
    let Ok(roadmap) = fs::read_to_string(root().join("concepts/ROADMAP.md")) else { return };
    let mut named = BTreeSet::new();
    for item in roadmap.split("\n### ").skip(1) {
        let title = item.lines().next().unwrap();
        let line = item.lines().find_map(|l| l.strip_prefix("**Specified as:** ")).unwrap_or_else(|| panic!("no folder: {title}"));
        let folder = line.trim_matches('`').to_owned();
        assert!(named.insert(folder), "two items name one folder: {title}");
    }
    assert_eq!(named, folders("specs"), "open items and open folders differ");
}

#[test]
fn a_finished_specification_is_archived_with_its_status() {
    for name in folders("specs") {
        let tasks = fs::read_to_string(root().join("specs").join(&name).join("tasks.md")).unwrap_or_default();
        assert!(!tasks.contains("- [x]") || tasks.contains("- [ ]"), "{name} has no open task: move it to specs/archive");
    }
    for name in folders("specs/archive") {
        let spec = fs::read_to_string(root().join("specs/archive").join(&name).join("spec.md")).unwrap();
        assert!(spec.lines().take(8).any(|l| l.starts_with("> **Status")), "{name} is archived without a status");
    }
}
