use super::*;
use std::fs;

fn transformer(session: &Session) -> Result<&Point> {
    session.view.points.iter().find(|point| point.target == "T1").ok_or_else(|| "expected transformer T1".into())
}

fn commissioned_shadow(dir: &std::path::Path, at: Timestamp) -> Result<(Session, PathBuf)> {
    let path = dir.join("model.json");
    let capture = dir.join("capture.json");
    let mut model: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(fms_adapters::feeder_export::MIXED_FEEDER)?;
    model.remove("rows");
    fs::write(&path, serde_json::to_vec(&model)?)?;
    let map: PointMap = serde_json::from_slice(include_bytes!("../../fixtures/iec104-map.json"))?;
    let (engine, model) = intake::monitor_model(&path, &map)?;
    Ok((Session::new(engine, &map, Capture::new(capture.clone(), &model)?, at), capture))
}

#[tokio::test]
async fn invalidation_and_duplicate_order_survive_capture_replay() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let at: Timestamp = "2026-11-24T10:00:00Z".parse()?;
    let moment = |seconds| at + jiff::SignedDuration::from_secs(seconds);
    let (mut session, capture) = commissioned_shadow(dir.path(), at)?;
    let mut sample = Observation {
        ca: 1,
        ioa: 100,
        at: Some(at),
        arrived_at: moment(1),
        value: Some(25.0),
        quality: "good".into(),
        target: Some(Target::Asset("T1".into())),
        admitted: true,
    };
    session.sample(sample.clone(), moment(2)).await?;
    // A queue delay must not change the displayed wire receipt. A repeated frame cannot renew it.
    sample.arrived_at = moment(3);
    session.sample(sample.clone(), moment(3)).await?;
    assert_eq!(transformer(&session)?.arrived_at, Some(moment(1)));
    assert_eq!(session.capture.rows, 1);

    sample.value = Some(30.0);
    session.sample(sample.clone(), moment(4)).await?;
    assert_eq!(transformer(&session)?.quality, "conflicting-timestamp");
    assert!(transformer(&session)?.value.is_none());
    assert!(transformer(&session)?.admitted.is_none());
    assert_eq!(session.capture.rows, 2);
    sample.at = Some(moment(-1));
    session.sample(sample.clone(), moment(5)).await?;
    assert!(transformer(&session)?.admitted.is_none());
    sample.at = Some(moment(2));
    session.sample(sample.clone(), moment(6)).await?;
    assert_eq!(transformer(&session)?.freshness, "fresh");

    sample.at = Some(moment(7));
    sample.arrived_at = moment(8);
    sample.quality = "bad-quality".into();
    sample.admitted = false;
    session.sample(sample.clone(), moment(8)).await?;
    session.tick(moment(9)).await?;
    assert_eq!(transformer(&session)?.freshness, "rejected");
    let recorded: serde_json::Value = serde_json::from_slice(&fs::read(&capture)?)?;
    assert_eq!(recorded.get("rows").and_then(serde_json::Value::as_array).map(Vec::len), Some(5));
    assert_eq!(intake::replay(&capture, None)?.log.head(), session.view.head);
    assert!(session.sample(sample, moment(7)).await.is_err());
    Ok(())
}

#[tokio::test]
async fn proposal_freezes_exact_meter_readings_and_points_to_the_original_replay_record() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let at: Timestamp = "2026-11-24T10:00:00Z".parse()?;
    let moment = |seconds| at + jiff::SignedDuration::from_secs(seconds);
    let (mut session, capture) = commissioned_shadow(dir.path(), at)?;
    let asset = Observation {
        ca: 1,
        ioa: 100,
        at: Some(at),
        arrived_at: moment(1),
        value: Some(25.0),
        quality: "good".into(),
        target: Some(Target::Asset("T1".into())),
        admitted: true,
    };
    session.sample(asset.clone(), moment(2)).await?;
    session.sample(Observation { ioa: 101, target: Some(Target::Connection("H1".into())), ..asset.clone() }, moment(2)).await?;
    session.tick(moment(3)).await?;
    let proposal = session.view.proposals.front().ok_or("expected overload")?;
    let [station, meter] = proposal.inputs.as_slice() else { return Err("expected two source readings".into()) };
    assert_eq!((&*station.target, station.kind, station.ioa), ("T1", trends::Kind::Asset, Some(100)));
    assert_eq!((&*meter.target, meter.kind, meter.ioa), ("H1", trends::Kind::Connection, Some(101)));
    for input in &proposal.inputs {
        assert_eq!(input.source, "rtu-north");
        assert_eq!(input.measured_at, at);
        assert_eq!(input.arrived_at, Some(moment(1)));
        assert_eq!(input.value, Some(25.0));
    }
    let frozen = serde_json::to_value(proposal)?;
    session.sample(Observation { at: Some(moment(4)), arrived_at: moment(5), value: Some(8.0), ..asset }, moment(5)).await?;
    session.tick(moment(6)).await?;
    assert_ne!(transformer(&session)?.value, Some(25.0));
    let original = session.view.proposals.front().ok_or("missing overload")?;
    assert_eq!(serde_json::to_value(original)?, frozen);

    let run = intake::replay(&capture, None)?;
    let record = run.log.records().iter().find(|r| r.seq == original.evidence_seq).ok_or("missing replay locator")?;
    let Output::Command(command) = &record.event else { return Err("locator must address a command".into()) };
    assert_eq!(original.at, command.decided_at);
    assert_eq!(original.valid_until, command.valid_until);
    assert_eq!(original.cause, command.reason.cause);
    assert_eq!(original.floor_kw, command.floor);
    assert_eq!(original.limit_kw, command.limit);
    assert_eq!(original.constraint.kind, command.reason.kind);
    assert_eq!(original.constraint.estimate, command.reason.estimate.mean);
    assert_eq!(original.constraint.threshold, command.reason.limit);
    assert_eq!(original.constraint.quality, command.reason.estimate.quality);
    assert_eq!(original.constraint.unit, "kW");
    assert_eq!(original.input_count, command.reason.inputs.len());
    assert_eq!(run.log.head(), session.view.head);
    Ok(())
}

#[test]
fn bounded_input_preview_prioritizes_electrical_identities_and_never_substitutes_a_sample() -> Result<()> {
    let mut command = recorded_command()?;
    let at = command.decided_at;
    let premises = command.assignment.as_ref().ok_or("missing premises")?.premises.clone();
    let make_ref = |target| InputRef { source: "rtu".into(), at, target };
    command.reason.inputs = (0..14).map(|i| make_ref(ReadingTarget::Asset(format!("L{i}")))).collect();
    command.reason.inputs.push(make_ref(ReadingTarget::Connection(premises.clone())));
    let asset_ref = make_ref(ReadingTarget::Asset(command.reason.asset.clone()));
    command.reason.inputs.push(asset_ref.clone());
    let reading = Point {
        ca: 1,
        ioa: 100,
        kind: trends::Kind::Asset,
        target: command.reason.asset.clone(),
        measured_at: Some(at),
        arrived_at: Some(at),
        value: Some(25.0),
        unit: "kW",
        quality: "good".into(),
        freshness: "fresh",
        watermark: Some(at),
        admitted: Some(asset_ref.clone()),
    };
    // The live card has a value at the same target, but the original reference differs by
    // source, timestamp, or target namespace. Only the command reference may be shown.
    for other in [
        InputRef { source: "other".into(), ..asset_ref.clone() },
        InputRef { at: at + jiff::SignedDuration::from_secs(1), ..asset_ref.clone() },
        make_ref(ReadingTarget::Connection(command.reason.asset.as_str().into())),
    ] {
        let point = Point { admitted: Some(other), ..reading.clone() };
        let proposal = Proposal::from_command(command.clone(), 1, &[point]);
        assert_eq!(proposal.input_count, 16);
        assert_eq!(proposal.inputs.len(), PROPOSAL_INPUTS);
        let [asset, connection, first_other, ..] = proposal.inputs.as_slice() else { return Err("expected prioritized inputs".into()) };
        assert_eq!((&*asset.target, asset.kind), (&*command.reason.asset, trends::Kind::Asset));
        assert_eq!((&*connection.target, connection.kind), (premises.0.as_str(), trends::Kind::Connection));
        assert_eq!(first_other.target, "L0");
        assert_eq!((asset.measured_at, asset.source.as_str()), (at, "rtu"));
        assert_eq!((asset.value, asset.arrived_at, asset.ca, asset.ioa), (None, None, None, None));
    }
    command.reason.kind = CongestionKind::Voltage;
    command.reason.voltage_node = Some("far-bus".into());
    let proposal = Proposal::from_command(command, 2, &[]);
    assert_eq!(proposal.constraint.unit, "p.u.");
    assert_eq!(proposal.constraint.voltage_node, Some("far-bus".into()));
    assert_eq!(proposal.inputs.first().map(|p| p.target.as_str()), Some(premises.0.as_str()));
    Ok(())
}

fn recorded_command() -> Result<Command> {
    let log = fms_core::evidence::Log::from_jsonl(include_str!("../../fixtures/partial-delivery.jsonl"))?;
    log.records()
        .iter()
        .find_map(|r| match &r.event {
            Output::Command(c) => Some(c.clone()),
            _ => None,
        })
        .ok_or_else(|| "missing commissioned command".into())
}

#[test]
fn retained_history_keeps_twenty_originals_and_excludes_redelivery() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut command = recorded_command()?;
    let (mut session, _) = commissioned_shadow(dir.path(), command.decided_at)?;
    // A clock-driven or operator-supplied command can have no measurement references.
    command.reason.inputs.clear();
    for seq in 1..=22 {
        command.msg = fms_core::command::MessageId(seq);
        session.view.record_proposal(command.clone(), seq);
    }
    command.attempt = 2;
    session.view.record_proposal(command, 23);
    assert_eq!(session.view.proposal_count, 22);
    assert_eq!(session.view.proposals.len(), HISTORY);
    assert_eq!(session.view.proposals.iter().map(|p| p.evidence_seq).collect::<Vec<_>>(), (3..=22).collect::<Vec<_>>());
    assert!(session.view.proposals.iter().all(|p| p.input_count == 0 && p.inputs.is_empty()));
    Ok(())
}

#[tokio::test]
async fn a_busbar_reading_is_shown_in_volts_and_its_alarm_stays_open_until_it_clears() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let at: Timestamp = "2026-11-24T10:00:00Z".parse()?;
    let moment = |seconds| at + jiff::SignedDuration::from_secs(seconds);
    let path = dir.path().join("model.json");
    let capture = dir.path().join("capture.json");
    let mut model: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(fms_adapters::feeder_export::MIXED_FEEDER)?;
    model.remove("rows");
    fs::write(&path, serde_json::to_vec(&model)?)?;
    let mut map: serde_json::Value = serde_json::from_slice(include_bytes!("../../fixtures/iec104-map.json"))?;
    map.get_mut("points").and_then(|p| p.as_array_mut()).ok_or("points")?.push(serde_json::json!({"ca":1,"ioa":110,"target":{"busbar":"L2"},"unit":"V"}));
    let map: PointMap = serde_json::from_value(map)?;
    map.validate()?;
    let (engine, model) = intake::monitor_model(&path, &map)?;
    let mut session = Session::new(engine, &map, Capture::new(capture.clone(), &model)?, at);
    let read = |volts, seconds| Observation {
        ca: 1,
        ioa: 110,
        at: Some(moment(seconds)),
        arrived_at: moment(seconds),
        value: Some(volts),
        quality: "good".into(),
        target: Some(Target::Busbar(fms_core::phases::Phase::L2)),
        admitted: true,
    };
    let titles = |s: &Session| s.view.alarms.iter().map(|a| (a.title, a.outcome)).collect::<Vec<_>>();
    session.sample(read(198.0, 1), moment(1)).await?;
    session.tick(moment(2)).await?;
    assert!(titles(&session).contains(&("Voltage below the band", "Out of band")), "{:?}", titles(&session));
    let opened = session.view.alarms.iter().map(|a| a.since).max();
    let point = session.view.points.iter().find(|p| p.target == "L2").ok_or("no busbar point")?;
    assert_eq!((point.kind, point.unit, point.value), (trends::Kind::Busbar, "V", Some(198.0)));
    session.tick(moment(3)).await?;
    assert_eq!(opened, session.view.alarms.iter().map(|a| a.since).max(), "reported once, still open");
    session.sample(read(231.0, 4), moment(4)).await?;
    session.tick(moment(5)).await?;
    assert!(!titles(&session).contains(&("Voltage below the band", "Out of band")));
    assert!(session.view.proposals.is_empty(), "a busbar reading limits nobody");
    // The capture replays to the same evidence, with the voltage as an incident of its own.
    let run = intake::replay(&capture, None)?;
    assert_eq!(run.log.head(), session.view.head);
    let review = review::Review::from_run(run);
    let band = review.incidents.iter().find(|i| i.title == "Voltage below the band").ok_or("no incident")?;
    assert!(band.subject.ends_with("L2") && band.closed.is_some() && band.outcome == "Cleared", "{}", band.subject);
    Ok(())
}
