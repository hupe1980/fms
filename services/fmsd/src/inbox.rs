//! The market inbox (spec 044): the events aggregators delivered to `fmsd market`, one JSON
//! line each, `{"received", "sender", "event"}`, only ever appended. The key of an event is
//! (authenticated sender, `source`, `id`) (CE-1): the same event again is a duplicate, another
//! event under a known key a conflict, and the first stays. The planner's `fmsd flex order` and
//! `fmsd flex settle` read the same file with [`read`].
use crate::profiles::flex;
use crate::review::events;
use serde_json::Value;
#[cfg(test)]
use serde_json::json;

pub(crate) use fms_service::inbox::{Inbox, Stored, read};

/// `flex-offer@1`, consumed by `fmsd flex order`.
pub(crate) const OFFER: &str = "urn:open-utility-stack:flex-offer:1";
/// `flex-prognosis@1`, consumed by `fmsd flex settle`.
pub(crate) const PROGNOSIS: &str = "urn:open-utility-stack:flex-prognosis:1";

/// What [`admit`] decided about a delivered event.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Admission {
    /// A profile fms consumes, checked: keep it.
    Consumed,
    /// Another `dataschema`: acknowledge it, keep nothing.
    Ignored,
}

/// Why an event cannot be kept: the field and what is wrong, never a secret.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Refusal(pub String);

/// Select `event` by `dataschema` alone (G2, CE-3). An offer or a prognosis must be a CloudEvent
/// with a known classification (CE-6), read as its profile, and come from `uftp_domain`, the
/// UFTP domain the register gives the provider whose secret signed it.
pub(crate) fn admit(event: &Value, uftp_domain: &str) -> std::result::Result<Admission, Refusal> {
    let schema = event.get("dataschema").and_then(Value::as_str).unwrap_or_default();
    if schema != OFFER && schema != PROGNOSIS {
        return Ok(Admission::Ignored);
    }
    let inbound = events::accept(event, schema).map_err(Refusal)?;
    if event.get("source").and_then(Value::as_str).is_none_or(|s| s.trim().is_empty()) {
        return Err(Refusal("source: the event has no source".into()));
    }
    if event.get("time").and_then(Value::as_str).and_then(|t| t.parse::<jiff::Timestamp>().ok()).is_none() {
        return Err(Refusal("time: the event has no RFC 3339 time".into()));
    }
    let time = event.get("time").and_then(Value::as_str).and_then(|t| t.parse::<jiff::Timestamp>().ok()).unwrap_or_default();
    let sender = if schema == OFFER {
        // Read as the profile and convert under UFTP's rules now, so the sender hears of a
        // broken offer and the planner never meets one.
        flex::read_offer(inbound.data).and_then(|d| flex::offer(&d, time, None).map(|_| d.market.sender))
    } else {
        flex::read_prognosis(inbound.data).map(|d| d.market.sender)
    }
    .map_err(|e| Refusal(format!("data.{e}")))?;
    if sender != uftp_domain {
        return Err(Refusal(format!("data.market.sender: {sender} is not the signing provider's UFTP domain")));
    }
    Ok(Admission::Consumed)
}

#[cfg(test)]
#[allow(clippy::indexing_slicing, reason = "tests edit fixture events by path")]
mod tests {
    use super::*;

    fn offer() -> Value {
        let fixtures = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/profiles/flex/flex-offer@1.example.json");
        let data: Value = serde_json::from_slice(&std::fs::read(fixtures).unwrap_or_default()).unwrap_or_default();
        json!({"specversion": "1.0", "id": "o-1", "source": "https://agr.example", "type": "anything", "dataschema": OFFER,
            "time": "2026-11-30T11:00:00Z", "dataclassification": "confidential", "data": data})
    }

    fn domain(event: &Value) -> String {
        event["data"]["market"]["sender"].as_str().unwrap_or_default().to_owned()
    }

    #[test]
    fn events_are_admitted_by_dataschema_and_the_signing_providers_domain() {
        let e = offer();
        assert_eq!(admit(&e, &domain(&e)), Ok(Admission::Consumed));
        assert!(admit(&e, "other.example").is_err_and(|r| r.0.starts_with("data.market.sender")));
        let mut erasure = e.clone();
        erasure["dataschema"] = json!("urn:open-utility-stack:erasure:1:confirmation");
        assert_eq!(admit(&erasure, "other.example"), Ok(Admission::Ignored), "not consumed, not refused");
        let mut secret = e.clone();
        secret["dataclassification"] = json!("secret");
        assert!(admit(&secret, &domain(&e)).is_err_and(|r| r.0.starts_with("dataclassification")));
        let mut broken = e.clone();
        broken["data"]["profile"] = json!("flex-order@1");
        assert!(admit(&broken, &domain(&e)).is_err_and(|r| r.0.starts_with("data.")));
        let mut open = e.clone();
        open["data"]["future_field"] = json!({"minor": "addition"});
        assert_eq!(admit(&open, &domain(&e)), Ok(Admission::Consumed), "profiles are open for reading");
    }
}
