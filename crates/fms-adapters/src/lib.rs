//! Feeder import, telemetry and dispatch adapters for the FMS decision engine.

use fms::engine::Output;
use fms::evidence::{Log, Record};

/// Select the commands and releases a transport would see, including retries in original order.
/// Each record retains its sequence number and hash for lookup in the full evidence log.
pub fn shadow_dispatches(log: &Log) -> impl Iterator<Item = &Record> {
    log.records().iter().filter(|record| matches!(record.event, Output::Command(_) | Output::Release(_)))
}

#[cfg(feature = "cim")]
pub mod cim;
pub mod erasure;
pub mod feeder_export;
#[cfg(feature = "flex")]
pub mod flex;
#[cfg(feature = "iec104")]
pub mod iec104;
pub mod ingress;
pub mod msb;
#[cfg(feature = "openadr")]
pub mod openadr;
pub mod profile;
pub mod register;
