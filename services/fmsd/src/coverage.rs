//! Observation accounting for a bounded feeder replay.
use fms_core::{
    prelude::ConnectionId,
    state::{Quality, Snapshot},
};
use jiff::Timestamp;
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(super) enum Observation {
    Inactive,
    Measured,
    Reconciled,
    Unobserved,
}

pub(super) fn observation(snapshot: Option<&Snapshot>, id: &ConnectionId) -> Observation {
    let Some(snapshot) = snapshot else { return Observation::Inactive };
    match snapshot.loads.get(id).map(|l| l.total.quality) {
        Some(Quality::Measured) => Observation::Measured,
        Some(Quality::Reconciled) => Observation::Reconciled,
        Some(Quality::Pseudo) | None => Observation::Unobserved,
    }
}

#[derive(Serialize)]
struct DecisionTick {
    number: usize,
    at: Timestamp,
}

#[derive(Default, Serialize)]
struct PremisesCoverage {
    measured: usize,
    reconciled: usize,
    unobserved: usize,
    first_unobserved: Option<DecisionTick>,
}

#[derive(Serialize)]
pub(super) struct Coverage {
    input_sha256: String,
    pub(super) evidence_head: String,
    pub(super) ticks: usize,
    inactive_ticks: usize,
    ticks_with_unobserved: usize,
    first_tick_at: Option<Timestamp>,
    pub(super) last_tick_at: Option<Timestamp>,
    premises: BTreeMap<ConnectionId, PremisesCoverage>,
}

impl Coverage {
    pub fn new(digest: String, ids: impl Iterator<Item = ConnectionId>) -> Self {
        Self {
            input_sha256: digest,
            evidence_head: fms_core::evidence::GENESIS.into(),
            ticks: 0,
            inactive_ticks: 0,
            ticks_with_unobserved: 0,
            first_tick_at: None,
            last_tick_at: None,
            premises: ids.map(|id| (id, PremisesCoverage::default())).collect(),
        }
    }

    pub fn record(&mut self, at: Timestamp, snapshot: Option<&Snapshot>) {
        self.ticks += 1;
        self.first_tick_at.get_or_insert(at);
        self.last_tick_at = Some(at);
        let Some(snapshot) = snapshot else {
            self.inactive_ticks += 1;
            return;
        };
        let mut gap = false;
        for (id, counts) in &mut self.premises {
            match observation(Some(snapshot), id) {
                Observation::Inactive => {}
                Observation::Measured => counts.measured += 1,
                Observation::Reconciled => counts.reconciled += 1,
                Observation::Unobserved => {
                    counts.unobserved += 1;
                    counts.first_unobserved.get_or_insert(DecisionTick { number: self.ticks, at });
                    gap = true;
                }
            }
        }
        self.ticks_with_unobserved += usize::from(gap);
    }
}
