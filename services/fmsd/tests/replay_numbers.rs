//! The same wire fixtures run in the default build and with the lab's unified JSON features.
use fms_adapters::feeder_export::{Event, Row};
use fms_core::evidence::{Log, Record};

#[test]
fn recording_keeps_its_original_evidence_head() -> Result<(), Box<dyn std::error::Error>> {
    let text = include_str!("../fixtures/partial-delivery.jsonl");
    let log = Log::from_jsonl(text)?;
    assert_eq!(log.records().len(), 25);
    assert_eq!(log.head(), "fafbe9ba47cdd195eb05d0773087a1839310cb540a0969f08316988fb8b90ba1");
    let first = text.lines().next().ok_or("empty fixture")?;
    let record: Record = serde_json::from_str(first)?;
    assert_eq!(serde_json::from_str::<Record>(&first.replace("7.56", "756e-2"))?, record);
    assert!(Log::from_jsonl(&text.replacen("7.56", "7.55", 1)).is_err());
    Ok(())
}

#[test]
fn replay_preserves_numeric_types_and_rejects_malformed_fields() -> Result<(), Box<dyn std::error::Error>> {
    let input = r#"{"id":"r","feeder":"F","arrived_at":"2026-11-25T00:00:00Z","event":{"kind":"measurement","source":"rtu","at":"2026-11-25T00:00:00Z","reading":{"kind":"asset","asset":"T","total":7.5600}}}"#;
    let row: Row = serde_json::from_str(input)?;
    let Event::Measurement { reading: fms_core::state::Reading::Asset { total, .. }, .. } = row.event else { return Err("expected asset measurement".into()) };
    assert_eq!(total.0, 7.56);
    for invalid in [r#""7.56""#, r#"{"$serde_json::private::Number":"7.56"}"#, "7.56,\"total\":7.56", "1e400"] {
        assert!(serde_json::from_str::<Row>(&input.replace("7.5600", invalid)).is_err());
    }
    let text = include_str!("../fixtures/partial-delivery.jsonl").lines().next().ok_or("empty fixture")?;
    let record: Record = serde_json::from_str(&text.replace("\"first_limit\":1", "\"first_limit\":18446744073709551615"))?;
    assert!(serde_json::to_string(&record)?.contains("\"first_limit\":18446744073709551615"));
    Ok(())
}
