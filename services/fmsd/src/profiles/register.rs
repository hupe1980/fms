//! `flex-register@1`: the grid operator's registers of flexibility service providers and their
//! controllable units, as one document. The operator keeps it (until a national register
//! replaces it); FMS checks it and serves each provider only its own entry and units.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub use crate::profiles::profile::Error;
use crate::profiles::profile::Result;

/// What a provider or unit is prequalified for, by whom, from and until when.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs, reason = "fields as the profile names them")]
pub struct Qualification {
    pub product: String,
    pub valid_from: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub valid_until: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
}

/// A flexibility service provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs, reason = "fields as the profile names them")]
pub struct Provider {
    pub id: String,
    pub name: String,
    pub uftp_domain: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registered_on: Option<String>,
    pub products: Vec<Qualification>,
}

/// A controllable unit and the provider that markets it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs, reason = "fields as the profile names them")]
pub struct Unit {
    pub id: String,
    pub provider: String,
    /// The Marktlokation, Redispatch TR-ID and congestion point, as the profile spells them.
    pub connection: Map<String, Value>,
    pub technology: String,
    pub max_consumption: i64,
    pub max_feed_in: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline: Option<String>,
    pub products: Vec<Qualification>,
}

/// The `flex-register@1` document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs, reason = "fields as the profile names them")]
pub struct Register {
    pub profile: String,
    pub operator: String,
    pub as_of: String,
    pub providers: Vec<Provider>,
    pub units: Vec<Unit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extensions: Option<Map<String, Value>>,
}

/// The register in `data`, checked: closed fields, unique provider and unit ids, every unit's
/// provider listed, and no qualification that ends before it starts.
///
/// # Errors
/// The first of those that does not hold, naming the field.
pub fn read(data: Value) -> Result<Register> {
    let r: Register = serde_json::from_value(data).map_err(|e| Error::new("register", e.to_string()))?;
    if r.profile != "flex-register@1" {
        return Err(Error::new("profile", format!("{:?} is not flex-register@1", r.profile)));
    }
    let mut providers = BTreeSet::new();
    for (i, p) in r.providers.iter().enumerate() {
        if !providers.insert(p.id.as_str()) {
            return Err(Error::new(format!("providers[{i}].id"), format!("{} is listed twice", p.id)));
        }
        dates(&p.products, &format!("providers[{i}]"))?;
    }
    let mut units = BTreeSet::new();
    for (i, u) in r.units.iter().enumerate() {
        if !units.insert(u.id.as_str()) {
            return Err(Error::new(format!("units[{i}].id"), format!("{} is listed twice", u.id)));
        }
        if !providers.contains(u.provider.as_str()) {
            return Err(Error::new(format!("units[{i}].provider"), format!("{} is not a listed provider", u.provider)));
        }
        dates(&u.products, &format!("units[{i}]"))?;
    }
    Ok(r)
}

fn dates(products: &[Qualification], at: &str) -> Result<()> {
    for (j, q) in products.iter().enumerate() {
        // ISO dates order as text.
        if q.valid_until.as_deref().is_some_and(|until| until < q.valid_from.as_str()) {
            return Err(Error::new(format!("{at}.products[{j}]"), "ends before it starts"));
        }
    }
    Ok(())
}

impl Register {
    /// What `provider` may see: its own entry and its own units, still a `flex-register@1`.
    /// `None` when the register does not list it.
    #[must_use]
    pub fn view(&self, provider: &str) -> Option<Register> {
        let own = self.providers.iter().find(|p| p.id == provider)?.clone();
        Some(Register {
            profile: self.profile.clone(),
            operator: self.operator.clone(),
            as_of: self.as_of.clone(),
            providers: vec![own],
            units: self.units.iter().filter(|u| u.provider == provider).cloned().collect(),
            extensions: None,
        })
    }
}
