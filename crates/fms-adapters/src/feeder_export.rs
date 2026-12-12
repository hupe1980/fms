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
    /// What the MSB did with an order: recorded as it is, and a settled answer reaches the engine.
    Dispatch(fms_core::receipt::Receipt),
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
            Event::Dispatch(receipt) => {
                let mut out = vec![Output::Dispatch(receipt.clone())];
                if let Some(input) = receipt.engine_input() {
                    out.extend(engine.step(input, self.arrived_at));
                }
                out
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
    use super::*;
    use fms_core::grid::{GridSpec, Line, Topology, Transformer};
    use fms_core::model::{Connection, ControlMode};
    use fms_core::rules::RuleSet;
    use jiff::SignedDuration;

    fn engine() -> Engine {
        let grid = GridSpec {
            v_nom_kv: 0.4,
            transformer: Transformer { id: "T1".into(), node: "ONS".into(), rating: Kw(100.0) },
            lines: vec![Line { id: "L1".into(), from: "ONS".into(), to: "N1".into(), rating: Kw(1000.0), r_ohm: 0.0001, x_ohm: 0.0 }],
        };
        let conn = Connection {
            id: "H01".into(),
            resource: None,
            node: "N1".into(),
            mode: ControlMode::Ems,
            area: "NB-1".into(),
            postcode: "34117".into(),
            devices: Vec::new(),
            relay_only: false,
            failsafe: None,
            failsafe_for: SignedDuration::from_hours(2),
            fuse: Kw(44.0),
        };
        Engine::new(Topology::new(grid).unwrap(), vec![conn], RuleSet::bk6_22_300()).unwrap()
    }

    #[test]
    fn a_dispatch_row_is_recorded_as_it_is_and_reaches_the_engine_like_the_live_path() {
        let text = r#"{"id":"r1","feeder":"West","arrived_at":"2027-01-15T17:01:00Z","event":{"kind":"dispatch",
            "connection":"H01","resource":"C1137355923","msg":3,"release":false,
            "order_reference":"0b6c2c1e-0000-4000-8000-000000000001","attempt":2,"stage":"withheld",
            "decided_at":"2027-01-15T16:55:00Z","observed_at":"2027-01-15T17:00:01Z","detail":"five minutes passed"}}"#;
        let row: Row = serde_json::from_str(text).unwrap();
        let Event::Dispatch(receipt) = &row.event else { panic!("not a dispatch row") };
        let out = row.advance(&mut engine(), |_| {});
        assert_eq!(out[0], Output::Dispatch(receipt.clone()), "recorded first, unchanged");
        // The live sender appends the same receipt and steps the same input: no message in flight here.
        assert!(matches!(&out[1], Output::IgnoredAck { why, .. } if why.contains("withheld: five minutes passed")), "{out:?}");
    }
}
