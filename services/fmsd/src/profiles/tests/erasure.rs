//! `erasure@1`: FMS reads the umbrella's example, confirms only what is true, and what it writes
//! passes the umbrella's checker when that checkout is present.

use crate::profiles::erasure::{self, Action, Answer, Confirmation, Erasure, Holding, Outcome};
use jiff::civil::date;
use serde_json::{Value, json};
use std::{error::Error, path::PathBuf, process::Command};

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

const EXAMPLE: &str = include_str!("../../../fixtures/profiles/erasure/erasure@1.example.json");
const EVENT: &str = "0193a1b2-7c3d-7e4f-8a9b-0c1d2e3f4a5b";
const CONNECTION: &str = "VK-1000123";

fn example() -> Result<Erasure> {
    Ok(erasure::read(serde_json::from_str(EXAMPLE)?)?)
}

fn answer(holds: &[Holding], at: &str) -> Result<Answer> {
    Ok(erasure::answer(&example()?, EVENT, holds, "fms", at.parse()?)?)
}

fn confirm(holds: &[Holding], at: &str) -> Result<Confirmation> {
    match answer(holds, at)? {
        Answer::Confirm(c) => Ok(c),
        Answer::Act { actions, .. } => Err(format!("no final confirmation: {actions:?}").into()),
    }
}

fn evidence(ended: &str) -> Result<Holding> {
    Ok(Holding::Evidence { log: "evidence.jsonl".into(), connection: CONNECTION.into(), ended: ended.parse()? })
}

/// Replaces the value at a JSON pointer.
fn set(value: &mut Value, pointer: &str, to: Value) -> Result {
    *value.pointer_mut(pointer).ok_or_else(|| format!("no {pointer}"))? = to;
    Ok(())
}

#[test]
fn the_umbrella_example_is_read_with_every_reference() -> Result {
    let e = example()?;
    let ids: Vec<_> = e.references().map(|x| x.id.as_str()).collect();
    assert_eq!(ids, ["4f1a2b3c-5d6e-4f70-8a91-b2c3d4e5f607", CONNECTION, "mako:vertrag/V-77"]);
    assert_eq!(serde_json::to_value(&e)?, serde_json::from_str::<Value>(EXAMPLE)?, "nothing is lost on the way in");
    Ok(())
}

#[test]
fn a_document_the_profile_does_not_allow_is_refused() -> Result {
    let data: Value = serde_json::from_str(EXAMPLE)?;
    let refused = |v: Value| erasure::read(v).err().map(|e| e.field);
    let mut extra = data.clone();
    extra.as_object_mut().ok_or("a document")?.insert("name".into(), json!("Erika Mustermann"));
    let read = erasure::read(extra).map_err(|e| e.to_string())?;
    assert!(!serde_json::to_string(&read)?.contains("Erika"), "open for reading, and a name the profile does not know is never kept");
    let mut blank = data.clone();
    set(&mut blank, "/subject/id", json!("  "))?;
    assert_eq!(refused(blank).as_deref(), Some("subject.id"));
    let mut scheme = data.clone();
    set(&mut scheme, "/also_known_as/1/scheme", json!("Mako"))?;
    assert_eq!(refused(scheme).as_deref(), Some("also_known_as[1].scheme"));
    let mut profile = data;
    set(&mut profile, "/profile", json!("erasure@2"))?;
    assert_eq!(refused(profile).as_deref(), Some("profile"));
    assert!(erasure::answer(&example()?, &"x".repeat(257), &[], "fms", "2026-11-29T09:31:12Z".parse()?).is_err());
    assert!(erasure::answer(&example()?, &"x".repeat(256), &[], "fms", "2026-11-29T09:31:12Z".parse()?).is_ok(), "CE-1 allows 256");
    let mut meter = serde_json::from_str::<Value>(EXAMPLE)?;
    set(&mut meter, "/also_known_as/0/kind", json!("metering-point"))?;
    assert_eq!(erasure::read(meter)?.also_known_as.first().map(|r| r.kind), Some(erasure::Kind::MeteringPoint));
    Ok(())
}

#[test]
fn nothing_held_is_none_held() -> Result {
    let c = confirm(&[], "2026-11-29T09:31:12Z")?;
    assert_eq!((c.outcome, &c.retained, c.erasure.as_str()), (Outcome::NoneHeld, &None, EVENT));
    assert_eq!(c.subject.id, "4f1a2b3c-5d6e-4f70-8a91-b2c3d4e5f607", "the confirmation names the erasure's subject, nothing FMS holds");
    Ok(())
}

#[test]
fn evidence_is_retained_two_berlin_years_after_the_last_reduction() -> Result {
    // The last one ended 23:30 UTC on 31 Dec 2024, which is already 1 Jan 2025 in Berlin.
    let holds = [evidence("2023-06-01T10:00:00Z")?, evidence("2024-12-31T23:30:00Z")?];
    let c = confirm(&holds, "2026-11-29T09:31:12Z")?;
    let [kept] = c.retained.as_deref().unwrap_or_default() else { return Err("one retained category".into()) };
    assert_eq!((c.outcome, kept.until), (Outcome::Retained, date(2027, 1, 1)));
    assert!(kept.basis.contains("BK6-22-300 Anlage 1 Ziffer 7.1 b and 7.3"), "{}", kept.basis);
    // The last day of the retention still keeps it; the next day the chained records only
    // name a connection FMS can no longer link to anyone.
    assert_eq!(confirm(&holds, "2027-01-01T22:59:59Z")?.outcome, Outcome::Retained);
    let after = confirm(&holds, "2027-01-01T23:00:00Z")?;
    assert_eq!((after.outcome, after.retained), (Outcome::Anonymised, None));
    Ok(())
}

fn export() -> Holding {
    Holding::Export { export: "feeder.json".into(), premises: "H1".into() }
}

fn pending(holds: &[Holding], at: &str) -> Result<Confirmation> {
    match answer(holds, at)? {
        Answer::Act { pending, .. } => Ok(pending),
        Answer::Confirm(c) => Err(format!("confirmed {:?} while a person must act", c.outcome).into()),
    }
}

#[test]
fn a_connection_in_an_export_is_pending_never_finally_confirmed() -> Result {
    let holds = [export(), evidence("2026-11-01T10:00:00Z")?];
    let Answer::Act { pending: first, actions } = answer(&holds, "2026-11-29T09:31:12Z")? else {
        return Err("confirmed while the export still holds the connection".into());
    };
    assert_eq!(actions, [Action::RemoveFromExport { export: "feeder.json".into(), premises: "H1".into() }]);
    assert_eq!((first.outcome, first.expected_by, &first.retained), (Outcome::Pending, Some(date(2026, 12, 29)), &None), "a month to act");
    assert_eq!((first.erasure.as_str(), first.subject.id.as_str()), (EVENT, "4f1a2b3c-5d6e-4f70-8a91-b2c3d4e5f607"));
    // The month is counted from the German date: 23:30 UTC on 31 Jan is 1 Feb in Berlin.
    assert_eq!(pending(&[export()], "2027-01-31T23:30:00Z")?.expected_by, Some(date(2027, 3, 1)));
    // Once the person has removed it, the final answer for the same erasure.
    let after = confirm(&holds[1..], "2026-12-03T08:00:00Z")?;
    assert_eq!((after.outcome, after.erasure.as_str(), after.expected_by), (Outcome::Retained, EVENT, None));
    Ok(())
}

/// Runs `uv run <umbrella>/contracts/check.py 'erasure@1#Confirmation'` on every outcome FMS
/// writes; without the umbrella checkout or `uv` the test says so and passes.
#[test]
fn confirmations_pass_the_umbrella_checker() -> Result {
    let umbrella =
        std::env::var_os("FMS_UMBRELLA").map_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../open-utility-stack"), PathBuf::from);
    let check = umbrella.join("contracts/check.py");
    if !check.exists() || Command::new("uv").arg("--version").output().is_err() {
        eprintln!("skipped: no umbrella checkout at {} or no uv", umbrella.display());
        return Ok(());
    }
    let dir = std::env::temp_dir().join(format!("fms-erasure-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let outcomes = [("none-held", vec![]), ("retained", vec![evidence("2026-01-10T10:00:00Z")?]), ("anonymised", vec![evidence("2023-01-10T10:00:00Z")?])];
    let at = "2026-11-29T09:31:12Z";
    let mut written = outcomes.into_iter().map(|(name, holds)| Ok((name, confirm(&holds, at)?))).collect::<Result<Vec<_>>>()?;
    written.push(("pending", pending(&[export()], at)?));
    for (name, confirmation) in written {
        let path = dir.join(format!("{name}.json"));
        std::fs::write(&path, serde_json::to_string_pretty(&confirmation)?)?;
        let out = Command::new("uv").args(["run", "--quiet"]).arg(&check).arg("erasure@1#Confirmation").arg(&path).output()?;
        assert!(out.status.success(), "{name}:\n{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}
