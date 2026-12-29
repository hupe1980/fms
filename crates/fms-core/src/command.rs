//! What the engine sends: commands and releases, each with the reason it was sent.

use crate::model::{ConnectionId, NodeId};
use crate::rules::Regime;
use crate::state::{CongestionKind, Estimate, Reading};
use crate::units::Kw;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

/// Correlates a command with its acknowledgement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct MessageId(pub u64);

/// Electrical channel observed by a meter or RTU.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReadingTarget {
    /// Net consumption at this electrical connection.
    Connection(ConnectionId),
    /// Power flow through this transformer or line.
    Asset(String),
    /// Voltage of this phase at the station's low-voltage busbar.
    Busbar(crate::phases::Phase),
}

/// A measurement a decision was computed from.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct InputRef {
    /// Meter or RTU.
    pub source: String,
    /// When it measured.
    pub at: Timestamp,
    /// The electrical channel measured at that instant.
    pub target: ReadingTarget,
}

impl InputRef {
    /// Identify one channel from the original measurement.
    pub fn from_reading(source: &str, at: Timestamp, reading: &Reading) -> Self {
        let target = match reading {
            Reading::Connection { connection, .. } => ReadingTarget::Connection(connection.clone()),
            Reading::Asset { asset, .. } => ReadingTarget::Asset(asset.clone()),
            Reading::Busbar { phase, .. } => ReadingTarget::Busbar(*phase),
        };
        Self { source: source.to_owned(), at, target }
    }
}

/// Why a command was sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Cause {
    /// To relieve a congestion the grid state shows.
    Relieve,
    /// To renew a reduction that is still necessary before it expires.
    Renew,
    /// On planning data, under the präventiv regime.
    Plan,
    /// A stepwise return towards release (Ziff. 4.3).
    Restore,
    /// An operator's instruction.
    Operator,
}

/// The station's low-voltage busbar on one phase, as measured.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BusbarVoltage {
    /// The phase: the lowest of the three.
    pub phase: crate::phases::Phase,
    /// Its voltage to neutral, p.u. of nominal.
    pub pu: f64,
}

/// The justification every command carries. There is no command without one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reason {
    /// Why.
    pub cause: Cause,
    /// Thermal asset ID, voltage controller class, or operator attribution.
    pub asset: String,
    /// Thermal or voltage.
    pub kind: CongestionKind,
    /// Topology node used for the voltage estimate, when recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voltage_node: Option<NodeId>,
    /// The measured busbar the voltage was reckoned from. `None`: from a busbar at nominal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub busbar: Option<BusbarVoltage>,
    /// The operating threshold (kW or p.u.).
    pub limit: f64,
    /// The estimate that justified it.
    pub estimate: Estimate,
    /// Required relief in the same unit as the threshold: kW for thermal, p.u. for voltage.
    pub needed: f64,
    /// The measurements behind the estimate.
    pub inputs: Vec<InputRef>,
    /// The rule set it was computed under.
    pub rule_set: String,
    /// Who, for an operator instruction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    /// Free text, for an operator instruction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The curtailment rule the depth was shared by, when the operator configured one other than
    /// fms's default ([`crate::curtail::Curtailment::label`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curtailment: Option<String>,
}

/// Membership that justified an offline commissioned order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Assignment {
    /// Electrical premises at which the load is measured.
    pub premises: ConnectionId,
    /// Assigned market resource, when the inventory contains an SR-ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource: Option<crate::model::SrId>,
    /// How the target receives its limit.
    pub mode: crate::model::ControlMode,
    /// Eligible legal units at the time of issue.
    pub units: Vec<crate::model::SteuVe>,
    /// Calculation and Annex 1 clause.
    pub calculation: String,
}

/// A limit on the SteuVE consumption of one connection, for a duration.
///
/// Only the engine makes one — `#[non_exhaustive]` keeps every other crate from writing a
/// `Command { .. }` literal, and the engine builds `limit` and `floor` from a
/// [`crate::rules::Limit`], so a command never carries a value below its floor. Deserializing a
/// command reads an evidence record back; the engine never takes a `Command` as input.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Command {
    /// Correlation id.
    pub msg: MessageId,
    /// The steuerbare Ressource.
    pub connection: ConnectionId,
    /// Dated routing and floor evidence when issued against a commissioned target.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignment: Option<Box<Assignment>>,
    /// The commanded limit, never below `floor`.
    pub limit: Kw,
    /// The Mindestleistung it respects.
    pub floor: Kw,
    /// The engine wanted less and was held at the floor.
    #[serde(default)]
    pub at_floor: bool,
    /// In Direktansteuerung, the split per SteuVE.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub per_device: Vec<(String, Kw)>,
    /// Engine time when the original decision became available, preserved on retransmission.
    pub decided_at: Timestamp,
    /// When the limit expires by itself at the Steuerbox.
    pub valid_until: Timestamp,
    /// Under which regime.
    pub regime: Regime,
    /// Delivery attempt (1 for the first).
    pub attempt: u32,
    /// Why.
    pub reason: Reason,
}

/// The end of a reduction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Release {
    /// The original command’s dated assignment, retained when releasing its target.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignment: Option<Box<Assignment>>,
    /// Correlation id.
    pub msg: MessageId,
    /// The steuerbare Ressource.
    pub connection: ConnectionId,
    /// The asset that no longer needs it.
    pub asset: String,
    /// Node recorded by the voltage decision being released.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voltage_node: Option<NodeId>,
    /// The premises' estimated total power at release, in kW.
    pub projected: Estimate,
}
