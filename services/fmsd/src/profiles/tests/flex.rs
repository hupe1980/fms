//! The flexibility market's profiles: what FMS emits must be the umbrella's examples byte for
//! byte, and must pass the umbrella's own checker when that checkout is present.

use crate::profiles::flex::{self, Baseline};
use flexibility::baseline::dprognosis;
use flexibility::jiff::civil::date;
use flexibility::{Grid, IspDuration, MeasurementPoint, Provenance, Rounding, Schedule, Series, Window, mw};
use jiff::Timestamp;
use serde_json::{Value, json};
use std::{error::Error, path::PathBuf, process::Command};
use uftp::{
    ActivationFactor, Amount, Currency, FlexHeader, FlexOrder, FlexOrderSettlement, FlexRequest, FlexRequestIsp, IspSpan, MessageUuid, Metadata, PowerIsp,
    SettlementIsp,
};

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

const SETTLEMENT_DIGEST: &str = "sha256:d562cf9b2746a1e4ce52762045a20b46a865556708f0f0586f5c9972c22ae151";

/// An umbrella example, vendored from `contracts/profiles/`.
fn fixture(name: &str) -> Result<String> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/profiles/flex").join(format!("{name}@1.example.json"));
    Ok(std::fs::read_to_string(path)?)
}

/// The examples' layout: two-space JSON and a final newline.
fn pretty(value: &impl serde::Serialize) -> Result<String> {
    Ok(serde_json::to_string_pretty(value)? + "\n")
}

/// The field a refused mapping names.
fn refused<T>(result: std::result::Result<T, flex::Error>) -> Result<String> {
    Ok(result.err().ok_or("unexpectedly accepted")?.field)
}

fn meta(sender: &str, recipient: &str, id: &str) -> Result<Metadata> {
    Ok(Metadata::new(sender.parse()?, recipient.parse()?, "2026-11-30T10:00:00Z".parse()?, id.parse()?))
}

fn header(id: &str) -> Result<FlexHeader> {
    Ok(FlexHeader::new(meta("dso.example", "agr.example", id)?, "Europe/Berlin".parse()?, date(2026, 12, 1), "ea1.2026-11.dso.example:cp-17".parse()?))
}

fn uftp_request() -> Result<FlexRequest> {
    let span = |s, d| IspSpan::new(s, d);
    Ok(FlexRequest::new(
        header("3f2b8c1e-4d5a-4b6c-9e7f-0a1b2c3d4e5f")?,
        "2026-11-30T12:00:00Z".parse()?,
        vec![
            FlexRequestIsp::available(span(1, 68)?, 0, 12_000_000),
            FlexRequestIsp::requested(span(69, 5)?, -8_000_000, -2_000_000),
            FlexRequestIsp::available(span(74, 23)?, 0, 12_000_000),
        ],
    ))
}

fn uftp_order(baseline_reference: Option<&str>) -> Result<FlexOrder> {
    Ok(FlexOrder {
        header: header("c1d2e3f4-a5b6-4c7d-8e9f-0a1b2c3d4e5f")?,
        isps: vec![PowerIsp { span: IspSpan::new(69, 5)?, power: -2_000_000 }],
        unsolicited: Some(false),
        flex_offer_message_id: Some("7a8b9c0d-1e2f-4a3b-8c4d-5e6f7a8b9c0d".parse()?),
        service_type: None,
        contract_id: None,
        d_prognosis_message_id: None,
        baseline_reference: baseline_reference.map(str::to_owned),
        price: "180.00".parse()?,
        currency: Currency::EUR,
        order_reference: "DSO-2026-1201-0042".into(),
        option_reference: Some("opt-1".into()),
        activation_factor: ActivationFactor::FULL,
    })
}

/// UFTP 3.1 § 2.6's example, settled by `flexibility`: 2 MW ordered down from a 10 MW
/// D-Prognosis, actual 7–11 MW, 36.00 EUR penalty by the contract.
fn our_settlement() -> Result<flex::FlexSettlement> {
    let order = uftp_order(None)?;
    let ordered = flexibility::uftp::ordered(&order, Rounding::HalfAwayFromZero)?;
    let grid: Grid = ordered.grid().clone();
    assert_eq!(grid, Grid::day(date(2026, 12, 1), &jiff::tz::TimeZone::get("Europe/Berlin")?, IspDuration::FIFTEEN_MINUTES)?.slice(69..=73)?);
    let who = Provenance::new("agr.example", "d-prognosis", grid.start());
    let base = dprognosis(&Schedule::new(Series::filled(grid.clone(), mw!(10)), who), Window::new(grid.start(), grid.end())?)?;
    let actual = Series::new(grid, vec![mw!(7), mw!(8), mw!(9), mw!(10), mw!(11)])?;
    let ours = flexibility::settle(&base, &actual, &ordered, MeasurementPoint::ConnectionPoint)?;
    let message = meta("dso.example", "agr.example", "e9f8a7b6-c5d4-4e3f-a2b1-c0d9e8f7a6b5")?;
    Ok(flex::settle(&message, Currency::EUR, &order, &ours, "36.00".parse()?)?)
}

/// Replaces the value at a JSON pointer.
fn set(value: &mut Value, pointer: &str, to: Value) -> Result {
    *value.pointer_mut(pointer).ok_or_else(|| format!("no {pointer}"))? = to;
    Ok(())
}

#[test]
fn request_order_and_settlement_are_the_umbrella_examples_byte_for_byte() -> Result {
    assert_eq!(pretty(&flex::request(&uftp_request()?)?)?, fixture("flex-request")?);
    assert_eq!(pretty(&flex::order(&uftp_order(Some("dprognosis@1"))?)?)?, fixture("flex-order")?);

    let mut settlement = our_settlement()?;
    assert_eq!(settlement.settlement_digest.as_deref(), Some(SETTLEMENT_DIGEST));
    assert_eq!(flex::digest(&settlement)?, SETTLEMENT_DIGEST, "the digest ignores its own field");
    settlement.settlement_digest = None;
    assert_eq!(pretty(&settlement)?, fixture("flex-settlement")?);
    Ok(())
}

#[test]
fn a_received_settlement_maps_its_deficiency_as_a_magnitude() -> Result {
    // uftp reads PowerDeficiency with the order's sign (SS-25); the profile fixes a magnitude.
    let order = uftp_order(Some("dprognosis@1"))?;
    let isp = |start, actual: i64, delivered, deficiency| -> Result<SettlementIsp> {
        Ok(SettlementIsp {
            span: IspSpan::single(start)?,
            baseline_power: 10_000_000,
            ordered_flex_power: -2_000_000,
            actual_power: actual,
            delivered_flex_power: delivered,
            power_deficiency: deficiency,
        })
    };
    let item = order
        .settlement(vec![
            isp(69, 7_000_000, -2_000_000, 0)?,
            isp(70, 8_000_000, -2_000_000, 0)?,
            isp(71, 9_000_000, -1_000_000, -1_000_000)?,
            isp(72, 10_000_000, 0, -2_000_000)?,
            isp(73, 11_000_000, 0, -3_000_000)?,
        ])
        .with_penalty("36.00".parse()?)?;
    let message = meta("dso.example", "agr.example", "e9f8a7b6-c5d4-4e3f-a2b1-c0d9e8f7a6b5")?;
    let mut doc = flex::settlement(&message, Currency::EUR, &order, &item)?;
    assert_eq!(doc, our_settlement()?, "a received item and our own settlement give one document");
    doc.settlement_digest = None;
    assert_eq!(pretty(&doc)?, fixture("flex-settlement")?);
    Ok(())
}

#[test]
fn mappings_refuse_what_the_profiles_cannot_say() -> Result {
    let mut request = uftp_request()?;
    request.isps.first_mut().ok_or("no ISP")?.disposition = None;
    assert_eq!(refused(flex::request(&request))?, "isps[0].disposition");
    let mut request = uftp_request()?;
    request.isps.get_mut(1).ok_or("no ISP")?.max_power = (1 << 53) + 1;
    assert_eq!(refused(flex::request(&request))?, "isps[1].max_power");

    // The 25-hour autumn day has 1500 ISPs at PT1M.
    let mut late = uftp_request()?;
    late.isps.first_mut().ok_or("no ISP")?.span = IspSpan::new(1450, 1)?;
    assert_eq!(flex::request(&late)?.isps.first().map(|i| i.start), Some(1450));
    late.isps.first_mut().ok_or("no ISP")?.span = IspSpan::new(1501, 1)?;
    assert_eq!(refused(flex::request(&late))?, "isps[0]");

    let mut order = uftp_order(Some("mbma@1"))?;
    order.d_prognosis_message_id = Some(MessageUuid::from_bytes([7; 16]));
    assert_eq!(refused(flex::order(&order))?, "baseline");
    let order = uftp_order(Some("GOPACS-baseline"))?;
    assert_eq!(refused(flex::order(&order))?, "baseline", "only flexibility method ids");
    let mut order = uftp_order(None)?;
    order.order_reference = " padded".into();
    assert_eq!(refused(flex::order(&order))?, "client_reference");

    let order = uftp_order(None)?;
    let message = meta("dso.example", "agr.example", "e9f8a7b6-c5d4-4e3f-a2b1-c0d9e8f7a6b5")?;
    let mut item: FlexOrderSettlement = order.settlement(vec![]);
    assert_eq!(refused(flex::settlement(&message, Currency::EUR, &order, &item))?, "baseline", "a settlement must name its baseline");
    item.order_reference = Some("DSO-other".into());
    assert_eq!(refused(flex::settlement(&message, Currency::EUR, &order, &item))?, "client_reference");
    Ok(())
}

#[test]
fn a_partial_activation_is_ordered_unscaled_and_settled_scaled() -> Result {
    let mut order = uftp_order(None)?;
    order.activation_factor = "0.55".parse()?;
    order.isps.first_mut().ok_or("no ISP")?.power = -1_001;
    let doc = flex::order(&order)?;
    assert_eq!(doc.activation_factor, "0.55");
    assert_eq!(doc.isps.first().map(|i| i.power), Some(-1_001), "the order carries the option's power, as on the wire");
    assert_eq!(doc.price, flex::Money { currency: "EUR".into(), value: "180.00".into(), scale: 2 }, "and its price");

    // The factor applies once, at settlement: −550.55 W rounds half away from zero.
    let ordered = flexibility::uftp::ordered(&order, Rounding::HalfAwayFromZero)?;
    let grid: Grid = ordered.grid().clone();
    let who = Provenance::new("agr.example", "d-prognosis", grid.start());
    let base = dprognosis(&Schedule::new(Series::filled(grid.clone(), mw!(10)), who), Window::new(grid.start(), grid.end())?)?;
    let ours = flexibility::settle(&base, &Series::filled(grid, mw!(10)), &ordered, MeasurementPoint::ConnectionPoint)?;
    let message = meta("dso.example", "agr.example", "e9f8a7b6-c5d4-4e3f-a2b1-c0d9e8f7a6b5")?;
    let settled = flex::settle(&message, Currency::EUR, &order, &ours, "0.00".parse()?)?;
    assert!(settled.isps.iter().all(|i| i.ordered_flex_power == -551), "{:?}", settled.isps);
    assert_eq!(settled.price.value, "99.00", "the settled price is the price × the factor");
    Ok(())
}

#[test]
fn an_offer_document_becomes_a_uftp_offer() -> Result {
    let data: Value = serde_json::from_str(&fixture("flex-offer")?)?;
    let time: Timestamp = "2026-11-30T11:00:00Z".parse()?;
    let doc = flex::read_offer(data.clone())?;
    assert_eq!(doc.baseline, Some(Baseline::Method("dprognosis@1".into())));
    let request_id: MessageUuid = "3f2b8c1e-4d5a-4b6c-9e7f-0a1b2c3d4e5f".parse()?;
    let offer = flex::offer(&doc, time, Some(request_id))?;
    assert_eq!(offer.header.meta.conversation_id, request_id);
    assert_eq!(offer.header.meta.timestamp, time);
    assert_eq!(offer.flex_request_message_id, Some(request_id));
    assert_eq!(offer.baseline_reference.as_deref(), Some("dprognosis@1"));
    let [option] = offer.options.as_slice() else { return Err("expected one option".into()) };
    assert_eq!((option.price, option.min_activation_factor), ("180.00".parse::<Amount>()?, "0.5".parse()?));
    assert_eq!(option.isps, [PowerIsp { span: IspSpan::new(69, 5)?, power: -2_000_000 }]);

    // A stated conversation wins over the caller's guess.
    let mut answering = data.clone();
    answering
        .pointer_mut("/market")
        .and_then(Value::as_object_mut)
        .ok_or("no market")?
        .insert("conversation_id".into(), json!("5d4c3b2a-1f0e-4d9c-8b7a-6f5e4d3c2b1a"));
    let stated = flex::offer(&flex::read_offer(answering)?, time, Some(request_id))?;
    assert_eq!(stated.header.meta.conversation_id, "5d4c3b2a-1f0e-4d9c-8b7a-6f5e4d3c2b1a".parse::<MessageUuid>()?);

    let mut extra = data.clone();
    extra.as_object_mut().ok_or("an offer")?.insert("surprise".into(), json!(1));
    let read = flex::read_offer(extra)?;
    assert_eq!(serde_json::to_value(&read)?.get("surprise"), None, "open for reading: a minor addition is read past, not kept");
    let mut other = data;
    set(&mut other, "/profile", json!("flex-order@1"))?;
    assert!(flex::read_offer(other).is_err());
    let mut scale = doc.clone();
    scale.options.first_mut().ok_or("no option")?.price.scale = 3;
    assert_eq!(refused(flex::offer(&scale, time, None))?, "options[0].price");
    let mut late = doc.clone();
    late.expiration = "2026-12-02T00:00:00Z".into();
    assert_eq!(refused(flex::offer(&late, time, None))?, "offer", "uftp's rules apply: an offer expires before its ISPs");
    Ok(())
}

/// Runs `uv run <umbrella>/contracts/check.py` on every document FMS emits. The umbrella is a
/// sibling checkout (`FMS_UMBRELLA` overrides it); without it, or without `uv`, the test says
/// so and passes, because the byte-for-byte tests above pin the same examples.
#[test]
fn emitted_documents_pass_the_umbrella_checker() -> Result {
    let umbrella =
        std::env::var_os("FMS_UMBRELLA").map_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../open-utility-stack"), PathBuf::from);
    let check = umbrella.join("contracts/check.py");
    if !check.exists() || Command::new("uv").arg("--version").output().is_err() {
        eprintln!("skipped: no umbrella checkout at {} or no uv", umbrella.display());
        return Ok(());
    }
    let dir = std::env::temp_dir().join(format!("fms-flex-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let mut late = uftp_request()?;
    late.isps.first_mut().ok_or("no ISP")?.span = IspSpan::new(1450, 1)?;
    let mut partial = uftp_order(None)?;
    partial.activation_factor = "0.55".parse()?;
    let mut answer = uftp_order(None)?;
    answer.header.meta = answer.header.meta.clone().in_conversation("3f2b8c1e-4d5a-4b6c-9e7f-0a1b2c3d4e5f".parse()?);
    let answering = flex::order(&answer)?;
    assert_eq!(answering.market.conversation_id.as_deref(), Some("3f2b8c1e-4d5a-4b6c-9e7f-0a1b2c3d4e5f"), "an answer names its conversation");
    let documents = [
        ("flex-request@1", "request", pretty(&flex::request(&uftp_request()?)?)?),
        ("flex-request@1", "late-request", pretty(&flex::request(&late)?)?),
        ("flex-order@1", "order", pretty(&flex::order(&uftp_order(Some("dprognosis@1"))?)?)?),
        ("flex-order@1", "partial-order", pretty(&flex::order(&partial)?)?),
        ("flex-order@1", "answering-order", pretty(&answering)?),
        ("flex-settlement@1", "settlement", pretty(&our_settlement()?)?),
    ];
    for (profile, name, text) in documents {
        let path = dir.join(format!("{name}.json"));
        std::fs::write(&path, text)?;
        let out = Command::new("uv").arg("run").arg("--quiet").arg(&check).arg(profile).arg(&path).output()?;
        assert!(out.status.success(), "{name} fails {profile}:\n{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

#[test]
fn the_umbrella_prognosis_is_read_and_covers_the_day() -> Result {
    let text = fixture("flex-prognosis")?;
    let doc = flex::read_prognosis(serde_json::from_str(&text)?)?;
    assert_eq!(pretty(&doc)?, text, "nothing is lost on the way in");
    let watts = doc.watts(96)?;
    assert_eq!((watts.len(), watts.first(), watts.get(68), watts.get(73)), (96, Some(&9_000_000), Some(&10_000_000), Some(&9_000_000)), "ISP 69 is index 68");
    assert_eq!(refused(doc.watts(100))?, "isps", "a 100-ISP day is not covered by 96");
    Ok(())
}

/// The umbrella's invalid cases, each set over its example: refused when read or when laid on
/// the day. Two of them need the day: a gap and a start after ISP 1.
#[test]
fn the_umbrella_invalid_prognoses_are_refused() -> Result {
    let example: Value = serde_json::from_str(&fixture("flex-prognosis")?)?;
    let cases: Vec<Value> = serde_json::from_str(include_str!("../../../fixtures/profiles/flex/flex-prognosis@1.invalid.json"))?;
    assert_eq!(cases.len(), 5);
    for case in cases {
        let mut doc = example.clone();
        let (Some(set), Some(fields)) = (case.get("set").and_then(Value::as_object), doc.as_object_mut()) else { return Err("a case sets fields".into()) };
        fields.extend(set.clone());
        let accepted = flex::read_prognosis(doc).and_then(|p| p.watts(96));
        assert!(accepted.is_err(), "accepted: {:?}", case.get("why"));
    }
    Ok(())
}

fn received(id: &str, revision: u64, at: &str) -> Result<flex::Received> {
    let mut doc = flex::read_prognosis(serde_json::from_str(&fixture("flex-prognosis")?)?)?;
    doc.revision = revision;
    doc.market.message_id = id.into();
    Ok(flex::Received { at: at.parse()?, prognosis: doc })
}

#[test]
fn the_named_prognosis_or_the_highest_revision_before_the_order() -> Result {
    let mut order = flex::order(&uftp_order(Some("dprognosis@1"))?)?;
    let at: Timestamp = "2026-11-30T10:00:00Z".parse()?;
    let got = [received("p-1", 1, "2026-11-30T08:00:00Z")?, received("p-3", 3, "2026-11-30T09:59:59Z")?, received("p-4", 4, "2026-11-30T10:00:00Z")?];
    let pick = |order: &flex::FlexOrder, got: &[flex::Received]| flex::baseline_prognosis(order, at, got).map(|p| p.market.message_id.clone());
    assert_eq!(pick(&order, &got)?, "p-3", "revision 4 arrived with the order, not before it");
    let mut reversed = got.clone();
    reversed.reverse();
    assert_eq!(pick(&order, &reversed)?, "p-3", "the order of arrival in the list does not matter");
    let mut other = got.clone();
    for r in &mut other {
        r.prognosis.market.congestion_point = "ea1.2026-11.dso.example:cp-18".into();
    }
    assert_eq!(refused(pick(&order, &other))?, "baseline", "another congestion point is no baseline");

    order.baseline = Some(Baseline::DPrognosis("p-1".into()));
    assert_eq!(pick(&order, &got)?, "p-1", "the order names its D-Prognosis");
    order.baseline = Some(Baseline::DPrognosis("p-9".into()));
    assert_eq!(refused(pick(&order, &got))?, "baseline");
    order.baseline = Some(Baseline::Method("mbma@1".into()));
    assert_eq!(refused(pick(&order, &got))?, "baseline", "only a D-Prognosis baseline settles against a prognosis");
    Ok(())
}
