//! In-process HTTP exchange against the published Control Measures router.

use crate::msb_wire::{Msb, Operator, callback_uri, responses};
use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode},
};
use energy_api::server::control_measures;
use fms_adapters::msb::Order;
use fms_core::prelude::*;
use jiff::{SignedDuration, Timestamp, civil::date};
use std::{error::Error as StdError, io::Write, sync::Arc};
use tokio::sync::mpsc;
use tower::ServiceExt;
use uuid::Uuid;

type Result<T> = std::result::Result<T, Box<dyn StdError>>;

async fn post(router: &Router, uri: &str, transaction: Uuid, at: Timestamp) -> Result<()> {
    let request = Request::post(uri).header("transactionId", transaction.to_string()).header("creationDateTime", at.to_string()).body(Body::empty())?;
    let status = router.clone().oneshot(request).await?.status();
    if status != StatusCode::ACCEPTED {
        return Err(format!("mock endpoint returned {status}").into());
    }
    Ok(())
}

pub(crate) fn feeder() -> Result<(Engine, Connection)> {
    let grid = GridSpec { v_nom_kv: 0.4, transformer: Transformer { id: "demo".into(), node: "bus".into(), rating: Kw(100.0) }, lines: vec![] };
    let connection = Connection {
        id: "demo-house".into(),
        node: "bus".into(),
        resource: Some("C1137355923".parse()?),
        mode: ControlMode::Ems,
        area: "demo".into(),
        postcode: "34117".into(),
        relay_only: false,
        failsafe: None,
        failsafe_for: SignedDuration::from_hours(2),
        fuse: Kw(44.0),
        devices: vec![Device {
            participates_from: None,
            operator: String::new(),
            id: "ev".into(),
            kind: DeviceKind::ChargingPoint,
            nominal: Kw(11.0),
            commissioned: date(2025, 1, 1),
            opted_in: false,
            exempt: false,
        }],
    };
    Ok((Engine::new(Topology::new(grid)?, vec![connection.clone()], RuleSet::current())?, connection))
}

pub(super) async fn run(refuse: bool, mut out: impl Write) -> Result<Log> {
    let (mut engine, connection) = feeder()?;
    let (order_tx, mut orders) = mpsc::channel(8);
    let (reply_tx, mut replies) = mpsc::channel(8);
    let msb = control_measures::router_behind_verifier(Arc::new(Msb(order_tx, None)));
    let operator = control_measures::router_behind_verifier(Arc::new(Operator(reply_tx)));
    let mut log = Log::new();
    let mut at: Timestamp = "2026-01-15T17:00:00Z".parse()?;
    for limit in [Some(Kw(5.0)), None] {
        let input = Input::Operator { author: "demo".into(), connection: connection.id.clone(), limit, note: "local MSB exchange".into() };
        let events = engine.step(input, at);
        let event = events.iter().find(|e| matches!(e, Output::Command(_) | Output::Release(_))).ok_or("engine emitted no dispatch")?;
        let mut order = Order::new(event, &connection, at)?;
        log.extend(at, events);
        post(&msb, order.uri_at(at)?, order.transaction(), at).await?;
        let received = orders.try_recv()?;
        writeln!(out, "MSB accepted {} {} · {:?}", received.location, received.data, engine.state_of(&connection.id))?;
        for (operation, field, body) in responses(refuse) {
            at = at.checked_add(SignedDuration::from_secs(1))?;
            let uri = callback_uri(received.reference, &received.location, operation, field, &body);
            post(&operator, &uri, Uuid::new_v4(), at).await?;
            let reply = replies.try_recv()?;
            if let Some(input) = order.receive(reply.reference, &reply.location, reply.data, at)? {
                log.extend(at, engine.step(input, at));
            }
            writeln!(out, "{operation} · {:?}", engine.state_of(&connection.id))?;
        }
        if refuse {
            break;
        }
        at = at.checked_add(SignedDuration::from_secs(1))?;
    }
    writeln!(out, "{} simulated evidence records · {}", log.records().len(), log.head())?;
    Ok(log)
}

#[cfg(test)]
mod tests {
    use super::*;
    use energy_api::models::electricity::LocationId;
    use fms_adapters::msb::Reply;

    #[test]
    fn callback_must_match_current_order_and_location() -> Result<()> {
        let (mut engine, c) = feeder()?;
        let at: Timestamp = "2026-01-15T17:00:00Z".parse()?;
        let events = engine.step(Input::Operator { author: "test".into(), connection: c.id.clone(), limit: Some(Kw(5.0)), note: String::new() }, at);
        let event = events.iter().find(|e| matches!(e, Output::Command(_))).ok_or("missing command")?;
        let Output::Command(cmd) = event else {
            return Err("missing command".into());
        };
        let location = LocationId::ControllableResource(energy_api::models::electricity::SrId::new("C1137355923")?);
        let foreign = LocationId::NetworkLocation(energy_api::models::electricity::NeloId::new("E1234848431")?);
        let mut order = Order::new(event, &c, at)?;
        let reference = order.transaction();
        assert!(order.receive(Uuid::new_v4(), &location, Reply::Succeeded, at).is_err());
        assert!(order.receive(reference, &foreign, Reply::Succeeded, at).is_err());
        assert!(order.receive(reference, &location, Reply::Succeeded, cmd.valid_until).is_err());
        assert!(order.receive(reference, &location, Reply::Preliminary, at)?.is_none());
        let input = order.receive(reference, &location, Reply::Succeeded, at)?.ok_or("missing ack")?;
        engine.step(input, at);
        assert_eq!(engine.state_of(&c.id), State::Confirmed);
        assert!(order.receive(reference, &location, Reply::Succeeded, at)?.is_none());
        let mut edited = cmd.clone();
        for kw in [cmd.floor.0 - 0.001, 5.0001, 1_000_000.0] {
            edited.limit = Kw(kw);
            assert!(Order::new(&Output::Command(edited.clone()), &c, at).is_err());
        }
        // A live clock has nanoseconds; the API has whole seconds, and never more than decided.
        let live = Order::new(event, &c, at.checked_add(SignedDuration::from_nanos(1_999_999_999))?)?;
        assert!(live.uri_at(at.checked_add(SignedDuration::from_secs(2))?)?.contains("2026-01-15T17%3A00%3A01Z"));
        assert!(Order::new(event, &c, cmd.valid_until).is_err());
        Ok(())
    }

    #[test]
    fn first_issue_uses_the_original_decision_at_nanosecond_precision() -> Result<()> {
        use fms_adapters::msb::IssueError;
        let (mut engine, target) = feeder()?;
        let at: Timestamp = "2026-01-15T17:00:00Z".parse()?;
        let operator = |limit| Input::Operator { author: "test".into(), connection: target.id.clone(), limit, note: String::new() };
        let outputs = engine.step(operator(Some(Kw(5.0))), at);
        let limit = outputs.iter().find(|e| matches!(e, Output::Command(_))).ok_or("missing limit")?;
        let boundary = at.checked_add(SignedDuration::from_mins(5))?;
        // Preparing a request later cannot extend the original decision window.
        let order = Order::new(limit, &target, boundary)?;
        assert!(order.uri_at(boundary).is_ok());
        assert_eq!(order.uri_at(boundary.checked_add(SignedDuration::from_nanos(1))?), Err(IssueError::StaleDecision));
        assert_eq!(order.uri_at(at.checked_sub(SignedDuration::from_nanos(1))?), Err(IssueError::FutureDecision));
        let Output::Command(cmd) = limit else { return Err("missing command".into()) };
        assert_eq!(cmd.decided_at, at);
        assert_eq!(order.uri_at(cmd.valid_until), Err(IssueError::Expired));
        let late = boundary.checked_add(SignedDuration::from_secs(1))?;
        let outputs = engine.step(operator(None), late);
        let release = outputs.iter().find(|e| matches!(e, Output::Release(_))).ok_or("missing release")?;
        assert!(Order::new(release, &target, late)?.uri_at(late)?.contains("/initialZustand/"));
        Ok(())
    }

    #[test]
    fn both_http_roles_run_through_the_published_router() -> Result<()> {
        let runtime = tokio::runtime::Builder::new_current_thread().build()?;
        for refuse in [false, true] {
            let mut output = Vec::new();
            let log = runtime.block_on(run(refuse, &mut output))?;
            let text = String::from_utf8(output)?;
            assert!(text.contains(r#""maximumPowerValue":"5.000""#));
            assert!(text.contains("vorlaeufigePositiveAntwort · Commanded"));
            if refuse {
                assert!(text.contains("negativeAntwort · Idle"));
                assert!(log.records().iter().any(|r| matches!(r.event, Output::Alarm(Alarm::Refused { .. }))));
            } else {
                assert!(text.contains("positiveAntwort · Confirmed"));
                assert!(log.records().iter().any(|r| matches!(r.event, Output::Release(_))));
            }
            assert_eq!(log.head(), Log::from_jsonl(&log.to_jsonl())?.head());
        }
        Ok(())
    }
}
