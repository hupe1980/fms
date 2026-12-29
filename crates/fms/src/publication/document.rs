//! `fms publish document`: the documentation of one month's measures, BK6-22-300 Anlage 1
//! Ziff. 7.1, and the check of präventive Steuerung against Ziff. 10.5.
//!
//! A query over the verified log and the dated register, nothing else: no counter of its own
//! (constitution VIII). A measure is the union of overlapping limits on one constraint (asset,
//! voltage node or operator) under one regime; its addressees are the targets it limited.
//! Every measure is kept until two German years after its end (Ziff. 7.3, [`keep_until`]).

use super::{Inputs, RegisterSpan};
use fms_core::command::{BusbarVoltage, Cause, InputRef};
use fms_core::engine::Output;
use fms_core::evidence::{Intervention, Outcome, interventions};
use fms_core::rules::Regime;
use fms_core::state::CongestionKind;
use fms_core::time::{berlin, keep_until, local_date};
use jiff::civil::{Date, date};
use jiff::{SignedDuration, Timestamp, ToSpan};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Ziff. 10.5: präventive Steuerung ends with 2028.
const PRAEVENTIV_UNTIL: Date = date(2028, 12, 31);

#[derive(Serialize)]
struct Addressee {
    target: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    sr_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    premises: Option<String>,
    deepest_kw: f64,
    floor_kw: f64,
    installed_kw: Option<f64>,
    intensity_percent: Option<f64>,
    from: Timestamp,
    until: Timestamp,
    hours: f64,
    /// What became of the orders that count; `refused` only if every one of them was.
    outcome: Outcome,
    /// Orders the target refused. They limited nobody and are not part of the other values.
    refused: usize,
}

#[derive(Serialize)]
struct Trigger {
    cause: Cause,
    kind: Option<CongestionKind>,
    asset: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    voltage_node: Option<String>,
    /// The measured busbar a voltage was reckoned from; without it, a busbar at nominal.
    #[serde(skip_serializing_if = "Option::is_none")]
    busbar: Option<BusbarVoltage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    author: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<String>,
    estimate: f64,
    sd: f64,
    threshold: f64,
    needed: f64,
    unit: &'static str,
    rule_set: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    curtailment: Option<String>,
    evidence_seq: u64,
    inputs: Vec<InputRef>,
}

#[derive(Serialize)]
struct Measure {
    id: String,
    regime: &'static str,
    from: Timestamp,
    until: Timestamp,
    hours: f64,
    trigger: Trigger,
    addressees: Vec<Addressee>,
    keep_until: Date,
}

#[derive(Serialize)]
struct DayCount {
    date: Date,
    units: usize,
}

#[derive(Serialize)]
struct Area {
    area: String,
    first_use: Date,
    window_end: Date,
    months_used: usize,
    max_hours_per_day: f64,
}

#[derive(Serialize, PartialEq, Eq, PartialOrd, Ord)]
struct Finding {
    kind: &'static str,
    target: String,
    date: Date,
    detail: String,
}

#[derive(Serialize)]
pub(super) struct Document {
    schema_version: u32,
    dso: String,
    area: String,
    month: String,
    sources: serde_json::Value,
    register: Vec<DayCount>,
    measures: Vec<Measure>,
    plan: Option<fms_core::evidence::AreaPlan>,
    praeventiv: Vec<Area>,
    findings: Vec<Finding>,
    keep_until: Option<Date>,
}

impl Document {
    pub(super) fn findings(&self) -> usize {
        self.findings.len()
    }
}

fn round(v: f64, places: i32) -> f64 {
    let f = 10f64.powi(places);
    (v * f).round() / f
}

fn hours(d: SignedDuration) -> f64 {
    d.as_secs_f64() / 3600.0
}

/// The constraint a limit served: an operator, a voltage node or an asset.
fn key(iv: &Intervention) -> String {
    match (&iv.cause, &iv.reason.voltage_node) {
        (Cause::Operator, _) => format!("operator:{}", iv.reason.author.as_deref().unwrap_or("?")),
        (_, Some(node)) => format!("node:{node}"),
        _ => format!("asset:{}", iv.asset),
    }
}

/// Installed SteuVE kW of `target` in the register at `at`.
fn installed(spans: &[RegisterSpan], target: &str, at: Timestamp) -> Option<f64> {
    let kw: Vec<f64> = spans.iter().filter(|s| s.target == target && s.from <= at && at < s.until).map(|s| s.installed_kw).collect();
    (!kw.is_empty()).then(|| kw.iter().sum())
}

fn measures(i: &Inputs, all: &[Intervention]) -> Vec<Measure> {
    let in_month: Vec<&Intervention> = all.iter().filter(|iv| iv.start < i.month.until && iv.end > i.month.from).collect();
    let mut groups: BTreeMap<(String, Regime), Vec<&Intervention>> = BTreeMap::new();
    for iv in in_month {
        groups.entry((key(iv), iv.regime)).or_default().push(iv);
    }
    let mut episodes: Vec<(Regime, Vec<&Intervention>)> = Vec::new();
    for ((_, regime), mut ivs) in groups {
        ivs.sort_by_key(|iv| (iv.start, iv.command_seq));
        let mut current: Vec<&Intervention> = Vec::new();
        let mut end = Timestamp::MIN;
        for iv in ivs {
            if !current.is_empty() && iv.start > end {
                episodes.push((regime, std::mem::take(&mut current)));
            }
            end = if current.is_empty() { iv.end } else { end.max(iv.end) };
            current.push(iv);
        }
        if !current.is_empty() {
            episodes.push((regime, current));
        }
    }
    episodes.sort_by_key(|(_, ivs)| ivs.first().map(|iv| (iv.start, iv.command_seq)));
    let records = i.log.records();
    episodes
        .into_iter()
        .enumerate()
        .filter_map(|(n, (regime, ivs))| {
            let first = *ivs.first()?;
            let from = ivs.iter().map(|iv| iv.start).min()?;
            let until = ivs.iter().map(|iv| iv.end).max()?;
            let mut per: BTreeMap<&str, Vec<&Intervention>> = BTreeMap::new();
            for iv in &ivs {
                per.entry(iv.connection.0.as_str()).or_default().push(iv);
            }
            let addressees = per
                .into_iter()
                .filter_map(|(target, ivs)| {
                    let assignment = ivs.iter().find_map(|iv| match &records.get(usize::try_from(iv.command_seq.checked_sub(1)?).ok()?)?.event {
                        Output::Command(c) => c.assignment.clone(),
                        _ => None,
                    });
                    let (counted, refused): (Vec<&Intervention>, Vec<&Intervention>) = ivs.into_iter().partition(|iv| iv.counts());
                    let refusals = refused.len();
                    let ivs = if counted.is_empty() { refused } else { counted };
                    let deepest = ivs.iter().map(|iv| iv.limit.0).fold(f64::INFINITY, f64::min);
                    let floor = ivs.iter().map(|iv| iv.floor.0).fold(0.0, f64::max);
                    let from = ivs.iter().map(|iv| iv.start).min()?;
                    let installed = installed(&i.spans, target, from);
                    Some(Addressee {
                        target: target.to_owned(),
                        sr_id: assignment.as_ref().and_then(|a| a.resource.as_ref()).map(|r| r.as_ref().to_owned()),
                        premises: assignment.as_ref().map(|a| a.premises.0.clone()),
                        deepest_kw: round(deepest, 3),
                        floor_kw: round(floor, 3),
                        installed_kw: installed.map(|v| round(v, 3)),
                        intensity_percent: installed.filter(|v| *v > 0.0).map(|v| round(((v - deepest) / v * 100.0).max(0.0), 1)),
                        from,
                        until: ivs.iter().map(|iv| iv.end).max()?,
                        hours: round(ivs.iter().filter(|iv| iv.counts()).map(|iv| hours(iv.duration())).sum(), 2),
                        // One order nobody could settle is worth a look, even among confirmed ones.
                        outcome: ivs.iter().map(|iv| iv.outcome).find(|o| *o == Outcome::Unresolved).or_else(|| ivs.iter().map(|iv| iv.outcome).min())?,
                        refused: refusals,
                    })
                })
                .collect();
            let r = &first.reason;
            let unit = if r.kind == CongestionKind::Voltage { "p.u." } else { "kW" };
            Some(Measure {
                id: format!("M{:03}", n + 1),
                regime: regime.label(),
                from,
                until,
                hours: round(hours(until.duration_since(from)), 2),
                trigger: Trigger {
                    cause: first.cause,
                    kind: (first.cause != Cause::Operator).then_some(r.kind),
                    asset: r.asset.clone(),
                    voltage_node: r.voltage_node.as_ref().map(|n| n.0.clone()),
                    busbar: r.busbar,
                    author: r.author.clone(),
                    note: r.note.clone(),
                    estimate: r.estimate.mean,
                    sd: r.estimate.sd,
                    threshold: r.limit,
                    needed: r.needed,
                    unit,
                    rule_set: r.rule_set.clone(),
                    curtailment: r.curtailment.clone(),
                    evidence_seq: first.command_seq,
                    inputs: r.inputs.clone(),
                },
                addressees,
                keep_until: keep_until(until),
            })
        })
        .collect()
}

/// Ziff. 7.1 a: units of the area in the register, per German day of the month.
fn register(i: &Inputs) -> Result<Vec<DayCount>> {
    let mut out = Vec::new();
    let mut day = i.first;
    while day.year() == i.first.year() && day.month() == i.first.month() {
        let (from, until) = (day.to_zoned_datetime(berlin())?.timestamp(), day.tomorrow()?.to_zoned_datetime(berlin())?.timestamp());
        let units: BTreeSet<&str> = i.spans.iter().filter(|s| s.area == i.m.area && s.from < until && s.until > from).map(|s| s.unit.as_str()).collect();
        out.push(DayCount { date: day, units: units.len() });
        day = day.tomorrow()?;
    }
    Ok(out)
}

/// Ziff. 10.5 over the whole log: per Netzbereich, the window from first use and the two hours.
fn praeventiv(i: &Inputs, all: &[Intervention]) -> Result<(Vec<Area>, Vec<Finding>)> {
    let area_of: BTreeMap<&str, &str> = i.spans.iter().map(|s| (s.target.as_str(), s.area.as_str())).collect();
    let mut findings = Vec::new();
    let mut per_area: BTreeMap<&str, Vec<&Intervention>> = BTreeMap::new();
    for iv in all.iter().filter(|iv| iv.regime == Regime::Praeventiv && iv.counts()) {
        match area_of.get(iv.connection.0.as_str()) {
            Some(area) => per_area.entry(area).or_default().push(iv),
            None => findings.push(Finding {
                kind: "not-in-register",
                target: iv.connection.0.clone(),
                date: local_date(iv.start),
                detail: format!("präventiv limit #{} for a target the register does not know", iv.command_seq),
            }),
        }
    }
    let mut areas = Vec::new();
    for (area, ivs) in per_area {
        let Some(first) = ivs.iter().map(|iv| local_date(iv.start)).min() else { continue };
        let window_end = first.checked_add(24.months())?.yesterday()?.min(PRAEVENTIV_UNTIL);
        let mut months = BTreeSet::new();
        let mut daily: BTreeMap<(&str, Date), f64> = BTreeMap::new();
        for iv in &ivs {
            // Split the limit at German midnights.
            let mut at = iv.start;
            while at < iv.end {
                let day = local_date(at);
                let next = day.tomorrow()?.to_zoned_datetime(berlin())?.timestamp().min(iv.end);
                months.insert((day.year(), day.month()));
                *daily.entry((iv.connection.0.as_str(), day)).or_default() += hours(next.duration_since(at));
                at = next;
            }
            let last = local_date(iv.end.checked_sub(SignedDuration::from_secs(1))?.max(iv.start));
            if last > PRAEVENTIV_UNTIL {
                findings.push(Finding {
                    kind: "after-2028",
                    target: iv.connection.0.clone(),
                    date: last,
                    detail: format!("limit #{} after 31.12.2028", iv.command_seq),
                });
            } else if last > window_end {
                findings.push(Finding {
                    kind: "after-window",
                    target: iv.connection.0.clone(),
                    date: last,
                    detail: format!("limit #{} after the 24 months from {first} (until {window_end})", iv.command_seq),
                });
            }
        }
        for ((target, day), h) in &daily {
            if *h > 2.0 + 1e-9 {
                findings.push(Finding { kind: "over-two-hours", target: (*target).to_owned(), date: *day, detail: format!("{:.2} h on one day", h) });
            }
        }
        areas.push(Area {
            area: area.to_owned(),
            first_use: first,
            window_end,
            months_used: months.len(),
            max_hours_per_day: round(daily.values().copied().fold(0.0, f64::max), 2),
        });
    }
    findings.sort();
    findings.dedup();
    Ok((areas, findings))
}

pub(super) fn document(i: &Inputs) -> Result<Document> {
    let until = i.log.records().last().map_or(i.month.until, |r| r.at).max(i.month.until);
    let all = interventions(&i.log, until);
    let measures = measures(i, &all);
    let (praeventiv, findings) = praeventiv(i, &all)?;
    Ok(Document {
        schema_version: 1,
        dso: i.m.dso.clone(),
        area: i.m.area.clone(),
        month: i.m.month.clone(),
        sources: serde_json::json!({"manifest_sha256": i.manifest_sha256, "register_sha256": i.register_sha256, "evidence_sha256": i.evidence_sha256, "evidence_head": i.log.head()}),
        register: register(i)?,
        keep_until: measures.iter().map(|m| m.keep_until).max(),
        measures,
        plan: i.m.plan.clone(),
        praeventiv,
        findings,
    })
}

/// German decimal comma.
fn de(v: f64, places: usize) -> String {
    format!("{v:.places$}").replace('.', ",")
}

fn local(t: Timestamp) -> String {
    t.to_zoned_datetime(berlin()).strftime("%d.%m.%Y %H:%M").to_string()
}

fn day(d: Date) -> String {
    d.strftime("%d.%m.%Y").to_string()
}

fn outcome(a: &Addressee) -> String {
    let word = match a.outcome {
        Outcome::Sent => "ohne Antwort",
        Outcome::Unresolved => "ungeklärt",
        Outcome::Confirmed => "bestätigt",
        Outcome::Refused => return "abgelehnt".to_owned(),
    };
    if a.refused == 0 { word.to_owned() } else { format!("{word}, {} abgelehnt", a.refused) }
}

/// The German Markdown, deterministic for one input.
pub(super) fn markdown(d: &Document) -> String {
    let mut s = String::new();
    let _ = writeln!(s, "# Dokumentation der Steuerungsmaßnahmen nach § 14a EnWG\n");
    let _ = writeln!(s, "{} · Netzbereich {} · {}\n", d.dso, d.area, d.month);
    let _ = writeln!(
        s,
        "Nach BK6-22-300 Anlage 1 Ziff. 7.1. Aufzubewahren bis {} (Ziff. 7.3: zwei Jahre nach Ende der letzten Maßnahme).\n",
        d.keep_until.map_or_else(|| "–".to_owned(), day)
    );
    let _ = writeln!(s, "## Quellen\n");
    for (k, label) in [
        ("evidence_sha256", "Nachweisprotokoll, SHA-256"),
        ("evidence_head", "Nachweisprotokoll, Kopf"),
        ("register_sha256", "Register, SHA-256"),
        ("manifest_sha256", "Manifest, SHA-256"),
    ] {
        let _ = writeln!(s, "- {label}: `{}`", d.sources.get(k).and_then(|v| v.as_str()).unwrap_or("–"));
    }
    let _ = writeln!(s, "\n## a) Steuerbare Verbrauchseinrichtungen im Netzbereich\n");
    let counts: Vec<usize> = d.register.iter().map(|c| c.units).collect();
    let _ = writeln!(
        s,
        "Anzahl laut Register je Tag: mindestens {}, höchstens {}, am Monatsende {}.\n",
        counts.iter().min().unwrap_or(&0),
        counts.iter().max().unwrap_or(&0),
        counts.last().unwrap_or(&0)
    );
    let _ = writeln!(s, "## b) Maßnahmen ({})\n", d.measures.len());
    if d.measures.is_empty() {
        let _ = writeln!(s, "Im Monat keine Steuerungsmaßnahme.\n");
    }
    for m in &d.measures {
        let t = &m.trigger;
        let what = match (t.cause, t.kind, &t.voltage_node) {
            (Cause::Operator, ..) => format!("Anweisung von {}", t.author.as_deref().unwrap_or("?")),
            (_, Some(CongestionKind::Voltage), Some(node)) => format!("Spannung an Knoten {node}"),
            (_, Some(CongestionKind::Voltage), None) => format!("Spannung ({})", t.asset),
            _ => format!("Auslastung von {}", t.asset),
        };
        let _ = writeln!(s, "### {} · {} – {} · {} · {}\n", m.id, local(m.from), local(m.until), m.regime, what);
        let places = if t.unit == "kW" { 1 } else { 3 };
        if t.cause == Cause::Operator {
            let _ = writeln!(s, "Anlass: Anweisung{}.", t.note.as_deref().map_or_else(String::new, |n| format!(" „{n}“")));
        } else {
            let _ = writeln!(
                s,
                "Anlass: Schätzwert {} {} (σ {}) gegen Grenze {} {}; benötigte Entlastung {} {}{}.",
                de(t.estimate, places),
                t.unit,
                de(t.sd, places),
                de(t.threshold, places),
                t.unit,
                de(t.needed, places),
                t.unit,
                t.busbar.map_or_else(String::new, |b| format!("; Sammelschiene {} gemessen mit {} p.u.", b.phase, de(b.pu, 3)))
            );
        }
        let _ = writeln!(
            s,
            "Regelwerk {}{}; {} Messwerte; Nachweis #{}.\n",
            t.rule_set,
            t.curtailment.as_deref().map_or_else(String::new, |c| format!(", Aufteilung {c}")),
            t.inputs.len(),
            t.evidence_seq
        );
        let _ = writeln!(s, "| Steuerbare Ressource | SR-ID | tiefste Grenze | Mindestleistung | installiert | Intensität | von | bis | Dauer | Ausgang |");
        let _ = writeln!(s, "|---|---|---:|---:|---:|---:|---|---|---:|---|");
        for a in &m.addressees {
            let _ = writeln!(
                s,
                "| {} | {} | {} kW | {} kW | {} | {} | {} | {} | {} h | {} |",
                a.target,
                a.sr_id.as_deref().unwrap_or("–"),
                de(a.deepest_kw, 1),
                de(a.floor_kw, 1),
                a.installed_kw.map_or_else(|| "–".to_owned(), |v| format!("{} kW", de(v, 1))),
                a.intensity_percent.map_or_else(|| "–".to_owned(), |v| format!("{} %", de(v, 1))),
                local(a.from),
                local(a.until),
                de(a.hours, 2),
                outcome(a)
            );
        }
        let _ = writeln!(s, "\nAufzubewahren bis {}.\n", day(m.keep_until));
    }
    let _ = writeln!(s, "## c) Planung\n");
    match &d.plan {
        Some(p) => {
            let _ = writeln!(s, "{}, voraussichtlicher Abschluss {}.\n", p.measure.label(), p.completion.as_deref().unwrap_or("–"));
        }
        None => {
            let _ = writeln!(s, "Keine Planung angegeben.\n");
        }
    }
    if !d.praeventiv.is_empty() || !d.findings.is_empty() {
        let _ = writeln!(s, "## Präventive Steuerung (Ziff. 10.5)\n");
        for a in &d.praeventiv {
            let _ = writeln!(
                s,
                "- {}: erste Anwendung {}, zulässig bis {}; {} Monate genutzt; höchstens {} h je Tag und Einrichtung.",
                a.area,
                day(a.first_use),
                day(a.window_end),
                a.months_used,
                de(a.max_hours_per_day, 2)
            );
        }
        if !d.findings.is_empty() {
            let _ = writeln!(s, "\n**Befunde ({})**\n", d.findings.len());
            for f in &d.findings {
                let _ = writeln!(s, "- {} · {} · {}: {}", f.kind, f.target, day(f.date), f.detail);
            }
        }
        let _ = writeln!(s);
    }
    s
}
