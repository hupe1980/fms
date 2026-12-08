//! Minimal receiver-side observations. Both capture and offline import use this format.
use fms_core::model::SrId;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Maximum committed rows in one receiver transcript.
pub const MAX_ROWS: usize = 32768;
/// Maximum bytes in one receiver transcript.
pub const MAX_BYTES: usize = 8 * 1024 * 1024;
/// Maximum bytes in one imported line.
pub const MAX_LINE: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
/// Operation admitted at the receiver.
pub enum Operation {
    /// Ordered ceiling in whole watts.
    Limit {
        /// Integer watts.
        watts: u32,
    },
    /// Return to regular operation.
    Release {},
}

impl Operation {
    /// Parse a wire ceiling expressed in decimal kilowatts without rounding.
    pub fn limit(kw: &str) -> Option<Self> {
        let (whole, fraction) = kw.split_once('.').unwrap_or((kw, ""));
        if kw.is_empty() || whole.len() > 6 || fraction.len() > 3 || kw.ends_with('.') || !whole.bytes().chain(fraction.bytes()).all(|c| c.is_ascii_digit()) {
            return None;
        }
        let digits = format!("{whole}{fraction:0<3}");
        Some(Self::Limit { watts: digits.parse().ok()? })
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
/// Versioned observation of an order admitted by a receiver.
pub struct Observation {
    /// Transcript format version.
    pub version: u8,
    /// UUID of the admitted order.
    pub order_reference: Uuid,
    /// Commissioned resource identifier.
    pub resource: String,
    /// Operation observed at admission.
    pub operation: Operation,
    /// Time of admission on the receiver clock.
    pub received_at: Timestamp,
}

impl Observation {
    /// Check the supported version, resource identifier and representable ceiling.
    pub fn valid(&self) -> bool {
        self.version == 1 && self.resource.parse::<SrId>().is_ok() && !matches!(self.operation, Operation::Limit {watts} if watts > 999_999_999)
    }
}

impl std::fmt::Display for Operation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Limit { watts } => write!(f, "limit {watts} W"),
            Self::Release {} => f.write_str("release"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_ceiling_preserves_each_watt_and_rejects_unrepresentable_values() {
        for (wire, watts) in [("0", 0), (".1", 100), ("1.01", 1010), ("7.560", 7560), ("999999.999", 999999999)] {
            assert_eq!(Operation::limit(wire), Some(Operation::Limit { watts }));
        }
        for wire in ["", ".", "1.", "1.0001", "-1", "NaN", "1000000", "1e3"] {
            assert_eq!(Operation::limit(wire), None);
        }
    }
}
