//! Immutable plant evidence and a searchable, paginated index of the admitted plants.
use super::{Result, desk};
use crate::plant_check::{Attempt, MAX_BYTES, PlantCase, PlantCheckReview, PlantKind, example, review_bytes};
use axum::{
    Json, Router,
    body::Bytes,
    extract::{Query, RawQuery, State},
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

const MAX_EXPLICIT: usize = 128;
const MAX_FLEET: usize = 10_000;
const MAX_ATTEMPTS: usize = 64;
const MAX_PACKED: u64 = 1024 * 1024 * 1024;
const PAGE: usize = 25;

#[derive(Serialize)]
struct Plant {
    id: String,
    name: String,
    kind: PlantKind,
    demos: Vec<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    attempt_count: Option<usize>,
    #[serde(skip)]
    search: String,
    #[serde(skip)]
    work_orders: Vec<String>,
    #[serde(skip)]
    sort_name: String,
    #[serde(skip)]
    records: Vec<Recording>,
}

impl Plant {
    fn matches(&self, terms: &[&str]) -> bool {
        terms.iter().all(|term| self.search.contains(term))
            || self.work_orders.iter().any(|order| terms.iter().all(|term| self.search.contains(term) || order.contains(term)))
    }
}

enum Body {
    Inline(Bytes),
    Packed { start: u64, len: usize },
}

struct Recording {
    attempt: Attempt,
    demo: Option<&'static str>,
    location: HeaderValue,
    body: Body,
}

// An anonymous temporary file keeps selected evidence bound to its startup digest.
// Readers use a blocking worker for the short, cursor-locked read of one recording.
struct Pack {
    file: Mutex<File>,
    len: u64,
}

impl Pack {
    fn new() -> io::Result<Self> {
        Ok(Self { file: Mutex::new(tempfile::tempfile()?), len: 0 })
    }

    fn append(&mut self, bytes: &[u8]) -> Result<Body> {
        let end = self.len + bytes.len() as u64;
        if end > MAX_PACKED {
            return Err("prepared plant reviews exceed the 1 GiB snapshot limit".into());
        }
        self.file.get_mut().map_err(|_| io::Error::other("snapshot lock poisoned"))?.write_all(bytes)?;
        let start = self.len;
        self.len = end;
        Ok(Body::Packed { start, len: bytes.len() })
    }

    fn read(&self, start: u64, len: usize) -> io::Result<Bytes> {
        let mut bytes = vec![0; len];
        let mut file = self.file.lock().map_err(|_| io::Error::other("snapshot lock poisoned"))?;
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(&mut bytes)?;
        Ok(bytes.into())
    }
}

#[derive(Default)]
struct Catalog {
    feeder: Option<String>,
    plants: Vec<Plant>,
    by_id: HashMap<String, usize>,
    initial: Option<String>,
    initial_demo: Option<&'static str>,
    pack: Option<Pack>,
}

impl Catalog {
    fn add(&mut self, review: PlantCheckReview, demo: Option<PlantCase>, initial: bool) -> Result<()> {
        let (id, name, kind) = review.plant();
        if id.len() > 256 {
            return Err("plant ID exceeds 256 UTF-8 bytes".into());
        }
        if name.len() > 512 {
            return Err("plant name exceeds 512 UTF-8 bytes".into());
        }
        let scenario = demo.map(PlantCase::scenario);
        let attempt = review.attempt();
        let ix = self.by_id.entry(id.into()).or_insert_with(|| {
            let kind_label = match kind {
                PlantKind::Generation => "generation",
                PlantKind::Storage => "storage",
            };
            let ix = self.plants.len();
            self.plants.push(Plant {
                id: id.into(),
                name: name.into(),
                kind,
                demos: Vec::new(),
                attempt_count: None,
                sort_name: name.to_lowercase(),
                search: format!("{name} {id} {kind_label}").to_lowercase(),
                work_orders: Vec::new(),
                records: Vec::new(),
            });
            ix
        });
        let plant = self.plants.get_mut(*ix).ok_or("plant index is inconsistent")?;
        if plant.name != name || plant.kind != kind {
            return Err(format!("inconsistent name or kind across recordings for plant {id}").into());
        }
        if plant.records.len() >= MAX_ATTEMPTS {
            return Err(format!("plant {id} exceeds the limit of {MAX_ATTEMPTS} attempts").into());
        }
        if plant.records.iter().any(|r| r.attempt.id == attempt.id) {
            return Err(format!("duplicate attempt {} for plant {id}", attempt.id).into());
        }
        if scenario.is_none()
            && plant.records.iter().any(|r| r.attempt.dispatched_at == attempt.dispatched_at && r.attempt.instruction_id == attempt.instruction_id)
        {
            return Err(format!("plant {id} already has a recording for instruction {} dispatched at {}", attempt.instruction_id, attempt.dispatched_at).into());
        }
        let mut params = form_urlencoded::Serializer::new(String::new());
        params.append_pair("plant", id);
        if let Some(scenario) = scenario {
            params.append_pair("demo", scenario);
            plant.demos.push(scenario);
        } else {
            params.append_pair("attempt", &attempt.id);
            if let Some(order) = &attempt.work_order {
                let folded = order.to_lowercase();
                if !plant.work_orders.contains(&folded) {
                    plant.work_orders.push(folded);
                }
            }
        }
        let location = format!("/api/v1/plant-check?{}", params.finish()).parse()?;
        let bytes = serde_json::to_vec(&review)?;
        let body = match &mut self.pack {
            Some(pack) => pack.append(&bytes)?,
            None => Body::Inline(bytes.into()),
        };
        plant.records.push(Recording { attempt, demo: scenario, location, body });
        if initial {
            self.initial = Some(id.to_owned());
            self.initial_demo = scenario;
        }
        Ok(())
    }

    fn finish(mut self) -> Self {
        self.plants.sort_unstable_by(|a, b| a.sort_name.cmp(&b.sort_name).then_with(|| a.id.cmp(&b.id)));
        for (ix, plant) in self.plants.iter_mut().enumerate() {
            self.by_id.insert(plant.id.clone(), ix);
            if plant.demos.is_empty() && plant.records.len() > 1 {
                plant.attempt_count = Some(plant.records.len());
                plant.records.sort_unstable_by(|a, b| b.attempt.dispatched_at.cmp(&a.attempt.dispatched_at).then_with(|| a.attempt.id.cmp(&b.attempt.id)));
            }
        }
        self
    }

    fn bundled(initial: PlantCase) -> Result<Self> {
        let mut catalog = Self::default();
        for case in PlantCase::ALL {
            catalog.add(review_bytes(example(case))?, Some(case), case == initial)?;
        }
        Ok(catalog.finish())
    }

    fn add_file(&mut self, file: File, digest: Option<&str>, initial: bool) -> Result<()> {
        let mut bytes = Vec::new();
        file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes)?;
        let review = review_bytes(&bytes)?;
        crate::check_anchor(&review.input_sha256, digest, "plant-check input")?;
        self.add(review, None, initial)
    }

    fn private(files: &[PathBuf], digest: Option<&str>) -> Result<Self> {
        if files.is_empty() || files.len() > MAX_EXPLICIT {
            return Err("load between 1 and 128 plant-check files".into());
        }
        if files.len() > 1 && digest.is_some() {
            return Err("--expect-sha256 requires exactly one plant-check file".into());
        }
        let mut catalog = Self { pack: Some(Pack::new()?), ..Self::default() };
        for (i, path) in files.iter().enumerate() {
            File::open(path).map_err(Into::into).and_then(|file| catalog.add_file(file, digest, i == 0)).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        Ok(catalog.finish())
    }

    fn from_dir(dir: &Path) -> Result<Self> {
        if !fs::symlink_metadata(dir)?.is_dir() {
            return Err("plant-check-dir must identify a directory".into());
        }
        #[cfg(unix)]
        let root = rustix::fs::open(
            dir,
            rustix::fs::OFlags::RDONLY | rustix::fs::OFlags::DIRECTORY | rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::CLOEXEC,
            rustix::fs::Mode::empty(),
        )?;
        let mut names = Vec::new();
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            if entry.path().extension().is_some_and(|ext| ext == "json") && entry.file_type()?.is_file() {
                names.push(entry.file_name());
                if names.len() > MAX_FLEET {
                    return Err("plant-check directory exceeds 10000 JSON files".into());
                }
            }
        }
        if names.is_empty() {
            return Err("plant-check directory has no regular .json files".into());
        }
        names.sort_unstable();
        let mut catalog = Self { pack: Some(Pack::new()?), ..Self::default() };
        for name in names {
            let path = dir.join(&name);
            #[cfg(unix)]
            let file = {
                use rustix::fs::{Mode, OFlags, openat};
                let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
                openat(&root, name.as_os_str(), flags, Mode::empty()).map(File::from).map_err(io::Error::from)
            };
            #[cfg(windows)]
            let file = {
                use std::os::windows::fs::OpenOptionsExt;
                const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x00200000;
                File::options().read(true).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(&path)
            };
            #[cfg(not(any(unix, windows)))]
            let file = File::open(&path);
            let file = file.map_err(|e| format!("{}: {e}", path.display()))?;
            if !file.metadata()?.is_file() {
                return Err(format!("{}: expected a regular JSON file", path.display()).into());
            }
            catalog.add_file(file, None, false).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        Ok(catalog.finish())
    }

    fn plant(&self, id: &str) -> std::result::Result<&Plant, StatusCode> {
        self.by_id.get(id).and_then(|ix| self.plants.get(*ix)).ok_or(StatusCode::NOT_FOUND)
    }

    fn selected(&self, selection: &Selection) -> std::result::Result<(&Plant, &Recording), StatusCode> {
        if selection.attempt.is_some() && (selection.plant.is_none() || selection.demo.is_some()) {
            return Err(StatusCode::BAD_REQUEST);
        }
        let id = selection.plant.as_deref().or(self.initial.as_deref()).ok_or(StatusCode::BAD_REQUEST)?;
        let plant = self.plant(id)?;
        let record = if let Some(attempt) = &selection.attempt {
            plant.records.iter().find(|r| r.demo.is_none() && r.attempt.id == *attempt)
        } else if let Some(demo) = selection.demo.as_deref().or(self.initial_demo.filter(|_| selection.plant.is_none())) {
            plant.records.iter().find(|r| r.demo == Some(demo))
        } else if plant.attempt_count.is_some() {
            return Err(StatusCode::CONFLICT);
        } else {
            plant.records.first()
        };
        Ok((plant, record.ok_or(StatusCode::NOT_FOUND)?))
    }

    fn page(&self, query: &DirectoryQuery) -> Page<'_> {
        let normalized = query.q.to_lowercase();
        let terms: Vec<_> = normalized.split_whitespace().collect();
        let total = self.plants.len();
        let mut matched = 0;
        let mut plants = Vec::with_capacity(PAGE);
        if terms.is_empty() {
            matched = total;
            plants.extend(self.plants.iter().skip(query.offset).take(PAGE));
        } else {
            for plant in self.plants.iter().filter(|p| p.matches(&terms)) {
                if matched >= query.offset && plants.len() < PAGE {
                    plants.push(plant);
                }
                matched += 1;
            }
        }
        let end = query.offset.saturating_add(plants.len());
        Page { feeder: self.feeder.as_deref(), plants, total, matched, offset: query.offset, next_offset: (end < matched).then_some(end) }
    }
}

#[derive(Serialize)]
struct Page<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    feeder: Option<&'a str>,
    plants: Vec<&'a Plant>,
    total: usize,
    matched: usize,
    offset: usize,
    next_offset: Option<usize>,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct DirectoryQuery {
    q: String,
    offset: usize,
}

async fn list(State(catalog): State<Arc<Catalog>>, Query(query): Query<DirectoryQuery>) -> std::result::Result<Response, StatusCode> {
    if query.q.len() > 1024 {
        return Err(StatusCode::BAD_REQUEST);
    }
    tokio::task::spawn_blocking(move || Json(catalog.page(&query)).into_response()).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    plant: Option<String>,
    demo: Option<String>,
    attempt: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlantQuery {
    plant: String,
}

async fn attempts(State(catalog): State<Arc<Catalog>>, Query(query): Query<PlantQuery>) -> std::result::Result<Response, StatusCode> {
    let plant = catalog.plant(&query.plant)?;
    if !plant.demos.is_empty() {
        return Err(StatusCode::NOT_FOUND);
    }
    let attempts: Vec<_> = plant.records.iter().map(|r| &r.attempt).collect();
    Ok(Json(serde_json::json!({ "plant": {"id":plant.id, "name":plant.name, "kind":plant.kind}, "attempts":attempts })).into_response())
}

async fn read(State(catalog): State<Arc<Catalog>>, Query(selection): Query<Selection>) -> std::result::Result<Response, StatusCode> {
    if selection.demo.as_deref().is_some_and(|s| !PlantCase::ALL.iter().any(|case| case.scenario() == s)) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let (plant, record) = catalog.selected(&selection)?;
    let count = plant.records.len();
    let location = record.location.clone();
    let scenarios = plant.demos.join(",");
    let body = match &record.body {
        Body::Inline(bytes) => bytes.clone(),
        Body::Packed { start, len } => {
            let (start, len) = (*start, *len);
            tokio::task::spawn_blocking(move || catalog.pack.as_ref().ok_or_else(|| io::Error::other("missing snapshot"))?.read(start, len))
                .await
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        }
    };
    let mut response = ([(header::CONTENT_TYPE, HeaderValue::from_static("application/json")), (header::CONTENT_LOCATION, location)], body).into_response();
    if !scenarios.is_empty() {
        response.headers_mut().insert("fms-demo-cases", scenarios.parse().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?);
    } else {
        response.headers_mut().insert("fms-attempt-count", HeaderValue::from(count));
    }
    Ok(response)
}

pub(super) fn routes(files: &[PathBuf], dir: Option<&Path>, initial: Option<PlantCase>, digest: Option<&str>, feeder: Option<&str>) -> Result<Router> {
    let mut catalog = match (initial, dir) {
        (Some(case), _) => Catalog::bundled(case)?,
        (_, Some(dir)) => Catalog::from_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?,
        _ => Catalog::private(files, digest)?,
    };
    catalog.feeder = feeder.map(str::to_owned);
    Ok(Router::new()
        .route("/plants", get(desk::shell))
        .route("/plant-check", get(case_entry))
        .route("/api/v1/plants", get(list))
        .route("/api/v1/plant-attempts", get(attempts))
        .route("/api/v1/plant-check", get(read))
        .with_state(Arc::new(catalog)))
}

async fn case_entry(State(catalog): State<Arc<Catalog>>, RawQuery(query): RawQuery) -> Response {
    if query.as_deref().unwrap_or_default().is_empty() && catalog.selected(&Selection::default()).is_err() {
        return axum::response::Redirect::temporary("/plants").into_response();
    }
    desk::shell().await.into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn input(id: &str, name: &str) -> Result<Vec<u8>> {
        let mut value: Value = serde_json::from_slice(example(PlantCase::Battery))?;
        for field in ["/plant/id", "/instruction/plant_id"] {
            *value.pointer_mut(field).ok_or("missing fixture plant ID")? = Value::from(id);
        }
        *value.pointer_mut("/plant/name").ok_or("missing fixture plant name")? = Value::from(name);
        Ok(serde_json::to_vec(&value)?)
    }

    fn recorded_attempt(id: &str, instruction: &str, day: u8, work_order: Option<&str>) -> Result<PlantCheckReview> {
        let raw = std::str::from_utf8(example(PlantCase::Battery))?.replace("2026-07-16", &format!("2026-07-{day:02}"));
        let mut value: Value = serde_json::from_str(&raw)?;
        *value.pointer_mut("/id").ok_or("missing attempt ID")? = id.into();
        *value.pointer_mut("/instruction/id").ok_or("missing instruction ID")? = instruction.into();
        if let Some(reference) = work_order {
            let evidence = value.as_object_mut().ok_or("missing fixture")?;
            evidence.insert("work_order".into(), reference.into());
            evidence.insert("purpose".into(), "retest".into());
        }
        review_bytes(&serde_json::to_vec(&value)?)
    }

    #[test]
    fn dated_attempts_retain_their_own_scope_and_never_default_to_a_later_call() -> Result<()> {
        let mut catalog = Catalog::default();
        let retest = recorded_attempt("retest / A", "again", 19, Some("WO #4/06"))?;
        let digest = retest.input_sha256.clone();
        catalog.add(recorded_attempt("annual", "first", 12, None)?, None, true)?;
        catalog.add(recorded_attempt("retest Z", "other", 19, Some("WO #4/06"))?, None, false)?;
        catalog.add(retest, None, false)?;
        catalog.add(review_bytes(example(PlantCase::Response))?, None, false)?;
        let catalog = catalog.finish();
        let plant = catalog.plant("BESS-04").map_err(|_| "missing history")?;
        let ids: Vec<_> = plant.records.iter().map(|r| r.attempt.id.as_str()).collect();
        assert_eq!(ids, ["retest / A", "retest Z", "annual"]);
        assert_eq!(plant.attempt_count, Some(3));
        let select = |plant: &str, attempt: Option<&str>| Selection { plant: Some(plant.into()), attempt: attempt.map(Into::into), ..Selection::default() };
        assert_eq!(catalog.selected(&Selection::default()).err(), Some(StatusCode::CONFLICT));
        assert_eq!(catalog.selected(&select("BESS-04", None)).err(), Some(StatusCode::CONFLICT));
        assert_eq!(catalog.selected(&select("PV-17", Some("retest / A"))).err(), Some(StatusCode::NOT_FOUND));
        let (_, chosen) = catalog.selected(&select("BESS-04", Some("retest / A"))).map_err(|_| "missing exact attempt")?;
        assert_eq!(chosen.location, "/api/v1/plant-check?plant=BESS-04&attempt=retest+%2F+A");
        let summary = serde_json::to_value(&chosen.attempt)?;
        for (key, expected) in [
            ("work_order", "WO #4/06"),
            ("purpose", "retest"),
            ("input_sha256", digest.as_str()),
            ("response", "measured_response"),
            ("retrieval_status", "retrieved"),
        ] {
            assert_eq!(summary.get(key).and_then(Value::as_str), Some(expected));
        }
        Ok(())
    }

    #[test]
    fn private_admission_checks_identity_duplicate_calls_and_per_plant_budget() -> Result<()> {
        let mut catalog = Catalog::default();
        catalog.add(recorded_attempt("first", "call", 16, None)?, None, true)?;
        assert!(catalog.add(recorded_attempt("first", "other", 20, None)?, None, false).is_err_and(|e| e.to_string().contains("duplicate attempt")));
        assert!(catalog.add(recorded_attempt("alternative", "call", 16, None)?, None, false).is_err_and(|e| e.to_string().contains("already has a recording")));
        assert!(
            catalog.add(review_bytes(&input("BESS-04", "Another battery")?)?, None, false).is_err_and(|e| e.to_string().contains("inconsistent name or kind"))
        );
        for i in 1..MAX_ATTEMPTS {
            let id = format!("attempt-{i}");
            catalog.add(recorded_attempt(&id, &id, 16, None)?, None, false)?;
        }
        assert!(catalog.add(recorded_attempt("another", "another", 16, None)?, None, false).is_err_and(|e| e.to_string().contains("64")));
        assert_eq!(catalog.finish().plants.first().and_then(|p| p.attempt_count), Some(MAX_ATTEMPTS));
        Ok(())
    }

    #[test]
    fn work_order_search_matches_one_ticket_at_a_time_and_returns_each_plant_once() -> Result<()> {
        let mut catalog = Catalog::default();
        catalog.add(recorded_attempt("one", "call-1", 4, Some("WO-052 North"))?, None, true)?;
        catalog.add(recorded_attempt("two", "call-2", 6, Some("WO-063 South"))?, None, false)?;
        catalog.add(recorded_attempt("three", "call-3", 7, Some("WO-052 North"))?, None, false)?;
        let mut solar: Value = serde_json::from_slice(example(PlantCase::Response))?;
        solar.as_object_mut().ok_or("missing solar fixture")?.insert("work_order".into(), "WO-052 North".into());
        catalog.add(review_bytes(&serde_json::to_vec(&solar)?)?, None, false)?;
        let catalog = catalog.finish();
        let hits = |q: &str| catalog.page(&DirectoryQuery { q: q.into(), offset: 0 });
        assert_eq!(hits("wO-052").matched, 2);
        assert_eq!(hits("sToRaGe 052 nOrTh").plants.first().map(|p| p.id.as_str()), Some("BESS-04"));
        assert_eq!(hits("generation 052").matched, 1);
        assert_eq!(hits("052 SOUTH").matched, 0);
        assert_eq!(hits("WO-052 WO-063").matched, 0);
        Ok(())
    }

    #[test]
    fn work_order_references_are_optional_bounded_printable_text() -> Result<()> {
        for invalid in ["", "   ", "two\nlines", &"é".repeat(129)] {
            assert!(recorded_attempt("valid", "call", 16, Some(invalid)).is_err());
        }
        assert!(recorded_attempt(&"é".repeat(129), "call", 16, None).is_err());
        assert!(recorded_attempt("valid", &"é".repeat(129), 16, None).is_err());
        let ok = recorded_attempt("valid", "call", 16, Some(&"é".repeat(128)))?;
        assert!(serde_json::to_value(ok)?.pointer("/evidence/work_order").is_some_and(Value::is_string));
        Ok(())
    }

    #[test]
    fn snapshot_budget_accepts_the_last_byte_and_preserves_it_after_refusal() -> Result<()> {
        let mut pack = Pack::new()?;
        pack.len = MAX_PACKED - 1;
        pack.file.get_mut().map_err(|_| io::Error::other("snapshot lock poisoned"))?.seek(SeekFrom::Start(pack.len))?;
        pack.append(b"a")?;
        assert!(pack.append(b"b").is_err());
        assert_eq!(pack.len, MAX_PACKED);
        assert_eq!(&pack.read(MAX_PACKED - 1, 1)?[..], b"a");
        Ok(())
    }

    #[test]
    fn battery_and_solar_retain_separate_observations_and_available_scenarios() -> Result<()> {
        let catalog = Catalog::bundled(PlantCase::Battery)?;
        let [storage, solar] = catalog.plants.as_slice() else { return Err("expected two distinct plants".into()) };
        assert_eq!(solar.demos, ["response", "no-response", "missing"]);
        assert_eq!(storage.demos, ["response"]);
        let (_, record) = catalog.selected(&Selection::default()).map_err(|_| "missing startup case")?;
        assert_eq!(record.location, "/api/v1/plant-check?plant=BESS-04&demo=response");
        let Body::Inline(ref bytes) = record.body else {
            return Err("expected bundled case".into());
        };
        let output: Value = serde_json::from_slice(bytes)?;
        assert_eq!(output.pointer("/evidence/plant/id").and_then(Value::as_str), Some("BESS-04"));
        assert_eq!(output.pointer("/evidence/instruction/target_kw").and_then(Value::as_f64), Some(-80.0));
        assert_eq!(output.get("response").and_then(Value::as_str), Some("measured_response"));
        assert_eq!(output.get("retrieval_status").and_then(Value::as_str), Some("retrieved"));
        Ok(())
    }

    #[test]
    fn directory_snapshot_is_immutable_and_pages_use_stable_plant_ids() -> Result<()> {
        let dir = tempfile::tempdir()?;
        for n in (0..53).rev() {
            let id = format!("DE-{n:03}");
            let name = if n < 28 { "West battery" } else { "East battery" };
            fs::write(dir.path().join(format!("{id}.json")), input(&id, name)?)?;
        }
        fs::create_dir(dir.path().join("subdir.json"))?;
        fs::write(dir.path().join("subdir.json/invalid.json"), b"malformed")?;
        fs::write(dir.path().join("invalid.txt"), b"malformed")?;
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.path().join("invalid.txt"), dir.path().join("symlink.json"))?;
        let catalog = Catalog::from_dir(dir.path())?;
        drop(dir);
        let page = catalog.page(&DirectoryQuery { q: "BATTERY  West storage".into(), offset: 25 });
        assert_eq!((page.total, page.matched, page.plants.len(), page.next_offset), (53, 28, 3, None));
        assert_eq!(page.plants.first().map(|p| p.id.as_str()), Some("DE-025"));
        assert_eq!(page.plants.last().map(|p| p.id.as_str()), Some("DE-027"));
        let page = catalog.page(&DirectoryQuery::default());
        assert_eq!(page.next_offset, Some(25));
        assert_eq!(page.plants.first().map(|p| p.id.as_str()), Some("DE-028"));
        let empty = catalog.page(&DirectoryQuery { q: "unlisted".into(), offset: 0 });
        assert_eq!((empty.total, empty.matched, empty.plants.len(), empty.next_offset), (53, 0, 0, None));
        let page = catalog.page(&DirectoryQuery { offset: usize::MAX, q: "battery".into() });
        assert_eq!((page.offset, page.matched, page.plants.len(), page.next_offset), (usize::MAX, 53, 0, None));
        assert_eq!(catalog.selected(&Selection::default()).err(), Some(StatusCode::BAD_REQUEST));
        let (_, selected) = catalog.selected(&Selection { plant: Some("DE-052".into()), ..Selection::default() }).map_err(|_| "missing selected plant")?;
        let Body::Packed { start, len } = selected.body else {
            return Err("expected disk snapshot".into());
        };
        let saved = catalog.pack.as_ref().ok_or("missing pack")?.read(start, len)?;
        assert_eq!(saved.as_ref(), serde_json::to_vec(&review_bytes(&input("DE-052", "East battery")?)?)?);
        Ok(())
    }
}
