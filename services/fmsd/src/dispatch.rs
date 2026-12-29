//! `fmsd monitor --msb FILE`: hand each limit and release to a commissioned MSB.
//!
//! The engine decides; this module only carries the decision. Every observation becomes a
//! [`Receipt`] that the monitor applies as a recorded row ([`Event::Dispatch`](fms_adapters::feeder_export::Event::Dispatch)), so the evidence
//! log and an offline replay agree. Answers arrive on a separate listener that requires a client
//! certificate from the configured issuers; they settle an order only when they name its first
//! transaction and its resource.

use fms_adapters::msb::client::{Answer, Callbacks, MsbConfig, Received, Sender, callback_router, callback_tls};
use fms_adapters::msb::{Order, ReceiveError, Reply};
use fms_core::prelude::{Connection, ConnectionId, Output};
use fms_core::receipt::{Receipt, Stage};
use jiff::{SignedDuration, Timestamp};
use prometheus_client::metrics::{counter::Counter, histogram::Histogram};
use prometheus_client::registry::Registry;
use serde::Serialize;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio::task::{AbortHandle, JoinSet};
use uuid::Uuid;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// What `--msb` adds to the ops registry.
#[derive(Clone)]
pub(crate) struct Metrics {
    issue: Histogram,
    answer: Histogram,
    unresolved: Counter,
    release_failed: Counter,
}

impl Default for Metrics {
    fn default() -> Self {
        // Seconds, around the five-minute bound of Ziff. 4.2.
        let buckets = [1.0, 5.0, 15.0, 30.0, 60.0, 120.0, 240.0, 300.0, 600.0];
        Self { issue: Histogram::new(buckets), answer: Histogram::new(buckets), unresolved: Counter::default(), release_failed: Counter::default() }
    }
}

impl Metrics {
    pub(crate) fn register(&self, r: &mut Registry) {
        r.register("dispatch_issue_seconds", "Grid decision to first issue of a limit (Ziff. 4.2: at most 300)", self.issue.clone());
        r.register("dispatch_answer_seconds", "First issue to the MSB's settled answer", self.answer.clone());
        r.register("dispatch_unresolved", "Orders whose outcome nobody confirmed", self.unresolved.clone());
        r.register("dispatch_release_failed", "Releases refused or unresolved: the limit may last until its end time", self.release_failed.clone());
    }
}

/// Counts for the telemetry desk.
#[derive(Clone, Debug, Default, Serialize)]
pub(crate) struct Status {
    destination: String,
    sent: u64,
    accepted: u64,
    confirmed: u64,
    refused: u64,
    withheld: u64,
    unresolved: u64,
    /// Seconds from decision to first issue of the latest limit.
    last_issue_seconds: Option<f64>,
}

struct Open {
    order: Order,
    /// Nobody knows its outcome; a late answer still settles it.
    unresolved: bool,
    attempt: u32,
    first_issue: Option<Timestamp>,
    accepted: bool,
}

/// The orders. Every node of a group derives them from the journal: an order is decided, its
/// `Submission` receipt fixes the transaction before anything leaves, and later receipts settle
/// it. Nothing here sends.
#[derive(Default)]
pub(crate) struct Outbox {
    /// Decided, in order, and without a recorded transaction.
    decided: VecDeque<(Output, Connection)>,
    open: HashMap<Uuid, Open>,
    /// Only the node that leads counts for the metrics.
    leading: bool,
    metrics: Metrics,
    pub(crate) status: Status,
}

/// The outbox and the sender that empties it. Only the node that leads sends.
pub(crate) struct Dispatch {
    config: MsbConfig,
    sender: Arc<Sender>,
    pub(crate) outbox: Outbox,
    receipts: mpsc::UnboundedSender<Receipt>,
    tasks: JoinSet<()>,
    /// The send under way for each target, with the order it carries.
    sending: HashMap<ConnectionId, (Uuid, AbortHandle)>,
}

/// The receiving ends the monitor loop selects on.
pub(crate) struct Inbound {
    pub(crate) receipts: mpsc::UnboundedReceiver<Receipt>,
    pub(crate) answers: mpsc::Receiver<Received>,
}

impl Dispatch {
    /// Load the certificates and build the sender. Nothing is sent before [`Self::lead`].
    pub(crate) fn new(config: MsbConfig, metrics: Metrics) -> Result<Self> {
        let sender = Arc::new(Sender::new(&config)?);
        callback_tls(&config.callback)?;
        let status = Status { destination: config.destination.clone(), ..Status::default() };
        let (receipts, _) = mpsc::unbounded_channel();
        Ok(Self { config, sender, outbox: Outbox { metrics, status, ..Outbox::default() }, receipts, tasks: JoinSet::new(), sending: HashMap::new() })
    }

    /// Start to send and to listen for the MSB's answers. A node of a `group` leads even while
    /// the address is taken, for example by the last leader's connection: orders leave, and the
    /// MSB repeats an answer nobody took.
    pub(crate) async fn lead(&mut self, group: bool) -> Result<Inbound> {
        let callback = &self.config.callback;
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(callback_tls(callback)?));
        let address = callback.listen;
        let busy = |e: std::io::Error| format!("callback.listen {address}: {e}");
        let first = TcpListener::bind(address).await;
        let (answer_tx, answers) = mpsc::channel(64);
        let routes = callback_router(Callbacks(answer_tx), callback)?;
        let mut listener = match first {
            Err(e) if group => {
                eprintln!("{}; trying again", busy(e));
                None
            }
            bound => Some(bound.map_err(busy)?),
        };
        let origin = callback.origin.clone();
        self.tasks.spawn(async move {
            let listener = loop {
                if let Some(l) = listener {
                    break l;
                }
                tokio::time::sleep(Duration::from_secs(1)).await;
                listener = TcpListener::bind(address).await.ok();
            };
            eprintln!("MSB callbacks at https://{} for {origin} (client certificate and content signature required)", listener.local_addr().unwrap_or(address));
            crate::cluster::serve(listener, acceptor, routes, "MSB callback", |_| true, Some(Duration::from_secs(30))).await;
        });
        let (receipts, receipts_rx) = mpsc::unbounded_channel();
        self.receipts = receipts;
        self.outbox.leading = true;
        Ok(Inbound { receipts: receipts_rx, answers })
    }

    /// Stop at once: another node may lead now. Whatever was under way, that node takes over.
    pub(crate) fn step_down(&mut self) {
        self.tasks = JoinSet::new();
        self.sending.clear();
        self.outbox.leading = false;
    }

    /// Send the open order `reference`, beginning with `first_attempt`.
    pub(crate) fn launch(&mut self, reference: &str, first_attempt: u32) {
        let Some((id, open)) = Uuid::parse_str(reference).ok().and_then(|r| Some((r, self.outbox.open.get(&r)?))) else { return };
        // A repeat of an older order must not arrive after this one.
        if let Some((old, send)) = self.sending.remove(open.order.connection())
            && !send.is_finished()
        {
            send.abort();
            if let Some(o) = self.outbox.open.get(&old) {
                let closing = o.order.receipt(Stage::Unresolved, o.attempt, o.first_issue, Timestamp::now());
                let _ = self.receipts.send(Receipt { detail: Some("a later order replaces it before an attempt was accepted".into()), ..closing });
            }
        }
        let target = open.order.connection().clone();
        let (sender, receipts, order) = (Arc::clone(&self.sender), self.receipts.clone(), open.order.clone());
        let send = self.tasks.spawn(async move {
            sender.send(&order, first_attempt, &Timestamp::now, &mut |r| drop(receipts.send(r))).await;
        });
        self.sending.insert(target, (id, send));
    }

    /// Whether an order is still on its way.
    pub(crate) fn sending(&self) -> bool {
        self.sending.values().any(|(_, send)| !send.is_finished())
    }
}

impl Outbox {
    /// The engine decided an order for `target`. Its repeats of one order are not orders: the
    /// sender repeats by itself until the order is accepted or too old.
    pub(crate) fn decided(&mut self, out: Output, target: &Connection) {
        if matches!(&out, Output::Command(c) if c.attempt > 1) {
            return;
        }
        self.decided.push_back((out, target.clone()));
    }

    /// The receipt that fixes the next decided order's transaction, to be recorded before
    /// [`Dispatch::launch`]; or why that order cannot go.
    pub(crate) fn submission(&mut self, now: Timestamp) -> Option<std::result::Result<Receipt, String>> {
        let (out, target) = self.decided.front()?;
        let order = Order::new(out, target, now).map_err(|why| format!("not sent to the MSB: {why}"));
        if order.is_err() {
            self.decided.pop_front();
        }
        Some(order.map(|o| o.receipt(Stage::Submission, 1, None, now)))
    }

    /// The orders another node recorded and nobody knows to have arrived, oldest first: the
    /// newest of each target to repeat, and a closing receipt for every one it replaces.
    pub(crate) fn unsettled(&self, now: Timestamp) -> (Vec<String>, Vec<Receipt>) {
        let mut orders: Vec<&Open> = self.open.values().filter(|o| !o.order.finished()).collect();
        orders.sort_by_key(|o| (o.order.started(), o.order.receipt(Stage::Submission, 1, None, now).msg));
        let (mut again, mut closed) = (Vec::new(), Vec::new());
        for (i, o) in orders.iter().enumerate().filter(|(_, o)| !o.accepted && !o.unresolved) {
            let receipt = o.order.receipt(Stage::Unresolved, o.attempt, o.first_issue, now);
            if orders.iter().skip(i + 1).any(|later| later.order.connection() == o.order.connection()) {
                closed.push(Receipt { detail: Some("the node that sent it was lost, and a later order replaces it".into()), ..receipt });
            } else {
                again.push(receipt.order_reference);
            }
        }
        (again, closed)
    }

    /// Follow a recorded receipt: counts, metrics and the open order's state.
    pub(crate) fn observe(&mut self, r: &Receipt) {
        let Ok(reference) = Uuid::parse_str(&r.order_reference) else { return };
        if r.stage == Stage::Submission {
            let same = |out: &Output| match out {
                Output::Command(c) => (&c.connection, c.msg, false) == (&r.connection, r.msg, r.release),
                Output::Release(x) => (&x.connection, x.msg, true) == (&r.connection, r.msg, r.release),
                _ => false,
            };
            let Some((out, target)) = self.decided.iter().position(|(out, _)| same(out)).and_then(|i| self.decided.remove(i)) else { return };
            self.status.sent += 1;
            // Orders older than a day will get no answer that matters any more.
            let stale = r.observed_at.checked_sub(SignedDuration::from_hours(24)).unwrap_or(r.observed_at);
            self.open.retain(|_, o| o.order.started() > stale && !o.order.finished());
            if let Ok(order) = Order::new(&out, &target, r.observed_at) {
                self.open
                    .insert(reference, Open { order: order.with_transaction(reference), unresolved: false, attempt: 1, first_issue: None, accepted: false });
            }
            return;
        }
        if let Some(open) = self.open.get_mut(&reference) {
            open.attempt = r.attempt;
            open.first_issue = r.first_issue_at.or(open.first_issue);
            open.accepted |= matches!(r.stage, Stage::Accepted | Stage::Preliminary);
        }
        match r.stage {
            Stage::Accepted => {
                self.status.accepted += 1;
                if let Some(s) = r.issue_seconds() {
                    if self.leading {
                        self.metrics.issue.observe(s);
                    }
                    self.status.last_issue_seconds = Some(s);
                }
            }
            Stage::ReportedSuccess => self.status.confirmed += 1,
            Stage::ReportedFailure => self.status.refused += 1,
            Stage::Withheld => self.status.withheld += 1,
            Stage::Unresolved => {
                self.status.unresolved += 1;
                if self.leading {
                    self.metrics.unresolved.inc();
                }
            }
            Stage::Submission | Stage::Preliminary => {}
        }
        if r.release && matches!(r.stage, Stage::ReportedFailure | Stage::Unresolved) && self.leading {
            self.metrics.release_failed.inc();
        }
        if r.terminal() {
            if r.stage != Stage::Unresolved {
                self.open.remove(&reference);
            } else if let Some(open) = self.open.get_mut(&reference) {
                open.unresolved = true;
            }
            if let Some(first) = r.first_issue_at.filter(|_| self.leading) {
                self.metrics.answer.observe(r.observed_at.duration_since(first).as_secs_f64().max(0.0));
            }
        }
    }

    /// Turn an MSB answer into a receipt, if it settles or advances an open order. The order
    /// itself changes only when the receipt is recorded and observed.
    pub(crate) fn answer(&self, a: &Answer, now: Timestamp) -> std::result::Result<Receipt, String> {
        let open = self.open.values().find(|o| o.order.references(a.reference)).ok_or("answer for no open order")?;
        let (stage, detail) = match a.reply {
            Reply::Preliminary => (Stage::Preliminary, None),
            Reply::Succeeded => (Stage::ReportedSuccess, None),
            Reply::Unconfirmed if open.unresolved => return Err("the order is already unresolved".into()),
            Reply::Unconfirmed => (Stage::Unresolved, Some("the MSB lost the control box: the order may still apply".into())),
            Reply::Failed(reason) => (Stage::ReportedFailure, Some(format!("{reason:?}"))),
        };
        match open.order.clone().receive(a.reference, &a.location, a.reply, now) {
            Ok(_) | Err(ReceiveError::ReleaseRefused(_)) => {}
            Err(e) => return Err(e.to_string()),
        }
        Ok(Receipt { callback_transaction: Some(a.transaction.clone()), detail, ..open.order.receipt(stage, open.attempt, open.first_issue, now) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fms_core::command::Command;
    use fms_core::model::{ControlMode, SrId};
    use fms_core::units::Kw;

    /// A recorded limit for `ems-1`, decided at `at`, and the target it goes to.
    fn limit(msg: u64, at: Timestamp) -> Result<(Output, Connection)> {
        let log = fms_core::evidence::Log::from_jsonl(include_str!("../fixtures/partial-delivery.jsonl"))?;
        let mut command: Command =
            log.records().iter().find_map(|r| if let Output::Command(c) = &r.event { Some(c.clone()) } else { None }).ok_or("no command")?;
        command.msg = serde_json::from_value(msg.into())?;
        command.decided_at = at;
        command.valid_until = at.checked_add(SignedDuration::from_hours(1))?;
        let target = Connection {
            id: command.connection.clone(),
            resource: Some(SrId::new("C1137355923").map_err(|e| e.to_string())?),
            node: "N1".into(),
            mode: ControlMode::Ems,
            area: "A".into(),
            postcode: "34117".into(),
            devices: Vec::new(),
            relay_only: false,
            failsafe: None,
            failsafe_for: SignedDuration::from_hours(2),
            fuse: Kw(44.0),
        };
        Ok((Output::Command(command), target))
    }

    /// Decide and record one limit; its first transaction.
    fn order(o: &mut Outbox, msg: u64, at: Timestamp) -> Result<Receipt> {
        let (out, target) = limit(msg, at)?;
        o.decided(out, &target);
        let submission = o.submission(at).ok_or("nothing decided")??;
        o.observe(&submission);
        Ok(submission)
    }

    /// The MSB answers the order `sent`.
    fn hear(o: &Outbox, sent: &Receipt, reply: Reply, now: Timestamp) -> Result<Receipt> {
        let reference = Uuid::parse_str(&sent.order_reference)?;
        let location = o.open.get(&reference).ok_or("no such order")?.order.location().clone();
        Ok(o.answer(&Answer { reference, transaction: Uuid::new_v4().to_string(), location, reply }, now)?)
    }

    fn at(s: i64) -> Result<Timestamp> {
        Ok("2026-12-29T17:00:00Z".parse::<Timestamp>()?.checked_add(SignedDuration::from_secs(s))?)
    }

    #[test]
    fn a_lost_control_box_leaves_the_order_open_for_a_late_answer() -> Result<()> {
        let mut o = Outbox::default();
        let sent = order(&mut o, 1, at(0)?)?;
        let lost = hear(&o, &sent, Reply::Unconfirmed, at(20)?)?;
        assert_eq!(lost.stage, Stage::Unresolved);
        o.observe(&lost);
        assert!(hear(&o, &sent, Reply::Unconfirmed, at(30)?).is_err(), "said once");
        let late = hear(&o, &sent, Reply::Succeeded, at(90)?)?;
        assert_eq!(late.stage, Stage::ReportedSuccess);
        o.observe(&late);
        assert_eq!((o.status.unresolved, o.status.confirmed), (1, 1));
        assert!(hear(&o, &sent, Reply::Succeeded, at(91)?).is_err(), "settled");
        Ok(())
    }

    #[test]
    fn a_new_leader_repeats_only_the_newest_order_nobody_knows_to_have_arrived() -> Result<()> {
        let mut o = Outbox::default();
        let (first, second) = (order(&mut o, 1, at(0)?)?, order(&mut o, 2, at(60)?)?);
        let (again, closed) = o.unsettled(at(70)?);
        assert_eq!(again, std::slice::from_ref(&second.order_reference));
        assert_eq!(closed.iter().map(|r| (&r.order_reference, r.stage)).collect::<Vec<_>>(), [(&first.order_reference, Stage::Unresolved)]);
        closed.iter().for_each(|r| o.observe(r));
        let kept = hear(&o, &second, Reply::Preliminary, at(75)?)?;
        o.observe(&kept);
        assert_eq!(o.unsettled(at(80)?), (Vec::new(), Vec::new()), "the MSB has it");
        Ok(())
    }

    #[test]
    fn the_engines_repeats_are_no_orders() -> Result<()> {
        let mut o = Outbox::default();
        let (out, target) = limit(1, at(0)?)?;
        let Output::Command(mut c) = out else { return Err("a command".into()) };
        c.attempt = 2;
        o.decided(Output::Command(c), &target);
        assert!(o.submission(at(1)?).is_none());
        Ok(())
    }
}
