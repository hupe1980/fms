//! `fmsd monitor --msb FILE`: hand each limit and release to a commissioned MSB.
//!
//! The engine decides; this module only carries the decision. Every observation becomes a
//! [`Receipt`] that the monitor applies as a capture row ([`Event::Dispatch`](fms_adapters::feeder_export::Event::Dispatch)), so the evidence
//! log and an offline replay agree. Answers arrive on a separate listener that requires a client
//! certificate from the configured issuers; they settle an order only when they name its first
//! transaction and its resource.

use fms_adapters::msb::client::{Answer, Callbacks, MsbConfig, Received, Sender, callback_router, callback_tls};
use fms_adapters::msb::{Order, ReceiveError, Reply};
use fms_core::prelude::{Connection, Output};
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
use tokio::task::JoinSet;
use uuid::Uuid;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// What `--msb` adds to the ops registry.
#[derive(Clone)]
pub(crate) struct Metrics {
    issue: Histogram,
    answer: Histogram,
    unresolved: Counter,
}

impl Default for Metrics {
    fn default() -> Self {
        // Seconds, around the five-minute bound of Ziff. 4.2.
        let buckets = [1.0, 5.0, 15.0, 30.0, 60.0, 120.0, 240.0, 300.0, 600.0];
        Self { issue: Histogram::new(buckets), answer: Histogram::new(buckets), unresolved: Counter::default() }
    }
}

impl Metrics {
    pub(crate) fn register(&self, r: &mut Registry) {
        r.register("dispatch_issue_seconds", "Grid decision to first issue of a limit (Ziff. 4.2: at most 300)", self.issue.clone());
        r.register("dispatch_answer_seconds", "First issue to the MSB's settled answer", self.answer.clone());
        r.register("dispatch_unresolved", "Orders no attempt of which was accepted", self.unresolved.clone());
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
    attempt: u32,
    first_issue: Option<Timestamp>,
    accepted: bool,
}

/// The outbox. Every node of a group derives it from the journal: an order is decided, its
/// `Submission` receipt fixes the transaction before anything leaves, and later receipts settle
/// it. Only the node that leads sends.
pub(crate) struct Dispatch {
    config: MsbConfig,
    sender: Arc<Sender>,
    /// Decided, in order, and without a recorded transaction.
    decided: VecDeque<(Output, Connection)>,
    open: HashMap<Uuid, Open>,
    receipts: mpsc::UnboundedSender<Receipt>,
    tasks: JoinSet<()>,
    leading: bool,
    metrics: Metrics,
    pub(crate) status: Status,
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
        Ok(Self { config, sender, decided: VecDeque::new(), open: HashMap::new(), receipts, tasks: JoinSet::new(), leading: false, metrics, status })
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
        self.leading = true;
        Ok(Inbound { receipts: receipts_rx, answers })
    }

    /// Stop at once: another node may lead now. Whatever was under way, that node takes over.
    pub(crate) fn step_down(&mut self) {
        self.tasks = JoinSet::new();
        self.leading = false;
    }

    /// The engine decided an order for `target`.
    pub(crate) fn decided(&mut self, out: Output, target: &Connection) {
        self.decided.push_back((out, target.clone()));
    }

    /// The receipt that fixes the next decided order's transaction, to be recorded before
    /// [`Self::launch`]; or why that order cannot go.
    pub(crate) fn submission(&mut self, now: Timestamp) -> Option<std::result::Result<Receipt, String>> {
        let (out, target) = self.decided.front()?;
        let order = Order::new(out, target, now).map_err(|why| format!("not sent to the MSB: {why}"));
        if order.is_err() {
            self.decided.pop_front();
        }
        Some(order.map(|o| o.receipt(Stage::Submission, 1, None, now)))
    }

    /// Send the open order `reference`, beginning with `first_attempt`.
    pub(crate) fn launch(&mut self, reference: &str, first_attempt: u32) {
        let Some(open) = Uuid::parse_str(reference).ok().and_then(|r| self.open.get(&r)) else { return };
        let (sender, receipts, order) = (Arc::clone(&self.sender), self.receipts.clone(), open.order.clone());
        self.status.sent += 1;
        self.tasks.spawn(async move {
            sender.send(&order, first_attempt, &Timestamp::now, &mut |r| drop(receipts.send(r))).await;
        });
    }

    /// The orders another node recorded and nobody knows to have arrived, oldest first: the
    /// newest of each target to repeat, and a closing receipt for every one it replaces.
    pub(crate) fn unsettled(&self, now: Timestamp) -> (Vec<String>, Vec<Receipt>) {
        let mut orders: Vec<&Open> = self.open.values().filter(|o| !o.order.finished()).collect();
        orders.sort_by_key(|o| (o.order.started(), o.order.receipt(Stage::Submission, 1, None, now).msg));
        let (mut again, mut closed) = (Vec::new(), Vec::new());
        for (i, o) in orders.iter().enumerate().filter(|(_, o)| !o.accepted) {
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
            // Orders older than a day will get no answer that matters any more.
            let stale = r.observed_at.checked_sub(SignedDuration::from_hours(24)).unwrap_or(r.observed_at);
            self.open.retain(|_, o| o.order.started() > stale && !o.order.finished());
            if let Ok(order) = Order::new(&out, &target, r.observed_at) {
                self.open.insert(reference, Open { order: order.with_transaction(reference), attempt: 1, first_issue: None, accepted: false });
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
        if r.terminal() {
            self.open.remove(&reference);
            if let Some(first) = r.first_issue_at.filter(|_| self.leading) {
                self.metrics.answer.observe(r.observed_at.duration_since(first).as_secs_f64().max(0.0));
            }
        }
    }

    /// Turn an MSB answer into a receipt, if it settles or advances an open order. The order
    /// itself changes only when the receipt is recorded and observed.
    pub(crate) fn answer(&self, a: &Answer, now: Timestamp) -> std::result::Result<Receipt, String> {
        let open = self.open.get(&a.reference).ok_or("answer for no open order")?;
        let (stage, detail) = match a.reply {
            Reply::Preliminary => (Stage::Preliminary, None),
            Reply::Succeeded => (Stage::ReportedSuccess, None),
            Reply::Failed(reason) => (Stage::ReportedFailure, Some(format!("{reason:?}"))),
        };
        match open.order.clone().receive(a.reference, &a.location, a.reply, now) {
            Ok(_) | Err(ReceiveError::ReleaseRefused(_)) => {}
            Err(e) => return Err(e.to_string()),
        }
        Ok(Receipt { callback_transaction: Some(a.transaction.clone()), detail, ..open.order.receipt(stage, open.attempt, open.first_issue, now) })
    }
}
