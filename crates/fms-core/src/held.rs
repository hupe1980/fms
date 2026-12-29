//! Which of our own limits held at a premises when a value was measured.
//!
//! A measurement describes the moment it was taken. One from before an order shows the full load,
//! one from just after it shows some devices reduced and some not yet. Judged against the limits
//! of *now*, a correct reading would look wrong, and a household that is still reacting would look
//! as if it ignored its limit.

use crate::units::Kw;
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};

/// How long a household may take to follow an order: until then its load may be either.
/// Orders are carried out within five minutes (BK6-22-300 Anlage 1 Ziff. 4.2).
pub const SETTLE: SignedDuration = SignedDuration::from_mins(5);

/// The limits of one premises over the last minutes, oldest first.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LimitHistory(Vec<Entry>);

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
struct Entry {
    from: Timestamp,
    /// `None`: not limited.
    limit: Option<Kw>,
    confirmed: bool,
}

/// What the SteuVE behind one premises were bound by while they could follow it. `None` is no limit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bounds {
    /// The highest limit in force.
    pub loosest: Option<Kw>,
    /// The lowest limit in force.
    pub tightest: Option<Kw>,
    /// Whether the last of them was acknowledged.
    pub confirmed: bool,
}

impl LimitHistory {
    /// From `now` on, this limit may be in force. What ended more than `keep` ago is forgotten.
    pub fn note(&mut self, now: Timestamp, limit: Option<Kw>, confirmed: bool, keep: SignedDuration) {
        self.0.retain(|e| e.from < now);
        let same = self.0.last().map_or(limit.is_none(), |e| (e.limit, e.confirmed) == (limit, confirmed));
        if !same {
            self.0.push(Entry { from: now, limit, confirmed });
        }
        // An entry ends where the next one begins.
        while self.0.get(1).is_some_and(|next| now.duration_since(next.from) > keep) {
            self.0.remove(0);
        }
    }

    /// Whether the limit changed after `from` and before `to`.
    #[must_use]
    pub fn changed(&self, from: Timestamp, to: Timestamp) -> bool {
        self.0.iter().any(|e| from <= e.from && e.from < to)
    }

    /// The limits a value measured at `at` can reflect: those in force in the [`SETTLE`] before it.
    #[must_use]
    pub fn at(&self, at: Timestamp) -> Bounds {
        let since = at.saturating_sub(SETTLE).unwrap_or(at);
        let kw = |l: Option<Kw>| l.map_or(f64::INFINITY, |k| k.0);
        let mut found = Bounds { loosest: None, tightest: None, confirmed: true };
        let (mut loosest, mut tightest) = (f64::NEG_INFINITY, f64::INFINITY);
        if self.0.first().is_none_or(|e| e.from > since) {
            loosest = f64::INFINITY;
        }
        for (i, e) in self.0.iter().enumerate() {
            let ended = self.0.get(i + 1).is_some_and(|next| next.from <= since);
            if e.from < at && !ended {
                loosest = loosest.max(kw(e.limit));
                tightest = tightest.min(kw(e.limit));
                found.confirmed = e.confirmed;
            }
        }
        found.loosest = loosest.is_finite().then_some(Kw(loosest));
        found.tightest = tightest.is_finite().then_some(Kw(tightest));
        found
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    fn t(min: i64) -> Timestamp {
        "2026-01-15T17:00:00Z".parse::<Timestamp>().unwrap().saturating_add(SignedDuration::from_mins(min)).unwrap()
    }

    #[test]
    fn a_reading_is_judged_by_the_limits_it_can_show() {
        let keep = SignedDuration::from_mins(10);
        let mut h = LimitHistory::default();
        h.note(t(-5), None, true, keep);
        assert_eq!(h.at(t(0)), Bounds { loosest: None, tightest: None, confirmed: true });
        h.note(t(0), Some(Kw(7.0)), false, keep);
        // Measured when the order was decided: still the full load.
        assert_eq!(h.at(t(0)).tightest, None);
        // On its way.
        assert_eq!(h.at(t(3)), Bounds { loosest: None, tightest: Some(Kw(7.0)), confirmed: false });
        h.note(t(1), Some(Kw(7.0)), true, keep);
        assert_eq!(h.at(t(5)), Bounds { loosest: Some(Kw(7.0)), tightest: Some(Kw(7.0)), confirmed: true });
        // A deeper one: the old one binds until the new one is in place.
        h.note(t(6), Some(Kw(5.0)), true, keep);
        assert_eq!(h.at(t(8)), Bounds { loosest: Some(Kw(7.0)), tightest: Some(Kw(5.0)), confirmed: true });
        assert!(h.changed(t(5), t(7)) && !h.changed(t(7), t(9)));
        h.note(t(30), None, true, keep);
        assert_eq!(h.at(t(32)), Bounds { loosest: None, tightest: Some(Kw(5.0)), confirmed: true });
        h.note(t(60), None, true, keep);
        assert_eq!(h.0.len(), 1, "the past is forgotten");
    }
}
