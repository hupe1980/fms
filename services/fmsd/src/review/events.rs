//! Every event type fmsd emits, with its schema and classification, in one place (CE-3, CE-6),
//! and the one check for an event it receives. Envelopes are built only through [`envelope`],
//! so an event without a declared classification or schema cannot leave; the profile mappings
//! in `fms-adapters` return documents only.
use serde_json::{Value, json};

/// Where fms's own closed JSON Schemas are published, major in the path (CE-3):
/// `site/static/schemas/events/v1/`. The unversioned copies one level up stay served until
/// 2027-12-01 (CE-11); nothing is emitted with them.
const SCHEMAS: &str = "https://hupe1980.github.io/fms/schemas/events/v1";

/// CE-6, as the umbrella catalogue states it for each profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Classification {
    /// No person in it: a feeder incident, a flexibility request.
    Internal,
    /// Commercially confidential, no person: offers, orders, settlements.
    Confidential,
    /// About a person or a connection in a home: `confidential`, `GDPR`, `standard`.
    PersonalConfidential,
}

/// Where an event type's `dataschema` lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Schema {
    /// fms's own schema, published at `SCHEMAS/<type>.json` (`…/events/v1/<type>.json`).
    Own,
    /// An Open Utility Stack profile (or one of its documents), by URN.
    Profile(&'static str),
}

pub struct EventType {
    pub name: &'static str,
    pub schema: Schema,
    pub classification: Classification,
}

/// Every type fmsd may emit. Subjects (CE-4): an incident's id; a flexibility request's
/// congestion point; an order's and its settlement's `client_reference`; an erasure's subject id.
/// A settlement's `id` is `<message_id>/<client_reference>`: one FlexSettlement message settles
/// several orders.
pub const TYPES: [EventType; 6] = [
    EventType { name: "de.fms.incident.opened", schema: Schema::Own, classification: Classification::Internal },
    EventType { name: "de.fms.incident.resolved", schema: Schema::Own, classification: Classification::Internal },
    EventType { name: "de.fms.flex.request.sent", schema: Schema::Profile("urn:open-utility-stack:flex-request:1"), classification: Classification::Internal },
    EventType { name: "de.fms.flex.order.sent", schema: Schema::Profile("urn:open-utility-stack:flex-order:1"), classification: Classification::Confidential },
    EventType {
        name: "de.fms.flex.settlement.sent",
        schema: Schema::Profile("urn:open-utility-stack:flex-settlement:1"),
        classification: Classification::Confidential,
    },
    EventType {
        name: "de.fms.erasure.confirmed",
        schema: Schema::Profile("urn:open-utility-stack:erasure:1#/$defs/Confirmation"),
        classification: Classification::PersonalConfidential,
    },
];

/// What caused an event (CE-7).
pub struct Cause<'a> {
    pub correlation_id: &'a str,
    pub causation_id: &'a str,
}

/// Who caused an event (CE-10, AUT-6): a person, named by `authid`, or the service on its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Actor {
    /// A person who ran the command: `authtype: user`, `authid`.
    Person(String),
    /// The service itself (an incident it observed): neither attribute.
    Service,
}

impl Actor {
    /// The longest `authid` accepted, in bytes.
    pub const MAX_ID: usize = 128;

    /// A person named by `id`: 1–128 bytes, printable, no control characters, not only space.
    pub fn person(id: &str) -> Result<Actor, String> {
        if id.trim().is_empty() || id.len() > Self::MAX_ID || id.chars().any(char::is_control) {
            return Err(format!("--actor: give who runs this, 1–{} printable characters", Self::MAX_ID));
        }
        Ok(Actor::Person(id.to_owned()))
    }
}

/// `--actor`, shared by the commands a person runs: required, from the flag or `FMS_ACTOR`.
#[derive(clap::Args, Debug, Clone)]
pub struct ActorArg {
    /// Who runs this command, recorded as the events' `authid` (CE-10), such as jana.schulz.
    #[arg(long = "actor", env = "FMS_ACTOR", value_name = "ID", value_parser = parse_actor)]
    pub actor: Actor,
}

fn parse_actor(id: &str) -> Result<Actor, String> {
    Actor::person(id)
}

/// A structured CloudEvent of a declared type; `subject` is also the partition key (CE-5).
/// The actor is required, so no person-caused event can leave unnamed (CE-10).
#[allow(clippy::too_many_arguments, reason = "every CloudEvent attribute the catalogue requires, none optional by accident")]
pub fn envelope(
    name: &str,
    id: &str,
    source: &str,
    subject: &str,
    time: impl serde::Serialize,
    data: Value,
    cause: Option<&Cause<'_>>,
    actor: &Actor,
) -> Result<Value, String> {
    let declared = TYPES.iter().find(|t| t.name == name).ok_or_else(|| format!("{name} is not a declared event type"))?;
    let dataschema = match declared.schema {
        Schema::Own => format!("{SCHEMAS}/{name}.json"),
        Schema::Profile(urn) => urn.to_owned(),
    };
    let mut event = json!({
        "specversion": "1.0",
        "id": id,
        "source": source,
        "type": name,
        "dataschema": dataschema,
        "subject": subject,
        "partitionkey": subject,
        "time": time,
        "datacontenttype": "application/json",
        "data": data,
    });
    let attrs = event.as_object_mut().ok_or("an envelope is an object")?;
    match declared.classification {
        Classification::Internal => {
            attrs.insert("dataclassification".into(), "internal".into());
        }
        Classification::Confidential => {
            attrs.insert("dataclassification".into(), "confidential".into());
        }
        Classification::PersonalConfidential => {
            attrs.insert("dataclassification".into(), "confidential".into());
            attrs.insert("dataregulation".into(), "GDPR".into());
            attrs.insert("datacategory".into(), "standard".into());
        }
    }
    if let Some(c) = cause {
        attrs.insert("correlationid".into(), c.correlation_id.into());
        attrs.insert("causationid".into(), c.causation_id.into());
    }
    if let Actor::Person(id) = actor {
        attrs.insert("authtype".into(), "user".into());
        attrs.insert("authid".into(), id.as_str().into());
    }
    Ok(event)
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

/// Select `event` by `dataschema` alone (G2, CE-3), never by sender or `type`, and refuse a
/// missing or unknown classification (CE-6), as the extension requires.
pub fn accept(event: &Value, schema: &str) -> Result<Inbound, String> {
    let attr = |name: &str| event.get(name).and_then(Value::as_str);
    if attr("specversion") != Some("1.0") {
        return Err("specversion: not a CloudEvent 1.0".into());
    }
    if attr("dataschema") != Some(schema) {
        return Err(format!("dataschema: {:?} is not {schema}", attr("dataschema")));
    }
    for (name, known) in [
        ("dataclassification", &["public", "internal", "confidential", "restricted"][..]),
        ("dataregulation", &["GDPR"][..]),
        ("datacategory", &["standard", "sensitive", "special-category"][..]),
    ] {
        match (event.get(name), name) {
            (None, "dataclassification") => return Err("dataclassification: the event declares no classification".into()),
            (None, _) => {}
            (Some(v), _) if v.as_str().is_some_and(|v| known.contains(&v)) => {}
            (Some(v), _) => return Err(format!("{name}: {v} is not a value fms recognises")),
        }
    }
    let id = attr("id").filter(|s| !s.trim().is_empty()).ok_or("id: the event has no id")?;
    let data = event.get("data").cloned().ok_or("data: the event carries no document")?;
    let trace = attr("traceparent").and_then(Trace::parse);
    Ok(Inbound { id: id.to_owned(), correlation_id: attr("correlationid").map(str::to_owned), trace, data })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    type Result = std::result::Result<(), Box<dyn std::error::Error>>;

    fn at<'a>(e: &'a Value, name: &str) -> Option<&'a str> {
        e.get(name).and_then(Value::as_str)
    }

    #[test]
    fn own_types_have_a_closed_published_schema_and_undeclared_types_are_refused() -> Result {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../site/static/schemas/events");
        let read = |path: PathBuf| -> std::result::Result<Value, Box<dyn std::error::Error>> { Ok(serde_json::from_str(&std::fs::read_to_string(path)?)?) };
        for t in TYPES.iter().filter(|t| t.schema == Schema::Own) {
            let schema = read(root.join("v1").join(format!("{}.json", t.name)))?;
            let mut unversioned = read(root.join(format!("{}.json", t.name)))?;
            if let (Some(o), Some(id)) = (unversioned.as_object_mut(), schema.get("$id")) {
                o.insert("$id".into(), id.clone());
            }
            assert_eq!(unversioned, schema, "the deprecated copy of {} is the same schema", t.name);
            assert_eq!(schema.get("$id").and_then(Value::as_str), Some(format!("{SCHEMAS}/{}.json", t.name).as_str()));
            assert_eq!(schema.get("additionalProperties"), Some(&Value::Bool(false)), "{} is closed", t.name);
            let event = envelope(t.name, "i.1.opened", "urn:fms:input:x", "i", "2026-11-29T00:00:00Z", json!({}), None, &Actor::Service)?;
            assert_eq!(at(&event, "dataclassification"), Some("internal"));
            assert_eq!((event.get("authtype"), event.get("authid")), (None, None), "the service names no person");
            assert_eq!(event.get("dataschema"), schema.get("$id"));
            assert_eq!(event.get("partitionkey"), event.get("subject"));
        }
        assert!(envelope("de.fms.incident.reopened", "x", "s", "i", "t", json!({}), None, &Actor::Service).is_err());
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
            "2026-11-30T10:00:00Z",
            order.clone(),
            Some(&cause),
            &Actor::person("jana.schulz")?,
        )?;
        assert_eq!((at(&e, "authtype"), at(&e, "authid")), (Some("user"), Some("jana.schulz")));
        assert_eq!((at(&e, "dataschema"), at(&e, "dataclassification")), (Some("urn:open-utility-stack:flex-order:1"), Some("confidential")));
        assert_eq!((at(&e, "dataregulation"), at(&e, "causationid")), (None, Some("offer-7")));
        let e = envelope("de.fms.flex.request.sent", "m-0", "urn:fms", "cp", "2026-11-30T10:00:00Z", json!({}), None, &Actor::Service)?;
        assert_eq!((at(&e, "dataclassification"), e.get("correlationid")), (Some("internal"), None));
        let e = envelope("de.fms.erasure.confirmed", "e/fms", "urn:fms", "party-1", "2026-11-30T10:00:00Z", json!({}), None, &Actor::Service)?;
        let personal = (at(&e, "dataclassification"), at(&e, "dataregulation"), at(&e, "datacategory"));
        assert_eq!(personal, (Some("confidential"), Some("GDPR"), Some("standard")));
        assert_eq!(at(&e, "dataschema"), Some("urn:open-utility-stack:erasure:1#/$defs/Confirmation"));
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
        assert_eq!(at(&e, "traceparent").map(|s| s.starts_with("00-4bf92f3577b34da6a3ce929d0e0e4736-")), Some(true));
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
