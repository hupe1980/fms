//! CloudEvents of a declared [`EventType`], built and opened on cloudevents-kit: an event that
//! leaves carries its type's `dataschema`, a classification no lower than the type's, the
//! subject as partition key and who caused it; an event that arrives is read within
//! cloudevents-kit's limits and checked against the type it is opened as.
//!
//! ```
//! use fms_events::{INCIDENT_OPENED, envelope::{Actor, Envelope, open_as}};
//!
//! let at: jiff::Timestamp = "2026-12-08T09:30:00Z".parse().unwrap();
//! let data = serde_json::json!({"incident_id": "i-1", "feeder": "F1", "source_mode": "replay",
//!     "url": "https://fms.example/incidents/i-1"});
//! let event = Envelope::new(&INCIDENT_OPENED, "i-1.7.opened", "urn:fms:replay:ab", "i-1", at, data, Actor::Service)
//!     .build()
//!     .unwrap();
//! let bytes = cloudevents_kit::json::to_vec(&event);
//! let opened = open_as(&INCIDENT_OPENED, &bytes).unwrap();
//! assert_eq!(opened.subject(), Some("i-1"));
//! assert!(open_as(&fms_events::INCIDENT_RESOLVED, &bytes).is_err());
//! ```
use crate::{Classification, EventType};
use alloc::{
    borrow::ToOwned,
    format,
    string::{String, ToString},
};
use cloudevents_kit::{Classifications, Data, Profile, ext::CLASSIFICATION_LEVELS};
pub use cloudevents_kit::{Event, Refusal};

/// Who caused an event (auth context extension): a person, named by `authid`, or the service
/// on its own, which names nobody.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Actor {
    /// A person who ran a command: `authtype: user`, `authid`.
    Person(String),
    /// The service itself, such as an incident it observed.
    Service,
}

impl Actor {
    /// The longest `authid` accepted, in bytes.
    pub const MAX_ID: usize = 128;

    /// A person named by `id`: 1 to 128 bytes, printable, not only space.
    pub fn person(id: &str) -> Result<Actor, String> {
        if id.trim().is_empty() || id.len() > Self::MAX_ID || id.chars().any(char::is_control) {
            return Err(format!("give who acts, 1 to {} printable characters", Self::MAX_ID));
        }
        Ok(Actor::Person(id.to_owned()))
    }
}

/// What caused an event (correlation extension).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cause<'a> {
    /// The conversation it belongs to.
    pub correlation_id: &'a str,
    /// The event that caused it.
    pub causation_id: &'a str,
}

/// An event of a declared type being built. Everything the type requires is an argument of
/// [`Envelope::new`]; the rest are optional.
#[derive(Debug, Clone)]
pub struct Envelope<'a> {
    ty: &'a EventType,
    id: String,
    source: String,
    subject: String,
    time: jiff::Timestamp,
    data: serde_json::Value,
    actor: Actor,
    classification: Classification,
    cause: Option<Cause<'a>>,
    traceparent: Option<String>,
}

impl<'a> Envelope<'a> {
    /// An event of type `ty` about `subject` (also its partition key), at `time`, with JSON
    /// `data`, caused by `actor`.
    pub fn new(
        ty: &'a EventType,
        id: impl Into<String>,
        source: impl Into<String>,
        subject: impl Into<String>,
        time: jiff::Timestamp,
        data: serde_json::Value,
        actor: Actor,
    ) -> Self {
        Envelope {
            ty,
            id: id.into(),
            source: source.into(),
            subject: subject.into(),
            time,
            data,
            actor,
            classification: ty.classification,
            cause: None,
            traceparent: None,
        }
    }

    /// Classify this event higher than its type requires. A lower level is refused.
    pub fn classification(mut self, level: Classification) -> Result<Self, Refusal> {
        if level < self.ty.classification {
            return Err(Refusal::Invalid { attribute: "dataclassification".into(), reason: "is below the level its type requires" });
        }
        self.classification = level;
        Ok(self)
    }

    /// The conversation and the event that caused this one.
    pub fn cause(mut self, cause: Cause<'a>) -> Self {
        self.cause = Some(cause);
        self
    }

    /// The W3C `traceparent` of the span that made it.
    pub fn traceparent(mut self, traceparent: impl Into<String>) -> Self {
        self.traceparent = Some(traceparent.into());
        self
    }

    /// The CloudEvent, checked by cloudevents-kit.
    pub fn build(self) -> Result<Event, Refusal> {
        let mut b = Event::builder(self.id, self.source, self.ty.name)
            .dataschema(self.ty.dataschema)
            .subject(self.subject.clone())
            .partitionkey(self.subject)
            .time(self.time)
            .datacontenttype("application/json")
            .data(Data::json(&self.data)?)
            .dataclassification(self.classification.as_str());
        if let Some(p) = self.ty.personal {
            b = b.dataregulation(&["GDPR"]).datacategory(p.as_str());
        }
        if let Some(c) = self.cause {
            b = b.correlationid(c.correlation_id).causationid(c.causation_id);
        }
        if let Actor::Person(id) = self.actor {
            b = b.authtype("user").authid(id);
        }
        if let Some(t) = self.traceparent {
            b = b.traceparent(t);
        }
        b.build()
    }
}

/// The classification levels, regulations and categories fms knows; any other is refused.
pub const KNOWN: Classifications =
    Classifications { levels: CLASSIFICATION_LEVELS, regulations: &["GDPR"], categories: &["standard", "sensitive", "special-category"] };

/// `event` as one structured JSON CloudEvent (`application/cloudevents+json`).
pub fn to_json(event: &Event) -> alloc::vec::Vec<u8> {
    cloudevents_kit::json::to_vec(event)
}

/// What every event fms reads carries: a classification it knows.
const READ: Profile = Profile::new().classification(KNOWN);

/// What every fms event carries besides.
const FMS: Profile = Profile::new().require(&["time", "subject", "partitionkey", "dataschema"]).classification(KNOWN);

/// Read `bytes`, one structured JSON CloudEvent, within cloudevents-kit's default limits, and
/// refuse it without a classification or with one fms does not know. Select what to do with
/// it by its `dataschema`, never by its sender or `type`.
pub fn open(bytes: &[u8]) -> Result<Event, Refusal> {
    let event = cloudevents_kit::json::from_slice(bytes)?;
    READ.check(&event)?;
    Ok(event)
}

/// Read `bytes` as an event of type `ty`: its type and `dataschema` are `ty`'s, it has a
/// time, subject and partition key, and its classification is known and no lower than `ty`'s.
pub fn open_as(ty: &EventType, bytes: &[u8]) -> Result<Event, Refusal> {
    let event = open(bytes)?;
    check(ty, &event)?;
    Ok(event)
}

/// The checks of [`open_as`] on an event already read.
pub fn check(ty: &EventType, event: &Event) -> Result<(), Refusal> {
    if event.ty() != ty.name {
        return Err(Refusal::Unknown { attribute: "type".into(), value: event.ty().into() });
    }
    FMS.check(event)?;
    if event.dataschema() != Some(ty.dataschema) {
        return Err(Refusal::Unknown { attribute: "dataschema".into(), value: event.dataschema().unwrap_or_default().into() });
    }
    let level = event.classification()?.and_then(|c| Classification::parse(c.level));
    if level.is_none_or(|l| l < ty.classification) {
        return Err(Refusal::Invalid { attribute: "dataclassification".into(), reason: "is below the level its type requires" });
    }
    Ok(())
}

/// `refusal` as one line that starts with the attribute it concerns, when it concerns one.
pub fn explain(refusal: &Refusal) -> String {
    match refusal.attribute() {
        Some(a) if !refusal.to_string().starts_with(a) => format!("{a}: {refusal}"),
        _ => refusal.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{INCIDENT_OPENED, INCIDENT_RESOLVED, PersonalData};
    use alloc::vec::Vec;

    fn at() -> jiff::Timestamp {
        jiff::Timestamp::from_second(1_765_186_200).unwrap_or_default()
    }

    fn opened(actor: Actor) -> Envelope<'static> {
        Envelope::new(&INCIDENT_OPENED, "i-1.7.opened", "urn:fms:replay:ab", "i-1", at(), serde_json::json!({"incident_id": "i-1"}), actor)
    }

    #[test]
    fn an_event_carries_what_its_type_declares() -> Result<(), Refusal> {
        let e = opened(Actor::Service).build()?;
        assert_eq!((e.dataschema(), e.subject(), e.partitionkey()), (Some(INCIDENT_OPENED.dataschema), Some("i-1"), Some("i-1")));
        let c = e.classification()?.ok_or(Refusal::NotACloudEvent)?;
        assert_eq!((c.level, c.regulation, c.category), ("internal", None, None));
        assert!(e.extension("authid").is_none(), "the service names no person");
        let e = opened(Actor::person("jana.schulz").map_err(|_| Refusal::NotACloudEvent)?)
            .cause(Cause { correlation_id: "c-1", causation_id: "x-1" })
            .classification(Classification::Confidential)?
            .build()?;
        assert_eq!(e.extension("authid").and_then(|v| v.as_str()), Some("jana.schulz"));
        assert_eq!(e.classification()?.map(|c| c.level), Some("confidential"));
        Ok(())
    }

    #[test]
    fn a_lower_classification_is_refused() {
        assert!(opened(Actor::Service).classification(Classification::Public).is_err());
        let personal = EventType { personal: Some(PersonalData::Standard), classification: Classification::Confidential, ..INCIDENT_OPENED };
        let e = Envelope::new(&personal, "x", "urn:fms", "s", at(), serde_json::json!({}), Actor::Service).build();
        let c = e.as_ref().ok().and_then(|e| e.classification().ok().flatten()).map(|c| (c.level, c.regulation, c.category));
        assert_eq!(c, Some(("confidential", Some("GDPR"), Some("standard"))));
    }

    #[test]
    fn open_as_refuses_another_type_and_what_is_missing() -> Result<(), Refusal> {
        let bytes = cloudevents_kit::json::to_vec(&opened(Actor::Service).build()?);
        assert_eq!(open_as(&INCIDENT_OPENED, &bytes)?.id(), "i-1.7.opened");
        assert_eq!(open_as(&INCIDENT_RESOLVED, &bytes).err().as_ref().and_then(Refusal::attribute), Some("type"));
        let mut v: serde_json::Value = serde_json::from_slice(&bytes).map_err(|_| Refusal::NotACloudEvent)?;
        for (name, refused) in [("time", "time"), ("partitionkey", "partitionkey"), ("dataclassification", "dataclassification")] {
            let mut e = v.clone();
            e.as_object_mut().map(|o| o.remove(name));
            let bytes = serde_json::to_vec(&e).map_err(|_| Refusal::NotACloudEvent)?;
            assert_eq!(open_as(&INCIDENT_OPENED, &bytes).err().as_ref().and_then(Refusal::attribute), Some(refused), "{name}");
        }
        if let Some(o) = v.as_object_mut() {
            o.insert("dataclassification".into(), "public".into());
        }
        let low = serde_json::to_vec(&v).map_err(|_| Refusal::NotACloudEvent)?;
        assert!(explain(&open_as(&INCIDENT_OPENED, &low).err().ok_or(Refusal::NotACloudEvent)?).starts_with("dataclassification"));
        Ok(())
    }

    #[test]
    fn an_oversized_event_is_refused_before_it_is_read() {
        let mut big: Vec<u8> = b"{\"specversion\":\"1.0\",\"data\":\"".to_vec();
        big.resize(2 << 20, b'x');
        big.extend_from_slice(b"\"}");
        assert_eq!(open_as(&INCIDENT_OPENED, &big).err().map(|r| r.code()), Some("too-large"));
    }
}
