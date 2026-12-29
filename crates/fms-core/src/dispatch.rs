//! What is actually in effect at each steuerbare Ressource.
//!
//! ```text
//! Idle ──send──▶ Commanded ──ack──▶ Confirmed ──release/expiry──▶ Idle
//!                   │ timeout×n
//!                   ▼                               any ──channel lost──▶ Failsafe ──restored──▶ Idle
//!                Unknown ──next command──▶ Commanded
//! ```
//!
//! Silence is not failure: a held-back order can still arrive (arXiv 2608.03751), so a limit
//! nobody confirmed is neither in force nor gone. Planning asks two questions and takes the side
//! that is safe for the grid in each:
//!
//! - [`Tracker::may_hold`]: which limit may be in force? Its load comes back when it ends, so an
//!   unanswered limit counts until its end time, and so does one whose release nobody confirmed.
//! - [`Tracker::answers`]: may the resource's reduction be relied on? Not after silence or a
//!   refusal, until it acknowledges an order again.

use crate::command::{Command, MessageId};
use crate::model::ConnectionId;
use crate::units::Kw;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The believed state of one resource.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    /// No reduction in effect.
    Idle,
    /// Sent, not yet acknowledged.
    Commanded,
    /// Acknowledged by the Steuerbox.
    Confirmed,
    /// Channel lost; the Steuerbox holds its failsafe value.
    Failsafe,
    /// Not acknowledged after every attempt.
    Unknown,
}

/// A state change, recorded as evidence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Transition {
    /// The resource.
    pub connection: ConnectionId,
    /// Before.
    pub from: State,
    /// After.
    pub to: State,
    /// The message concerned, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub msg: Option<MessageId>,
    /// What caused it.
    pub why: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Resource {
    state: State,
    current: Option<Command>,
    /// The order `current` replaced and whether it was acknowledged. It applies again if the new
    /// one is refused or never leaves.
    replaced: Option<(Command, bool)>,
    deadline: Option<Timestamp>,
    failsafe: Option<Kw>,
    failsafe_for: jiff::SignedDuration,
    /// When the failsafe began; `None` once it has lapsed and the device is unbound.
    failsafe_since: Option<Timestamp>,
    /// A released limit whose release is not confirmed yet.
    released: Option<Released>,
    /// The last order went unanswered or was refused; an acknowledgement clears it.
    unreliable: bool,
    /// When the first order without an answer went out; newer orders do not restart the wait.
    unanswered: Option<Timestamp>,
    /// After a refusal: no new order before this instant.
    not_before: Option<Timestamp>,
}

/// A limit that stays possible until its release is confirmed or it ends by itself.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Released {
    limit: Kw,
    until: Timestamp,
    release: MessageId,
}

/// Parameters of delivery.
#[derive(Debug, Clone, Copy)]
pub struct Delivery {
    /// Time to wait for an acknowledgement.
    pub ack_timeout: jiff::SignedDuration,
    /// Attempts before `Unknown`.
    pub max_attempts: u32,
}

/// The least time between a refused order's decision and the next order to that resource. An order
/// withheld as five minutes old (BK6-22-300 Anlage 1 Ziff. 4.2) is thus replaced at once.
pub const RETRY_AFTER: jiff::SignedDuration = jiff::SignedDuration::from_mins(5);

/// The per-resource state machines.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Tracker {
    res: BTreeMap<ConnectionId, Resource>,
}

/// What a tick produced.
#[derive(Debug, Default)]
pub struct TickOutcome {
    /// Commands to send again.
    pub resend: Vec<Command>,
    /// State changes.
    pub transitions: Vec<Transition>,
}

impl Tracker {
    /// Whether both follow the same resources, each with the same failsafe.
    pub(crate) fn follows_same(&self, other: &Tracker) -> bool {
        self.res.len() == other.res.len()
            && self.res.iter().zip(&other.res).all(|((a, x), (b, y))| (a, x.failsafe, x.failsafe_for) == (b, y.failsafe, y.failsafe_for))
    }

    /// Register a connection and its failsafe value.
    pub fn register(&mut self, c: ConnectionId, failsafe: Option<Kw>, failsafe_for: jiff::SignedDuration) {
        self.res.entry(c).or_insert(Resource {
            state: State::Idle,
            current: None,
            replaced: None,
            deadline: None,
            failsafe,
            failsafe_for,
            failsafe_since: None,
            released: None,
            unreliable: false,
            unanswered: None,
            not_before: None,
        });
    }

    /// The state of a resource.
    #[must_use]
    pub fn state(&self, c: &ConnectionId) -> State {
        self.res.get(c).map_or(State::Idle, |r| r.state)
    }

    /// The command in effect (or in flight), if any.
    #[must_use]
    pub fn current(&self, c: &ConnectionId) -> Option<&Command> {
        self.res.get(c).and_then(|r| r.current.as_ref())
    }

    /// The limit that may be in force: ordered and not refused, whether or not it was confirmed,
    /// or released without a confirmation yet.
    #[must_use]
    pub fn may_hold(&self, c: &ConnectionId) -> Option<Kw> {
        let r = self.res.get(c)?;
        match r.state {
            State::Commanded | State::Confirmed | State::Unknown => r.current.as_ref().map(|c| c.limit),
            // After its duration the EMS is no longer bound by the failsafe value.
            State::Failsafe => r.failsafe.filter(|_| r.failsafe_since.is_some()),
            State::Idle => r.released.as_ref().map(|l| l.limit),
        }
    }

    /// Whether planning may count on the resource to follow an order.
    #[must_use]
    pub fn answers(&self, c: &ConnectionId) -> bool {
        self.res.get(c).is_none_or(|r| !r.unreliable)
    }

    /// Whether a refusal still holds back the next order.
    #[must_use]
    pub fn held_back(&self, c: &ConnectionId, now: Timestamp) -> bool {
        self.res.get(c).and_then(|r| r.not_before).is_some_and(|t| now < t)
    }

    /// Record that a command is being sent.
    pub fn send(&mut self, cmd: &Command, now: Timestamp, d: Delivery) -> Option<Transition> {
        let r = self.res.get_mut(&cmd.connection)?;
        r.replaced = r.current.replace(cmd.clone()).map(|old| (old, r.state == State::Confirmed));
        r.released = None;
        r.unanswered.get_or_insert(now);
        r.deadline = Some(now.saturating_add(d.ack_timeout).unwrap_or(now));
        if r.state == State::Failsafe {
            // The channel is down: the Steuerbox rejects whatever arrives during the fault (FNN 2a).
            // The command is recorded as held, not silently dropped.
            return Some(Transition {
                connection: cmd.connection.clone(),
                from: State::Failsafe,
                to: State::Failsafe,
                msg: Some(cmd.msg),
                why: "command held: the channel is down, the Steuerbox keeps its failsafe".into(),
            });
        }
        let from = r.state;
        r.state = State::Commanded;
        (from != State::Commanded).then(|| Transition {
            connection: cmd.connection.clone(),
            from,
            to: State::Commanded,
            msg: Some(cmd.msg),
            why: "sent".into(),
        })
    }

    /// Record that a reduction ended (released by the engine).
    pub fn release(&mut self, c: &ConnectionId, msg: MessageId) -> Option<Transition> {
        let r = self.res.get_mut(c)?;
        let ended = r.current.take();
        r.replaced = None;
        r.deadline = None;
        r.unanswered = None;
        if r.state == State::Failsafe {
            return None;
        }
        r.released = ended.map(|l| Released { limit: l.limit, until: l.valid_until, release: msg });
        let from = std::mem::replace(&mut r.state, State::Idle);
        (from != State::Idle).then(|| Transition { connection: c.clone(), from, to: State::Idle, msg: Some(msg), why: "released".into() })
    }

    /// The order was refused or never left: it is not in force, and the limit it was to replace
    /// still is, until its own end. The next order waits until [`RETRY_AFTER`] the decision, so a
    /// resource that refuses is not asked again on every cycle.
    pub fn refuse(&mut self, c: &ConnectionId, msg: MessageId, now: Timestamp) -> Option<Transition> {
        let r = self.res.get_mut(c)?;
        r.not_before = r.current.take().and_then(|cur| cur.decided_at.checked_add(RETRY_AFTER).ok());
        let still = r.replaced.take().filter(|(old, _)| old.valid_until > now);
        r.deadline = None;
        r.unreliable = true;
        r.unanswered = None;
        let (to, msg, why) = match still {
            Some((old, confirmed)) => {
                let msg = old.msg;
                r.current = Some(old);
                (if confirmed { State::Confirmed } else { State::Unknown }, msg, "refused; the earlier limit still applies")
            }
            None => (State::Idle, msg, "refused"),
        };
        if r.state == State::Failsafe {
            return None;
        }
        let from = std::mem::replace(&mut r.state, to);
        (from != to).then(|| Transition { connection: c.clone(), from, to, msg: Some(msg), why: why.into() })
    }

    /// An acknowledgement arrived. `Err` names why it was ignored.
    ///
    /// # Errors
    /// When the message is unknown or superseded — it is never applied.
    pub fn ack(&mut self, c: &ConnectionId, msg: MessageId) -> Result<Option<Transition>, String> {
        let r = self.res.get_mut(c).ok_or_else(|| "unknown resource".to_owned())?;
        if r.released.as_ref().is_some_and(|l| l.release == msg) {
            r.released = None;
            r.unreliable = false;
            r.unanswered = None;
            return Ok(None);
        }
        match &r.current {
            Some(cur) if cur.msg == msg => {}
            Some(_) => return Err("superseded message".into()),
            None => return Err("no command in flight".into()),
        }
        r.replaced = None;
        r.deadline = None;
        r.unreliable = false;
        r.unanswered = None;
        r.not_before = None;
        if r.state == State::Confirmed || r.state == State::Failsafe {
            return Ok(None);
        }
        let from = std::mem::replace(&mut r.state, State::Confirmed);
        Ok(Some(Transition { connection: c.clone(), from, to: State::Confirmed, msg: Some(msg), why: "acknowledged".into() }))
    }

    /// The channel to the Steuerbox is lost: it falls back to its failsafe value.
    pub fn channel_lost(&mut self, c: &ConnectionId, now: Timestamp) -> Option<Transition> {
        let r = self.res.get_mut(c)?;
        if r.state != State::Failsafe {
            r.failsafe_since = Some(now);
        }
        let from = std::mem::replace(&mut r.state, State::Failsafe);
        (from != State::Failsafe).then(|| Transition { connection: c.clone(), from, to: State::Failsafe, msg: None, why: "channel lost".into() })
    }

    /// The channel is back: the failsafe ends; whatever is still needed is commanded afresh.
    pub fn channel_restored(&mut self, c: &ConnectionId) -> Option<Transition> {
        let r = self.res.get_mut(c)?;
        if r.state != State::Failsafe {
            return None;
        }
        r.state = State::Idle;
        r.current = None;
        r.replaced = None;
        r.released = None;
        r.unreliable = false;
        r.unanswered = None;
        r.not_before = None;
        r.deadline = None;
        r.failsafe_since = None;
        Some(Transition { connection: c.clone(), from: State::Failsafe, to: State::Idle, msg: None, why: "channel restored".into() })
    }

    /// Advance time: retries, timeouts, expiry.
    pub fn tick(&mut self, now: Timestamp, d: Delivery) -> TickOutcome {
        let mut out = TickOutcome::default();
        for (id, r) in &mut self.res {
            if r.released.as_ref().is_some_and(|l| l.until <= now) {
                r.released = None;
            }
            if r.state == State::Failsafe
                && let Some(since) = r.failsafe_since
                && since.saturating_add(r.failsafe_for).unwrap_or(since) <= now
            {
                r.failsafe_since = None;
                out.transitions.push(Transition {
                    connection: id.clone(),
                    from: State::Failsafe,
                    to: State::Failsafe,
                    msg: None,
                    why: "failsafe duration over; the EMS is unbound".into(),
                });
            }
            // Orders that replace one another within the wait would otherwise hide the silence.
            let patience = d.ack_timeout * i32::try_from(d.max_attempts * (d.max_attempts + 1) / 2).unwrap_or(1);
            if r.state == State::Commanded && r.unanswered.is_some_and(|since| now.duration_since(since) >= patience) {
                r.unreliable = true;
            }
            let Some(cur) = r.current.as_mut() else { continue };
            if cur.valid_until <= now {
                let from = r.state;
                r.current = None;
                r.replaced = None;
                r.deadline = None;
                r.unanswered = None;
                if matches!(from, State::Commanded | State::Confirmed | State::Unknown) {
                    r.state = State::Idle;
                    out.transitions.push(Transition { connection: id.clone(), from, to: State::Idle, msg: None, why: "expired".into() });
                }
                continue;
            }
            if r.state == State::Commanded && r.deadline.is_some_and(|dl| dl <= now) {
                if cur.attempt < d.max_attempts {
                    cur.attempt += 1;
                    r.deadline = Some(now.saturating_add(d.ack_timeout * i32::try_from(cur.attempt).unwrap_or(1)).unwrap_or(now));
                    out.resend.push(cur.clone());
                } else {
                    r.state = State::Unknown;
                    r.unreliable = true;
                    r.deadline = None;
                    out.transitions.push(Transition {
                        connection: id.clone(),
                        from: State::Commanded,
                        to: State::Unknown,
                        msg: Some(cur.msg),
                        why: format!("no acknowledgement after {} attempts", cur.attempt),
                    });
                }
            }
        }
        out
    }
}
