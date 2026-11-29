//! Read-only review of a synthetic 2026 individual active-power test.
use crate::hex;
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

pub(crate) const MAX_BYTES: usize = 1024 * 1024;
const MAX_READINGS: usize = 512;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum PlantCase {
    Response,
    NoResponse,
    Missing,
    Battery,
}

impl PlantCase {
    pub(crate) const ALL: [Self; 4] = [Self::Response, Self::NoResponse, Self::Missing, Self::Battery];

    pub(crate) fn scenario(self) -> &'static str {
        match self {
            Self::Response | Self::Battery => "response",
            Self::NoResponse => "no-response",
            Self::Missing => "missing",
        }
    }
}

pub(crate) fn example(case: PlantCase) -> &'static [u8] {
    match case {
        PlantCase::Response => include_bytes!("../fixtures/plant-check/response.json"),
        PlantCase::NoResponse => include_bytes!("../fixtures/plant-check/no-response.json"),
        PlantCase::Battery => include_bytes!("../fixtures/plant-check/battery.json"),
        PlantCase::Missing => include_bytes!("../fixtures/plant-check/missing.json"),
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PlantEvidence {
    id: String,
    origin: Origin,
    profile: Profile,
    purpose: Purpose,
    #[serde(skip_serializing_if = "Option::is_none")]
    work_order: Option<String>,
    test_year: i16,
    sign_convention: SignConvention,
    plant: Plant,
    instruction: Instruction,
    readings: Vec<Reading>,
    retrieval: Retrieval,
    determination: Option<Determination>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Origin {
    Synthetic,
}

#[derive(Deserialize, Serialize)]
enum Profile {
    #[serde(rename = "individual-active-power-2026-v2")]
    Individual2026,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Purpose {
    AnnualCheck,
    Retest,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum SignConvention {
    PositiveFeedInKw,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Plant {
    id: String,
    name: String,
    kind: PlantKind,
    boundary: String,
    boundary_kind: BoundaryKind,
    meter_source: String,
    control_path: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PlantKind {
    Generation,
    Storage,
}

#[derive(Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum BoundaryKind {
    IndividualPlant,
    Aggregate,
    Unknown,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Instruction {
    id: String,
    kind: InstructionKind,
    plant_id: String,
    control_path: String,
    baseline_from: Timestamp,
    dispatched_at: Timestamp,
    acknowledgement_id: Option<String>,
    acknowledged_at: Option<Timestamp>,
    target_kw: f64,
    tolerance_kw: f64,
    assess_from: Timestamp,
    ends_at: Timestamp,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum InstructionKind {
    InjectionSetpoint,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Reading {
    id: String,
    at: Timestamp,
    source: String,
    boundary: String,
    injection_kw: Option<f64>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Retrieval {
    id: String,
    requested_at: Timestamp,
    reply: Option<Reply>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    id: String,
    at: Timestamp,
    reading_id: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Determination {
    outcome: Adjustment,
    reviewer: String,
    at: Timestamp,
    reason: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Adjustment {
    MeasuredResponse,
    NoMeasuredResponse,
    Incomplete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum RetrievalStatus {
    Retrieved,
    Unavailable,
}

#[derive(Serialize)]
pub(crate) struct PlantCheckReview {
    pub input_sha256: String,
    evidence: PlantEvidence,
    response: Adjustment,
    retrieval_status: RetrievalStatus,
    baseline_id: Option<String>,
    assessment_ids: Vec<String>,
    findings: Vec<String>,
}

#[derive(Serialize)]
pub(crate) struct Attempt {
    pub(crate) id: String,
    #[serde(skip)]
    pub(crate) instruction_id: String,
    pub(crate) dispatched_at: Timestamp,
    purpose: Purpose,
    pub(crate) work_order: Option<String>,
    response: Adjustment,
    retrieval_status: RetrievalStatus,
    input_sha256: String,
}

impl PlantCheckReview {
    pub(crate) fn plant(&self) -> (&str, &str, PlantKind) {
        let plant = &self.evidence.plant;
        (&plant.id, &plant.name, plant.kind)
    }

    pub(crate) fn attempt(&self) -> Attempt {
        Attempt {
            id: self.evidence.id.clone(),
            instruction_id: self.evidence.instruction.id.clone(),
            dispatched_at: self.evidence.instruction.dispatched_at,
            purpose: self.evidence.purpose,
            work_order: self.evidence.work_order.clone(),
            response: self.response,
            retrieval_status: self.retrieval_status,
            input_sha256: self.input_sha256.clone(),
        }
    }
}

fn text(value: &str) -> Result<()> {
    if value.trim().is_empty() || value.chars().any(char::is_control) {
        return Err("plant check identifiers and labels must be nonempty printable text".into());
    }
    Ok(())
}

impl PlantEvidence {
    fn validate(&self) -> Result<()> {
        if self.readings.len() > MAX_READINGS {
            return Err("plant check evidence exceeds 512 meter rows".into());
        }
        let plant = &self.plant;
        let call = &self.instruction;
        if self.id.len() > 256 || call.id.len() > 256 {
            return Err("plant attempt and instruction IDs must fit in 256 UTF-8 bytes".into());
        }
        if let Some(reference) = &self.work_order {
            text(reference)?;
            if reference.len() > 256 {
                return Err("work-order reference exceeds 256 UTF-8 bytes".into());
            }
        }
        for value in [&self.id, &plant.id, &plant.name, &plant.boundary, &plant.meter_source, &plant.control_path, &call.plant_id, &call.control_path] {
            text(value)?;
        }
        if self.test_year != 2026 || call.dispatched_at.in_tz("Europe/Berlin")?.year() != self.test_year {
            return Err("the plant check and dispatch must belong to the 2026 profile year in Europe/Berlin".into());
        }
        if !(call.baseline_from < call.dispatched_at && call.dispatched_at <= call.assess_from && call.assess_from < call.ends_at) {
            return Err("expected a baseline before dispatch and a settled assessment window before control ends".into());
        }
        if call.dispatched_at.duration_since(call.baseline_from) > SignedDuration::from_mins(15)
            || call.ends_at.duration_since(call.dispatched_at) > SignedDuration::from_hours(1)
        {
            return Err("this rehearsal uses a baseline of at most 15 minutes and a test of at most 60 minutes".into());
        }
        if call.tolerance_kw < 0.0 || !call.tolerance_kw.is_finite() || !call.target_kw.is_finite() {
            return Err("a finite injection setpoint and nonnegative finite tolerance in kW are required".into());
        }
        if matches!(plant.kind, PlantKind::Generation) && call.target_kw < 0.0 {
            return Err("a negative injection setpoint requests charging and requires a storage plant".into());
        }
        if call.acknowledged_at.is_some_and(|at| at < call.dispatched_at) || call.acknowledgement_id.is_some() != call.acknowledged_at.is_some() {
            return Err("an acknowledgement requires its own ID and a timestamp at or after dispatch".into());
        }
        let mut ids = BTreeSet::new();
        let mut instants = BTreeSet::new();
        let evidence_ids = [&call.id, &self.retrieval.id].into_iter().chain(call.acknowledgement_id.iter()).chain(self.retrieval.reply.iter().map(|r| &r.id));
        for id in evidence_ids.chain(self.readings.iter().map(|r| &r.id)) {
            text(id)?;
            if !ids.insert(id) {
                return Err("instruction, receipt, query, reply and meter rows need unique evidence IDs".into());
            }
        }
        let mut latest = call.ends_at.max(self.retrieval.requested_at);
        if let Some(at) = call.acknowledged_at {
            latest = latest.max(at);
        }
        for row in &self.readings {
            text(&row.source)?;
            text(&row.boundary)?;
            if row.injection_kw.is_some_and(|kw| !kw.is_finite()) || !instants.insert((&row.source, &row.boundary, row.at)) {
                return Err("each meter instant must carry a single finite kW value or an unavailable marker".into());
            }
            latest = latest.max(row.at);
        }
        if let Some(reply) = &self.retrieval.reply {
            if reply.at < self.retrieval.requested_at || !self.readings.iter().any(|r| r.id == reply.reading_id) {
                return Err("a retrieval reply must follow the request and identify an existing meter row".into());
            }
            latest = latest.max(reply.at);
        }
        if let Some(decision) = &self.determination {
            text(&decision.reviewer)?;
            text(&decision.reason)?;
            if decision.at < latest {
                return Err("the recorded operator review predates the end of the test or supplied evidence".into());
            }
        }
        Ok(())
    }

    fn commissioned_meter(&self, row: &Reading) -> bool {
        self.plant.boundary_kind == BoundaryKind::IndividualPlant && row.source == self.plant.meter_source && row.boundary == self.plant.boundary
    }

    fn response(&self, baseline: Option<&Reading>, assessment: &[&Reading]) -> (Adjustment, &'static str) {
        let call = &self.instruction;
        if call.plant_id != self.plant.id || call.control_path != self.plant.control_path {
            return (Adjustment::Incomplete, "The instruction does not identify this plant and its commissioned control path.");
        }
        if self.plant.boundary_kind != BoundaryKind::IndividualPlant {
            return (Adjustment::Incomplete, "An individual plant assessment requires a commissioned individual measurement boundary.");
        }
        let Some(before) = baseline.and_then(|r| r.injection_kw) else {
            return (Adjustment::Incomplete, "The baseline window lacks a usable last reading from the commissioned plant meter.");
        };
        let near = |value: f64, reference: f64| (value - reference).abs() <= call.tolerance_kw;
        if near(before, call.target_kw) {
            return (Adjustment::Incomplete, "The pre-test power was already inside the requested band. This instruction cannot demonstrate an adjustment.");
        }
        if assessment.len() < 2 || assessment.iter().any(|r| r.injection_kw.is_none()) {
            return (Adjustment::Incomplete, "The settled response window requires two or more commissioned readings and has missing plant-meter evidence.");
        }
        let mut values = assessment.iter().filter_map(|r| r.injection_kw);
        if values.clone().all(|kw| near(kw, call.target_kw)) {
            (Adjustment::MeasuredResponse, "All settled readings from the commissioned plant meter reached the requested band.")
        } else if values.all(|kw| !near(kw, call.target_kw) && near(kw, before)) {
            (Adjustment::NoMeasuredResponse, "All settled readings stayed within the baseline band and outside the requested band.")
        } else {
            (Adjustment::Incomplete, "The settled observations show a partial or inconsistent adjustment. Review the original readings.")
        }
    }

    fn retrieval_status(&self) -> Result<RetrievalStatus> {
        let Some(reply) = &self.retrieval.reply else {
            return Ok(RetrievalStatus::Unavailable);
        };
        let requested = self.retrieval.requested_at;
        let call = &self.instruction;
        if !(call.baseline_from..call.ends_at).contains(&requested)
            || requested.in_tz("Europe/Berlin")?.year() != self.test_year
            || reply.at.in_tz("Europe/Berlin")?.year() != self.test_year
        {
            return Ok(RetrievalStatus::Unavailable);
        }
        let found = self.readings.iter().any(|r| {
            r.id == reply.reading_id && self.commissioned_meter(r) && r.injection_kw.is_some() && requested <= r.at && r.at <= reply.at && r.at < call.ends_at
        });
        Ok(if found { RetrievalStatus::Retrieved } else { RetrievalStatus::Unavailable })
    }
}

pub(crate) fn review_bytes(bytes: &[u8]) -> Result<PlantCheckReview> {
    if bytes.len() > MAX_BYTES {
        return Err("plant check evidence exceeds 1 MiB".into());
    }
    let mut de = serde_json::Deserializer::from_slice(bytes);
    let evidence: PlantEvidence = serde_path_to_error::deserialize(&mut de)?;
    de.end()?;
    evidence.validate()?;
    let c = &evidence.instruction;
    let meter = evidence.readings.iter().filter(|r| evidence.commissioned_meter(r));
    let baseline = meter.clone().filter(|r| c.baseline_from <= r.at && r.at < c.dispatched_at).max_by_key(|r| r.at);
    let mut assessment: Vec<_> = meter.filter(|r| c.assess_from <= r.at && r.at < c.ends_at).collect();
    assessment.sort_by_key(|r| r.at);
    let (response, finding) = evidence.response(baseline, &assessment);
    if evidence.determination.as_ref().is_some_and(|d| d.outcome != Adjustment::Incomplete && d.outcome != response) {
        return Err("recorded adjustment determination is unsupported by the commissioned plant-meter evidence".into());
    }
    let retrieval_status = evidence.retrieval_status()?;
    let mut findings = vec![finding.to_string()];
    if retrieval_status == RetrievalStatus::Unavailable {
        findings
            .push("Actual feed-in retrieval lacks a usable commissioned reading sampled for a query within this test and returned in the test year.".into());
    }
    Ok(PlantCheckReview {
        input_sha256: hex(&Sha256::digest(bytes)),
        response,
        retrieval_status,
        baseline_id: baseline.map(|r| r.id.clone()),
        assessment_ids: assessment.iter().map(|r| r.id.clone()).collect(),
        findings,
        evidence,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn changed(case: PlantCase, edits: &[(&str, Value)]) -> Result<PlantCheckReview> {
        let mut input: Value = serde_json::from_slice(example(case))?;
        for (path, value) in edits {
            *input.pointer_mut(path).ok_or_else(|| format!("missing fixture field {path}"))? = value.clone();
        }
        review_bytes(&serde_json::to_vec(&input)?)
    }

    #[test]
    fn cases_separate_physical_action_from_the_individual_meter_query() -> Result<()> {
        for (case, response, retrieval) in [
            (PlantCase::Response, Adjustment::MeasuredResponse, RetrievalStatus::Retrieved),
            (PlantCase::NoResponse, Adjustment::NoMeasuredResponse, RetrievalStatus::Retrieved),
            (PlantCase::Missing, Adjustment::Incomplete, RetrievalStatus::Unavailable),
        ] {
            let bytes = example(case);
            let review = review_bytes(bytes)?;
            assert_eq!(review.response, response);
            assert_eq!(review.retrieval_status, retrieval);
            assert_eq!(review.baseline_id.as_deref(), Some("meter-2"));
            assert_eq!(review.assessment_ids, ["meter-4", "meter-5"]);
            assert_eq!(review.input_sha256, hex(&Sha256::digest(bytes)));
        }
        for row in ["meter-2", "meter-6"] {
            let review = changed(PlantCase::Response, &[("/retrieval/reply/reading_id", json!(row))])?;
            assert_eq!(review.retrieval_status, RetrievalStatus::Unavailable, "{row}");
            assert_eq!(review.response, Adjustment::MeasuredResponse);
        }
        Ok(())
    }

    #[test]
    fn an_unrelated_retrieval_cannot_be_attributed_to_the_adjustment() -> Result<()> {
        for requested in ["2025-07-16T10:06:59Z", "2026-07-15T10:06:59Z"] {
            let review = changed(PlantCase::Response, &[("/retrieval/requested_at", json!(requested))])?;
            assert_eq!(review.retrieval_status, RetrievalStatus::Unavailable);
            assert_eq!(review.response, Adjustment::MeasuredResponse);
        }
        let later = changed(PlantCase::Response, &[("/retrieval/reply/at", json!("2027-01-01T10:00:00Z")), ("/determination", Value::Null)])?;
        assert_eq!(later.retrieval_status, RetrievalStatus::Unavailable);
        let recovery = changed(
            PlantCase::Response,
            &[
                ("/retrieval/requested_at", json!("2026-07-16T10:09:00Z")),
                ("/retrieval/reply/at", json!("2026-07-16T10:10:02Z")),
                ("/retrieval/reply/reading_id", json!("meter-6")),
            ],
        )?;
        assert_eq!(recovery.retrieval_status, RetrievalStatus::Unavailable);
        Ok(())
    }

    #[test]
    fn excessive_readings_are_rejected_before_projection() -> Result<()> {
        let input: Value = serde_json::from_slice(example(PlantCase::Response))?;
        let row = input.pointer("/readings/0").ok_or("missing test meter")?;
        let too_many = Value::Array(vec![row.clone(); MAX_READINGS + 1]);
        assert!(changed(PlantCase::Response, &[("/readings", too_many)]).is_err_and(|error| error.to_string().contains("512")));
        Ok(())
    }

    #[test]
    fn receipt_cannot_overrule_missing_or_unrelated_evidence() -> Result<()> {
        for (path, change) in [
            ("/plant/boundary_kind", json!("aggregate")),
            ("/plant/boundary_kind", json!("unknown")),
            ("/plant/meter_source", json!("other-meter")),
            ("/instruction/plant_id", json!("storage-99")),
            ("/instruction/control_path", json!("market-controller")),
            ("/readings/1/injection_kw", Value::Null),
            ("/readings/3/boundary", json!("feeder-aggregate")),
            ("/readings/3/injection_kw", Value::Null),
            ("/readings/3/injection_kw", json!(88)),
            ("/instruction/target_kw", json!(120)),
            ("/instruction/ends_at", json!("2026-07-16T10:07:00Z")),
        ] {
            assert!(changed(PlantCase::Response, &[(path, change.clone())]).is_err(), "{path}");
            let review = changed(PlantCase::Response, &[("/determination", Value::Null), (path, change)])?;
            assert_eq!(review.response, Adjustment::Incomplete, "{path}");
        }
        assert!(changed(PlantCase::Missing, &[("/determination/outcome", json!("measured_response"))]).is_err());
        Ok(())
    }

    #[test]
    fn wrong_purpose_dangling_rows_and_impossible_times_are_rejected() {
        for (path, change) in [
            ("/profile", json!("field-profile")),
            ("/purpose", json!("eeg_first_test")),
            ("/origin", json!("field")),
            ("/sign_convention", json!("positive_import_kw")),
            ("/test_year", json!(2025)),
            ("/instruction/kind", json!("premises_import_cap")),
            ("/instruction/tolerance_kw", json!(-3)),
            ("/instruction/target_kw", json!(-60)),
            ("/instruction/baseline_from", json!("2025-07-16T10:01:00Z")),
            ("/instruction/ends_at", json!("2026-07-16T11:03:01Z")),
            ("/instruction/assess_from", json!("2026-07-16T10:10:00Z")),
            ("/instruction/acknowledgement_id", Value::Null),
            ("/determination/at", json!("2026-07-16T10:01:00Z")),
            ("/determination/reason", json!("  ")),
            ("/retrieval/reply/reading_id", json!("unknown")),
            ("/retrieval/reply/at", json!("2026-07-16T10:02:00Z")),
            ("/readings/0/id", json!("query-17")),
            ("/readings/1/at", json!("2026-07-16T10:01:30Z")),
        ] {
            assert!(changed(PlantCase::Response, &[(path, change)]).is_err(), "{path}");
        }
        assert!(review_bytes(&vec![b' '; MAX_BYTES + 1]).is_err());
    }

    #[test]
    fn signed_storage_target_zero_and_inclusive_tolerance_bounds_are_observable() -> Result<()> {
        let storage = [
            ("/plant/kind", json!("storage")),
            ("/instruction/target_kw", json!(-60)),
            ("/readings/3/injection_kw", json!(-63)),
            ("/readings/4/injection_kw", json!(-57)),
        ];
        assert_eq!(changed(PlantCase::Response, &storage)?.response, Adjustment::MeasuredResponse);
        let zero = [("/instruction/target_kw", json!(0)), ("/readings/3/injection_kw", json!(0)), ("/readings/4/injection_kw", json!(0))];
        assert_eq!(changed(PlantCase::Response, &zero)?.response, Adjustment::MeasuredResponse);
        let independent = [("/retrieval/reply", Value::Null), ("/instruction/acknowledgement_id", Value::Null), ("/instruction/acknowledged_at", Value::Null)];
        let review = changed(PlantCase::Response, &independent)?;
        assert_eq!(review.response, Adjustment::MeasuredResponse);
        assert_eq!(review.retrieval_status, RetrievalStatus::Unavailable);
        Ok(())
    }
}
