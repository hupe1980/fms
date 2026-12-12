//! Bounded views of active-power observations. The capture and evidence log retain original rows.
use fms_adapters::feeder_export::{Event, Row};
use fms_core::{
    command::{InputRef, ReadingTarget},
    evidence::DevelopmentFeederTick,
    state::Reading,
};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::Arc,
};

const WINDOW: usize = 120;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
    Asset,
    Connection,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Channel {
    pub source: String,
    pub kind: Kind,
    pub target: String,
}

impl Channel {
    fn new(source: &str, target: &ReadingTarget) -> Self {
        let (kind, target) = match target {
            ReadingTarget::Asset(id) => (Kind::Asset, id.clone()),
            ReadingTarget::Connection(id) => (Kind::Connection, id.0.clone()),
        };
        Self { source: source.into(), kind, target }
    }
}

#[derive(Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Status {
    Observed,
    Rejected,
    Withdrawn,
    Missing,
}

#[derive(Clone, Serialize)]
struct Sample {
    at: Timestamp,
    arrived_at: Timestamp,
    kw: Option<f64>,
    status: Status,
    row_id: String,
}

#[derive(Clone, Default)]
struct Trace {
    total: u64,
    samples: VecDeque<Sample>,
}

/// A published monitor checkpoint shares its buffers until the next update to that channel.
#[derive(Clone)]
pub(crate) struct Store {
    max_age_seconds: i64,
    channels: BTreeMap<Channel, Arc<Trace>>,
}

impl Store {
    pub fn new(max_age: jiff::SignedDuration) -> Self {
        Self { max_age_seconds: max_age.as_secs(), channels: BTreeMap::new() }
    }

    pub fn register(&mut self, channel: Channel) {
        self.channels.entry(channel).or_default();
    }

    fn push(&mut self, channel: Channel, sample: Sample) {
        let trace = Arc::make_mut(self.channels.entry(channel).or_default());
        if trace.samples.len() == WINDOW {
            trace.samples.pop_front();
        }
        trace.samples.push_back(sample);
        trace.total += 1;
    }

    pub fn row(&mut self, row: &Row) {
        let (channel, at, kw, status) = match &row.event {
            Event::Measurement { source, at, reading } => {
                let reference = InputRef::from_reading(source, *at, reading);
                let kw = match reading {
                    Reading::Asset { total, .. } | Reading::Connection { total, .. } => total.0,
                };
                (Channel::new(source, &reference.target), *at, Some(kw), Status::Observed)
            }
            Event::Withdraw { observation, .. } => (Channel::new(&observation.source, &observation.target), row.arrived_at, None, Status::Withdrawn),
            Event::Tick | Event::Dispatch(_) => return,
        };
        self.push(channel, Sample { at, arrived_at: row.arrived_at, kw, status, row_id: row.id.clone() });
    }

    pub fn reject(&mut self, input: &InputRef) {
        if let Some(trace) = self.channels.get_mut(&Channel::new(&input.source, &input.target))
            && let Some(sample) = Arc::make_mut(trace).samples.iter_mut().rev().find(|s| s.at == input.at && s.status == Status::Observed)
        {
            sample.kw = None;
            sample.status = Status::Rejected;
        }
    }

    pub fn development_tick(&mut self, tick: &DevelopmentFeederTick, seq: u64, recorded_at: Timestamp) {
        self.push(
            Channel { source: tick.source.clone(), kind: Kind::Asset, target: tick.asset.clone() },
            Sample {
                at: tick.tick_at,
                arrived_at: recorded_at,
                kw: tick.total_kw.map(|value| value.0),
                status: if tick.total_kw.is_some() { Status::Observed } else { Status::Missing },
                row_id: format!("record-{seq}"),
            },
        );
    }

    pub fn directory(&self, feeder: &str, head: &str, digest: Option<&str>) -> Value {
        json!({"feeder":feeder,"evidence_head":head,"input_sha256":digest,"channels":self.channels.keys().collect::<Vec<_>>()})
    }

    pub fn series(&self, channel: &Channel, feeder: &str, head: &str, digest: Option<&str>) -> Option<Value> {
        let trace = self.channels.get(channel)?;
        Some(json!({
            "feeder":feeder,"evidence_head":head,"input_sha256":digest,"channel":channel,"total":trace.total,
            "max_age_seconds":self.max_age_seconds,"samples":trace.samples
        }))
    }
}
