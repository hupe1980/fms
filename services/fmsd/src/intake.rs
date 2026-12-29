//! Replay a bounded export with the engine's explicit decision clock.
pub(super) mod compare;

use crate::hex;
use crate::recording::{self, Start, Window};
use fms_adapters::feeder_export::{Event, Row};
use fms_core::{
    command::{InputRef, ReadingTarget},
    commission::{Commissioning, Premises},
    prelude::*,
};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs::File,
    io::{Read, Write},
    path::Path,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
pub(super) const MAX_ROWS: usize = 10000;
pub(super) const MAX_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Bundle {
    #[serde(rename = "schema_version")]
    _version: u32,
    feeder: String,
    topology_revision: String,
    assignments_revision: String,
    rule_set: String,
    power_unit: String,
    grid: GridSpec,
    #[serde(default)]
    asset_names: BTreeMap<String, String>,
    /// WGS 84 `[longitude, latitude]` per transformer or line ID; absent or complete.
    #[serde(default)]
    locations: BTreeMap<String, Vec<[f64; 2]>>,
    connections: Vec<Premises>,
    /// The operator's named, versioned curtailment rule; omitted means fms's default.
    #[serde(default)]
    curtailment: Option<fms_core::curtail::Curtailment>,
    #[serde(default)]
    rows: Vec<Box<serde_json::value::RawValue>>,
}

#[derive(Clone, Serialize)]
pub(super) struct SourceRow {
    id: String,
    source: String,
    at: Timestamp,
    arrived_at: Timestamp,
    reading: Reading,
}

pub(super) type Sources = BTreeMap<InputRef, SourceRow>;

pub(super) struct Run {
    pub log: Log,
    pub feeder: String,
    pub sources: Sources,
    pub input_sha256: String,
    pub report: Value,
    pub coverage: crate::coverage::Coverage,
    pub trends: crate::trends::Store,
    pub catalog: crate::feeder_view::Catalog,
}

fn validate(b: &Bundle) -> Result<()> {
    if b.power_unit != "kW" {
        return Err("expected power_unit kW".into());
    }
    b.rules()?;
    if [&b.feeder, &b.assignments_revision, &b.topology_revision].iter().any(|s| s.trim().is_empty()) {
        return Err("feeder, topology_revision and assignments_revision must be named".into());
    }
    if b.connections.len() > 128 || b.grid.lines.len() > 256 || b.rows.len() > MAX_ROWS {
        return Err("one export supports up to 128 connections, up to 256 lines and up to 10000 rows".into());
    }
    if b.grid.v_nom_kv <= 0.0 {
        return Err("v_nom_kv must be positive".into());
    }
    let mut assets = BTreeSet::new();
    for id in std::iter::once(&b.grid.transformer.id).chain(b.grid.lines.iter().map(|l| &l.id)) {
        if id.trim().is_empty() || !assets.insert(id) {
            return Err(format!("empty or duplicate grid asset {id:?}").into());
        }
    }
    assets.insert(&b.grid.transformer.node.0);
    assets.extend(b.grid.lines.iter().map(|l| &l.to.0));
    for (id, name) in &b.asset_names {
        if !assets.contains(id) || name.trim().is_empty() || name.chars().count() > 256 || name.chars().any(char::is_control) {
            return Err(format!("asset_names entry for {id:?} requires a known grid ID and a display name of 1–256 printable characters").into());
        }
    }
    validate_locations(&b.grid, &b.locations)
}

/// Geography is drawn, never computed with: it is all or nothing, keyed by equipment only
/// (never a node or a premises), in WGS 84 degrees.
fn validate_locations(grid: &GridSpec, locations: &BTreeMap<String, Vec<[f64; 2]>>) -> Result<()> {
    if locations.is_empty() {
        return Ok(());
    }
    let max = fms_adapters::cim::MAX_ROUTE_POINTS;
    let assets = std::iter::once((&grid.transformer.id, 1..=1)).chain(grid.lines.iter().map(|l| (&l.id, 2..=max)));
    let mut placed = 0;
    for (id, points) in assets {
        let Some(route) = locations.get(id) else {
            return Err(format!("locations must place the transformer and every line; {id:?} has none").into());
        };
        placed += 1;
        if !points.contains(&route.len()) {
            return Err(
                format!("locations entry for {id:?} needs {} points", if points.end() == &1 { "exactly 1".into() } else { format!("2 to {max}") }).into()
            );
        }
        if route.iter().any(|[lon, lat]| !lon.is_finite() || !lat.is_finite() || lon.abs() > 180.0 || lat.abs() > 90.0) {
            return Err(format!("locations entry for {id:?} needs WGS 84 [longitude, latitude] within ±180 and ±90 degrees").into());
        }
    }
    if placed != locations.len() {
        return Err("locations may name only the transformer and line sections of this grid".into());
    }
    Ok(())
}

/// `continued`: rows before these may have brought what they refer to.
fn validate_event(row: &Row, b: &Bundle, sources: &mut Sources, continued: bool) -> std::result::Result<(), String> {
    if let Event::Withdraw { observation, reason } = &row.event
        && (!(continued || sources.contains_key(observation)) || reason.trim().is_empty())
    {
        return Err("withdrawal requires an earlier matching observation and a reason".into());
    }
    let Event::Measurement { source, at, reading } = &row.event else { return Ok(()) };
    if source.trim().is_empty() || at > &row.arrived_at {
        return Err("missing source or event time after arrival".into());
    }
    let key = InputRef::from_reading(source, *at, reading);
    let known = match &key.target {
        ReadingTarget::Connection(id) => b.connections.iter().any(|c| &c.id == id),
        ReadingTarget::Asset(id) => id == &b.grid.transformer.id || b.grid.lines.iter().any(|l| &l.id == id),
        ReadingTarget::Busbar(_) => true,
    };
    if !known {
        return Err("unknown reading target".into());
    }
    let entry = match sources.entry(key) {
        std::collections::btree_map::Entry::Vacant(entry) => entry,
        std::collections::btree_map::Entry::Occupied(entry) => {
            return Err(format!("source, measurement time and reading target already claimed by row {:?}", entry.get().id));
        }
    };
    entry.insert(SourceRow { id: row.id.clone(), source: source.clone(), at: *at, arrived_at: row.arrived_at, reading: reading.clone() });
    Ok(())
}

fn validate_rows(b: &Bundle, continued: bool) -> Result<(Vec<Row>, Sources)> {
    let mut first_index = BTreeMap::<String, usize>::new();
    let mut ordered = Vec::<Row>::new();
    let mut sources = Sources::new();
    let mut previous = None;
    let mut errors = Vec::new();
    for (i, raw) in b.rows.iter().enumerate() {
        let line = i + 1;
        let row: Row = match serde_path_to_error::deserialize(&mut serde_json::Deserializer::from_str(raw.get())) {
            Ok(row) => row,
            Err(e) => {
                errors.push(format!("row {line}: {e}"));
                continue;
            }
        };
        let last = previous.replace(row.arrived_at);
        let status = if row.id.trim().is_empty() || row.feeder != b.feeder {
            Err("missing ID or feeder differs from manifest".into())
        } else if last.is_some_and(|p| p > row.arrived_at) {
            Err("arrival time goes backwards".into())
        } else if let Some(first) = first_index.get(&row.id).and_then(|n| ordered.get(*n)) {
            if first.event == row.event {
                continue;
            }
            Err("conflicting duplicate ID".into())
        } else {
            validate_event(&row, b, &mut sources, continued)
        };
        match status {
            Ok(()) => {
                first_index.insert(row.id.clone(), ordered.len());
                ordered.push(row);
            }
            Err(reason) => errors.push(format!("row {line} ({:?}): {reason}", row.id)),
        }
    }
    if !errors.is_empty() {
        return Err(errors.join("\n").into());
    }
    if !ordered.iter().any(|r| matches!(r.event, Event::Tick)) {
        return Err("include at least one tick to evaluate the feeder".into());
    }
    Ok((ordered, sources))
}

fn read_bytes(path: &Path) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("export exceeds 8 MiB".into());
    }
    Ok(bytes)
}

fn expect(digest: &str, expected: Option<&str>) -> Result<()> {
    if expected.is_some_and(|h| !digest.eq_ignore_ascii_case(h)) {
        return Err("export SHA-256 differs from expected digest".into());
    }
    Ok(())
}

/// What a monitor's recording has beside its rows.
struct Recorded {
    /// Where each file after the first begins, and the state it says it continues from.
    starts: VecDeque<(usize, Start)>,
    base: Option<(Start, Log)>,
    first: u32,
    files: usize,
    records: Vec<String>,
}

/// An export file or a recording directory, before its rows are checked.
struct Input {
    bundle: Bundle,
    digest: String,
    /// The export's object, without its rows.
    model: serde_json::Map<String, Value>,
    recorded: Option<Recorded>,
}

impl Input {
    fn open(path: &Path) -> Result<Self> {
        Self::since(path, None)
    }

    /// `since` begins a recording at the file that holds this instant.
    fn since(path: &Path, since: Option<Timestamp>) -> Result<Self> {
        if !path.is_dir() {
            return if since.is_some() { Err("--since takes a recording directory".into()) } else { Self::bytes(&read_bytes(path)?) };
        }
        let Window { model, rows, sha256, starts, base, first, files, recorded } = recording::read(path, since)?;
        let mut bundle = decode(&serde_json::to_vec(&model)?)?;
        bundle.rows = rows;
        let recorded = Recorded { starts: starts.into(), base, first, files, records: recorded };
        Ok(Self { bundle, digest: sha256, model, recorded: Some(recorded) })
    }

    fn bytes(bytes: &[u8]) -> Result<Self> {
        let bundle = decode(bytes)?;
        let mut model: serde_json::Map<String, Value> = serde_json::from_slice(bytes)?;
        model.remove("rows");
        Ok(Self { bundle, digest: hex(&Sha256::digest(bytes)), model, recorded: None })
    }
}

fn decode(bytes: &[u8]) -> Result<Bundle> {
    #[derive(Deserialize)]
    struct Version {
        schema_version: u32,
    }
    if serde_json::from_slice::<Version>(bytes)?.schema_version != 2 {
        return Err("expected schema_version 2: declare device participation and explicit control targets".into());
    }
    let mut de = serde_json::Deserializer::from_slice(bytes);
    let bundle: Bundle = serde_path_to_error::deserialize(&mut de)?;
    de.end()?;
    validate(&bundle)?;
    Ok(bundle)
}

/// The engine a bundle commissions, with its curtailment rule.
fn engine(bundle: &mut Bundle, layout: Commissioning) -> Result<Engine> {
    let topology = Topology::new(bundle.grid.clone())?;
    Ok(Engine::commissioned(topology, layout, bundle.rules()?)?.with_curtailment(bundle.curtailment.take().unwrap_or_default())?)
}

fn model_engine(mut bundle: Bundle) -> Result<Engine> {
    if !bundle.rows.is_empty() {
        return Err("the commissioning model must have empty or omitted rows".into());
    }
    let layout = Commissioning::resolve(&bundle.connections, bundle.rules()?.grouping)?;
    engine(&mut bundle, layout)
}

pub(super) fn validate_commissioning_model(bytes: &[u8]) -> Result<()> {
    model_engine(decode(bytes)?).map(|_| ())
}

pub(super) fn monitor_model(path: &Path, map: &fms_adapters::iec104::PointMap) -> Result<(Engine, serde_json::Map<String, Value>)> {
    use fms_adapters::iec104::Target;
    let bytes = read_bytes(path)?;
    let b = decode(&bytes)?;
    if b.feeder != map.feeder || b.topology_revision != map.topology_revision {
        return Err("point map does not match the feeder and topology revision".into());
    }
    if b.rule_set != RuleSet::current().name {
        return Err(format!("rule_set {} is superseded; new decisions are made under {}", b.rule_set, RuleSet::current().name).into());
    }
    let e = model_engine(b)?;
    for point in &map.points {
        let known = match &point.target {
            Target::Asset(id) => e.topology().assets().any(|asset| e.topology().asset_id(asset) == id),
            Target::Connection(id) => e.connections().contains_key(&ConnectionId(id.clone())),
            Target::Busbar(_) => true,
        };
        if !known {
            return Err(format!("unknown feeder target for CA {} IOA {}", point.ca, point.ioa).into());
        }
    }
    let mut manifest: serde_json::Map<String, Value> = serde_json::from_slice(&bytes)?;
    manifest.remove("rows");
    Ok((e, manifest))
}

/// The feeder of an export, checked like any replay input, with each premises' node, and the
/// SHA-256 of the export's bytes.
pub(super) fn feeder(path: &Path) -> Result<(Topology, BTreeMap<String, NodeId>, String)> {
    let p = prepare(Input::open(path)?)?;
    let nodes = p.bundle.connections.iter().map(|c| (c.id.0.clone(), c.node.clone())).collect();
    Ok((Topology::new(p.bundle.grid)?, nodes, p.digest))
}

/// Every identity an export ties to a premises, mapped to that premises: its own id, its control
/// targets and their market resources, its devices and their operators, and reading targets.
/// The export is checked like any replay input first.
pub(super) fn identities(path: &Path) -> Result<BTreeMap<String, String>> {
    let mut input = Input::open(path)?;
    let model = std::mem::take(&mut input.model);
    let p = prepare(input)?;
    let text = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).map(str::to_owned);
    let mut ids = BTreeMap::new();
    for premises in model.get("connections").and_then(Value::as_array).into_iter().flatten() {
        let Some(id) = text(premises, "id") else { continue };
        let list = |key: &str| premises.get(key).and_then(Value::as_array).into_iter().flatten();
        let names =
            list("targets").flat_map(|t| [text(t, "id"), text(t, "resource")]).chain(list("devices").flat_map(|d| [text(d, "id"), text(d, "operator")]));
        for name in names.flatten().chain([id.clone()]) {
            ids.insert(name, id.clone());
        }
    }
    for k in p.sources.keys() {
        if let ReadingTarget::Connection(c) = &k.target {
            ids.entry(c.0.clone()).or_insert_with(|| c.0.clone());
        }
    }
    Ok(ids)
}

pub(super) fn commission(path: &Path, on: jiff::civil::Date) -> Result<Value> {
    let Input { mut bundle, digest, .. } = Input::open(path)?;
    let layout = Commissioning::resolve(&bundle.connections, bundle.rules()?.grouping)?;
    let rules = bundle.rules()?;
    let curtailment = bundle.curtailment.clone().unwrap_or_default();
    let report = json!({"status":"ready","input_sha256":digest,"feeder":bundle.feeder,"assignments_revision":bundle.assignments_revision,"rule_set":rules.name,
        "curtailment":{"label":curtailment.label(),"rule":curtailment.sentence_de()},"commissioning":layout.preview(&rules,on)});
    engine(&mut bundle, layout)?;
    Ok(report)
}

struct Prepared {
    bundle: Bundle,
    digest: String,
    layout: Commissioning,
    ordered: Vec<Row>,
    sources: Sources,
    recorded: Option<Recorded>,
}

fn prepare(Input { bundle, digest, recorded, .. }: Input) -> Result<Prepared> {
    let layout = Commissioning::resolve(&bundle.connections, bundle.rules()?.grouping)?;
    let (ordered, sources) = validate_rows(&bundle, recorded.as_ref().is_some_and(|r| r.base.is_some()))?;
    if recorded.is_some() && ordered.len() != bundle.rows.len() {
        return Err("a recording holds a row twice".into());
    }
    Ok(Prepared { bundle, digest, layout, ordered, sources, recorded })
}

impl Bundle {
    /// The edition the export declares: a recording replays under the rules it was made with.
    pub(super) fn rules(&self) -> Result<RuleSet> {
        RuleSet::named(&self.rule_set).ok_or_else(|| format!("unknown rule_set {:?}; the current edition is {}", self.rule_set, RuleSet::current().name).into())
    }

    fn catalog(&mut self, rules: &RuleSet, layout: &Commissioning) -> crate::feeder_view::Catalog {
        let mut catalog =
            crate::feeder_view::Catalog::commissioned(&self.grid, rules, &self.topology_revision, &self.assignments_revision, &self.connections, layout);
        catalog.asset_names = std::mem::take(&mut self.asset_names);
        catalog.locations = std::mem::take(&mut self.locations);
        catalog
    }
}

pub(super) fn review_bundle(path: &Path, expected: Option<&str>, since: Option<Timestamp>) -> Result<crate::review::Review> {
    let input = Input::since(path, since)?;
    expect(&input.digest, expected)?;
    if !input.bundle.rows.is_empty() {
        return Ok(crate::review::Review::from_run(replay_prepared(prepare(input)?)?));
    }
    let Input { mut bundle, digest, .. } = input;
    let rules = bundle.rules()?;
    let layout = Commissioning::resolve(&bundle.connections, rules.grouping)?;
    let catalog = bundle.catalog(&rules, &layout);
    engine(&mut bundle, layout)?;
    let mut review = crate::review::Review::build(Log::new(), bundle.feeder, false, false);
    review.commissioning_only = true;
    review.mode = "Commissioning model · no observations";
    review.integrity = "Feeder model validated";
    review.input_sha256 = Some(digest);
    review.catalog = Some(catalog);
    Ok(review)
}

fn executable_digest() -> Result<String> {
    Ok(hex(&Sha256::digest(std::fs::read(std::env::current_exe()?)?)))
}

pub(super) fn replay(path: &Path, expected: Option<&str>, since: Option<Timestamp>) -> Result<Run> {
    let input = Input::since(path, since)?;
    expect(&input.digest, expected)?;
    replay_prepared(prepare(input)?)
}

pub(super) fn replay_bytes(bytes: &[u8]) -> Result<Run> {
    replay_prepared(prepare(Input::bytes(bytes)?)?)
}

/// A file of a recording must begin where the one before it ends.
fn check_start(start: &Start, engine: &Engine, log: &Log) -> Result<()> {
    if engine.state() == &start.state && log.head() == start.position.head && log.records().len() as u64 == start.position.records {
        return Ok(());
    }
    Err(format!("the file that begins after row {} does not begin with the state the rows before it derive", start.position.rows).into())
}

fn replay_prepared(prepared: Prepared) -> Result<Run> {
    let Prepared { mut bundle, digest, layout, ordered, sources, recorded } = prepared;
    let rules = bundle.rules()?;
    let catalog = bundle.catalog(&rules, &layout);
    let mut engine = engine(&mut bundle, layout)?;
    let mut log = Log::new();
    let (mut starts, recording, records) = match recorded {
        Some(r) => (r.starts, Some(json!({"files":r.files,"first_file":r.first,"records_on_disk":r.records.len()})), Some((r.base, r.records))),
        None => (VecDeque::new(), None, None),
    };
    let (base, on_disk) = records.unwrap_or_default();
    let continued = base.is_some();
    if let Some((start, before)) = base {
        engine.resume(start.state)?;
        log = before;
    }
    let first_record = log.records().len();
    let mut gaps = Vec::new();
    let mut rejections = Vec::new();
    let mut proposals = Vec::new();
    let mut releases = Vec::new();
    let mut previous_tick = None;
    let mut clock_gaps = Vec::new();
    let mut stale_on_arrival = Vec::new();
    let mut trends = crate::trends::Store::new(engine.rules().max_data_age);
    let mut coverage = crate::coverage::Coverage::new(digest.clone(), engine.connections().keys().cloned());
    let source_id = |r: &InputRef| match sources.get(r) {
        Some(s) => Ok(s.id.as_str()),
        None if continued => Ok("in an earlier file"),
        None => Err(format!("missing source row for observation {r:?}")),
    };
    for (i, row) in ordered.iter().enumerate() {
        while let Some((_, start)) = starts.pop_front_if(|(at, _)| *at == i) {
            check_start(&start, &engine, &log)?;
        }
        trends.row(row);
        match &row.event {
            Event::Withdraw { .. } | Event::Dispatch(_) => {}
            Event::Tick => {
                if let Some(last) = previous_tick
                    && row.arrived_at.duration_since(last) > engine.rules().max_data_age
                {
                    clock_gaps.push(json!({"from":last,"to":row.arrived_at,"next_tick":row.id}));
                }
                previous_tick = Some(row.arrived_at);
            }
            Event::Measurement { at, .. } => {
                if row.arrived_at.duration_since(*at) > engine.rules().max_data_age {
                    stale_on_arrival.push(&row.id);
                }
            }
        };
        for event in row.advance(&mut engine, |snapshot| coverage.record(row.arrived_at, snapshot)) {
            let seq = log.records().len() + 1;
            match &event {
                Output::Alarm(Alarm::StaleData | Alarm::DataRestored | Alarm::NotDeterminable { .. } | Alarm::Determinable { .. }) => {
                    gaps.push(json!({"seq":seq,"tick":row.id,"at":row.arrived_at,"event":event}))
                }
                Output::Rejected { input, .. } => {
                    trends.reject(input);
                    rejections.push(json!({"seq":seq,"trigger_row":row.id,"source_row":source_id(input)?,"event":event}));
                }
                Output::Release(r) => releases.push(json!({
                    "seq":seq,"tick":row.id,"target":r.connection,"connection":r.assignment.as_ref().map(|a|&a.premises),
                    "asset":r.asset,"voltage_node":r.voltage_node
                })),
                Output::Command(c) => {
                    let inputs: Vec<_> = c.reason.inputs.iter().map(&source_id).collect::<std::result::Result<_, _>>()?;
                    proposals.push(json!({
                        "seq":seq,"tick":row.id,"target":c.connection,"connection":c.assignment.as_ref().map(|a|&a.premises),
                        "floor_kw":c.floor,"limit_kw":c.limit,"attempt":c.attempt,"input_rows":inputs,
                        "constraint_kind":c.reason.kind,"asset":c.reason.asset,"voltage_node":c.reason.voltage_node
                    }));
                }
                _ => {}
            }
            log.append(row.arrived_at, event);
        }
    }
    for (_, start) in starts {
        check_start(&start, &engine, &log)?;
    }
    let derived = log.records().get(first_record..).unwrap_or_default();
    if let Some((r, _)) = derived.iter().zip(&on_disk).find(|(r, hash)| r.hash != **hash) {
        return Err(format!("evidence.jsonl record {} is not what the rows derive", r.seq).into());
    }
    if on_disk.len() > derived.len() {
        return Err("evidence.jsonl holds records that no row derives".into());
    }
    coverage.evidence_head = log.head().into();
    let mut report = json!({
        "schema_version":2,"mode":"offline-proposals","input_sha256":digest,"build_version":env!("CARGO_PKG_VERSION"),
        "executable_sha256":executable_digest()?,"feeder":bundle.feeder,"topology_revision":bundle.topology_revision,
        "assignments_revision":bundle.assignments_revision,"rule_set":bundle.rule_set,"max_data_age":engine.rules().max_data_age,
        "clock":"arrival time, file order for ties, explicit ticks","unique_rows":ordered.len(),"duplicate_rows":bundle.rows.len()-ordered.len(),
        "coverage":coverage,"ticks":coverage.ticks,"clock_gaps":clock_gaps,"stale_on_arrival":stale_on_arrival,"coverage_changes":gaps,"rejections":rejections,"proposed_limits":proposals,"proposed_releases":releases,"observed_responses":[],
        "records":log.records().len(),"evidence_head":log.head()
    });
    if let (Some(recording), Some(report)) = (recording, report.as_object_mut()) {
        report.insert("recording".into(), recording);
    }
    Ok(Run { log, feeder: bundle.feeder, sources, input_sha256: digest, report, coverage, catalog, trends })
}

pub(super) fn write_evidence(path: &Path, log: &Log) -> Result<()> {
    write_new(path, log.to_jsonl().as_bytes())
}

pub(super) fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")))?;
    tmp.write_all(bytes)?;
    tmp.persist_noclobber(path)?;
    Ok(())
}
