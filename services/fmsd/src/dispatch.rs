//! `fmsd monitor --msb FILE`: hand each limit and release to a commissioned MSB.
//!
//! The engine decides; this module only carries the decision. Every observation becomes a
//! [`Receipt`] that the monitor applies as a capture row ([`Event::Dispatch`](fms_adapters::feeder_export::Event::Dispatch)), so the evidence
//! log and an offline replay agree. Answers arrive on a separate listener that requires a client
//! certificate from the configured issuers; they settle an order only when they name its first
//! transaction and its resource.

use fms_adapters::msb::client::{Answer, Callbacks, MsbConfig, Sender, callback_router, callback_tls};
use fms_adapters::msb::{Order, ReceiveError, Reply};
use fms_core::prelude::{Connection, Output};
use fms_core::receipt::{Receipt, Stage};
use hyper_util::{rt::TokioIo, server::conn::auto, service::TowerToHyperService};
use jiff::{SignedDuration, Timestamp};
use prometheus_client::metrics::{counter::Counter, histogram::Histogram};
use prometheus_client::registry::Registry;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::mpsc;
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
}

pub(crate) struct Dispatch {
    sender: Arc<Sender>,
    open: HashMap<Uuid, Open>,
    receipts: mpsc::UnboundedSender<Receipt>,
    metrics: Metrics,
    pub(crate) status: Status,
}

/// The receiving ends the monitor loop selects on.
pub(crate) struct Inbound {
    pub(crate) receipts: mpsc::UnboundedReceiver<Receipt>,
    pub(crate) answers: mpsc::Receiver<Answer>,
}

impl Dispatch {
    /// Load the configuration, build the sender and start the callback listener.
    pub(crate) async fn start(config: &MsbConfig, metrics: Metrics) -> Result<(Self, Inbound)> {
        let sender = Sender::new(config)?;
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(callback_tls(&config.callback)?));
        let listener = TcpListener::bind(config.callback.listen).await?;
        let (answer_tx, answers) = mpsc::channel(64);
        let routes = callback_router(Callbacks(answer_tx), &config.callback)?;
        eprintln!("MSB callbacks at https://{} for {} (client certificate and content signature required)", listener.local_addr()?, config.callback.origin);
        tokio::spawn(async move {
            loop {
                let Ok((stream, peer)) = listener.accept().await else { continue };
                let (acceptor, routes) = (acceptor.clone(), routes.clone());
                tokio::spawn(async move {
                    let Ok(Ok(tls)) = tokio::time::timeout(Duration::from_secs(10), acceptor.accept(stream)).await else {
                        eprintln!("MSB callback from {peer}: handshake refused");
                        return;
                    };
                    let builder = auto::Builder::new(hyper_util::rt::TokioExecutor::new());
                    let serve = builder.serve_connection(TokioIo::new(tls), TowerToHyperService::new(routes));
                    if !matches!(tokio::time::timeout(Duration::from_secs(30), serve).await, Ok(Ok(()))) {
                        eprintln!("MSB callback from {peer}: connection closed early or timed out");
                    }
                });
            }
        });
        let (receipts, receipts_rx) = mpsc::unbounded_channel();
        let status = Status { destination: config.destination.clone(), ..Status::default() };
        Ok((Self { sender: Arc::new(sender), open: HashMap::new(), receipts, metrics, status }, Inbound { receipts: receipts_rx, answers }))
    }

    /// Hand one engine output to the MSB, if it is an order for a target the sender can address.
    /// Returns why not, for the desk, when it is an order that cannot go.
    pub(crate) fn order(&mut self, out: &Output, target: Option<&Connection>, now: Timestamp) -> Option<String> {
        if !matches!(out, Output::Command(_) | Output::Release(_)) {
            return None;
        }
        // Orders older than a day will get no answer that matters any more.
        let stale = now.checked_sub(SignedDuration::from_hours(24)).unwrap_or(now);
        self.open.retain(|_, o| o.order.started() > stale && !o.order.finished());
        let target = target?;
        let order = match Order::new(out, target, now) {
            Ok(order) => order,
            Err(why) => return Some(format!("not sent to the MSB: {why}")),
        };
        let (sender, receipts, copy) = (Arc::clone(&self.sender), self.receipts.clone(), order.clone());
        self.open.insert(order.transaction(), Open { order, attempt: 1, first_issue: None });
        self.status.sent += 1;
        tokio::spawn(async move {
            sender.send(&copy, &Timestamp::now, &mut |r| drop(receipts.send(r))).await;
        });
        None
    }

    /// Note a receipt before it is applied: counts, metrics and the open order's state.
    pub(crate) fn observe(&mut self, r: &Receipt) {
        let Ok(reference) = Uuid::parse_str(&r.order_reference) else { return };
        if let Some(open) = self.open.get_mut(&reference) {
            open.attempt = r.attempt;
            open.first_issue = r.first_issue_at.or(open.first_issue);
        }
        match r.stage {
            Stage::Accepted => {
                self.status.accepted += 1;
                if let Some(s) = r.issue_seconds() {
                    self.metrics.issue.observe(s);
                    self.status.last_issue_seconds = Some(s);
                }
            }
            Stage::ReportedSuccess => self.status.confirmed += 1,
            Stage::ReportedFailure => self.status.refused += 1,
            Stage::Withheld => {
                self.status.withheld += 1;
                self.open.remove(&reference);
            }
            Stage::Unresolved => {
                self.status.unresolved += 1;
                self.metrics.unresolved.inc();
                self.open.remove(&reference);
            }
            Stage::Submission | Stage::Preliminary => {}
        }
        if r.terminal()
            && let Some(first) = r.first_issue_at
        {
            self.metrics.answer.observe(r.observed_at.duration_since(first).as_secs_f64().max(0.0));
        }
    }

    /// Turn an MSB answer into a receipt, if it settles or advances an open order.
    pub(crate) fn answer(&mut self, a: Answer, now: Timestamp) -> std::result::Result<Receipt, String> {
        let open = self.open.get_mut(&a.reference).ok_or("answer for no open order")?;
        if open.order.finished() {
            return Err("duplicate answer".into());
        }
        let stage = match a.reply {
            Reply::Preliminary => Stage::Preliminary,
            Reply::Succeeded => Stage::ReportedSuccess,
            Reply::Failed(_) => Stage::ReportedFailure,
        };
        let detail = match a.reply {
            Reply::Failed(reason) => Some(format!("{reason:?}")),
            _ => None,
        };
        match open.order.receive(a.reference, &a.location, a.reply, now) {
            Ok(_) | Err(ReceiveError::ReleaseRefused(_)) => {}
            Err(e) => return Err(e.to_string()),
        }
        let receipt = Receipt { callback_transaction: Some(a.transaction), detail, ..open.order.receipt(stage, open.attempt, open.first_issue, now) };
        if receipt.terminal() {
            self.open.remove(&a.reference);
        }
        Ok(receipt)
    }
}
