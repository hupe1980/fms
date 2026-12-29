//! A read-only projection of one verified feeder replay.

use fms_core::{
    dispatch::State,
    engine::{Alarm, Output},
    evidence::ReceiptStage,
    evidence::{FeederTarget, Log, Record, interventions},
};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};

pub const PAGE: usize = 25;

#[derive(Serialize)]
pub struct Incident {
    pub id: String,
    pub title: String,
    pub subject: String,
    pub opened: u64,
    pub closed: Option<u64>,
    pub outcome: String,
    pub opened_at: jiff::Timestamp,
    pub local_time: String,
    #[serde(skip)]
    pub history: Vec<u64>,
    #[serde(skip)]
    rehearsal: Option<usize>,
}

/// What an alarm does to the condition it names.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Change {
    Opened,
    Closed,
    /// Something that happened and does not last.
    Noted,
}

/// The condition an alarm opens, closes or notes, in the words of the desk.
#[derive(Clone)]
pub(crate) struct Condition {
    pub key: String,
    pub title: &'static str,
    pub subject: String,
    pub outcome: &'static str,
    pub change: Change,
}

impl Condition {
    /// None for a refusal by a Steuerbox: it belongs to its limit.
    pub fn of(alarm: &Alarm, feeder: &str) -> Option<Self> {
        use Change::{Closed, Noted, Opened};
        use fms_core::engine::BandSide;
        const NOTICE: &str = "Operator notice";
        let band = |side: &BandSide| match side {
            BandSide::Low => ("band/low", "Voltage below the band"),
            BandSide::High => ("band/high", "Voltage above the band"),
        };
        let of = |key: String, title, subject: &str, outcome, change| Some(Self { key, title, subject: subject.to_owned(), outcome, change });
        match alarm {
            Alarm::StaleData => of("stale".into(), "Missing observations", feeder, "Stale", Opened),
            Alarm::DataRestored => of("stale".into(), "Missing observations", feeder, "Data restored", Closed),
            Alarm::NotDeterminable { .. } => of("determinable".into(), "Grid state not determinable", feeder, "Not determinable", Opened),
            Alarm::Determinable { .. } => of("determinable".into(), "Grid state not determinable", feeder, "Determinable", Closed),
            Alarm::Shortfall { asset, .. } => of(format!("shortfall/asset/{asset}"), "Capacity shortfall", asset, "Shortfall", Opened),
            Alarm::ShortfallCleared { asset } => of(format!("shortfall/asset/{asset}"), "Capacity shortfall", asset, "Cleared", Closed),
            Alarm::VoltageShortfall { node, .. } => of(format!("shortfall/node/{node}"), "Voltage shortfall", &node.0, "Shortfall", Opened),
            Alarm::VoltageShortfallCleared { node } => of(format!("shortfall/node/{node}"), "Voltage shortfall", &node.0, "Cleared", Closed),
            Alarm::VoltageBand { side, node, phase, .. } => {
                let (key, title) = band(side);
                of(key.into(), title, &format!("{node} · {phase}"), "Out of band", Opened)
            }
            Alarm::VoltageBandCleared { side } => {
                let (key, title) = band(side);
                of(key.into(), title, feeder, "Cleared", Closed)
            }
            Alarm::FeedIn { asset } => of(format!("feed-in/{asset}"), NOTICE, asset, "Feed-in", Opened),
            Alarm::FeedInCleared { asset } => of(format!("feed-in/{asset}"), NOTICE, asset, "Cleared", Closed),
            Alarm::Inconsistent { source, .. } => of(format!("source/{source}"), NOTICE, source, "Inconsistent", Opened),
            Alarm::InconsistentCleared { source } => of(format!("source/{source}"), NOTICE, source, "Cleared", Closed),
            Alarm::LimitNotKept { connection, .. } => of(format!("kept/{connection}"), "Limit not kept", &connection.0, "Not kept", Opened),
            Alarm::LimitKept { connection } => of(format!("kept/{connection}"), "Limit not kept", &connection.0, "Cleared", Closed),
            Alarm::RuleSetInactive { rule_set } => of("rule-set".into(), NOTICE, rule_set, "Inactive rule set", Opened),
            Alarm::Deferred { .. } => of("deferred".into(), NOTICE, feeder, "Deferred", Noted),
            Alarm::Refused { .. } => None,
        }
    }
}

pub struct Review {
    pub log: Log,
    pub input_sha256: Option<String>,
    pub commissioning_only: bool,
    pub catalog: Option<crate::feeder_view::Catalog>,
    pub coverage: Option<crate::coverage::Coverage>,
    pub trends: Option<crate::trends::Store>,
    pub sources: Option<crate::intake::Sources>,
    pub(super) has_plant_reviews: bool,
    pub(super) directory: Option<super::directory::Directory>,
    pub feeder: String,
    pub featured_incident: Option<String>,
    pub mode: &'static str,
    pub integrity: &'static str,
    pub incidents: Vec<Incident>,
    pub reductions: usize,
    pub open_conditions: usize,
    pub delivered: std::sync::atomic::AtomicUsize,
    pub delivery_enabled: std::sync::atomic::AtomicBool,
    pub events: Vec<(u64, usize, &'static str)>,
    peer_records: BTreeMap<(fms_core::model::ConnectionId, fms_core::command::MessageId), (usize, u64)>,
    messages: BTreeMap<(fms_core::model::ConnectionId, fms_core::command::MessageId), usize>,
    activity: BTreeMap<String, usize>,
    /// The latest FNN Table 1 verdict recorded, if the rule set asks for one.
    determinable: Option<Value>,
    ids: HashMap<String, usize>,
    order: Vec<usize>,
}

impl Review {
    pub(crate) fn from_run(run: crate::intake::Run) -> Self {
        let mut review = Self::build(run.log, run.feeder, false, false);
        review.mode = "Shadow replay · proposed interventions";
        review.catalog = Some(run.catalog);
        review.sources = Some(run.sources);
        review.coverage = Some(run.coverage);
        review.input_sha256 = Some(run.input_sha256);
        review.trends = Some(run.trends);
        review.integrity = "Recomputed from input bundle";
        review
    }

    pub fn build(log: Log, feeder: String, demo: bool, anchored: bool) -> Self {
        let mut incidents: Vec<Incident> = Vec::new();
        let mut active: BTreeMap<String, usize> = BTreeMap::new();
        let mut messages = BTreeMap::new();
        let mut last_command = BTreeMap::new();
        let mut events = Vec::new();
        let mut feeder_ticks = Vec::new();
        let mut trends = crate::trends::Store::new(fms_core::rules::RuleSet::current().max_data_age);
        let mut peer_records = BTreeMap::new();
        for r in log.records() {
            // A single recovery record can end both the channel outage and the last limit.
            if let Output::Transition(t) = &r.event
                && t.from == State::Failsafe
                && t.to == State::Idle
                && let Some(idx) = active.remove(&format!("order/{}", t.connection))
                && let Some(i) = incidents.get_mut(idx)
            {
                i.closed = Some(r.seq);
                i.history.push(r.seq);
                events.push((r.seq, idx, "resolved"));
            }
            let mut lasts = matches!(r.event, Output::Command(_) | Output::Transition(_));
            let (key, title, subject, outcome, close) = match &r.event {
                Output::Command(c) if c.attempt == 1 => (format!("order/{}", c.connection), "Power limit", c.connection.to_string(), "Unconfirmed", false),
                Output::Transition(t) if t.to == State::Failsafe || t.from == State::Failsafe => (
                    format!("channel/{}", t.connection),
                    "Channel outage",
                    t.connection.to_string(),
                    if t.to == State::Failsafe { "Failsafe" } else { "Channel restored" },
                    t.to != State::Failsafe,
                ),
                Output::Release(c) => (format!("order/{}", c.connection), "", c.connection.to_string(), "Released", true),
                Output::Transition(t) if t.to == State::Idle => (format!("order/{}", t.connection), "", t.connection.to_string(), "Ended", true),
                Output::Transition(t) => {
                    let Some(&idx) = t.msg.and_then(|m| messages.get(&(t.connection.clone(), m))) else { continue };
                    // Its replacement was refused: that one is over, and this limit applies again.
                    let key = format!("order/{}", t.connection);
                    if matches!(t.to, State::Confirmed | State::Unknown) && active.get(&key) != Some(&idx) {
                        if let Some(refused) = active.insert(key, idx)
                            && let Some(i) = incidents.get_mut(refused)
                        {
                            i.closed = Some(r.seq);
                            i.history.push(r.seq);
                            events.push((r.seq, refused, "resolved"));
                        }
                        if let Some(i) = incidents.get_mut(idx) {
                            i.closed = None;
                        }
                        events.push((r.seq, idx, "opened"));
                    }
                    if let Some(i) = incidents.get_mut(idx) {
                        i.history.push(r.seq);
                        if matches!(t.to, State::Confirmed | State::Unknown) {
                            i.outcome = format!("{:?}", t.to);
                        }
                    }
                    continue;
                }
                Output::Command(c) => {
                    if let Some(i) = messages.get(&(c.connection.clone(), c.msg)).and_then(|i: &usize| incidents.get_mut(*i)) {
                        i.history.push(r.seq);
                    }
                    continue;
                }
                Output::Alarm(Alarm::Refused { connection, .. }) => {
                    if let Some(i) = last_command.get(connection).and_then(|i: &usize| incidents.get_mut(*i)) {
                        i.outcome = "Refused".into();
                        i.history.push(r.seq);
                    }
                    continue;
                }
                Output::Rejected { input, .. } => (format!("sample/{}", r.seq), "Rejected observation", input.source.clone(), "Recorded", false),
                Output::Alarm(alarm) => {
                    let Some(c) = Condition::of(alarm, &feeder) else { continue };
                    lasts = c.change != Change::Noted;
                    (c.key, c.title, c.subject, c.outcome, c.change == Change::Closed)
                }
                Output::DevelopmentFeederTick(tick) => {
                    trends.development_tick(tick, r.seq, r.at);
                    feeder_ticks.push((r.seq, tick));
                    continue;
                }
                Output::Dispatch(receipt) => {
                    if let Some(&idx) = messages.get(&(receipt.connection.clone(), receipt.msg))
                        && let Some(i) = incidents.get_mut(idx)
                    {
                        i.history.push(r.seq);
                        let what = if receipt.release { "Release" } else { "Limit" };
                        match receipt.stage {
                            ReceiptStage::ReportedSuccess => i.outcome = format!("{what} confirmed by MSB"),
                            ReceiptStage::ReportedFailure => i.outcome = format!("{what} refused by MSB"),
                            ReceiptStage::Withheld => i.outcome = format!("{what} withheld"),
                            ReceiptStage::Unresolved => i.outcome = format!("{what} unresolved"),
                            _ => {}
                        }
                    }
                    continue;
                }
                Output::DevelopmentMsbReceipt(receipt) => {
                    if let Some(&idx) = messages.get(&(receipt.connection.clone(), receipt.msg))
                        && let Some(i) = incidents.get_mut(idx)
                    {
                        i.history.push(r.seq);
                        peer_records.insert((receipt.connection.clone(), receipt.msg), (idx, r.seq));
                        match (receipt.release, receipt.stage) {
                            (true, ReceiptStage::ReportedFailure) => i.outcome = "Release refused".into(),
                            (true, ReceiptStage::ReportedSuccess) => i.outcome = "Peer reported release".into(),
                            (true, _) => i.outcome = "Release unresolved".into(),
                            (false, ReceiptStage::Withheld) => {
                                i.outcome = "Limit withheld".into();
                                let key = format!("order/{}", receipt.connection);
                                if active.get(&key) == Some(&idx) {
                                    active.remove(&key);
                                    i.closed = Some(r.seq);
                                    events.push((r.seq, idx, "resolved"));
                                }
                            }
                            (false, ReceiptStage::Unresolved) => i.outcome = "Limit unresolved".into(),
                            _ => {}
                        }
                    }
                    continue;
                }
                Output::IgnoredAck { connection, msg, .. } => {
                    if let Some(i) = messages.get(&(connection.clone(), *msg)).and_then(|idx| incidents.get_mut(*idx)) {
                        i.history.push(r.seq);
                    }
                    continue;
                }
            };
            let command = matches!(r.event, Output::Command(_));
            if let Some(idx) = active.get(&key).copied() {
                let Some(i) = incidents.get_mut(idx) else { continue };
                if let Output::Release(release) = &r.event {
                    messages.insert((release.connection.clone(), release.msg), idx);
                }
                if close || command {
                    i.closed = Some(r.seq);
                    events.push((r.seq, idx, "resolved"));
                    active.remove(&key);
                }
                i.history.push(r.seq);
                if !command {
                    if close && i.title != "Power limit" {
                        i.outcome = outcome.into();
                    }
                    continue;
                }
            }
            if close {
                continue;
            }
            let idx = incidents.len();
            if let Output::Command(c) = &r.event {
                messages.insert((c.connection.clone(), c.msg), idx);
                last_command.insert(c.connection.clone(), idx);
            }
            if lasts {
                active.insert(key, idx);
            }
            incidents.push(Incident {
                id: r.hash.clone(),
                title: title.into(),
                subject,
                opened: r.seq,
                closed: None,
                outcome: outcome.into(),
                opened_at: r.at,
                local_time: r.at.to_zoned_datetime(fms_core::time::berlin()).strftime("%Y-%m-%dT%H:%M:%S%:z").to_string(),
                history: vec![r.seq],
                rehearsal: None,
            });
            events.push((r.seq, idx, "opened"));
        }
        let has_ticks = !feeder_ticks.is_empty();
        let mut timelines = std::collections::BTreeSet::new();
        for (seq, tick) in feeder_ticks {
            let Some(&root) = tick.targets.iter().find_map(|t| messages.get(&(t.connection.clone(), t.first_limit))) else { continue };
            if let Some(i) = incidents.get_mut(root) {
                i.history.push(seq);
                timelines.insert(root);
            }
            for target in &tick.targets {
                for msg in [Some(target.first_limit), target.order()].into_iter().flatten() {
                    if let Some(i) = messages.get(&(target.connection.clone(), msg)).and_then(|idx| incidents.get_mut(*idx)) {
                        i.rehearsal = Some(root);
                    }
                }
            }
        }
        for idx in timelines {
            if let Some(i) = incidents.get_mut(idx) {
                i.history.sort_unstable();
            }
        }
        let development_msb = has_ticks || log.records().iter().any(|r| matches!(r.event, Output::DevelopmentMsbReceipt(_)));
        let last = log.records().last().map(|r| r.at);
        let reductions = last.map_or(0, |at| interventions(&log, at).iter().filter(|iv| iv.counts()).count());
        let mut order: Vec<_> = (0..incidents.len()).collect();
        order.sort_by_key(|idx| {
            incidents.get(*idx).map(|i| {
                (
                    i.closed.is_some(),
                    !matches!(
                        i.outcome.as_str(),
                        "Failsafe"
                            | "Stale"
                            | "Shortfall"
                            | "Out of band"
                            | "Not kept"
                            | "Unknown"
                            | "Refused"
                            | "Release refused"
                            | "Release unresolved"
                            | "Limit unresolved"
                            | "Limit withheld"
                            | "Limit refused by MSB"
                            | "Release refused by MSB"
                    ),
                    std::cmp::Reverse(i.opened),
                )
            })
        });
        let mut activity = BTreeMap::new();
        for incident in &incidents {
            *activity.entry(incident.title.clone()).or_default() += 1;
        }
        let ids = incidents.iter().enumerate().map(|(n, i)| (i.id.clone(), n)).collect();
        let determinable = log.records().iter().rev().find_map(|r| match &r.event {
            Output::Alarm(Alarm::NotDeterminable { setup, share, required }) => {
                Some(json!({"determinable": false, "setup": setup, "share": share, "required": required, "since": r.at, "seq": r.seq}))
            }
            Output::Alarm(Alarm::Determinable { setup, share }) => {
                Some(json!({"determinable": true, "setup": setup, "share": share, "required": null, "since": r.at, "seq": r.seq}))
            }
            _ => None,
        });
        Self {
            determinable,
            log,
            input_sha256: None,
            commissioning_only: false,
            has_plant_reviews: false,
            directory: None,
            sources: None,
            coverage: None,
            trends: has_ticks.then_some(trends),
            catalog: None,
            feeder,
            featured_incident: None,
            mode: if development_msb {
                "Development MSB · synthetic exchange"
            } else if demo {
                "Synthetic replay"
            } else {
                "Imported replay · origin unknown"
            },
            integrity: if anchored { "Expected head matched" } else { "Chain internally verified" },
            incidents,
            reductions,
            open_conditions: active.len(),
            delivered: Default::default(),
            delivery_enabled: Default::default(),
            events,
            peer_records,
            messages,
            activity,
            ids,
            order,
        }
    }
    pub fn feeder_view(&self) -> Value {
        json!({"source":self.meta(),"featured_incident":self.featured_incident,"activity":self.activity,"determinable":self.determinable,"model":self.catalog.as_ref().map(|catalog|catalog.overview())})
    }
    pub fn premises(&self, query: &super::PremisesQuery) -> Option<Value> {
        self.catalog
            .as_ref()
            .map(|catalog| json!({"source":self.meta(),"page":catalog.premises(&query.q,query.node.as_deref(),query.premises.as_deref(),query.offset,PAGE)}))
    }
    pub fn find(&self, id: &str) -> Option<&Incident> {
        self.ids.get(id).and_then(|i| self.incidents.get(*i))
    }
    pub fn record(&self, seq: u64) -> Option<&Record> {
        self.log.records().get(usize::try_from(seq.checked_sub(1)?).ok()?)
    }
    pub fn meta(&self) -> Value {
        json!({"commissioning_only":self.commissioning_only,"has_plant_reviews":self.has_plant_reviews,"has_station_directory":self.directory.is_some(),"has_feeder_model":self.catalog.is_some(),"input_sha256":self.input_sha256,"feeder":self.feeder,"source_mode":self.mode,"integrity":self.integrity,"head":self.log.head(),"last_tick_at":self.coverage.as_ref().and_then(|c|c.last_tick_at),"last_event":self.log.records().last().map(|r|r.at),"webhook": {"enabled":self.delivery_enabled.load(std::sync::atomic::Ordering::Relaxed),"delivered":self.delivered.load(std::sync::atomic::Ordering::Relaxed),"available":self.events.len()},"incident_count":self.incidents.len(),"open_conditions":self.open_conditions,"interventions":self.reductions})
    }
    pub fn list(&self, offset: usize, query: &str) -> Value {
        let term = query.trim().to_lowercase();
        let mut matches = self
            .order
            .iter()
            .filter_map(|idx| self.incidents.get(*idx))
            .filter(|i| {
                term.is_empty()
                    || i.title.to_lowercase().contains(&term)
                    || i.subject.to_lowercase().contains(&term)
                    || self.record(i.opened).is_some_and(|r| {
                        matches!(&r.event, Output::Command(c)
                        if c.assignment.as_ref().is_some_and(|a| a.premises.0.to_lowercase().contains(&term))
                        || c.reason.voltage_node.as_ref().is_some_and(|node| node.0.to_lowercase().contains(&term)))
                    })
                    || i.outcome.to_lowercase().starts_with(&term)
            })
            .skip(offset);
        let items: Vec<_> = matches.by_ref().take(PAGE).collect();
        let next_offset = matches.next().and_then(|_| offset.checked_add(PAGE));
        json!({"source": self.meta(), "offset": offset, "items": items, "next_offset": next_offset})
    }
    fn feeder_target(&self, target: &FeederTarget) -> Value {
        let order = target.order();
        let key = (target.connection.clone(), order.unwrap_or(target.first_limit));
        let owner = self.messages.get(&key).and_then(|idx| self.incidents.get(*idx));
        let command = owner.and_then(|i| self.record(i.opened)).and_then(|r| match &r.event {
            Output::Command(cmd) => Some(cmd),
            _ => None,
        });
        let receipt = order.and_then(|_| {
            let (idx, seq) = self.peer_records.get(&key)?;
            let incident = self.incidents.get(*idx)?;
            let position = incident.history.binary_search(seq).ok()?;
            let Output::DevelopmentMsbReceipt(observed) = &self.record(*seq)?.event else { return None };
            Some(json!({"incident":incident.id, "seq":seq, "stage":observed.stage, "refusal_reason":observed.refusal_reason, "offset": position/PAGE*PAGE}))
        });
        json!({"connection":target.connection, "decision":target.decision, "incident":owner.map(|i| &i.id),
            "floor_kw":command.map(|c| c.floor), "resource":command.and_then(|c| c.assignment.as_ref()?.resource.as_ref()), "peer_receipt":receipt})
    }

    pub fn detail(&self, i: &Incident, offset: usize) -> Value {
        let opening_command = self.record(i.opened).and_then(|r| match &r.event {
            Output::Command(c) => Some(c),
            _ => None,
        });
        let command = opening_command.map(|c| {
            let confirmation = i.history.iter().enumerate().find_map(|(index, seq)| {
                let r = self.record(*seq)?;
                matches!(&r.event, Output::Transition(t) if t.to == State::Confirmed && t.msg == Some(c.msg))
                    .then(|| json!({"seq": r.seq, "at": r.at, "offset": (index / PAGE) * PAGE}))
            });
            let unit = match c.reason.kind {
                fms_core::state::CongestionKind::Thermal => "kW",
                fms_core::state::CongestionKind::Voltage => "p.u.",
            };
            json!({
                "message_id": c.msg, "asset": c.reason.asset, "cause": c.reason.cause, "rule_set": c.reason.rule_set,
                "constraint_kind": c.reason.kind, "voltage_node": c.reason.voltage_node,
                "limit_kw": c.limit, "floor_kw": c.floor, "estimate": c.reason.estimate.mean,
                "sd": c.reason.estimate.sd, "threshold": c.reason.limit, "unit": unit, "confirmation": confirmation,
                "assignment":c.assignment, "target":c.connection,
                "input_rows": self.sources.as_ref().and_then(|sources| c.reason.inputs.iter().map(|r| sources.get(r)).collect::<Option<Vec<_>>>()),
                "decided_at": c.decided_at, "valid_until": c.valid_until,
                "expiry_inferred": i.closed.is_none() && self.log.records().last().is_some_and(|r| r.at >= c.valid_until)
            })
        });
        let mut receipts = BTreeMap::new();
        for (index, seq) in i.history.iter().enumerate() {
            if let Some(r) = self.record(*seq)
                && let Output::DevelopmentMsbReceipt(receipt) = &r.event
            {
                let operation = if receipt.release { "release" } else { "limit" };
                let decision_age =
                    opening_command.filter(|c| c.msg == receipt.msg).zip(receipt.issue_checked_at).map(|(c, at)| at.duration_since(c.decided_at).as_secs_f64());
                receipts.insert(
                    operation,
                    json!({"operation":operation,"stage":receipt.stage,"order_reference":receipt.order_reference,
                    "peer_certificate_sha256":receipt.peer_certificate_sha256, "issue_checked_at":receipt.issue_checked_at,"decision_age_seconds":decision_age,
                    "withheld_reason":receipt.withheld_reason,"unresolved_reason":receipt.unresolved_reason,"seq":seq,"offset":index/PAGE*PAGE}),
                );
            }
        }
        let feeder_response = i.rehearsal.and_then(|idx| self.incidents.get(idx)).map(|root| {
            let ticks: Vec<_> = root
                .history
                .iter()
                .enumerate()
                .filter_map(|(index, seq)| {
                    let Output::DevelopmentFeederTick(tick) = &self.record(*seq)?.event else { return None };
                    let targets: Vec<_> = tick.targets.iter().map(|target| self.feeder_target(target)).collect();
                    Some(json!({"tick_at":tick.tick_at,"source":tick.source,"asset":tick.asset,"rating_kw":tick.rating_kw,"total_kw":tick.total_kw,
                        "targets":targets,"seq":seq,"offset":index/PAGE*PAGE}))
                })
                .collect();
            json!({"incident":root.id,"ticks":ticks})
        });
        let rejection = self.record(i.opened).and_then(|r| match &r.event {
            Output::Rejected { input, reason } => Some(json!({"explanation":reason.to_string(),"row":self.sources.as_ref().and_then(|s|s.get(input))})),
            _ => None,
        });
        let dispatch: Vec<_> = i
            .history
            .iter()
            .enumerate()
            .filter_map(|(index, seq)| {
                let r = self.record(*seq)?;
                let Output::Dispatch(d) = &r.event else { return None };
                let answer = d.first_issue_at.filter(|_| d.terminal()).map(|first| d.observed_at.duration_since(first).as_secs_f64());
                Some(json!({"operation": if d.release { "release" } else { "limit" }, "attempt": d.attempt, "stage": d.stage,
                    "order_reference": d.order_reference, "observed_at": d.observed_at, "issue_seconds": d.issue_seconds(),
                    "answer_seconds": answer, "detail": d.detail, "seq": seq, "offset": index / PAGE * PAGE}))
            })
            .collect();
        json!({"source":self.meta(),"incident":i,"command":command,"feeder_response":feeder_response,"development_receipts":receipts.into_values().collect::<Vec<_>>(),"dispatch":dispatch,"rejection":rejection,"records":i.history.iter().skip(offset).take(PAGE).filter_map(|s|self.record(*s)).collect::<Vec<_>>(),"next_offset":next(offset,i.history.len())})
    }
}
pub fn next(offset: usize, len: usize) -> Option<usize> {
    offset.checked_add(PAGE).filter(|n| *n < len)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_voltage_record_does_not_invent_a_topology_node() -> Result<(), Box<dyn std::error::Error>> {
        // Captured head of the two-tick West replay before node attribution was added.
        let log = Log::from_jsonl(include_str!("../../tests/fixtures/legacy-voltage.jsonl"))?;
        assert_eq!(log.head(), "3153e5bda327455054165428fd83231318bcee2453fa0654d63eaef154676db0");
        let replay = Review::build(log, "West".into(), false, false);
        let detail = replay.detail(replay.incidents.first().ok_or("missing incident")?, 0);
        assert_eq!(detail.pointer("/command/constraint_kind"), Some(&json!("voltage")));
        assert_eq!(detail.pointer("/command/voltage_node"), Some(&json!(null)));
        assert_eq!(detail.pointer("/command/unit"), Some(&json!("p.u.")));
        assert_eq!(detail.pointer("/source/has_feeder_model"), Some(&json!(false)));
        Ok(())
    }

    #[test]
    fn a_commissioned_receipt_shows_its_timing_and_settles_the_incident() -> Result<(), Box<dyn std::error::Error>> {
        use fms_core::receipt::{Receipt, Stage};
        let mut log = Log::from_jsonl(include_str!("../../tests/fixtures/legacy-voltage.jsonl"))?;
        let Some(c) = log.records().iter().find_map(|r| if let Output::Command(c) = &r.event { Some(c.clone()) } else { None }) else {
            return Err("fixture has no command".into());
        };
        let first = c.decided_at.checked_add(jiff::SignedDuration::from_secs(40))?;
        let resource = fms_core::model::SrId::new("C1137355923").map_err(|e| e.to_string())?;
        let receipt = |stage, secs: i64| -> std::result::Result<Receipt, jiff::Error> {
            Ok(Receipt {
                connection: c.connection.clone(),
                resource: resource.clone(),
                msg: c.msg,
                release: false,
                order_reference: "0b6c2c1e-0000-4000-8000-000000000001".into(),
                attempt: 1,
                stage,
                decided_at: Some(c.decided_at),
                first_issue_at: Some(first),
                observed_at: first.checked_add(jiff::SignedDuration::from_secs(secs))?,
                callback_transaction: None,
                detail: None,
            })
        };
        let at = log.records().last().ok_or("empty")?.at;
        log.append(at, Output::Dispatch(receipt(Stage::Accepted, 1)?));
        log.append(at, Output::Dispatch(receipt(Stage::ReportedSuccess, 20)?));
        log.append(at, Output::Alarm(Alarm::NotDeterminable { setup: fms_core::state::MeteringSetup::Transformer, share: 0.25, required: 0.3 }));
        let review = Review::build(log, "West".into(), false, false);
        let incident = review.incidents.iter().find(|i| i.title == "Power limit").ok_or("no limit incident")?;
        assert_eq!(incident.outcome, "Limit confirmed by MSB");
        let detail = review.detail(incident, 0);
        assert_eq!(detail.pointer("/dispatch/0/issue_seconds"), Some(&json!(40.0)));
        assert_eq!(detail.pointer("/dispatch/0/answer_seconds"), Some(&json!(null)), "an acceptance settles nothing");
        assert_eq!(detail.pointer("/dispatch/1/answer_seconds"), Some(&json!(20.0)));
        let view = review.feeder_view();
        assert_eq!(view.pointer("/determinable/determinable"), Some(&json!(false)));
        assert_eq!(view.pointer("/determinable/setup"), Some(&json!("transformer")));
        let open = |r: &Review| r.incidents.iter().find(|i| i.title == "Grid state not determinable").map(|i| i.closed);
        assert_eq!(open(&review), Some(None), "open while the share is short");
        let conditions = review.open_conditions;
        let mut log = review.log.clone();
        log.append(at, Output::Alarm(Alarm::Determinable { setup: fms_core::state::MeteringSetup::Transformer, share: 0.31 }));
        let later = Review::build(log, "West".into(), false, false);
        assert!(matches!(open(&later), Some(Some(_))), "closed once the share is reached");
        assert_eq!(later.open_conditions, conditions - 1);
        assert_eq!(later.feeder_view().pointer("/determinable/determinable"), Some(&json!(true)));
        Ok(())
    }

    /// A refused replacement ends its own incident, and the limit it was to replace is open again.
    #[test]
    fn a_refused_replacement_reopens_the_limit_in_force() -> Result<(), Box<dyn std::error::Error>> {
        use fms_core::command::MessageId;
        let mut log = Log::from_jsonl(include_str!("../../tests/fixtures/legacy-voltage.jsonl"))?;
        let c = log.records().iter().find_map(|r| if let Output::Command(c) = &r.event { Some(c.clone()) } else { None }).ok_or("no command")?;
        let at = log.records().last().ok_or("empty")?.at;
        let next = MessageId(c.msg.0 + 1000);
        let mut deeper = c.clone();
        deeper.msg = next;
        log.append(at, Output::Command(deeper));
        let seq = log.records().len() as u64;
        let back = fms_core::dispatch::Transition {
            connection: c.connection.clone(),
            from: State::Commanded,
            to: State::Confirmed,
            msg: Some(c.msg),
            why: "refused; the earlier limit still applies".into(),
        };
        log.append(at, Output::Transition(back));
        log.append(at, Output::Alarm(Alarm::Refused { connection: c.connection.clone(), why: "unable".into() }));
        let review = Review::build(log, "West".into(), false, false);
        let limits: Vec<_> = review.incidents.iter().filter(|i| i.title == "Power limit" && i.subject == c.connection.to_string()).collect();
        let [first, refused] = limits.as_slice() else { return Err("expected two limits".into()) };
        assert_eq!((first.outcome.as_str(), first.closed), ("Confirmed", None));
        assert_eq!((refused.outcome.as_str(), refused.closed), ("Refused", Some(seq + 1)));
        let last: Vec<_> = review.events.iter().rev().take(2).map(|(s, _, kind)| (*s, *kind)).collect();
        assert_eq!(last, [(seq + 1, "opened"), (seq + 1, "resolved")]);
        Ok(())
    }

    #[test]
    fn identically_named_shortfalls_close_only_their_own_incident() -> Result<(), Box<dyn std::error::Error>> {
        let at = "2026-01-15T17:00:00Z".parse()?;
        let mut log = Log::new();
        log.append(at, Output::Alarm(Alarm::Shortfall { asset: "voltage".into(), missing: fms_core::prelude::Kw(2.0) }));
        log.append(at, Output::Alarm(Alarm::VoltageShortfall { node: "voltage".into(), missing_pu: fms_core::units::PerUnit(0.01) }));
        log.append(at, Output::Alarm(Alarm::VoltageShortfallCleared { node: "voltage".into() }));
        let review = Review::build(log, "West".into(), false, false);
        let [thermal, voltage] = review.incidents.as_slice() else { return Err("expected separate incidents".into()) };
        assert_eq!((thermal.title.as_str(), thermal.closed), ("Capacity shortfall", None));
        assert_eq!((voltage.title.as_str(), voltage.closed), ("Voltage shortfall", Some(3)));
        assert_eq!(voltage.subject, "voltage");
        assert_eq!(voltage.outcome, "Cleared");
        assert_eq!(review.open_conditions, 1);
        Ok(())
    }

    #[test]
    fn repeated_local_hour_preserves_offset_and_resolution() -> Result<(), Box<dyn std::error::Error>> {
        let mut log = Log::new();
        log.append("2026-10-25T00:30:00Z".parse()?, Output::Alarm(Alarm::StaleData));
        let mut extended = Log::from_jsonl(&log.to_jsonl())?;
        let initial = Review::build(log, "North".into(), false, false);
        extended.append("2026-10-25T01:30:00Z".parse()?, Output::Alarm(Alarm::DataRestored));
        let replay = Review::build(extended, "North".into(), false, false);
        let id = &initial.incidents.first().ok_or("missing opening")?.id;
        let i = replay.find(id).ok_or("opening ID changed")?;
        assert_eq!(i.local_time, "2026-10-25T02:30:00+02:00");
        let closure = replay.record(i.closed.ok_or("missing closure")?).ok_or("missing record")?;
        assert_eq!(closure.at.to_zoned_datetime(fms_core::time::berlin()).strftime("%H:%M%:z").to_string(), "02:30+01:00");
        assert_eq!(replay.open_conditions, 0);
        Ok(())
    }
}
