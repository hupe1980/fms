//! The grid operator's market loop: a request from forecast congestion, orders in merit order,
//! the same inputs giving the same documents, and every document passing the umbrella checker.

use crate::profiles::flex::{
    self,
    market::{self, Need},
};
use jiff::{Timestamp, civil::date};
use serde_json::{Value, json};
use std::{error::Error, path::PathBuf, process::Command};
use uftp::{Currency, FlexHeader, FlexOffer, FlexRequest, Metadata};

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

const REQUEST: &str = "3f2b8c1e-4d5a-4b6c-9e7f-0a1b2c3d4e5f";
const RATING: i64 = 12_000_000;

fn now() -> Result<Timestamp> {
    Ok("2026-11-30T11:30:00Z".parse()?)
}

fn header() -> Result<FlexHeader> {
    let meta = Metadata::new("dso.example".parse()?, "agr.example".parse()?, now()?, REQUEST.parse()?);
    Ok(FlexHeader::new(meta, "Europe/Berlin".parse()?, date(2026, 12, 1), "ea1.2026-11.dso.example:cp-17".parse()?))
}

/// 1.5 MW too much consumption in ISPs 69–73 (17:00–18:15).
fn needs(watts: i64) -> Vec<Need> {
    (69..=73).map(|isp| Need { isp, watts }).collect()
}

fn request(watts: i64) -> Result<FlexRequest> {
    market::request(header()?, "2026-11-30T12:00:00Z".parse()?, RATING, &needs(watts))?.ok_or_else(|| "no request".into())
}

/// The umbrella's offer (opt-1: −2 MW over ISPs 69–73 for 180.00 EUR, at least half), with a
/// message id, a price and a power of our choosing.
fn offer(id: &str, price: &str, power: i64) -> Result<FlexOffer> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/profiles/flex/flex-offer@1.example.json");
    let mut data: Value = serde_json::from_str(&std::fs::read_to_string(path)?)?;
    *data.pointer_mut("/market/message_id").ok_or("no id")? = json!(id);
    *data.pointer_mut("/options/0/price/value").ok_or("no price")? = json!(price);
    *data.pointer_mut("/options/0/isps/0/power").ok_or("no power")? = json!(power);
    Ok(flex::offer(&flex::read_offer(data)?, now()?, Some(REQUEST.parse()?))?)
}

#[test]
fn a_request_asks_each_congested_isp_for_its_need_in_one_direction() -> Result {
    let doc = flex::request(&request(-1_500_000)?)?;
    let kind = |d: flex::Disposition| serde_json::to_value(d).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default();
    let spans: Vec<_> = doc.isps.iter().map(|i| (i.start, i.duration, kind(i.disposition), i.min_power, i.max_power)).collect();
    let band = |s, d, k: &str, min, max| (s, d, k.to_owned(), min, max);
    assert_eq!(
        spans,
        [band(1, 68, "available", -RATING, RATING), band(69, 5, "requested", -RATING, -1_500_000), band(74, 23, "available", -RATING, RATING)],
        "a requested ISP points one way: at least 1.5 MW less consumption"
    );
    let more = flex::request(&request(800_000)?)?;
    assert_eq!(more.isps.get(1).map(|i| (i.min_power, i.max_power)), Some((800_000, RATING)), "feed-in overload asks for more consumption");
    let uneven = [Need { isp: 69, watts: -1_000 }, Need { isp: 70, watts: -2_000 }];
    let split = market::request(header()?, now()?, RATING, &uneven)?.ok_or("a request")?;
    assert_eq!(split.isps.len(), 4, "ISPs with different needs are not merged");
    assert!(market::request(header()?, now()?, RATING, &[])?.is_none(), "nothing needed, nothing asked");
    assert!(market::request(header()?, now()?, RATING, &[Need { isp: 97, watts: -1 }]).is_err(), "1 Dec has 96 quarter hours");
    assert_eq!(market::derived_id(&["a", "b"]), market::derived_id(&["a", "b"]));
    assert_ne!(market::derived_id(&["a", "b"]), market::derived_id(&["a\nb"]), "distinct parts give distinct ids");
    Ok(())
}

#[test]
fn the_cheapest_option_is_ordered_first_with_the_smallest_sufficient_factor() -> Result {
    let offers = [offer("7a8b9c0d-1e2f-4a3b-8c4d-5e6f7a8b9c0d", "240.00", -2_000_000)?, offer("1b2c3d4e-5f60-4718-9a2b-3c4d5e6f7a8b", "180.00", -2_000_000)?];
    let picked = market::select(&request(-1_500_000)?, &needs(-1_500_000), &offers, Currency::EUR, now()?);
    let [order] = picked.orders.as_slice() else { return Err(format!("one order, got {:?}", picked.orders.len()).into()) };
    assert_eq!(order.flex_offer_message_id.map(|id| id.to_string()).as_deref(), Some("1b2c3d4e-5f60-4718-9a2b-3c4d5e6f7a8b"), "the cheaper one");
    assert_eq!(order.activation_factor.to_string(), "0.75", "1.5 of 2 MW");
    assert!(picked.shortfall.is_empty());
    assert_eq!(order.header.meta.conversation_id, offers.get(1).ok_or("offer")?.header.meta.conversation_id, "an order joins the offer's conversation");

    // More than the cheaper one can give: both, the dearer at the share still needed.
    let both = market::select(&request(-3_000_000)?, &needs(-3_000_000), &offers, Currency::EUR, now()?);
    let factors: Vec<_> = both.orders.iter().map(|o| o.activation_factor.to_string()).collect();
    assert_eq!(factors, ["1.00", "0.50"], "UFTP writes factors with two decimals");
    // Only the cheaper: a visible shortfall of 1 MW per ISP.
    let short = market::select(&request(-3_000_000)?, &needs(-3_000_000), &offers[1..], Currency::EUR, now()?);
    assert_eq!(short.shortfall, needs(-1_000_000));
    // An order document maps back to the order it came from.
    for o in &both.orders {
        let doc = flex::order(o)?;
        assert_eq!(flex::order(&flex::wire_order(&doc, now()?)?)?, doc);
    }
    // The same inputs, the same orders.
    assert_eq!(both, market::select(&request(-3_000_000)?, &needs(-3_000_000), &offers, Currency::EUR, now()?));
    Ok(())
}

#[test]
fn offers_for_something_else_or_the_wrong_way_are_not_ordered() -> Result {
    let req = request(-1_500_000)?;
    let reason = |o: FlexOffer, currency: Currency, at: Timestamp| -> Result<String> {
        let s = market::select(&req, &needs(-1_500_000), &[o], currency, at);
        assert!(s.orders.is_empty() && s.shortfall == needs(-1_500_000), "a skipped offer leaves the need visible");
        Ok(s.skipped.first().ok_or("not skipped")?.reason.clone())
    };
    let id = "7a8b9c0d-1e2f-4a3b-8c4d-5e6f7a8b9c0d";
    assert_eq!(reason(offer(id, "1.00", 2_000_000)?, Currency::EUR, now()?)?, "worsens needed ISP 69");
    assert_eq!(reason(offer(id, "1.00", -2_000_000)?, Currency::EUR, "2026-11-30T14:00:00Z".parse()?)?, "has expired");
    assert_eq!(reason(offer(id, "1.00", -2_000_000)?, "GBP".parse::<Currency>()?, now()?)?, "is priced in another currency");
    let mut elsewhere = offer(id, "1.00", -2_000_000)?;
    elsewhere.flex_request_message_id = Some(market::derived_id(&["another"]));
    assert_eq!(reason(elsewhere, Currency::EUR, now()?)?, "answers another request");
    Ok(())
}

/// Requests and orders pass `check.py` when the umbrella checkout and `uv` are present.
#[test]
fn market_documents_pass_the_umbrella_checker() -> Result {
    let umbrella =
        std::env::var_os("FMS_UMBRELLA").map_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../open-utility-stack"), PathBuf::from);
    let check = umbrella.join("contracts/check.py");
    if !check.exists() || Command::new("uv").arg("--version").output().is_err() {
        eprintln!("skipped: no umbrella checkout at {} or no uv", umbrella.display());
        return Ok(());
    }
    let offers = [offer("7a8b9c0d-1e2f-4a3b-8c4d-5e6f7a8b9c0d", "240.00", -2_000_000)?, offer("1b2c3d4e-5f60-4718-9a2b-3c4d5e6f7a8b", "180.00", -2_000_000)?];
    let picked = market::select(&request(-3_000_000)?, &needs(-3_000_000), &offers, Currency::EUR, now()?);
    let mut documents = vec![("flex-request@1", serde_json::to_string_pretty(&flex::request(&request(-3_000_000)?)?)?)];
    for o in &picked.orders {
        documents.push(("flex-order@1", serde_json::to_string_pretty(&flex::order(o)?)?));
    }
    let dir = std::env::temp_dir().join(format!("fms-market-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    for (n, (profile, text)) in documents.into_iter().enumerate() {
        let path = dir.join(format!("{n}.json"));
        std::fs::write(&path, text)?;
        let out = Command::new("uv").args(["run", "--quiet"]).arg(&check).arg(profile).arg(&path).output()?;
        assert!(out.status.success(), "{profile}:\n{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}
