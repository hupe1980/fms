//! `erasure@1` as FMS consumes it (umbrella N6; Art. 17(2) and 19 GDPR): another role erased a
//! person and names them by references FMS received. FMS holds connections, not people, so it
//! matches by id, and it gives a final `erasure@1#/$defs/Confirmation` only when that answer
//! is true. Where a person has to act first, it answers `pending` at once, with the date the
//! final answer follows by, and says what the person has to do.
//!
//! The evidence log is a hash chain and is never rewritten (constitution VIII). FMS erases the
//! mapping, not the chained record: once no export ties a connection id to its premises, a
//! reduction in the log names a connection FMS can no longer link to anyone.
//!
//! | What FMS holds | Answer |
//! |---|---|
//! | a connection in an export | `pending` until a person removes it from the export, then the final answer |
//! | a reduction that ended at most two years ago | `retained` until two years after the last one ended (BK6-22-300 Anlage 1 Ziffer 7.1 b, 7.3) |
//! | only older reductions | `anonymised`: the chained records keep a connection id with no mapping |
//! | nothing | `none-held` |
//!
//! The module reads and returns documents; fmsd selects the event and builds the envelope.

use fms::time::local_date;
use jiff::{Timestamp, ToSpan, civil::Date};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub use crate::profiles::profile::Error;
use crate::profiles::profile::Result;

/// How long a person has to act before the final answer: the month of Art. 12(3) GDPR.
pub const ANSWER_WITHIN_MONTHS: i8 = 1;

/// How long BK6-22-300 Anlage 1 Ziffer 7.3 keeps the documentation of a reduction.
pub const RETENTION_YEARS: i16 = 2;

const CATEGORY: &str = "§ 14a control evidence: addressee, intensity and duration of each reduction";
const NORM: &str = "Art. 17(3)(b) GDPR with BK6-22-300 Anlage 1 Ziffer 7.1 b and 7.3";

/// What a reference names. A DSO meets a person as a `metering-point` (Marktlokation,
/// Messlokation), a `unit` (a controllable resource, an EMS target) or a `device` (a
/// controllable device's identifier, a meter serial).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[allow(missing_docs, reason = "the profile's own enumeration")]
pub enum Kind {
    Party,
    Account,
    Contract,
    Lead,
    Occupancy,
    Job,
    MeteringPoint,
    Unit,
    Device,
    Other,
}

/// A reference consumers know the person by; never a name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reference {
    /// What it names.
    pub kind: Kind,
    /// The emitter's id.
    pub id: String,
    /// Whose id it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheme: Option<String>,
}

/// Why the person's data was erased.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[allow(missing_docs, reason = "the profile's own enumeration")]
pub enum Basis {
    Request,
    RetentionEnded,
    ConsentWithdrawn,
    Objection,
    Order,
    Other,
}

/// What is kept, under which norm, until when.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Retained {
    /// What is kept.
    pub category: String,
    /// The norm that requires keeping it.
    pub basis: String,
    /// The last day it is kept.
    pub until: Date,
}

/// The `erasure@1` document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs, reason = "fields as the profile names them")]
pub struct Erasure {
    pub profile: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_reference: Option<String>,
    pub subject: Reference,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also_known_as: Vec<Reference>,
    pub basis: Basis,
    pub erased_at: Timestamp,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub retained: Vec<Retained>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm_to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extensions: Option<Map<String, Value>>,
}

impl Erasure {
    /// `subject` and every `also_known_as` reference.
    pub fn references(&self) -> impl Iterator<Item = &Reference> {
        std::iter::once(&self.subject).chain(&self.also_known_as)
    }
}

/// The consumer's answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[allow(missing_docs, reason = "the profile's own enumeration")]
pub enum Outcome {
    Erased,
    Anonymised,
    NoneHeld,
    Retained,
    /// Received; a person must still act, and the final answer follows by `expected_by`.
    Pending,
}

/// The `erasure@1#/$defs/Confirmation` document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs, reason = "fields as the profile names them")]
pub struct Confirmation {
    pub profile: String,
    pub subject: Reference,
    pub erasure: String,
    pub consumer: String,
    pub done_at: Timestamp,
    pub outcome: Outcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retained: Option<Vec<Retained>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_by: Option<Date>,
}

/// The `erasure@1` document an event carries.
///
/// # Errors
/// Data that `erasure@1` does not allow: an unknown field, a blank or overlong reference id, a
/// scheme that is not a lowercase name.
pub fn read(data: Value) -> Result<Erasure> {
    let erasure: Erasure = serde_json::from_value(data).map_err(|e| Error::new("data", e.to_string()))?;
    if erasure.profile != "erasure@1" {
        return Err(Error::new("profile", format!("{:?} is not erasure@1", erasure.profile)));
    }
    for (i, r) in erasure.references().enumerate() {
        let field = if i == 0 { "subject".to_owned() } else { format!("also_known_as[{}]", i - 1) };
        if r.id.trim().is_empty() || r.id.chars().count() > 160 {
            return Err(Error::new(format!("{field}.id"), "must hold 1 to 160 characters, not only spaces"));
        }
        if let Some(s) = &r.scheme
            && !scheme(s)
        {
            return Err(Error::new(format!("{field}.scheme"), format!("{s:?} is not a lowercase scheme name of at most 32 characters")));
        }
    }
    Ok(erasure)
}

fn scheme(s: &str) -> bool {
    let mut chars = s.chars();
    s.len() <= 32 && chars.next().is_some_and(|c| c.is_ascii_lowercase()) && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// One thing FMS holds about a matched reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Holding {
    /// A reference names this premises in the export: the premises itself, one of its control
    /// targets or market resources, devices or device operators, or a reading target.
    Export {
        /// The export file.
        export: String,
        /// The premises id.
        premises: String,
    },
    /// The evidence log holds a reduction of the connection that ended at `ended`. Ziffer 7.3
    /// keeps each measure two years after it, so every reduction is one holding.
    Evidence {
        /// The log file.
        log: String,
        /// The matched connection id.
        connection: String,
        /// When the reduction ended.
        ended: Timestamp,
    },
}

/// What a person must do before FMS can confirm.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "action", rename_all = "kebab-case")]
pub enum Action {
    /// Remove the premises from the export, or retire the export.
    RemoveFromExport {
        /// The export file.
        export: String,
        /// The premises id.
        premises: String,
    },
}

/// FMS's answer to one erasure.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    /// A final confirmation that is true.
    Confirm(Confirmation),
    /// A person must act first: the `pending` confirmation to send at once, and what must
    /// happen before the final one.
    Act {
        /// `outcome: pending` with `expected_by`.
        pending: Confirmation,
        /// What the person has to do.
        actions: Vec<Action>,
    },
}

/// The answer to the erasure event `erasure_id`, given what FMS `holds` for its references, as
/// `consumer` at `done_at`. The retention is counted in German civil dates, and a `pending`
/// answer expects the final one [`ANSWER_WITHIN_MONTHS`] after `done_at`'s German date.
///
/// # Errors
/// An event id of more than the 256 characters a confirmation can name (CE-1).
pub fn answer(erasure: &Erasure, erasure_id: &str, holds: &[Holding], consumer: &str, done_at: Timestamp) -> Result<Answer> {
    if erasure_id.trim().is_empty() || erasure_id.len() > 256 {
        return Err(Error::new("id", "a confirmation names the erasure event by an id of 1 to 256 characters"));
    }
    let today = local_date(done_at);
    let mut actions = Vec::new();
    let (mut until, mut expired) = (None::<Date>, false);
    for h in holds {
        match h {
            Holding::Export { export, premises } => actions.push(Action::RemoveFromExport { export: export.clone(), premises: premises.clone() }),
            Holding::Evidence { ended, .. } => {
                let kept = local_date(*ended).checked_add(RETENTION_YEARS.years()).unwrap_or(Date::MAX);
                if kept >= today {
                    until = until.max(Some(kept));
                } else {
                    expired = true;
                }
            }
        }
    }
    let confirmation = |outcome, retained, expected_by| Confirmation {
        profile: "erasure@1".into(),
        subject: erasure.subject.clone(),
        erasure: erasure_id.into(),
        consumer: consumer.into(),
        done_at,
        outcome,
        retained,
        expected_by,
    };
    if !actions.is_empty() {
        let by = today.checked_add(ANSWER_WITHIN_MONTHS.months()).unwrap_or(Date::MAX);
        return Ok(Answer::Act { pending: confirmation(Outcome::Pending, None, Some(by)), actions });
    }
    let retained = until.map(|until| vec![Retained { category: CATEGORY.into(), basis: NORM.into(), until }]);
    let outcome = match (&retained, expired) {
        (Some(_), _) => Outcome::Retained,
        (None, true) => Outcome::Anonymised,
        (None, false) => Outcome::NoneHeld,
    };
    Ok(Answer::Confirm(confirmation(outcome, retained, None)))
}
