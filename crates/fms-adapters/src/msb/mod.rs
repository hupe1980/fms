//! Translation at the Control Measures v1 boundary for one aggregate EMS resource.

#[cfg(feature = "control-measures")]
pub mod client;

use energy_api::models::electricity::{CommandControl, CommandRegular, LocationId, MaximumPowerValue, ReasonNegative, SrId};
use fms_core::prelude::{Connection, ConnectionId, ControlMode, Input, MessageId, Output};
use fms_core::receipt::{Receipt, Stage};
use jiff::{SignedDuration, Timestamp};
use uuid::Uuid;

/// The most attempts a sender makes for one order: more than fit into its five minutes.
pub const MAX_ATTEMPTS: u32 = 20;

/// One original order and the fields needed to match its asynchronous response.
#[derive(Clone)]
pub struct Order {
    transaction: Uuid,
    location: LocationId,
    resource: fms_core::model::SrId,
    connection: ConnectionId,
    msg: MessageId,
    command: Command,
    uri: String,
    decided_at: Option<Timestamp>,
    until: Option<Timestamp>,
    started: Timestamp,
    finished: bool,
}

/// What an [`Order`] asks of the MSB.
#[derive(Clone, Debug)]
pub enum Command {
    /// `konfiguration`: a power limit.
    Limit(CommandControl),
    /// `initialZustand`: back to the regular state.
    Release(CommandRegular),
}

/// The first limit submission failed its local timing check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueError {
    /// The submission clock precedes the engine decision.
    FutureDecision,
    /// The decision is older than the five-minute maximum.
    StaleDecision,
    /// The command's own validity window has already ended.
    Expired,
}

impl std::fmt::Display for IssueError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::FutureDecision => "The issue clock precedes the decision. Check the controller clock.",
            Self::StaleDecision => "The decision is over five minutes old. Please obtain a fresh determination.",
            Self::Expired => "The limit has expired. Please obtain a fresh determination.",
        })
    }
}
impl std::error::Error for IssueError {}

/// Business outcome reported by the MSB. HTTP acceptance alone supplies no outcome.
#[derive(Debug, Clone, Copy)]
pub enum Reply {
    /// Execution remains pending.
    Preliminary,
    /// The MSB reported successful execution.
    Succeeded,
    /// The MSB reported failure and its reason: the order is not in force.
    Failed(ReasonNegative),
    /// The MSB lost the control box: the order may have arrived, or may still arrive.
    Unconfirmed,
}

impl From<ReasonNegative> for Reply {
    fn from(reason: ReasonNegative) -> Self {
        match reason {
            ReasonNegative::CommunicationFailure => Self::Unconfirmed,
            ReasonNegative::Overload | ReasonNegative::Unable => Self::Failed(reason),
        }
    }
}

/// Why a callback could not be applied to the engine.
#[derive(Debug)]
pub enum ReceiveError {
    /// The callback identifies a different order or location.
    Unrelated,
    /// The callback is early or the order has expired.
    OutsideWindow,
    /// The peer reported a failed release. The engine has no corresponding acknowledgement input.
    ReleaseRefused(ReasonNegative),
}
impl std::fmt::Display for ReceiveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unrelated => f.write_str("callback does not match the order reference and location"),
            Self::OutsideWindow => f.write_str("callback outside command window"),
            Self::ReleaseRefused(reason) => write!(f, "MSB refused release: {reason:?}"),
        }
    }
}
impl std::error::Error for ReceiveError {}

/// The API's whole UTC seconds. A fraction is cut: a limit never lasts longer on the wire than
/// in the evidence.
fn wire_time(at: Timestamp) -> Result<String, String> {
    let text = Timestamp::from_second(at.as_second()).map_err(|e| e.to_string())?.to_string();
    if !text.starts_with("20") || text.len() != 20 {
        return Err("control window must lie in 2000–2099".into());
    }
    Ok(text)
}

impl Order {
    /// Prepare the first submission. Retry correlation requires the original transaction ID.
    pub fn new(event: &Output, target: &Connection, at: Timestamp) -> Result<Self, String> {
        if target.mode != ControlMode::Ems || target.relay_only {
            return Err("an aggregate EMS power limit requires a continuously controllable EMS resource".into());
        }
        let sr = target.resource.as_ref().ok_or("connection has no SR-ID")?;
        let location = LocationId::ControllableResource(SrId::new(sr.as_ref()).map_err(|e| e.to_string())?);
        let from = wire_time(at)?;
        let (command, connection, msg, until, assignment) = match event {
            Output::Command(c) => {
                let kw = c.limit.0;
                if !c.per_device.is_empty() || c.attempt != 1 {
                    return Err("expected an original aggregate EMS command".into());
                }
                if kw.is_sign_negative()
                    || !kw.is_finite()
                    || !(0.0..1_000_000.0).contains(&kw)
                    || !c.floor.0.is_finite()
                    || c.floor.0 < 0.0
                    || kw < c.floor.0
                    || c.limit.round_w() != c.limit
                {
                    return Err("limit must respect the floor and fit six kW digits and three decimal places".into());
                }
                if c.valid_until <= at {
                    return Err("command has expired".into());
                }
                let body = CommandControl {
                    maximum_power_value: MaximumPowerValue(format!("{kw:.3}")),
                    execution_time_from: from,
                    execution_time_until: Some(wire_time(c.valid_until)?),
                };
                (Command::Limit(body), &c.connection, c.msg, Some(c.valid_until), c.assignment.as_deref())
            }
            Output::Release(r) => (Command::Release(CommandRegular { execution_time_from: from }), &r.connection, r.msg, None, r.assignment.as_deref()),
            _ => return Err("expected a dispatch command or release".into()),
        };
        if connection != &target.id {
            return Err("dispatch connection differs from the assigned resource".into());
        }
        if assignment.is_some_and(|a| a.mode != target.mode || a.resource.as_ref() != Some(sr)) {
            return Err("dispatch registration differs from the recorded control assignment".into());
        }
        let (op, field, data) = match &command {
            Command::Limit(body) => ("konfiguration", "commandControl", serde_json::to_string(body)),
            Command::Release(body) => ("initialZustand", "commandRegular", serde_json::to_string(body)),
        };
        let query = form_urlencoded::Serializer::new(String::new())
            .append_pair("locationId", &location.to_string())
            .append_pair(field, &data.map_err(|e| e.to_string())?)
            .finish();
        Ok(Self {
            transaction: Uuid::new_v4(),
            location,
            connection: connection.clone(),
            msg,
            command,
            uri: format!("/[Post]/steuerbefehl/{op}/?{query}"),
            decided_at: match event {
                Output::Command(c) => Some(c.decided_at),
                _ => None,
            },
            until,
            resource: sr.clone(),
            started: at,
            finished: false,
        })
    }

    /// The same order under a transaction already recorded for it, so another node can take over.
    #[must_use]
    pub fn with_transaction(self, transaction: Uuid) -> Self {
        Self { transaction, ..self }
    }

    /// The control target.
    pub fn connection(&self) -> &ConnectionId {
        &self.connection
    }

    /// The last instant an attempt may leave: five minutes after the grid decision (BK6-22-300
    /// Anlage 1 Ziff. 4.2) and before the limit ends. For a release, five minutes after it was prepared.
    pub fn deadline(&self) -> Timestamp {
        let from = self.decided_at.unwrap_or(self.started);
        let five = from.checked_add(SignedDuration::from_mins(5)).unwrap_or(from);
        self.until.map_or(five, |end| five.min(end))
    }

    /// The controllable resource addressed.
    pub fn location(&self) -> &LocationId {
        &self.location
    }

    /// Whether a final answer has been applied.
    pub fn finished(&self) -> bool {
        self.finished
    }

    /// When the order was prepared.
    pub fn started(&self) -> Timestamp {
        self.started
    }

    /// Whether this order closes a restriction.
    pub fn release(&self) -> bool {
        self.until.is_none()
    }

    /// A receipt for this order: one observed `stage` of `attempt` at `observed_at`.
    pub fn receipt(&self, stage: Stage, attempt: u32, first_issue_at: Option<Timestamp>, observed_at: Timestamp) -> Receipt {
        Receipt {
            connection: self.connection.clone(),
            resource: self.resource.clone(),
            msg: self.msg,
            release: self.release(),
            order_reference: self.transaction.to_string(),
            attempt,
            stage,
            decided_at: self.decided_at,
            first_issue_at,
            observed_at,
            callback_transaction: None,
            detail: None,
        }
    }

    /// Obtain the encoded target immediately before first submission, using the actual issue clock.
    /// FNN 2g covers result availability to first issue. The local policy guards every first limit.
    pub fn uri_at(&self, issue_at: Timestamp) -> Result<&str, IssueError> {
        if let Some(decided_at) = self.decided_at {
            if issue_at < decided_at {
                return Err(IssueError::FutureDecision);
            }
            if self.until.is_some_and(|until| issue_at >= until) {
                return Err(IssueError::Expired);
            }
            if issue_at.duration_since(decided_at) > SignedDuration::from_mins(5) {
                return Err(IssueError::StaleDecision);
            }
        }
        Ok(&self.uri)
    }

    /// The command, as [`Self::uri_at`] encodes it.
    pub fn command(&self) -> &Command {
        &self.command
    }

    /// Value of the transactionId request header.
    pub fn transaction(&self) -> Uuid {
        self.transaction
    }

    /// The `transactionId` of attempt `n` (from 1). The first attempt carries [`Self::transaction`];
    /// a retry needs a new one (with the first as `initialTransactionId`), derived here so an
    /// answer that references any attempt correlates without keeping a list.
    #[must_use]
    pub fn attempt_transaction(&self, n: u32) -> Uuid {
        if n <= 1 { self.transaction } else { Uuid::new_v5(&self.transaction, &n.to_be_bytes()) }
    }

    /// Whether `reference` names this order's first transaction or one of its retries.
    #[must_use]
    pub fn references(&self, reference: Uuid) -> bool {
        (1..=MAX_ATTEMPTS).any(|n| self.attempt_transaction(n) == reference)
    }

    /// Apply a correlated response. Preliminary, duplicate and successful release responses need no engine input.
    /// Neither does [`Reply::Unconfirmed`]: the order stays open for a later answer.
    /// A failed release requires operator attention and is returned as an error.
    pub fn receive(&mut self, reference: Uuid, location: &LocationId, reply: Reply, at: Timestamp) -> Result<Option<Input>, ReceiveError> {
        if !self.references(reference) || location != &self.location {
            return Err(ReceiveError::Unrelated);
        }
        if self.finished {
            return Ok(None);
        }
        if at < self.started || self.until.is_some_and(|end| at >= end) {
            return Err(ReceiveError::OutsideWindow);
        }
        let input = match reply {
            Reply::Preliminary | Reply::Unconfirmed => return Ok(None),
            Reply::Succeeded => self.until.map(|_| Input::Ack { connection: self.connection.clone(), msg: self.msg }),
            Reply::Failed(reason) => {
                let why = format!("MSB refusal: {reason:?}");
                if self.until.is_none() {
                    self.finished = true;
                    return Err(ReceiveError::ReleaseRefused(reason));
                }
                Some(Input::Refused { connection: self.connection.clone(), msg: self.msg, why })
            }
        };
        self.finished = true;
        Ok(input)
    }
}
