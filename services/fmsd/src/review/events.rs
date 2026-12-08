//! Every event type fmsd emits, with its schema and classification, in one place (CE-3, CE-6),
//! and the one check for an event it receives. Envelopes are built only through [`envelope`],
//! so an event without a declared classification or schema cannot leave; the profile mappings
//! in `fms-adapters` return documents only.
use fms_events::envelope::{Envelope, explain, to_json};
pub use fms_events::{
    Classification, EventType, PersonalData,
    envelope::{Actor, Cause},
};
use serde_json::Value;
#[cfg(test)]
use serde_json::json;

/// Every type fmsd may emit: fms's own from `fms-events`, and the stack's profiles. Subjects
/// (CE-4): an incident's id; a flexibility request's congestion point; an order's and its
/// settlement's `client_reference`; an erasure's subject id. A settlement's `id` is
/// `<message_id>/<client_reference>`: one FlexSettlement message settles several orders.
pub const TYPES: [EventType; 6] = [
    fms_events::INCIDENT_OPENED,
    fms_events::INCIDENT_RESOLVED,
    profile("de.fms.flex.request.sent", "urn:open-utility-stack:flex-request:1", Classification::Internal, None),
    profile("de.fms.flex.order.sent", "urn:open-utility-stack:flex-order:1", Classification::Confidential, None),
    profile("de.fms.flex.settlement.sent", "urn:open-utility-stack:flex-settlement:1", Classification::Confidential, None),
    profile("de.fms.erasure.confirmed", "urn:open-utility-stack:erasure:1:confirmation", Classification::Confidential, Some(PersonalData::Standard)),
];

const fn profile(name: &'static str, dataschema: &'static str, classification: Classification, personal: Option<PersonalData>) -> EventType {
    EventType { name, dataschema, classification, personal }
}

/// `--actor`, shared by the commands a person runs: required, from the flag or `FMS_ACTOR`.
#[derive(clap::Args, Debug, Clone)]
pub struct ActorArg {
    /// Who runs this command, recorded as the events' `authid` (CE-10), such as jana.schulz.
    #[arg(long = "actor", env = "FMS_ACTOR", value_name = "ID", value_parser = parse_actor)]
    pub actor: Actor,
}

fn parse_actor(id: &str) -> Result<Actor, String> {
    Actor::person(id).map_err(|e| format!("--actor: {e}"))
}

/// A structured CloudEvent of a declared type, built by `fms-events` on cloudevents-kit:
/// `subject` is also the partition key (CE-5), the classification is the type's (CE-6) and
/// the actor is required, so no person-caused event can leave unnamed (CE-10).
#[allow(clippy::too_many_arguments, reason = "every CloudEvent attribute the catalogue requires, none optional by accident")]
pub fn envelope(
    name: &str,
    id: &str,
    source: &str,
    subject: &str,
    time: jiff::Timestamp,
    data: Value,
    cause: Option<&Cause<'_>>,
    actor: &Actor,
) -> Result<Value, String> {
    let declared = TYPES.iter().find(|t| t.name == name).ok_or_else(|| format!("{name} is not a declared event type"))?;
    let mut e = Envelope::new(declared, id, source, subject, time, data, actor.clone());
    if let Some(c) = cause {
        e = e.cause(*c);
    }
    let event = e.build().map_err(|r| explain(&r))?;
    serde_json::from_slice(&to_json(&event)).map_err(|e| e.to_string())
}

/// W3C Trace Context: the trace an event or a request belongs to and the span that made it.
/// CloudEvents carry it as `traceparent` (distributed-tracing extension) whenever a trace exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Trace {
    pub trace_id: [u8; 16],
    pub span_id: [u8; 8],
}

impl Trace {
    /// A span of the trace `trace_id`, its id derived from `name` so the same document gets
    /// the same span.
    pub fn span(trace_id: [u8; 16], name: &str) -> Trace {
        use sha2::{Digest, Sha256};
        let digest = Sha256::digest(name.as_bytes());
        let mut span_id = [0u8; 8];
        span_id.copy_from_slice(digest.get(..8).unwrap_or(&[1; 8]));
        if span_id == [0; 8] {
            span_id[7] = 1;
        }
        Trace { trace_id, span_id }
    }

    /// A new span in the same trace.
    pub fn child(&self, name: &str) -> Trace {
        Trace::span(self.trace_id, name)
    }

    /// `00-<trace-id>-<span-id>-01`.
    pub fn traceparent(&self) -> String {
        format!("00-{}-{}-01", crate::hex(&self.trace_id), crate::hex(&self.span_id))
    }

    /// A `traceparent` as W3C Trace Context reads it: version 00, lowercase hex, neither id
    /// all zeros. Anything else is no trace.
    pub fn parse(header: &str) -> Option<Trace> {
        let mut parts = header.trim().split('-');
        let (version, trace, span, flags) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
        if version != "00" || parts.next().is_some() || flags.len() != 2 {
            return None;
        }
        let bytes = |s: &str, n: usize| -> Option<Vec<u8>> {
            (s.len() == 2 * n && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
                .then(|| (0..n).filter_map(|i| s.get(2 * i..2 * i + 2).and_then(|h| u8::from_str_radix(h, 16).ok())).collect())
        };
        let trace_id: [u8; 16] = bytes(trace, 16)?.try_into().ok()?;
        let span_id: [u8; 8] = bytes(span, 8)?.try_into().ok()?;
        u8::from_str_radix(flags, 16).ok()?;
        (trace_id != [0; 16] && span_id != [0; 8]).then_some(Trace { trace_id, span_id })
    }
}

/// `event` with its `traceparent`, when it belongs to a trace.
pub fn traced(mut event: Value, trace: Option<&Trace>) -> Value {
    if let (Some(t), Some(attrs)) = (trace, event.as_object_mut()) {
        attrs.insert("traceparent".into(), t.traceparent().into());
    }
    event
}

/// An event fmsd accepted.
pub struct Inbound {
    pub id: String,
    pub correlation_id: Option<String>,
    pub trace: Option<Trace>,
    pub data: Value,
}

/// Select `event` by `dataschema` alone (G2, CE-3), never by sender or `type`, read it as a
/// CloudEvent within cloudevents-kit's limits, and refuse a missing or unknown classification
/// (CE-6).
pub fn accept(event: &Value, schema: &str) -> Result<Inbound, String> {
    let attr = |name: &str| event.get(name).and_then(Value::as_str);
    if attr("specversion") != Some("1.0") {
        return Err("specversion: not a CloudEvent 1.0".into());
    }
    if attr("dataschema") != Some(schema) {
        return Err(format!("dataschema: {:?} is not {schema}", attr("dataschema")));
    }
    let bytes = serde_json::to_vec(event).map_err(|e| e.to_string())?;
    let read = fms_events::envelope::open(&bytes).map_err(|r| explain(&r))?;
    let data = read.data_as::<Value>().map_err(|r| explain(&r))?;
    let trace = attr("traceparent").and_then(Trace::parse);
    Ok(Inbound { id: read.id().to_owned(), correlation_id: attr("correlationid").map(str::to_owned), trace, data })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    type Result = std::result::Result<(), Box<dyn std::error::Error>>;

    fn attr<'a>(e: &'a Value, name: &str) -> Option<&'a str> {
        e.get(name).and_then(Value::as_str)
    }

    fn at(t: &str) -> jiff::Timestamp {
        t.parse().unwrap_or_default()
    }

    #[test]
    fn own_types_have_a_closed_published_schema_and_undeclared_types_are_refused() -> Result {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../site/static/schemas/events/v1");
        for t in &fms_events::ALL {
            let schema: Value = serde_json::from_str(fms_events::schema(t).ok_or("no schema")?)?;
            let published: Value = serde_json::from_str(&std::fs::read_to_string(root.join(format!("{}.json", t.name)))?)?;
            assert_eq!(published, schema, "the site publishes the crate's schema of {}", t.name);
            assert_eq!(schema.get("$id").and_then(Value::as_str), Some(t.dataschema));
            assert_eq!(schema.get("additionalProperties"), Some(&Value::Bool(false)), "{} is closed", t.name);
            let event = envelope(t.name, "i.1.opened", "urn:fms:input:x", "i", at("2026-11-29T00:00:00Z"), json!({}), None, &Actor::Service)?;
            assert_eq!(attr(&event, "dataclassification"), Some("internal"));
            assert_eq!((event.get("authtype"), event.get("authid")), (None, None), "the service names no person");
            assert_eq!(event.get("dataschema"), schema.get("$id"));
            assert_eq!(event.get("partitionkey"), event.get("subject"));
        }
        assert!(envelope("de.fms.incident.reopened", "x", "s", "i", jiff::Timestamp::UNIX_EPOCH, json!({}), None, &Actor::Service).is_err());
        Ok(())
    }

    /// The profile types carry the umbrella catalogue's classification and the profile URN.
    #[test]
    fn profile_types_carry_the_catalogue_classification() -> Result {
        let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../services/fmsd/fixtures/profiles/flex");
        let order: Value = serde_json::from_str(&std::fs::read_to_string(fixtures.join("flex-order@1.example.json"))?)?;
        let reference = order.get("client_reference").and_then(Value::as_str).ok_or("no client_reference")?;
        let cause = Cause { correlation_id: "c-1", causation_id: "offer-7" };
        let e = envelope(
            "de.fms.flex.order.sent",
            "m-1",
            "urn:fms",
            reference,
            at("2026-11-30T10:00:00Z"),
            order.clone(),
            Some(&cause),
            &Actor::person("jana.schulz")?,
        )?;
        assert_eq!((attr(&e, "authtype"), attr(&e, "authid")), (Some("user"), Some("jana.schulz")));
        assert_eq!((attr(&e, "dataschema"), attr(&e, "dataclassification")), (Some("urn:open-utility-stack:flex-order:1"), Some("confidential")));
        assert_eq!((attr(&e, "dataregulation"), attr(&e, "causationid")), (None, Some("offer-7")));
        let e = envelope("de.fms.flex.request.sent", "m-0", "urn:fms", "cp", at("2026-11-30T10:00:00Z"), json!({}), None, &Actor::Service)?;
        assert_eq!((attr(&e, "dataclassification"), e.get("correlationid")), (Some("internal"), None));
        let e = envelope("de.fms.erasure.confirmed", "e/fms", "urn:fms", "party-1", at("2026-11-30T10:00:00Z"), json!({}), None, &Actor::Service)?;
        let personal = (attr(&e, "dataclassification"), attr(&e, "dataregulation"), attr(&e, "datacategory"));
        assert_eq!(personal, (Some("confidential"), Some("GDPR"), Some("standard")));
        assert_eq!(attr(&e, "dataschema"), Some("urn:open-utility-stack:erasure:1:confirmation"));
        Ok(())
    }

    /// D-025: CloudEvents types `dataschema` as an absolute URI; cloudevents-kit refuses one
    /// with a fragment, so no declared type may carry one.
    #[test]
    fn no_dataschema_has_a_fragment() -> Result {
        for t in &TYPES {
            let e = envelope(t.name, "x", "urn:fms", "s", at("2026-12-08T00:00:00Z"), json!({}), None, &Actor::Service)?;
            let schema = attr(&e, "dataschema").ok_or("dataschema")?;
            assert!(!schema.contains('#'), "{}: {schema}", t.name);
        }
        Ok(())
    }

    #[test]
    fn an_actor_is_a_printable_name_of_bounded_length() {
        assert_eq!(Actor::person("jana.schulz"), Ok(Actor::Person("jana.schulz".into())));
        assert!(Actor::person(&"x".repeat(Actor::MAX_ID)).is_ok());
        for bad in ["", "   ", "jana\nadmin", "tab\there", &"x".repeat(Actor::MAX_ID + 1)] {
            assert!(Actor::person(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn trace_context_is_read_and_written_as_w3c_says() -> Result {
        let t = Trace::parse("00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01").ok_or("the W3C example")?;
        assert_eq!(t.traceparent(), "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01");
        for bad in [
            "01-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01",
            "00-00000000000000000000000000000000-00f067aa0ba902b7-01",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-0000000000000000-01",
            "00-4BF92F3577B34DA6A3CE929D0E0E4736-00f067aa0ba902b7-01",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7",
        ] {
            assert_eq!(Trace::parse(bad), None, "{bad}");
        }
        let child = t.child("order-1");
        assert_eq!((child.trace_id, child == t.child("order-1"), child.span_id == t.span_id), (t.trace_id, true, false));
        let e = traced(json!({"id": "x"}), Some(&child));
        assert_eq!(attr(&e, "traceparent").map(|s| s.starts_with("00-4bf92f3577b34da6a3ce929d0e0e4736-")), Some(true));
        assert_eq!(traced(json!({"id": "x"}), None).get("traceparent"), None, "no trace, no attribute");
        Ok(())
    }

    #[test]
    fn an_inbound_event_is_selected_by_dataschema_and_classification_alone() -> Result {
        let schema = "urn:open-utility-stack:flex-offer:1";
        let event = json!({"specversion":"1.0","id":"o-1","source":"https://agr.example","type":"anything","dataschema":schema,
            "time":"2026-11-30T11:00:00Z","dataclassification":"confidential","data":{}});
        assert_eq!(accept(&event, schema)?.id, "o-1");
        let refused = |change: &dyn Fn(&mut serde_json::Map<String, Value>)| -> std::result::Result<String, String> {
            let mut e = event.clone();
            change(e.as_object_mut().ok_or("object")?);
            accept(&e, schema).err().ok_or_else(|| "accepted".to_owned())
        };
        assert!(refused(&|e| drop(e.insert("dataschema".into(), json!("urn:open-utility-stack:flex-order:1"))))?.starts_with("dataschema"));
        assert!(refused(&|e| drop(e.remove("dataclassification")))?.starts_with("dataclassification"));
        assert!(refused(&|e| drop(e.insert("dataclassification".into(), json!("secret"))))?.starts_with("dataclassification"));
        assert!(refused(&|e| drop(e.insert("dataregulation".into(), json!("CCPA"))))?.starts_with("dataregulation"));
        assert!(refused(&|e| drop(e.insert("specversion".into(), json!("0.3"))))?.starts_with("specversion"));
        Ok(())
    }
}
