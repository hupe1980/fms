//! The events fms emits about itself: their names, `dataschema`, classification and JSON
//! Schemas, so a consumer reads them with types instead of strings.
//!
//! Without features the crate is `no_std` and has no dependencies:
//!
//! ```
//! let t = fms_events::find("de.fms.incident.opened").unwrap();
//! assert_eq!(t.classification, fms_events::Classification::Internal);
//! assert_eq!(t.personal, None);
//! assert!(t.dataschema.ends_with("/v1/de.fms.incident.opened.json"));
//! assert!(fms_events::schema(t).unwrap().contains("\"additionalProperties\": false"));
//! ```
//!
//! With `envelope`, [`envelope`] builds and opens them as CloudEvents on cloudevents-kit.
#![no_std]

#[cfg(feature = "envelope")]
extern crate alloc;
#[cfg(feature = "envelope")]
pub mod envelope;

/// Where the schemas are published, major version in the path.
pub const SCHEMAS: &str = "https://hupe1980.github.io/fms/schemas/events/v1";

/// The CloudEvents data classification extension's levels, lowest first, so a level can be
/// compared with the one a type requires.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Classification {
    /// Anyone may read it.
    Public,
    /// Inside the organisation: a feeder incident, a flexibility request.
    Internal,
    /// Need to know: commercial documents, anything about one connection in a home.
    Confidential,
    /// The narrowest circle.
    Restricted,
}

impl Classification {
    /// Every level, lowest first.
    pub const ALL: [Classification; 4] = [Self::Public, Self::Internal, Self::Confidential, Self::Restricted];

    /// The attribute value: `public`, `internal`, `confidential` or `restricted`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Internal => "internal",
            Self::Confidential => "confidential",
            Self::Restricted => "restricted",
        }
    }

    /// The level an attribute value names; an unknown value is `None`, and a reader refuses it.
    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.as_str() == value)
    }
}

/// The GDPR category of an event about a person (`dataregulation: GDPR`, `datacategory`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PersonalData {
    /// Personal data (Art. 4(1) GDPR): a connection in a home.
    Standard,
    /// Data a stack profile treats with extra care.
    Sensitive,
    /// Art. 9 GDPR.
    SpecialCategory,
}

impl PersonalData {
    /// The `datacategory` value.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Sensitive => "sensitive",
            Self::SpecialCategory => "special-category",
        }
    }
}

/// One event type: what it is called, which schema its data follows and how it is classified.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EventType {
    /// The CloudEvents `type`, such as `de.fms.incident.opened`.
    pub name: &'static str,
    /// The `dataschema`: an absolute URI without a fragment.
    pub dataschema: &'static str,
    /// The lowest classification an event of this type may carry.
    pub classification: Classification,
    /// Whether it is about a person, and in which GDPR category.
    pub personal: Option<PersonalData>,
}

/// fms opened an incident on a feeder: a congestion it established or a fault in its own
/// operation. Subject and partition key: the incident's id.
pub const INCIDENT_OPENED: EventType = EventType {
    name: "de.fms.incident.opened",
    dataschema: "https://hupe1980.github.io/fms/schemas/events/v1/de.fms.incident.opened.json",
    classification: Classification::Internal,
    personal: None,
};

/// An incident ended. Subject and partition key: the incident's id.
pub const INCIDENT_RESOLVED: EventType = EventType {
    name: "de.fms.incident.resolved",
    dataschema: "https://hupe1980.github.io/fms/schemas/events/v1/de.fms.incident.resolved.json",
    classification: Classification::Internal,
    personal: None,
};

/// Every type fms declares here. A service that also speaks a profile adds its own types.
pub const ALL: [EventType; 2] = [INCIDENT_OPENED, INCIDENT_RESOLVED];

/// The type called `name`.
pub fn find(name: &str) -> Option<&'static EventType> {
    ALL.iter().find(|t| t.name == name)
}

/// The JSON Schema text of one of [`ALL`]: closed, draft 2020-12, its `$id` the type's
/// `dataschema`.
pub fn schema(t: &EventType) -> Option<&'static str> {
    match t.name {
        "de.fms.incident.opened" => Some(include_str!("../schemas/v1/de.fms.incident.opened.json")),
        "de.fms.incident.resolved" => Some(include_str!("../schemas/v1/de.fms.incident.resolved.json")),
        _ => None,
    }
}
