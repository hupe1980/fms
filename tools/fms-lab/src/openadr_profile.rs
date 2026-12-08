//! Local producer, VTN and simulated meters for the dedicated flexible-load profile.
use crate::openadr_peer;
use fms_adapters::openadr::{MeterScope, SiteCapBinding};
use fms_core::{
    commission::{Commissioning, Premises},
    prelude::*,
};
use jiff::Timestamp;
use openadr::{
    client::{BusinessLogic, Client, Query},
    core::FixedClock,
    model::{ObjectId, ProgramRequest, Report, Value, VenRequest},
    vtn::{Vtn, auth::StaticTokenAuth, store::MemoryStorage},
};
use serde::Serialize;
use std::{error::Error, sync::Arc, time::Duration};
use tokio::net::TcpListener;
use uuid::Uuid;

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const TARGET: &str = "ems-1";
const COMPARISON: &str = "site-b";
pub(super) const TARGET_DEMAND: f64 = 14.0;
pub(super) const COMPARISON_DEMAND: f64 = 9.0;

#[derive(Serialize)]
pub(super) struct Sample {
    pub(super) at: Timestamp,
    pub(super) target_kw: f64,
    pub(super) comparison_kw: f64,
}

fn decision(at: Timestamp) -> Result<Command> {
    let premises: Vec<Premises> = serde_json::from_slice(include_bytes!("../fixtures/closed-loop-premises.json"))?;
    let grid = GridSpec { v_nom_kv: 0.4, transformer: Transformer { id: "T1".into(), node: "bus".into(), rating: Kw(18.) }, lines: vec![] };
    let mut engine = Engine::commissioned(Topology::new(grid)?, Commissioning::resolve(&premises)?, RuleSet::bk6_22_300())?;
    let mut readings = Vec::new();
    // H1 is a dedicated charging site. Site B's present consumption is entirely unrelated load.
    for (id, total, flexible) in [("H1", TARGET_DEMAND, TARGET_DEMAND), ("H2", COMPARISON_DEMAND, 0.)] {
        readings.push(Measurement {
            source: format!("meter-{id}"),
            at,
            reading: Reading::Connection { connection: ConnectionId::from(id), total: Kw(total), steuve: Some(Kw(flexible)) },
        });
    }
    readings.push(Measurement {
        source: "transformer-meter".into(),
        at,
        reading: Reading::Asset { asset: "T1".into(), total: Kw(TARGET_DEMAND + COMPARISON_DEMAND) },
    });
    let mut outputs = engine.step(Input::Measurements(readings), at);
    outputs.extend(engine.step(Input::Tick, at));
    let mut commands = outputs.into_iter().filter_map(|o| match o {
        Output::Command(c) => Some(Ok(c)),
        Output::Rejected { .. } => Some(Err("synthetic feeder reading rejected")),
        _ => None,
    });
    let order = commands.next().ok_or("overload did not produce a limit")??;
    if commands.next().is_some() || order.connection.0 != TARGET || order.limit.0 >= TARGET_DEMAND {
        return Err("expected one reduction on the dedicated site".into());
    }
    Ok(order)
}

fn binding(program: ObjectId) -> Result<SiteCapBinding> {
    Ok(SiteCapBinding {
        premises: ConnectionId::from("H1"),
        ems: ConnectionId::from(TARGET),
        resource: "C1137355923".parse()?,
        program,
        target: TARGET.parse()?,
        meter_scope: MeterScope::DedicatedFlexibleLoad,
    })
}

/// Match one profile receipt to the stamped sender, event and addressed resource.
fn receipt<'a>(reports: &'a [Report], event: &ObjectId) -> Result<&'a Report> {
    let [report] = reports else {
        return Err("expected exactly one receipt after duplicate polling".into());
    };
    let [resource] = report.content.resources.as_slice() else {
        return Err("expected one reporting resource".into());
    };
    let [interval] = resource.intervals.as_slice() else {
        return Err("expected one receipt interval".into());
    };
    let [status] = interval.payloads.as_slice() else {
        return Err("expected one status".into());
    };
    if &report.content.event_id != event
        || report.client_id.as_ref().map(|id| id.as_str()) != Some(TARGET)
        || report.content.client_name.as_str() != TARGET
        || resource.resource_name.as_str() != TARGET
        || interval.id != 0
        || status.value_type.as_str() != "EVENT_STATUS"
        || !matches!(status.values.as_slice(), [Value::String(s)] if s == "EVENT_RECEIVED")
    {
        return Err("receipt does not match the addressed event, sender or status".into());
    }
    Ok(report)
}

// Both HTTP roles are built with the exact registry release pinned in the workspace manifest.
const OPENADR_RELEASE: &str = "openadr 0.14.1";
/// The independent library the receiving peer decodes the cap with.
const PEER_DECODER: &str = "flexibility 0.6.0";

async fn exchange(base: &str, tokens: &[String; 3], at: Timestamp, missed: bool) -> Result<serde_json::Value> {
    let [publisher, target, comparison] = tokens;
    let client = Client::<BusinessLogic>::builder(base)?.bearer_token(publisher).build()?;
    for id in [TARGET, COMPARISON] {
        client.vens().create(&VenRequest::for_client(id.parse()?, id.parse()?, vec![id.parse()?])).await?;
    }
    let program = client.programs().create(&ProgramRequest::new("fms-site-import".parse()?).with_targets(vec![TARGET.parse()?])).await?;
    let order = decision(at)?;
    let event = binding(program.id.clone())?.publish(&client, &order, at).await.map_err(|e| -> Box<dyn Error> { e })?;
    let samples = openadr_peer::observe(base, target, comparison, missed).await?;
    let reports = client.reports().list_with(&Query::new().event(&event.id)).await?;
    let ack = receipt(&reports, &event.id)?;
    let [before, active, expired] = samples.as_slice() else {
        return Err("missing meter samples".into());
    };
    if before.at >= at
        || active.at != at
        || expired.at != order.valid_until
        || before.target_kw != TARGET_DEMAND
        || expired.target_kw != TARGET_DEMAND
        || active.target_kw != if missed { TARGET_DEMAND } else { order.limit.0 }
        || samples.iter().any(|s| s.comparison_kw != COMPARISON_DEMAND)
    {
        return Err("observed meter readings do not match the requested rehearsal".into());
    }
    // Lift the cap the way a release does when it comes before the end: delete the event, then
    // read as the addressed VEN, which must no longer see it.
    SiteCapBinding::lift(&client, &event.id).await.map_err(|e| -> Box<dyn Error> { e })?;
    let ven = Client::<openadr::client::VirtualEndNode>::builder(base)?.bearer_token(target).build()?;
    if ven.events().list().await?.iter().any(|e| e.id == event.id) {
        return Err("the VEN still sees the lifted cap".into());
    }
    Ok(serde_json::json!({
        "schema": "fms.openadr-site-cap.v1", "publisher_version": OPENADR_RELEASE, "peer_version": OPENADR_RELEASE, "peer_decoder": PEER_DECODER,
        "target": TARGET, "comparison_target": COMPARISON, "transformer": order.reason.asset, "message_id": order.msg.0.to_string(),
        "program_id": program.id, "event_id": event.id, "report_id": ack.id, "peer_status": "EVENT_RECEIVED",
        "start": order.decided_at, "end": order.valid_until, "cap_kw": order.limit, "samples": samples,
        "event_name": event.content.event_name, "lifted": true
    }))
}

/// Publish a site cap to a local VTN and record the two simulated meters and the VEN receipt.
pub async fn rehearse_site_cap(missed: bool) -> Result<serde_json::Value> {
    let at: Timestamp = "2026-11-24T12:00:00Z".parse()?;
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await?;
    let base = format!("http://{}{}", listener.local_addr()?, openadr::DEFAULT_BASE_PATH);
    // Use the same proxy selection as the OpenADR HTTP client before issuing any credentials.
    if hyper_util::client::proxy::matcher::Matcher::from_system().intercept(&base.parse()?).is_some() {
        return Err("the HTTP proxy intercepts the local VTN; add 127.0.0.1 to NO_PROXY".into());
    }
    let tokens = std::array::from_fn(|_| Uuid::new_v4().to_string());
    let [publisher, target, comparison] = &tokens;
    let auth = StaticTokenAuth::new(format!("{base}/auth/token"))
        .with_business_logic(publisher, "fms".parse()?)
        .with_ven(target, TARGET.parse()?)
        .with_ven(comparison, COMPARISON.parse()?);
    let vtn = Vtn::builder().storage(MemoryStorage::shared()).authenticator(Arc::new(auth)).clock(Arc::new(FixedClock::new(at.into()))).build();
    tokio::select! {
        server = axum::serve(listener, vtn.router()).into_future() => { server?; Err("local VTN stopped during rehearsal".into()) }
        result = tokio::time::timeout(Duration::from_secs(20), exchange(&base, &tokens, at, missed)) => result?,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn correlates_receipt_to_sender_event_and_original_interval() -> Result<()> {
        let event = "event-7".parse()?;
        let mut report: Report = serde_json::from_value(serde_json::json!({
            "id":"report-1","createdDateTime":"2026-11-24T12:00:00Z","modificationDateTime":"2026-11-24T12:00:00Z",
            "eventID":"event-7","clientID":"ems-1","clientName":"ems-1","resources":[{"resourceName":"ems-1",
            "intervals":[{"id":0,"payloads":[{"type":"EVENT_STATUS","values":["EVENT_RECEIVED"]}]}]}]
        }))?;
        assert!(receipt(std::slice::from_ref(&report), &event).is_ok());
        assert!(receipt(&[report.clone(), report.clone()], &event).is_err());
        assert!(receipt(std::slice::from_ref(&report), &"event-8".parse()?).is_err());
        report.client_id = Some(COMPARISON.parse()?);
        assert!(receipt(&[report], &event).is_err());
        Ok(())
    }

    #[test]
    fn rejects_scope_identity_and_invalid_orders() -> Result<()> {
        let at: Timestamp = "2026-11-24T12:00:00Z".parse()?;
        let order = decision(at)?;
        let mut route = binding("p1".parse()?)?;
        assert!(route.event(&order, at).is_ok());
        assert!(route.event(&order, order.valid_until).is_err());
        assert!(route.event(&order, at.checked_sub(jiff::SignedDuration::from_secs(1))?).is_err());
        let mut retry = order.clone();
        retry.attempt = 2;
        assert!(route.event(&retry, at).is_err());
        let mut bad = order.clone();
        bad.limit = Kw(order.floor.0 - 0.1);
        assert!(route.event(&bad, at).is_err());
        route.meter_scope = MeterScope::MixedOrUnknown;
        assert!(route.event(&order, at).is_err());
        route.meter_scope = MeterScope::DedicatedFlexibleLoad;
        route.ems = COMPARISON.into();
        assert!(route.event(&order, at).is_err());
        Ok(())
    }

    /// F43: a VEN can probe other VENs' targets, so neither the event nor its target may name
    /// the household.
    #[test]
    fn the_event_and_its_target_name_no_household() -> Result<()> {
        let at: Timestamp = "2026-11-24T12:00:00Z".parse()?;
        let order = decision(at)?;
        let mut route = binding("p1".parse()?)?;
        let event = route.event(&order, at).map_err(|e| -> Box<dyn Error> { e })?;
        let name = event.event_name.clone().unwrap_or_default();
        assert_eq!(name, format!("fms-{}", order.msg.0));
        assert!(!name.contains(TARGET) && !name.contains("H1"), "{name}");
        for named in ["51238696781", "DE00014545768S0000000000000003054", "C1137355923", "site/C1137355923", "ems-51238696781"] {
            route.target = named.parse()?;
            let refused = route.event(&order, at).err().map(|e| e.to_string()).unwrap_or_default();
            assert!(refused.contains("opaque target"), "{named}: {refused}");
        }
        Ok(())
    }
}
