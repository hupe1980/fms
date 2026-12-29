//! Connections, devices, and who is a steuerbare Verbrauchseinrichtung (SteuVE).

use crate::units::Kw;
use jiff::SignedDuration;
use jiff::civil::{Date, date};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;

/// Identifies a Netzanschluss in the DSO's master data.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ConnectionId(pub String);

impl fmt::Display for ConnectionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for ConnectionId {
    fn from(s: &str) -> Self {
        ConnectionId(s.to_owned())
    }
}

/// Identifies a node of the low-voltage topology.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct NodeId(pub String);

impl fmt::Display for NodeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for NodeId {
    fn from(s: &str) -> Self {
        NodeId(s.to_owned())
    }
}

/// The ID of a steuerbare Ressource (SR-ID, Codetyp `C`) and of a technische Ressource (TR-ID,
/// Codetyp `D`): rubo4e's, so the stack checks one Bildungsvorschrift in one place.
pub use rubo4e::identifiers::{SrId, TrId};

/// How the DSO reaches the SteuVE behind a connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ControlMode {
    /// Direktansteuerung: every SteuVE is addressed and owed its own minimum.
    Direct,
    /// One value for the whole connection, distributed by the customer's energy manager.
    Ems,
}

/// The kinds of device § 14a EnWG can make controllable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DeviceKind {
    /// A non-public charging point for electric vehicles.
    ChargingPoint,
    /// A heat pump, including its auxiliary heating element.
    HeatPump,
    /// Space cooling (Anlage zur Raumkühlung).
    Cooling,
    /// A battery storage system — only its charging is controllable.
    Storage,
}

impl DeviceKind {
    /// Heat pumps and cooling are each grouped behind one connection (Ziff. 2.4.2).
    #[must_use]
    pub fn is_thermal(self) -> bool {
        matches!(self, DeviceKind::HeatPump | DeviceKind::Cooling)
    }

    /// A short human label.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            DeviceKind::ChargingPoint => "wallbox",
            DeviceKind::HeatPump => "heat pump",
            DeviceKind::Cooling => "cooling",
            DeviceKind::Storage => "storage",
        }
    }
}

/// A device behind a connection.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Device {
    /// Verified participation start for commissioned inventory, including legacy transfers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub participates_from: Option<Date>,
    /// The device's operator (Betreiber), recorded in its eligibility evidence. Under
    /// [`Grouping::Operator`] only the heat pumps (or cooling units) of one operator form a group.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub operator: String,
    /// Identifier, unique within the connection.
    pub id: String,
    /// What it is.
    pub kind: DeviceKind,
    /// Netzanschlussleistung — for storage, the charging power.
    pub nominal: Kw,
    /// Commissioning date.
    pub commissioned: Date,
    /// An older device whose operator moved to the new § 14a rules.
    #[serde(default)]
    pub opted_in: bool,
    /// Exempt from participation (Ziff. 3.1.b: StVO § 35 Sonderrechte; heat pumps or cooling not
    /// serving living, office or common rooms).
    #[serde(default)]
    pub exempt: bool,
}

impl Device {
    pub(crate) fn active_from(&self) -> Option<Date> {
        if self.exempt {
            return None;
        }
        self.participates_from.map(|d| d.max(self.commissioned)).or_else(|| (self.opted_in || self.commissioned >= SCOPE_START).then_some(self.commissioned))
    }
}

/// From this date new devices must participate (Ziff. 3.1.b: commissioned after 31.12.2023).
pub const SCOPE_START: Date = date(2024, 1, 1);

/// The power above which a device — or a heat-pump or cooling group — is a SteuVE.
pub const THRESHOLD: Kw = Kw(4.2);

/// Which heat pumps (or cooling units) behind one connection count together (Ziff. 2.4.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Grouping {
    /// All of them, whoever operates them.
    Connection,
    /// Those of one operator: "Bei der Zusammenlegung erfolgt eine betreiberspezifische
    /// Betrachtung", for the Mindestleistung too (BNetzA, Fragen und Antworten zu § 14a EnWG).
    Operator,
}

/// One SteuVE: a single device, or a group of heat pumps (or of cooling units) behind one
/// connection, which counts as one (Ziff. 2.4.2, [`Grouping`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SteuVe {
    /// Exact physical member IDs. The display label may contain punctuation from the inventory.
    pub members: Vec<String>,
    /// The device id, or the group's ids joined by `+`.
    pub id: String,
    /// The kind.
    pub kind: DeviceKind,
    /// Its (summed) Netzanschlussleistung.
    pub nominal: Kw,
}

fn default_failsafe_for() -> SignedDuration {
    SignedDuration::from_hours(2)
}

/// A Netzanschluss behind which SteuVE may sit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Connection {
    /// The connection.
    pub id: ConnectionId,
    /// Its steuerbare Ressource in market communication, if one was issued.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource: Option<SrId>,
    /// Where it hangs in the topology.
    pub node: NodeId,
    /// Direct or EMS.
    pub mode: ControlMode,
    /// Netzbereich (NeBe-ID) for the publication.
    pub area: String,
    /// Five-digit postcode for the publication.
    pub postcode: String,
    /// The devices behind it (controllable or not).
    pub devices: Vec<Device>,
    /// Controlled by the Steuerbox relay alone: closed holds every SteuVE at its minimum.
    #[serde(default)]
    pub relay_only: bool,
    /// The limit the Steuerbox hands the EMS for a lost channel.
    #[serde(default)]
    pub failsafe: Option<Kw>,
    /// How long the EMS holds the failsafe before it is unbound (2–24 h).
    #[serde(default = "default_failsafe_for")]
    pub failsafe_for: SignedDuration,
    /// The connection's rating; a measurement above it is implausible.
    pub fuse: Kw,
}

impl Connection {
    /// The SteuVE behind this connection on `on`.
    ///
    /// A device takes part when it is one of the four kinds, not exempt, and commissioned from
    /// 2024 or opted in. Heat pumps form groups by `grouping`, and cooling units do; a group
    /// whose sum is above 4,2 kW is one SteuVE. Any other device above 4,2 kW is one SteuVE.
    #[must_use]
    pub fn steuve(&self, on: Date, grouping: Grouping) -> Vec<SteuVe> {
        let takes_part = |d: &&Device| d.active_from().is_some_and(|from| from <= on);
        let mut out = Vec::new();
        let mut groups: BTreeMap<(DeviceKind, &str), Vec<&Device>> = BTreeMap::new();
        for d in self.devices.iter().filter(takes_part).filter(|d| d.kind.is_thermal()) {
            let operator = if grouping == Grouping::Operator { d.operator.trim() } else { "" };
            groups.entry((d.kind, operator)).or_default().push(d);
        }
        for ((kind, _), mut group) in groups {
            group.sort_by(|a, b| a.id.cmp(&b.id));
            let nominal: Kw = group.iter().map(|d| d.nominal).sum();
            if nominal > THRESHOLD {
                let members: Vec<_> = group.iter().map(|d| d.id.clone()).collect();
                out.push(SteuVe { id: members.join("+"), members, kind, nominal });
            }
        }
        for d in self.devices.iter().filter(takes_part).filter(|d| !d.kind.is_thermal() && d.nominal > THRESHOLD) {
            out.push(SteuVe { id: d.id.clone(), members: vec![d.id.clone()], kind: d.kind, nominal: d.nominal });
        }
        out
    }

    /// The summed Netzanschlussleistung of its SteuVE on `on`.
    #[must_use]
    pub fn steuve_nominal(&self, on: Date, grouping: Grouping) -> Kw {
        self.steuve(on, grouping).iter().map(|d| d.nominal).sum()
    }
}
