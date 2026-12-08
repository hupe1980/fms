//! Timestamped meter and decision rows in an FMS feeder export.
use fms_core::command::InputRef;
use fms_core::prelude::*;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

/// Bundled mixed direct/EMS feeder export used for commissioning and protocol rehearsals.
pub const MIXED_FEEDER: &[u8] = include_bytes!("../fixtures/mixed-feeder.json");

/// Matching export with a corrected premises meter reading.
pub const MIXED_FEEDER_CORRECTED: &[u8] = include_bytes!("../fixtures/mixed-feeder-corrected.json");

/// One arrival in source order. Duplicate deliveries have the same row ID and event.
#[derive(Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Row {
    /// Source row identity within the feeder.
    pub id: String,
    /// Feeder named by the exporting system.
    pub feeder: String,
    /// Time when the row became available to the engine.
    pub arrived_at: Timestamp,
    /// Original meter sample or a decision tick.
    #[serde(deserialize_with = "fms_core::replay_json::event")]
    pub event: Event,
}

/// Engine input represented by a feeder export row.
#[derive(Deserialize, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Event {
    /// One observed value with its original source and sampling time.
    Measurement {
        /// Originating meter or gateway.
        source: String,
        /// Instant of measurement.
        at: Timestamp,
        /// Observed asset or premises value.
        reading: Reading,
    },
    /// A previously admitted observation was explicitly invalidated by its station.
    Withdraw {
        /// Identity of the cached reading to remove.
        observation: InputRef,
        /// Source quality or admission diagnostic.
        reason: String,
    },
    /// Evaluate the current feeder state.
    Tick,
}

impl Row {
    /// Apply a validated row at its arrival time and optionally inspect the decision snapshot.
    pub fn advance(&self, engine: &mut Engine, observe: impl FnOnce(Option<&fms_core::state::Snapshot>)) -> Vec<Output> {
        match &self.event {
            Event::Withdraw { observation, .. } => {
                engine.withdraw_measurement(observation);
                Vec::new()
            }
            Event::Tick => engine.tick_with_snapshot(self.arrived_at, observe),
            Event::Measurement { source, at, reading } => {
                let sample = Measurement { source: source.clone(), at: *at, reading: reading.clone() };
                engine.step(Input::Measurements(vec![sample]), self.arrived_at)
            }
        }
    }
}
