//! Receiving side of the loopback OpenADR rehearsal. Each VEN has its own grant and client.
use crate::openadr_profile::{COMPARISON_DEMAND, Sample, TARGET_DEMAND};
use flexibility::{Power, Provenance, Window, openadr::limits};
use jiff::{SignedDuration, Timestamp};
use openadr::{
    client::{Client, Query, VirtualEndNode},
    core::FixedClock,
    model::{Event, EventRequest, Interval, ReportRequest, ReportResource, StartTime, Unit, ValuesMap},
    ven::{VenConfig, VenRuntime},
};
use std::{error::Error, sync::Arc};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// The site-cap window and its import cap, decoded by `flexibility` rather than by hand, so the
/// receiving side does not share the sender's arithmetic.
fn profile_window(event: &EventRequest) -> Result<(Timestamp, Timestamp, Power)> {
    let period = event.interval_period.as_ref().ok_or("missing site-cap window")?;
    let start = period.start.as_ref().and_then(StartTime::absolute).ok_or("an absolute start is required")?;
    let end = period.duration.as_ref().ok_or("missing site-cap duration")?.checked_add_to(start)?.ok_or("open-ended cap")?;
    let (start, end): (Timestamp, Timestamp) = (start.into(), end.into());
    let [descriptor] = event.payload_descriptors.as_deref().unwrap_or_default() else { return Err("expected one unit descriptor".into()) };
    let [receipt] = event.report_descriptors.as_deref().unwrap_or_default() else { return Err("expected a receipt request".into()) };
    let [interval] = event.intervals.as_deref().unwrap_or_default() else { return Err("expected one import-cap interval".into()) };
    if !matches!(event.targets.as_slice(), [target] if target.as_str() == "ems-1")
        || descriptor.payload_type.as_str() != "IMPORT_CAPACITY_LIMIT"
        || descriptor.units != Some(Unit::Kw)
        || receipt.payload_type.as_str() != "EVENT_STATUS"
        || receipt.frequency != 0
        || interval.id != 0
        || interval.interval_period.is_some()
        || event.duration.is_some()
        || period.randomize_start.is_some()
        || end <= start
    {
        return Err("unsupported target, units, receipt or window in the site-cap profile".into());
    }
    let window = Window::new(start, end)?;
    let decoded = limits(event, None, window, start, &Provenance::new("fms", "site-cap", start))?;
    let [cap] = decoded.as_slice() else { return Err("expected one import cap".into()) };
    let (Some(max), None, true) = (cap.bounds().max(), cap.bounds().min(), cap.window() == window) else {
        return Err("expected one import cap over the whole window".into());
    };
    if max <= Power::ZERO {
        return Err("invalid site import cap".into());
    }
    Ok((start, end, max))
}

#[derive(Default)]
struct Load {
    cap: Option<Power>,
    transitions: usize,
}

impl Load {
    /// Follow what the VEN runtime reports as active. The only event's cap was decoded and
    /// checked once in [`profile_window`].
    fn follow(&mut self, ven: &VenRuntime, at: Timestamp, cap: Power) -> Result<()> {
        let next = ven.active_at(at.into()).map(|_| cap);
        if self.cap != next {
            self.cap = next;
            self.transitions += 1;
        }
        Ok(())
    }

    fn meter(&self, demand: f64, stuck: bool) -> f64 {
        // The simulated meter reports kW; the cap is whole watts.
        let cap = self.cap.map(|p| p.watts() as f64 / 1000.0);
        if stuck { demand } else { cap.unwrap_or(demand).min(demand) }
    }
}

async fn poll(ven: &VenRuntime, event: &Event) -> Result<()> {
    let update = ven.sync().await?;
    if !update.changed() {
        return Ok(());
    }
    if !matches!(update.added.as_slice(), [id] if *id == event.id)
        || !update.updated.is_empty()
        || !update.ended.is_empty()
        || !update.removed.is_empty()
        || !matches!(ven.events().as_slice(), [seen] if seen == event)
    {
        return Err("the received schedule changed during the rehearsal".into());
    }
    // Receipt describes admission into this VEN's schedule. The separate meter records effect.
    let resource = ReportResource {
        resource_name: "ems-1".parse()?,
        interval_period: None,
        intervals: vec![Interval::new(0, vec![ValuesMap::single("EVENT_STATUS".parse()?, "EVENT_RECEIVED")])],
    };
    ven.client().reports().create(&ReportRequest::new(event.id.clone(), "ems-1".parse()?, vec![resource])).await?;
    Ok(())
}

pub(super) async fn observe(base: &str, target_token: &str, comparison_token: &str, missed: bool) -> Result<Vec<Sample>> {
    let client = |token: &str| Client::<VirtualEndNode>::builder(base)?.bearer_token(token).build();
    let target = client(target_token)?;
    let comparison = client(comparison_token)?;
    let target_grant = "ems-1".parse()?;
    let grant_query = Query::new().target(&target_grant);
    let name = "fms-site-import".parse()?;
    let programs = target.programs().list_with(&grant_query.clone().program_name(&name)).await?;
    let [program] = programs.as_slice() else { return Err("target expected one enrolled site-cap programme".into()) };
    if program.content.program_name != name {
        return Err("unexpected site-cap programme".into());
    }
    let events = target.events().list_with(&grant_query.clone().program(&program.id)).await?;
    let [event] = events.as_slice() else { return Err("target expected exactly one event".into()) };
    let (start, end, cap) = profile_window(&event.content)?;
    let before = start.checked_sub(SignedDuration::from_secs(1))?;
    let clock = Arc::new(FixedClock::new(before.into()));
    // Site B knows the requested grant and the event ID. Its own credential must authorize neither read.
    if !comparison.events().list().await?.is_empty()
        || !comparison.events().list_with(&grant_query).await?.is_empty()
        || comparison.events().try_get(&event.id).await?.is_some()
    {
        return Err("site B can see another site's event".into());
    }
    // The VTN's grant decides what each VEN sees; the runtime names no targets of its own.
    let target = VenRuntime::new(target, VenConfig::new("ems-1".parse()?)).with_clock(clock.clone());
    let comparison = VenRuntime::new(comparison, VenConfig::new("site-b".parse()?)).with_clock(clock);
    poll(&target, event).await?;
    comparison.sync().await?;
    if !comparison.events().is_empty() {
        return Err("site B received an addressed event".into());
    }

    let mut site = Load::default();
    let mut sibling = Load::default();
    let mut samples = Vec::new();
    for at in [before, start, end] {
        site.follow(&target, at, cap)?;
        sibling.follow(&comparison, at, cap)?;
        if at == start {
            poll(&target, event).await?;
            site.follow(&target, at, cap)?;
            if site.transitions != 1 || site.cap.is_none() {
                return Err("duplicate delivery changed the actuator state".into());
            }
        }
        samples.push(Sample { at, target_kw: site.meter(TARGET_DEMAND, missed), comparison_kw: sibling.meter(COMPARISON_DEMAND, false) });
    }
    if site.transitions != 2 || site.cap.is_some() || sibling.transitions != 0 {
        return Err("site-cap schedule failed the expiry or comparison check".into());
    }
    Ok(samples)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn receiver_requires_explicit_site_units_and_expiry_before_receipting() -> Result<()> {
        let request = json!({
            "programID": "program-1",
            "targets": ["ems-1"],
            "intervalPeriod": {"start": "2026-11-24T12:00:00Z", "duration":"PT10M"},
            "payloadDescriptors": [{"payloadType":"IMPORT_CAPACITY_LIMIT","units":"KW"}],
            "reportDescriptors": [{"payloadType":"EVENT_STATUS","frequency":0}],
            "intervals": [{"id":0,"payloads":[{"type":"IMPORT_CAPACITY_LIMIT","values":[7.25]}]}]
        });
        let (start, end, cap) = profile_window(&serde_json::from_value(request.clone())?)?;
        assert_eq!(end.duration_since(start), SignedDuration::from_secs(600));
        assert_eq!(cap, Power::from_watts(7_250));
        for (pointer, value) in [
            ("/targets", json!([])),
            ("/targets/0", json!("site-b")),
            ("/intervalPeriod/duration", json!("P9999Y")),
            ("/intervalPeriod/duration", json!("PT0S")),
            ("/payloadDescriptors/0/units", json!("KWH")),
            ("/intervals/0/payloads/0/values", json!([4.2, 7.25])),
            ("/intervals/0/payloads/0/values/0", json!(-1)),
            ("/intervals/0/payloads/0/values/0", json!(0)),
            ("/intervals/0/payloads/0/values/0", json!(7.2505)),
            ("/reportDescriptors/0/payloadType", json!("USAGE")),
        ] {
            let mut modified = request.clone();
            *modified.pointer_mut(pointer).ok_or("invalid mutation path")? = value;
            assert!(profile_window(&serde_json::from_value(modified)?).is_err(), "{pointer}");
        }
        Ok(())
    }
}
