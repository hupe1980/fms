//! The time a service acts on: the system's, or a simulated one that a developer sets and
//! advances, so an evening peak can be rehearsed at noon. A decision core takes the time as
//! an argument; the service asks its clock once per step.
use jiff::{SignedDuration, Timestamp};
use std::sync::{Arc, Mutex};

/// The system clock, or a simulated one shared by every clone.
#[derive(Clone, Debug, Default)]
pub struct Clock(Option<Arc<Mutex<Timestamp>>>);

impl Clock {
    /// The system clock.
    pub fn system() -> Clock {
        Clock(None)
    }

    /// A simulated clock that starts at `at` and stands still until set or advanced.
    pub fn simulated(at: Timestamp) -> Clock {
        Clock(Some(Arc::new(Mutex::new(at))))
    }

    /// Whether this clock is simulated: a service says so wherever it shows the time.
    pub fn is_simulated(&self) -> bool {
        self.0.is_some()
    }

    /// The current time.
    pub fn now(&self) -> Timestamp {
        match &self.0 {
            None => Timestamp::now(),
            Some(t) => t.lock().map_or_else(|p| *p.into_inner(), |t| *t),
        }
    }

    /// Set a simulated clock to `at`. The system clock is not set.
    pub fn set(&self, at: Timestamp) -> Result<Timestamp, String> {
        let t = self.0.as_ref().ok_or("the system clock cannot be set")?;
        let mut t = t.lock().map_err(|_| "the clock is poisoned")?;
        *t = at;
        Ok(at)
    }

    /// Move a simulated clock forward by `by` (not back: decisions already made stay in the past).
    pub fn advance(&self, by: SignedDuration) -> Result<Timestamp, String> {
        if by.is_negative() {
            return Err("a clock is advanced forward only".into());
        }
        let t = self.0.as_ref().ok_or("the system clock cannot be advanced")?;
        let mut t = t.lock().map_err(|_| "the clock is poisoned")?;
        *t = t.checked_add(by).map_err(|e| e.to_string())?;
        Ok(*t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_simulated_clock_is_shared_set_and_advanced_forward_only() -> Result<(), Box<dyn std::error::Error>> {
        let at: Timestamp = "2026-01-15T17:00:00Z".parse()?;
        let c = Clock::simulated(at);
        let other = c.clone();
        other.advance(SignedDuration::from_mins(15))?;
        assert_eq!(c.now(), "2026-01-15T17:15:00Z".parse()?);
        assert!(c.advance(SignedDuration::from_secs(-1)).is_err());
        c.set(at)?;
        assert_eq!(other.now(), at);
        let s = Clock::system();
        assert!(!s.is_simulated() && s.set(at).is_err() && s.now() > at);
        Ok(())
    }
}
