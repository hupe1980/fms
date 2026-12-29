//! Commission the mixed feeder used in the operator and delayed-grid exercises.
use fms_adapters::feeder_export::{Event, MIXED_FEEDER, Row};
use fms_core::{
    commission::{Commissioning, Premises},
    prelude::*,
};
use jiff::Timestamp;
use serde::Deserialize;
use std::collections::BTreeSet;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Deserialize)]
struct MixedFeeder {
    grid: GridSpec,
    connections: Vec<Premises>,
    rows: Vec<Row>,
}

fn mixed_feeder() -> Result<MixedFeeder> {
    Ok(serde_json::from_slice(MIXED_FEEDER)?)
}

pub(super) fn example_engine() -> Result<Engine> {
    let feeder = mixed_feeder()?;
    Ok(Engine::commissioned(Topology::new(feeder.grid)?, Commissioning::resolve(&feeder.connections, RuleSet::current().grouping)?, RuleSet::current())?)
}

/// Replay the example up to its EMS decision, preserving measurement ages on the lab clock.
pub(super) fn example_grid_result(engine: &mut Engine, at: Timestamp) -> Result<Vec<Output>> {
    let rows = mixed_feeder()?.rows;
    let (tick, decision) =
        rows.iter().enumerate().find(|(_, row)| row.id == "cycle-next" && row.event == Event::Tick).ok_or("missing example EMS decision tick")?;
    let shift = at.duration_since(decision.arrived_at);
    let mut seen = BTreeSet::new();
    let mut events = Vec::new();
    for mut row in rows.into_iter().take(tick + 1) {
        if !seen.insert(row.id.clone()) {
            continue;
        }
        row.arrived_at = row.arrived_at.checked_add(shift)?;
        if let Event::Measurement { at, .. } = &mut row.event {
            *at = at.checked_add(shift)?;
        }
        events = row.advance(engine, |_| {});
    }
    Ok(events)
}
