use super::*;
use std::fs;

fn transformer(session: &Session) -> Result<&Point> {
    session.view.points.iter().find(|point| point.target == "T1").ok_or_else(|| "expected transformer T1".into())
}

fn commissioned_shadow(dir: &std::path::Path, at: Timestamp) -> Result<(Session, PathBuf)> {
    let path = dir.join("model.json");
    let recording = dir.join("recording");
    let mut model: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(fms_adapters::feeder_export::MIXED_FEEDER)?;
    model.remove("rows");
    fs::write(&path, serde_json::to_vec(&model)?)?;
    let map: PointMap = serde_json::from_slice(include_bytes!("../../fixtures/iec104-map.json"))?;
    let (engine, model) = intake::monitor_model(&path, &map)?;
    let (open, _) = Recording::open(&recording, model)?;
    Ok((Session::new(engine, &map, open, at), recording))
}

#[tokio::test]
async fn invalidation_and_duplicate_order_survive_replay() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let at: Timestamp = "2026-11-24T10:00:00Z".parse()?;
    let moment = |seconds| at + jiff::SignedDuration::from_secs(seconds);
    let (mut session, recording) = commissioned_shadow(dir.path(), at)?;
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
    assert_eq!(session.recording.position.rows, 1);

    sample.value = Some(30.0);
    session.sample(sample.clone(), moment(4)).await?;
    assert_eq!(transformer(&session)?.quality, "conflicting-timestamp");
    assert!(transformer(&session)?.value.is_none());
    assert!(transformer(&session)?.admitted.is_none());
    assert_eq!(session.recording.position.rows, 2);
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
    assert_eq!(fs::read_to_string(recording.join("000001.jsonl"))?.lines().count(), 1 + 5, "the model and five rows");
    assert_eq!(intake::replay(&recording, None, None)?.log.head(), session.view.head);
    // A clock corrected by a second does not end the session.
    session.sample(sample, moment(7)).await?;
    session.tick(moment(9)).await?;
    Ok(())
}

#[tokio::test]
async fn a_clock_set_back_a_little_waits_and_one_set_back_far_ends_the_session() -> Result<()> {
    let started = Timestamp::now();
    for (ahead, goes_on) in [(2, true), (60, false)] {
        let dir = tempfile::tempdir()?;
        let last = started + jiff::SignedDuration::from_secs(ahead);
        let (mut session, _) = commissioned_shadow(dir.path(), last)?;
        session.tick(last).await?;
        match session.now() {
            Ok(now) => assert!(goes_on && now >= last, "records stay in order"),
            Err(e) => assert!(!goes_on && e.to_string().contains("synchronise"), "{e}"),
        }
    }
    Ok(())
}

#[tokio::test]
async fn proposal_freezes_exact_meter_readings_and_points_to_the_original_replay_record() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let at: Timestamp = "2026-11-24T10:00:00Z".parse()?;
    let moment = |seconds| at + jiff::SignedDuration::from_secs(seconds);
    let (mut session, recording) = commissioned_shadow(dir.path(), at)?;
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

    let run = intake::replay(&recording, None, None)?;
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
    let recording = dir.path().join("recording");
    let mut model: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(fms_adapters::feeder_export::MIXED_FEEDER)?;
    model.remove("rows");
    fs::write(&path, serde_json::to_vec(&model)?)?;
    let mut map: serde_json::Value = serde_json::from_slice(include_bytes!("../../fixtures/iec104-map.json"))?;
    map.get_mut("points").and_then(|p| p.as_array_mut()).ok_or("points")?.push(serde_json::json!({"ca":1,"ioa":110,"target":{"busbar":"L2"},"unit":"V"}));
    let map: PointMap = serde_json::from_value(map)?;
    map.validate()?;
    let (engine, model) = intake::monitor_model(&path, &map)?;
    let (open, _) = Recording::open(&recording, model)?;
    let mut session = Session::new(engine, &map, open, at);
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
    assert!(session.view.proposals.is_empty(), "a low busbar alone limits nobody");
    // The recording replays to the same evidence, with the voltage as an incident of its own.
    let run = intake::replay(&recording, None, None)?;
    assert_eq!(run.log.head(), session.view.head);
    let review = review::Review::from_run(run);
    let band = review.incidents.iter().find(|i| i.title == "Voltage below the band").ok_or("no incident")?;
    assert!(band.subject.ends_with("L2") && band.closed.is_some() && band.outcome == "Cleared", "{}", band.subject);
    Ok(())
}

/// Open the recording in `dir` as a monitor that starts again does.
fn reopened(dir: &std::path::Path) -> Result<Session> {
    let map: PointMap = serde_json::from_slice(include_bytes!("../../fixtures/iec104-map.json"))?;
    let (mut engine, model) = intake::monitor_model(&dir.join("model.json"), &map)?;
    let (recording, Resumed { start, rows }) = Recording::open(&dir.join("recording"), model)?;
    let mut at = Timestamp::UNIX_EPOCH;
    if let Some(s) = start {
        at = s.at;
        engine.resume(s.state)?;
    }
    let mut session = Session::new(engine, &map, recording, at);
    session.resume(&rows)?;
    Ok(session)
}

/// One minute of an evening on T1 and H1: a peak that is limited, then restored, then another.
async fn minute(session: &mut Session, at: Timestamp, i: i64) -> Result<()> {
    let now = at + jiff::SignedDuration::from_mins(i);
    let kw = if (i / 40) % 2 == 0 { 25.0 } else { 6.0 + (i % 7) as f64 / 10.0 };
    for (ioa, target) in [(100, Target::Asset("T1".into())), (101, Target::Connection("H1".into()))] {
        let sample = Observation { ca: 1, ioa, at: Some(now), arrived_at: now, value: Some(kw), quality: "good".into(), target: Some(target), admitted: true };
        session.sample(sample, now).await?;
    }
    session.tick(now).await
}

fn shown(s: &Session) -> Result<serde_json::Value> {
    let mut view = serde_json::to_value(&s.view)?;
    // When a reading arrived is known to the process that received it.
    for p in view.get_mut("points").and_then(|p| p.as_array_mut()).into_iter().flatten() {
        p.as_object_mut().ok_or("point")?.remove("arrived_at");
    }
    for p in view.get_mut("proposals").and_then(|p| p.as_array_mut()).into_iter().flatten() {
        p.as_object_mut().ok_or("proposal")?.remove("inputs");
    }
    Ok(view)
}

#[tokio::test]
async fn a_monitor_that_starts_again_decides_and_shows_what_an_unbroken_one_does() -> Result<()> {
    let at: Timestamp = "2026-11-24T10:00:00Z".parse()?;
    let unbroken = tempfile::tempdir()?;
    let (mut reference, _) = commissioned_shadow(unbroken.path(), at)?;
    let broken = tempfile::tempdir()?;
    let (mut session, recording) = commissioned_shadow(broken.path(), at)?;
    for i in 0..200 {
        minute(&mut reference, at, i).await?;
        minute(&mut session, at, i).await?;
        // Lost at minute 13 and 90, each with a limit in force or on its way back; stopped at 50 and 130.
        if [13, 50, 90, 130].contains(&i) {
            if i % 20 == 10 && i != 90 {
                session.recording.close(session.engine.state())?;
            }
            drop(session);
            session = reopened(broken.path())?;
            assert_eq!(session.engine.state(), reference.engine.state(), "minute {i}");
            assert_eq!(shown(&session)?, shown(&reference)?, "minute {i}");
        }
    }
    assert!(session.view.proposal_count > 3, "the evening limits and restores");
    assert_eq!(session.view.head, reference.view.head);
    drop(session);
    let whole = fs::read(unbroken.path().join("recording/evidence.jsonl"))?;
    assert_eq!(fs::read(recording.join("evidence.jsonl"))?, whole, "one log, whatever happened to the process");

    // An auditor derives it again, all of it or from the state a file begins with.
    let all = intake::replay(&recording, None, None)?;
    assert_eq!(all.log.to_jsonl().as_bytes(), whole);
    assert_eq!(all.report.pointer("/recording/files"), Some(&3.into()));
    let late = intake::replay(&recording, None, Some(at + jiff::SignedDuration::from_mins(140)))?;
    assert_eq!(late.report.pointer("/recording/first_file"), Some(&3.into()));
    assert_eq!(late.log.to_jsonl().as_bytes(), whole);
    Ok(())
}

#[tokio::test]
async fn a_full_file_is_closed_and_the_evidence_goes_on() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let at: Timestamp = "2026-11-24T10:00:00Z".parse()?;
    let (mut session, recording) = commissioned_shadow(dir.path(), at)?;
    for i in 0..100 {
        minute(&mut session, at, i).await?;
    }
    for i in 1..=9_900 {
        session.apply(Event::Tick, at + jiff::SignedDuration::from_mins(99) + jiff::SignedDuration::from_secs(5 * i)).await?;
    }
    session.recording.sync()?;
    let position = session.recording.position.clone();
    drop(session);
    assert_eq!(position.rows, 10_200);
    assert_eq!(fs::read_to_string(recording.join("000001.jsonl"))?.lines().count(), 1 + 10_000);
    let again = reopened(dir.path())?;
    assert_eq!(again.recording.position, position);
    let run = intake::replay(&recording, None, None)?;
    assert_eq!((run.log.head(), run.log.records().len() as u64), (position.head.as_str(), position.records));
    Ok(())
}

#[tokio::test]
async fn a_file_full_by_size_ends_with_a_limit_in_force() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let at: Timestamp = "2026-11-24T10:00:00Z".parse()?;
    let (mut session, recording) = commissioned_shadow(dir.path(), at)?;
    minute(&mut session, at, 0).await?;
    let first = session.engine.readings().next().ok_or("no reading")?;
    let observation = fms_core::command::InputRef::from_reading(&first.source, first.at, &first.reading);
    for i in 1..14 {
        minute(&mut session, at, i).await?;
    }
    let limited = |s: &Session| s.engine.targets().keys().find_map(|t| s.engine.possible_limit(t));
    let limit = limited(&session).ok_or("no limit in force")?;
    for _ in 0..900 {
        let long = Event::Withdraw { observation: observation.clone(), reason: "x".repeat(10_000) };
        session.apply(long, at + jiff::SignedDuration::from_mins(13)).await?;
    }
    session.recording.sync()?;
    assert!(session.recording.position.rows < 1_000 && recording.join("000002.jsonl").exists(), "full by size, not by rows");
    let state = session.engine.state().clone();
    drop(session);
    let mut session = reopened(dir.path())?;
    assert_eq!(session.engine.state(), &state);
    assert_eq!(limited(&session), Some(limit));
    for i in 14..60 {
        minute(&mut session, at, i).await?;
    }
    session.recording.sync()?;
    let run = intake::replay(&recording, None, None)?;
    assert_eq!(run.log.to_jsonl(), fs::read_to_string(recording.join("evidence.jsonl"))?);
    Ok(())
}

#[tokio::test]
async fn another_feeder_model_begins_another_recording() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let at: Timestamp = "2026-11-24T10:00:00Z".parse()?;
    let (mut session, recording) = commissioned_shadow(dir.path(), at)?;
    minute(&mut session, at, 0).await?;
    drop(session);
    let path = dir.path().join("model.json");
    let mut model: serde_json::Value = serde_json::from_slice(&fs::read(&path)?)?;
    *model.pointer_mut("/grid/transformer/rating").ok_or("rating")? = 25.into();
    fs::write(&path, model.to_string())?;
    let refused = reopened(dir.path()).err().ok_or("another rating went on")?.to_string();
    assert!(refused.contains("another feeder model"), "{refused}");
    assert!(!recording.join("000002.jsonl").exists());
    Ok(())
}

#[tokio::test]
async fn a_damaged_recording_is_refused_by_name() -> Result<()> {
    let at: Timestamp = "2026-11-24T10:00:00Z".parse()?;
    let record = async || -> Result<(tempfile::TempDir, PathBuf)> {
        let dir = tempfile::tempdir()?;
        let (mut session, recording) = commissioned_shadow(dir.path(), at)?;
        for i in 0..60 {
            minute(&mut session, at, i).await?;
            if [20, 40].contains(&i) {
                session.recording.close(session.engine.state())?;
            }
        }
        assert!(Recording::open(&recording, serde_json::Map::new()).err().ok_or("two writers")?.to_string().contains("another monitor"));
        Ok((dir, recording))
    };
    type Damage = fn(&std::path::Path) -> Result<()>;
    let cases: [(&str, Damage, Option<&str>, Option<&str>); 7] = [
        ("a missing file", |d| Ok(fs::remove_file(d.join("000002.jsonl"))?), Some("000002.jsonl is missing"), Some("000002.jsonl is missing")),
        (
            "a changed row",
            |d| {
                let path = d.join("000002.jsonl");
                let text = fs::read_to_string(&path)?;
                Ok(fs::write(path, text.replacen("\"total\":25.0", "\"total\":24.0", 1))?)
            },
            Some("changed after it was closed"),
            Some("does not continue"),
        ),
        (
            "another state",
            |d| {
                let path = d.join("000003.jsonl");
                let text = fs::read_to_string(&path)?;
                let changed = text.replacen("\"next_msg\":", "\"next_msg\":1", 1);
                assert_ne!(changed, text);
                Ok(fs::write(path, changed)?)
            },
            Some("is not what 000003.jsonl derives"),
            Some("does not begin with the state"),
        ),
        (
            "evidence cut short",
            |d| {
                let path = d.join("evidence.jsonl");
                let text = fs::read_to_string(&path)?;
                Ok(fs::write(path, text.split_inclusive('\n').take(1).collect::<String>())?)
            },
            Some("ends at record 1"),
            None,
        ),
        (
            "a last line cut off",
            |d| {
                let path = d.join("000003.jsonl");
                let mut bytes = fs::read(&path)?;
                bytes.extend_from_slice(br#"{"id":"li"#);
                Ok(fs::write(path, bytes)?)
            },
            None,
            None,
        ),
        (
            "the evidence of another evening",
            |d| {
                let path = d.join("evidence.jsonl");
                let mut other = fms_core::evidence::Log::new();
                for r in fms_core::evidence::Log::from_jsonl(&fs::read_to_string(&path)?)?.records() {
                    other.append(r.at + jiff::SignedDuration::from_secs(1), r.event.clone());
                }
                Ok(fs::write(path, other.to_jsonl())?)
            },
            Some("is not the evidence 000003.jsonl continues from"),
            Some("is not what"),
        ),
        (
            "evidence nothing derives",
            |d| {
                let path = d.join("evidence.jsonl");
                let mut log = fms_core::evidence::Log::from_jsonl(&fs::read_to_string(&path)?)?;
                log.append("2026-11-24T12:00:00Z".parse()?, Output::Alarm(Alarm::StaleData));
                Ok(fs::write(path, log.to_jsonl())?)
            },
            Some("no recorded row derives"),
            Some("no row derives"),
        ),
    ];
    for (what, damage, resume, replay) in cases {
        let (dir, recording) = record().await?;
        damage(&recording)?;
        for (step, outcome, expected) in
            [("replay", intake::replay(&recording, None, None).map(drop), replay), ("resume", reopened(dir.path()).map(drop), resume)]
        {
            match (outcome, expected) {
                (Ok(()), None) => {}
                (Err(e), Some(why)) if e.to_string().contains(why) => {}
                (outcome, _) => return Err(format!("{what}, {step}: {:?}", outcome.map_err(|e| e.to_string())).into()),
            }
        }
    }
    Ok(())
}
