//! Every event type fmsd emits, with its schema and classification, in one place (CE-3, CE-6),
//! and the one check for an event it receives. Envelopes are built only through [`envelope`],
//! so an event without a declared classification or schema cannot leave; the profile mappings
//! in `fms-adapters` return documents only.
use serde_json::{Value, json};

/// Where fms's own closed JSON Schemas are published (`site/static/schemas/events/`).
const SCHEMAS: &str = "https://hupe1980.github.io/fms/schemas/events";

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
    /// fms's own schema, published at `SCHEMAS/<type>.json`.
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

/// A structured CloudEvent of a declared type; `subject` is also the partition key (CE-5).
pub fn envelope(
    name: &str,
    id: &str,
    source: &str,
    subject: &str,
    time: impl serde::Serialize,
    data: Value,
    cause: Option<&Cause<'_>>,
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
    Ok(event)
}

/// An event fmsd accepted.
pub struct Inbound {
    pub id: String,
    pub correlation_id: Option<String>,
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
    Ok(Inbound { id: id.to_owned(), correlation_id: attr("correlationid").map(str::to_owned), data })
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
        for t in TYPES.iter().filter(|t| t.schema == Schema::Own) {
            let schema: Value = serde_json::from_str(&std::fs::read_to_string(root.join(format!("{}.json", t.name)))?)?;
            assert_eq!(schema.get("$id").and_then(Value::as_str), Some(format!("{SCHEMAS}/{}.json", t.name).as_str()));
            assert_eq!(schema.get("additionalProperties"), Some(&Value::Bool(false)), "{} is closed", t.name);
            let event = envelope(t.name, "i.1.opened", "urn:fms:input:x", "i", "2026-11-29T00:00:00Z", json!({}), None)?;
            assert_eq!(at(&event, "dataclassification"), Some("internal"));
            assert_eq!(event.get("dataschema"), schema.get("$id"));
            assert_eq!(event.get("partitionkey"), event.get("subject"));
        }
        assert!(envelope("de.fms.incident.reopened", "x", "s", "i", "t", json!({}), None).is_err());
        Ok(())
    }

    /// The profile types carry the umbrella catalogue's classification and the profile URN.
    #[test]
    fn profile_types_carry_the_catalogue_classification() -> Result {
        let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../crates/fms-adapters/tests/fixtures/flex");
        let order: Value = serde_json::from_str(&std::fs::read_to_string(fixtures.join("flex-order@1.example.json"))?)?;
        let reference = order.get("client_reference").and_then(Value::as_str).ok_or("no client_reference")?;
        let cause = Cause { correlation_id: "c-1", causation_id: "offer-7" };
        let e = envelope("de.fms.flex.order.sent", "m-1", "urn:fms", reference, "2026-11-30T10:00:00Z", order.clone(), Some(&cause))?;
        assert_eq!((at(&e, "dataschema"), at(&e, "dataclassification")), (Some("urn:open-utility-stack:flex-order:1"), Some("confidential")));
        assert_eq!((at(&e, "dataregulation"), at(&e, "causationid")), (None, Some("offer-7")));
        let e = envelope("de.fms.flex.request.sent", "m-0", "urn:fms", "cp", "2026-11-30T10:00:00Z", json!({}), None)?;
        assert_eq!((at(&e, "dataclassification"), e.get("correlationid")), (Some("internal"), None));
        let e = envelope("de.fms.erasure.confirmed", "e/fms", "urn:fms", "party-1", "2026-11-30T10:00:00Z", json!({}), None)?;
        let personal = (at(&e, "dataclassification"), at(&e, "dataregulation"), at(&e, "datacategory"));
        assert_eq!(personal, (Some("confidential"), Some("GDPR"), Some("standard")));
        assert_eq!(at(&e, "dataschema"), Some("urn:open-utility-stack:erasure:1#/$defs/Confirmation"));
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
