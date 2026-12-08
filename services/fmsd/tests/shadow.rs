//! Verify the shadow command through its process boundary.

use fms_core::engine::{Alarm, Output};
use fms_core::evidence::{Log, Record};
use std::fs;
use std::process::Command;

#[test]
fn shadow_verifies_the_whole_log_before_printing_dispatches() -> Result<(), Box<dyn std::error::Error>> {
    let at = "2026-01-15T00:00:00Z".parse()?;
    let release = serde_json::from_str(r#"{"type":"release","msg":7,"connection":"H1","asset":"T1","projected":{"mean":10,"sd":1,"quality":"measured"}}"#)?;
    let mut log = Log::new();
    log.append(at, Output::Alarm(Alarm::DataRestored));
    log.append(at, release);

    let path = std::env::temp_dir().join(format!("fmsd-shadow-{}.jsonl", std::process::id()));
    let run = || Command::new(env!("CARGO_BIN_EXE_fmsd")).arg("shadow").arg(&path).output();
    fs::File::create_new(&path)?;
    let text = log.to_jsonl();
    fs::write(&path, &text)?;
    let valid = run()?;
    fs::write(&path, format!("{text}\ninvalid\n"))?;
    let broken = run()?;
    fs::remove_file(path)?;

    assert!(valid.status.success());
    let record: Record = serde_json::from_slice(&valid.stdout)?;
    assert_eq!(Some(&record), log.records().last());
    assert!(!broken.status.success());
    assert!(broken.stdout.is_empty());
    assert!(String::from_utf8(broken.stderr)?.contains("not a record"));
    Ok(())
}
