//! The grid operator's side of a local flexibility market (spec 040): ask the market for a
//! forecast congestion, order the cheapest flexibility that covers it, settle what was
//! delivered. Each command reads files and prints events from the one catalogue; nothing is
//! sent, the same files give the same documents, and no agent decides.
use crate::profiles::flex::{
    self,
    market::{self, Need},
};
use crate::{hex, intake, review::events};
use clap::{Args, Subcommand};
use flexibility::{MeasurementPoint, Power, Provenance, Rounding, Schedule, Series, Window};
use fms::{
    congestion::{self, Assessment, Demand, IspForecast},
    model::NodeId,
    units::Kw,
};
use jiff::{Timestamp, civil::Date};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const MAX_FORECAST_BYTES: u64 = 8 * 1024 * 1024;
const MAX_EVENT_BYTES: u64 = 1024 * 1024;

#[derive(Subcommand)]
pub(super) enum Command {
    /// Ask the market: the forecast congestion of one asset as a flex-request@1 event.
    Request(Ask),
    /// Order the cheapest flexibility that covers the need from flex-offer@1 events.
    Order(Order),
    /// Settle an order with a D-Prognosis baseline from metered power.
    Settle(Settle),
}

#[derive(Args)]
pub(super) struct Ask {
    /// The feeder export the forecast is for.
    export: PathBuf,
    /// The congestion forecast (JSON, schema_version 1).
    #[arg(long)]
    forecast: PathBuf,
    /// Until when aggregators may answer.
    #[arg(long)]
    expiration: Timestamp,
    /// When the request is made; give it for byte-identical output. Default: now.
    #[arg(long)]
    at: Option<Timestamp>,
    /// The events' `source`.
    #[arg(long, default_value = "urn:fms")]
    source: String,
}

#[derive(Args)]
pub(super) struct Order {
    #[command(flatten)]
    ask: Ask,
    /// A flex-offer@1 event; repeat for each.
    #[arg(long = "offer", value_name = "FILE", required = true)]
    offers: Vec<PathBuf>,
    /// The currency orders are placed in.
    #[arg(long, default_value = "EUR")]
    currency: String,
}

#[derive(Args)]
pub(super) struct Settle {
    /// The flex-order@1 event to settle.
    #[arg(long)]
    order: PathBuf,
    /// A flex-prognosis@1 event; repeat for each received. The order is settled against the
    /// one its baseline names, else the highest revision received before the order.
    #[arg(long = "prognosis", value_name = "EVENT", required_unless_present = "d_prognosis")]
    prognoses: Vec<PathBuf>,
    /// For the lab: the D-Prognosis for the order's ISPs as a file, {"start": ISP, "watts": [..]}.
    #[arg(long, value_name = "FILE", conflicts_with = "prognoses")]
    d_prognosis: Option<PathBuf>,
    /// The metered power for the same ISPs, same form.
    #[arg(long)]
    actual: PathBuf,
    /// The contract's penalty for the deficiency.
    #[arg(long, default_value = "0.00")]
    penalty: String,
    /// When the settlement is made; give it for byte-identical output. Default: now.
    #[arg(long)]
    at: Option<Timestamp>,
    /// The event's `source`.
    #[arg(long, default_value = "urn:fms")]
    source: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Forecast {
    schema_version: u32,
    congestion_point: String,
    /// The transformer or line the congestion point stands for.
    asset: String,
    date: Date,
    zone: String,
    isp_duration: String,
    /// The DSO's UFTP domain.
    sender: String,
    /// The aggregator's UFTP domain.
    recipient: String,
    isps: Vec<ForecastIsp>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ForecastIsp {
    isp: u32,
    /// Per connection (premises id): expected kW and its standard deviation.
    demand: BTreeMap<String, ForecastDemand>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ForecastDemand {
    kw: f64,
    sigma: f64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Metered {
    start: u32,
    watts: Vec<i64>,
}

fn bounded(path: &Path, max: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path).map_err(|e| format!("{}: {e}", path.display()))?.take(max + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        return Err(format!("{}: more than {max} bytes", path.display()).into());
    }
    Ok(bytes)
}

/// The request the export and forecast call for, with the need per ISP and what it rests on.
struct Asked {
    request: Option<uftp::FlexRequest>,
    needs: Vec<Need>,
    assessed: Vec<Assessment>,
    asset: String,
    at: Timestamp,
}

fn ask(a: &Ask) -> Result<Asked> {
    let (topology, nodes, export_digest) = intake::feeder(&a.export).map_err(|e| format!("{}: {e}", a.export.display()))?;
    let bytes = bounded(&a.forecast, MAX_FORECAST_BYTES)?;
    let f: Forecast = serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", a.forecast.display()))?;
    if f.schema_version != 1 {
        return Err(format!("{}: schema_version {} is not 1", a.forecast.display(), f.schema_version).into());
    }
    let asset = topology.assets().find(|r| topology.asset_id(*r) == f.asset).ok_or_else(|| format!("asset {} is not in the export", f.asset))?;
    let at = a.at.unwrap_or_else(|| Timestamp::from_second(Timestamp::now().as_second()).unwrap_or(Timestamp::UNIX_EPOCH));
    let id = market::derived_id(&["flex-request", &export_digest, &hex(&Sha256::digest(&bytes)), &a.expiration.to_string()]);
    let meta = uftp::Metadata::new(f.sender.parse()?, f.recipient.parse()?, at, id);
    let header = uftp::FlexHeader::new(meta, f.zone.parse()?, f.date, f.congestion_point.parse()?).with_isp_duration(f.isp_duration.parse()?);
    let count = uftp::DayGrid::new(header.period, header.time_zone.clone(), header.isp_duration)?.count();
    let mut forecast = Vec::with_capacity(f.isps.len());
    for row in &f.isps {
        if row.isp == 0 || row.isp > count {
            return Err(format!("ISP {} is outside {}'s 1–{count}", row.isp, f.date).into());
        }
        let demand = row
            .demand
            .iter()
            .map(|(id, d)| {
                let node: &NodeId = nodes.get(id).ok_or_else(|| format!("ISP {}: connection {id} is not in the export", row.isp))?;
                Ok(Demand { node: node.clone(), expected: Kw(d.kw), sigma: Kw(d.sigma) })
            })
            .collect::<Result<_>>()?;
        forecast.push(IspForecast { isp: row.isp, demand });
    }
    let assessed = congestion::assess(&topology, asset, &forecast)?;
    // Whole watts, rounded so that the ordered change covers the excess.
    let needs: Vec<Need> = assessed
        .iter()
        .filter(|a| a.congested())
        .map(|a| Need { isp: a.isp, watts: -(a.excess.0 * 1000.0).signum() as i64 * (a.excess.0.abs() * 1000.0).ceil() as i64 })
        .collect();
    let rating_w = (topology.rating(asset).0 * 1000.0).floor() as i64;
    let request = market::request(header, a.expiration, rating_w, &needs)?;
    Ok(Asked { request, needs, assessed, asset: f.asset, at })
}

/// The trace one market round runs in: its trace id is the request's message id, so the
/// assessment, the request, its orders and their settlements share it.
fn round(r: &uftp::FlexRequest) -> Result<events::Trace> {
    let id: uuid::Uuid = r.header.meta.message_id.to_string().parse()?;
    Ok(events::Trace::span(*id.as_bytes(), &format!("flex-request/{id}")))
}

fn request_event(r: &uftp::FlexRequest, source: &str) -> Result<Value> {
    let doc = flex::request(r)?;
    let id = doc.market.message_id.clone();
    let subject = doc.market.congestion_point.clone();
    let event = events::envelope("de.fms.flex.request.sent", &id, source, &subject, r.header.meta.timestamp, serde_json::to_value(doc)?, None)?;
    Ok(events::traced(event, Some(&round(r)?)))
}

/// The congested ISPs, consecutive ones with the same numbers merged into a span, as the
/// profiles write ISPs.
fn congested(asked: &Asked) -> Vec<Value> {
    let kw = |k: Kw| (k.0 * 1000.0).round() / 1000.0;
    let row = |a: &Assessment| (kw(a.expected), kw(a.sigma), kw(a.rating), kw(a.excess));
    type Row = (f64, f64, f64, f64);
    let mut spans: Vec<(u32, u32, Row)> = Vec::new();
    for a in asked.assessed.iter().filter(|a| a.congested()) {
        match spans.last_mut() {
            Some((start, duration, last)) if *start + *duration == a.isp && *last == row(a) => *duration += 1,
            _ => spans.push((a.isp, 1, row(a))),
        }
    }
    spans
        .into_iter()
        .map(|(start, duration, (expected, sigma, rating, excess))| {
            json!({"start": start, "duration": duration, "expected_kw": expected, "sigma_kw": sigma, "rating_kw": rating, "excess_kw": excess})
        })
        .collect()
}

fn print(value: &Value) -> Result<()> {
    writeln!(std::io::stdout().lock(), "{}", serde_json::to_string_pretty(value)?)?;
    Ok(())
}

pub(super) fn run(command: &Command) -> Result<ExitCode> {
    match command {
        Command::Request(a) => {
            let asked = ask(a)?;
            let request = asked.request.as_ref().map(|r| request_event(r, &a.source)).transpose()?;
            let summary = if request.is_some() { "congestion forecast: ask the market" } else { "no congestion forecast: nothing to ask" };
            print(&json!({"summary": summary, "asset": asked.asset, "congested": congested(&asked), "request": request}))?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Order(o) => {
            let asked = ask(&o.ask)?;
            let request = asked.request.as_ref().ok_or("no congestion forecast: nothing to order")?;
            let currency: uftp::Currency = o.currency.parse()?;
            let mut offers = Vec::new();
            let mut causes = BTreeMap::new();
            for path in &o.offers {
                let event: Value = serde_json::from_slice(&bounded(path, MAX_EVENT_BYTES)?)?;
                let inbound = events::accept(&event, "urn:open-utility-stack:flex-offer:1").map_err(|e| format!("{}: {e}", path.display()))?;
                let time: Timestamp = event.get("time").and_then(Value::as_str).ok_or_else(|| format!("{}: the event has no time", path.display()))?.parse()?;
                let offer = flex::offer(&flex::read_offer(inbound.data)?, time, Some(request.header.meta.message_id))
                    .map_err(|e| format!("{}: {e}", path.display()))?;
                causes.insert(offer.header.meta.message_id, (inbound.correlation_id.unwrap_or_else(|| inbound.id.clone()), inbound.id));
                offers.push(offer);
            }
            let picked = market::select(request, &asked.needs, &offers, currency, asked.at);
            let mut orders = Vec::new();
            for order in &picked.orders {
                let doc = flex::order(order)?;
                let (correlation, causation) = order.flex_offer_message_id.and_then(|id| causes.get(&id)).ok_or("an order without its offer")?;
                let cause = events::Cause { correlation_id: correlation, causation_id: causation };
                let id = doc.market.message_id.clone();
                let subject = doc.client_reference.clone();
                let event = events::envelope("de.fms.flex.order.sent", &id, &o.ask.source, &subject, asked.at, serde_json::to_value(doc)?, Some(&cause))?;
                orders.push(events::traced(event, Some(&round(request)?.child(&format!("flex-order/{id}")))));
            }
            let shortfall: Vec<Value> = picked.shortfall.iter().map(|n| json!({"isp": n.isp, "watts": n.watts})).collect();
            let skipped: Vec<Value> = picked.skipped.iter().map(|s| json!({"offer": s.offer, "option": s.option, "reason": s.reason})).collect();
            let summary = if shortfall.is_empty() { "the orders cover the need" } else { "the orders leave a shortfall; § 14a control covers the rest" };
            print(&json!({"summary": summary, "orders": orders, "shortfall": shortfall, "skipped": skipped}))?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Settle(s) => settle(s),
    }
}

fn settle(s: &Settle) -> Result<ExitCode> {
    let event: Value = serde_json::from_slice(&bounded(&s.order, MAX_EVENT_BYTES)?)?;
    let inbound = events::accept(&event, "urn:open-utility-stack:flex-order:1").map_err(|e| format!("{}: {e}", s.order.display()))?;
    let at = s.at.unwrap_or_else(|| Timestamp::from_second(Timestamp::now().as_second()).unwrap_or(Timestamp::UNIX_EPOCH));
    let doc = flex::read_order(inbound.data)?;
    let order = flex::wire_order(&doc, at)?;
    let ordered = flexibility::uftp::ordered(&order, Rounding::HalfAwayFromZero)?;
    let grid = ordered.grid().clone();
    let window = Window::new(grid.start(), grid.end())?;
    let series = |path: &Path| -> Result<Series<Power>> {
        let m: Metered = serde_json::from_slice(&bounded(path, MAX_EVENT_BYTES)?).map_err(|e| format!("{}: {e}", path.display()))?;
        let first = order.isps.iter().map(|i| i.span.start()).min().unwrap_or(0);
        if m.start != first {
            return Err(format!("{}: starts at ISP {}, the order at {first}", path.display(), m.start).into());
        }
        Ok(Series::new(grid.clone(), m.watts.into_iter().map(Power::from_watts).collect()).map_err(|e| format!("{}: {e}", path.display()))?)
    };
    let aggregator = order.header.meta.recipient_domain.to_string();
    let base = if let Some(path) = &s.d_prognosis {
        let Some(prognosis) = order.d_prognosis_message_id else {
            let named = order.baseline_reference.as_deref().unwrap_or("none");
            return Err(format!("--d-prognosis needs an order that names its D-Prognosis; this one names {named}").into());
        };
        let who = Provenance::new(aggregator, prognosis.to_string(), grid.start());
        flexibility::baseline::dprognosis(&Schedule::new(series(path)?, who), window)?
    } else {
        let ordered_at: Timestamp =
            event.get("time").and_then(Value::as_str).ok_or_else(|| format!("{}: the order event has no time", s.order.display()))?.parse()?;
        let mut received = Vec::with_capacity(s.prognoses.len());
        for path in &s.prognoses {
            let event: Value = serde_json::from_slice(&bounded(path, MAX_EVENT_BYTES)?)?;
            let inbound = events::accept(&event, "urn:open-utility-stack:flex-prognosis:1").map_err(|e| format!("{}: {e}", path.display()))?;
            let at: Timestamp = event.get("time").and_then(Value::as_str).ok_or_else(|| format!("{}: the event has no time", path.display()))?.parse()?;
            received.push(flex::Received { at, prognosis: flex::read_prognosis(inbound.data).map_err(|e| format!("{}: {e}", path.display()))? });
        }
        let prognosis = flex::baseline_prognosis(&doc, ordered_at, &received)?;
        let day = flexibility::uftp::grid(&order.header)?;
        let watts = prognosis.watts(day.count())?;
        let who = Provenance::new(aggregator, prognosis.market.message_id.clone(), grid.start());
        // The order's ISPs only, as the lab file holds them: the settlement digest covers the baseline's grid.
        let schedule = Schedule::new(Series::new(day, watts.into_iter().map(Power::from_watts).collect())?.over(window)?, who);
        writeln!(std::io::stderr().lock(), "baseline: flex-prognosis {} revision {}", prognosis.market.message_id, prognosis.revision)?;
        flexibility::baseline::dprognosis(&schedule, window)?
    };
    let settled = flexibility::settle(&base, &series(&s.actual)?, &ordered, MeasurementPoint::ConnectionPoint)?;
    let id = market::derived_id(&["flex-settlement", &doc.market.message_id, &settled.digest().to_string()]);
    let meta = uftp::Metadata::new(order.header.meta.sender_domain.clone(), order.header.meta.recipient_domain.clone(), at, id);
    let document = flex::settle(&meta, order.currency, &order, &settled, s.penalty.parse()?)?;
    let event_id = format!("{}/{}", document.market.message_id, document.client_reference);
    let subject = document.client_reference.clone();
    let cause = events::Cause { correlation_id: inbound.correlation_id.as_deref().unwrap_or(&inbound.id), causation_id: &inbound.id };
    let event = events::envelope("de.fms.flex.settlement.sent", &event_id, &s.source, &subject, at, serde_json::to_value(document)?, Some(&cause))?;
    print(&events::traced(event, inbound.trace.map(|t| t.child(&format!("flex-settlement/{event_id}"))).as_ref()))?;
    Ok(ExitCode::SUCCESS)
}
