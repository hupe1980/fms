//! Compare aligned decision ticks without retaining either run's event payloads.
use super::{Event, Prepared, Result, Row, Sources, executable_digest, prepare, read, read_bytes};
use crate::coverage::{Observation, observation};
use fms_core::{evidence::EvidenceHead, prelude::*};
use jiff::Timestamp;
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    process::ExitCode,
};

#[derive(clap::Args)]
pub(crate) struct Options {
    baseline: PathBuf,
    candidate: PathBuf,
    /// Emit a deterministic versioned report.
    #[arg(long)]
    json: bool,
}

#[derive(Serialize)]
struct Identity {
    feeder: String,
    input_sha256: String,
    build: &'static str,
    executable_sha256: String,
    topology_revision: String,
    assignments_revision: String,
    rule_set: String,
    evidence_head: String,
}

#[derive(Serialize)]
struct Comparison {
    schema_version: u32,
    mode: &'static str,
    baseline: Identity,
    candidate: Identity,
    same_input: bool,
    same_evidence: bool,
    outcome: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    diagnostic: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    counts: Option<Counts>,
    first_difference: Option<Difference>,
}

#[derive(Serialize)]
struct Counts {
    target_actions: usize,
    observations: usize,
}

#[derive(Serialize)]
struct Difference {
    tick: usize,
    occurrence: usize,
    at: Timestamp,
    baseline_row: String,
    candidate_row: String,
    changes: Vec<Change>,
}

#[derive(Serialize)]
struct Change {
    entity: &'static str,
    id: ConnectionId,
    changed_fields: BTreeSet<&'static str>,
    baseline: Value,
    candidate: Value,
}

struct Side {
    identity: Identity,
    premises: Vec<ConnectionId>,
    rows: std::vec::IntoIter<Row>,
    engine: Engine,
    sources: Sources,
    head: EvidenceHead,
}

#[derive(Default)]
struct Tick {
    id: String,
    actions: BTreeMap<ConnectionId, Vec<Action>>,
    observation: BTreeMap<ConnectionId, Observation>,
}
#[derive(Serialize)]
struct Action {
    decision: Value,
    seq: u64,
    input_rows: Vec<String>,
}

impl Side {
    fn new(p: Prepared, binary: &str) -> Result<Self> {
        let b = p.bundle;
        let rules = b.rules()?;
        Ok(Self {
            premises: b.connections.into_iter().map(|p| p.id).collect(),
            identity: Identity {
                feeder: b.feeder,
                input_sha256: p.digest,
                build: env!("CARGO_PKG_VERSION"),
                executable_sha256: binary.into(),
                topology_revision: b.topology_revision,
                assignments_revision: b.assignments_revision,
                rule_set: b.rule_set,
                evidence_head: String::new(),
            },
            rows: p.ordered.into_iter(),
            sources: p.sources,
            head: EvidenceHead::default(),
            engine: Engine::commissioned(Topology::new(b.grid)?, p.layout, rules)?,
        })
    }

    fn next_tick(&mut self) -> Result<Option<Tick>> {
        for row in self.rows.by_ref() {
            let is_tick = matches!(row.event, Event::Tick);
            let mut tick = Tick::default();
            let events = row.advance(&mut self.engine, |snapshot| {
                for id in &self.premises {
                    tick.observation.insert(id.clone(), observation(snapshot, id));
                }
            });
            for event in events {
                let seq = self.head.append(row.arrived_at, &event);
                match event {
                    Output::Command(c) => {
                        let rows = c
                            .reason
                            .inputs
                            .iter()
                            .map(|r| self.sources.get(r).map(|s| s.id.clone()).ok_or("missing observation locator"))
                            .collect::<std::result::Result<_, _>>()?;
                        let kind = if c.attempt > 1 { "retry" } else { "limit" };
                        let decision = json!({"kind":kind,"limit_kw":c.limit,"floor_kw":c.floor,"valid_until":c.valid_until,
                            "cause":c.reason.cause,"asset":c.reason.asset,"constraint":c.reason.kind,"voltage_node":c.reason.voltage_node});
                        tick.actions.entry(c.connection).or_default().push(Action { decision, seq, input_rows: rows });
                    }
                    Output::Release(r) => tick.actions.entry(r.connection).or_default().push(Action {
                        decision: json!({"kind":"release","asset":r.asset,"voltage_node":r.voltage_node}),
                        seq,
                        input_rows: vec![],
                    }),
                    _ => {}
                }
            }
            if is_tick {
                tick.id = row.id;
                return Ok(Some(tick));
            }
        }
        Ok(None)
    }
}

fn assignments(p: &Prepared) -> BTreeMap<&ConnectionId, Value> {
    p.layout
        .targets()
        .map(|(parent, t)| {
            let members: Vec<_> =
                t.devices.iter().map(|d| json!([d.id, d.kind, d.operator, d.commissioned, d.participates_from, d.opted_in, d.exempt])).collect();
            (&t.id, json!([parent, t.mode, t.resource, members]))
        })
        .collect()
}
fn changed_fields(left: Option<&Vec<Action>>, right: Option<&Vec<Action>>) -> BTreeSet<&'static str> {
    let l = left.map(Vec::as_slice).unwrap_or_default();
    let r = right.map(Vec::as_slice).unwrap_or_default();
    let mut changed = BTreeSet::new();
    if l.len() != r.len() {
        changed.insert("action_count");
    }
    for (a, b) in l.iter().zip(r) {
        for field in ["kind", "floor_kw", "limit_kw", "valid_until", "cause", "asset", "constraint", "voltage_node"] {
            if a.decision.get(field) != b.decision.get(field) {
                changed.insert(field);
            }
        }
    }
    changed
}

fn clock(p: &Prepared) -> Vec<Timestamp> {
    p.ordered.iter().filter(|r| matches!(r.event, Event::Tick)).map(|r| r.arrived_at).collect()
}

fn incompatible(a: &Prepared, b: &Prepared, ac: &[Timestamp], bc: &[Timestamp]) -> Option<Value> {
    if a.bundle.feeder != b.bundle.feeder {
        return Some(json!({"reason":"different feeders"}));
    }
    let premises = |p: &Prepared| p.bundle.connections.iter().map(|s| s.id.clone()).collect::<BTreeSet<_>>();
    if premises(a) != premises(b) {
        return Some(json!({"reason":"different electrical premises"}));
    }
    let (left, right) = (assignments(a), assignments(b));
    for id in left.keys().chain(right.keys()).collect::<BTreeSet<_>>() {
        if left.get(id) != right.get(id) {
            return Some(json!({"reason":"changed target identity or membership","target":id}));
        }
    }
    if ac != bc {
        let i = ac.iter().zip(bc).position(|(l, r)| l != r).unwrap_or(ac.len().min(bc.len()));
        return Some(json!({"reason":"different decision clock","tick":i+1,"baseline":ac.get(i),"candidate":bc.get(i)}));
    }
    None
}

fn compare(options: &Options) -> Result<(u8, Comparison)> {
    let load = |path: &std::path::Path| read_bytes(path).and_then(|bytes| read(&bytes, None)).and_then(|(bundle, digest)| prepare(bundle, digest));
    let a = load(&options.baseline).map_err(|_| "baseline export is invalid or unreadable; inspect it privately with replay-input")?;
    let b = load(&options.candidate).map_err(|_| "candidate export is invalid or unreadable; inspect it privately with replay-input")?;
    let clock_a = clock(&a);
    let issue = incompatible(&a, &b, &clock_a, &clock(&b));
    let binary = executable_digest()?;
    let mut left = Side::new(a, &binary).map_err(|_| "invalid baseline feeder topology or commissioning")?;
    let mut right = Side::new(b, &binary).map_err(|_| "invalid candidate feeder topology or commissioning")?;
    let mut first = None;
    let (mut actions, mut observations) = (0, 0);
    if issue.is_none() {
        let mut previous = None;
        let mut occurrence = 0;
        for (i, at) in clock_a.iter().enumerate() {
            occurrence = if previous == Some(at) { occurrence + 1 } else { 1 };
            previous = Some(at);
            let a = left.next_tick()?.ok_or("missing baseline tick")?;
            let b = right.next_tick()?.ok_or("missing candidate tick")?;
            let mut changes = Vec::new();
            for id in a.observation.keys() {
                if a.observation.get(id) != b.observation.get(id) {
                    observations += 1;
                    if first.is_none() {
                        changes.push(Change {
                            entity: "premises",
                            id: id.clone(),
                            changed_fields: BTreeSet::from(["observation"]),
                            baseline: json!(a.observation.get(id)),
                            candidate: json!(b.observation.get(id)),
                        });
                    }
                }
            }
            for id in a.actions.keys().chain(b.actions.keys()).collect::<BTreeSet<_>>() {
                let l = a.actions.get(id);
                let r = b.actions.get(id);
                if !l.into_iter().flatten().map(|a| &a.decision).eq(r.into_iter().flatten().map(|a| &a.decision)) {
                    actions += 1;
                    if first.is_none() {
                        changes.push(Change {
                            entity: "target",
                            id: id.clone(),
                            changed_fields: changed_fields(l, r),
                            baseline: json!(l),
                            candidate: json!(r),
                        });
                    }
                }
            }
            if !changes.is_empty() {
                first = Some(Difference { tick: i + 1, occurrence, at: *at, baseline_row: a.id, candidate_row: b.id, changes });
            }
        }
    }
    // Finish the chains, including trailing measurements and inputs on incompatible clocks.
    while left.next_tick()?.is_some() {}
    while right.next_tick()?.is_some() {}
    left.identity.evidence_head = left.head.hash().into();
    right.identity.evidence_head = right.head.hash().into();
    let (status, outcome, counts) = if issue.is_some() {
        (2, "incomparable", None)
    } else {
        let changed = first.is_some();
        (u8::from(changed), if changed { "different" } else { "equal" }, Some(Counts { target_actions: actions, observations }))
    };
    Ok((
        status,
        Comparison {
            schema_version: 1,
            mode: "offline-replay",
            same_input: left.identity.input_sha256 == right.identity.input_sha256,
            same_evidence: left.identity.evidence_head == right.identity.evidence_head,
            baseline: left.identity,
            candidate: right.identity,
            outcome,
            counts,
            diagnostic: issue,
            first_difference: first,
        },
    ))
}

// JSON already escapes ASCII controls. Escape remaining non-printing Unicode for a terminal.
fn label(value: &Value) -> String {
    value.to_string().chars().map(|ch| if ch.is_ascii() { ch.to_string() } else { ch.escape_debug().to_string() }).collect()
}

fn describe(side: &Value) -> String {
    match side {
        Value::Null => "no action".into(),
        Value::Array(actions) => actions
            .iter()
            .map(|a| format!("{} · evidence #{} · input {}", label(&a["decision"]), a["seq"], label(&a["input_rows"])))
            .collect::<Vec<_>>()
            .join(" / "),
        other => label(other),
    }
}

pub(crate) fn run(options: Options) -> Result<ExitCode> {
    let (status, report) = match compare(&options) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("fmsd compare: {e}");
            return Ok(ExitCode::from(2));
        }
    };
    if options.json {
        println!("{}", serde_json::to_string_pretty(&report)?)
    } else {
        println!("Offline replay · {}\nInput bytes equal: {}   Evidence heads equal: {}", report.outcome, report.same_input, report.same_evidence);
        if let Some(reason) = report.diagnostic {
            println!("Cannot align runs: {}", label(&reason));
        }
        if let Some(counts) = report.counts {
            println!("Changed target actions: {}   Changed observations: {}", counts.target_actions, counts.observations);
        }
        if let Some(d) = report.first_difference {
            println!("First difference · tick {} at {} (occurrence {}) · rows {:?} / {:?}", d.tick, d.at, d.occurrence, d.baseline_row, d.candidate_row);
            for change in d.changes {
                println!("  {} {:?} · {}", change.entity, change.id.0, change.changed_fields.into_iter().collect::<Vec<_>>().join(", "));
                println!("    Baseline   {}", describe(&change.baseline));
                println!("    Candidate  {}", describe(&change.candidate));
            }
        }
        for (label, side) in [("Baseline", report.baseline), ("Candidate", report.candidate)] {
            println!("{label} input {} · evidence {}", side.input_sha256, side.evidence_head);
        }
    }
    Ok(ExitCode::from(status))
}
