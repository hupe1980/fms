//! A baseline to beat: voltage-feedback backoff and restoration (VFBR) after Alsulayhim and Lu,
//! "Voltage-Feedback Backoff and Restoration for Priority-Based EV Charging Control"
//! (arXiv:2611.33300, 24 Nov 2026).
//!
//! Every 15 minutes the controller reads the lowest bus voltage. Below 0.95 p.u. it backs off one
//! group of charging wallboxes (a tenth of them); at 0.955 p.u. or above it restores a tenth of
//! the suspended ones. The paper ranks by 0.75 · urgency − 0.25 · offline sensitivity; the
//! simulator has no departure times, so the rank here is the sensitivity alone: the households
//! whose load moves the voltage most are suspended first and restored last. A suspended
//! household is held at its Mindestleistung, never below, so both controllers face the same
//! legal bound. VFBR reads voltage only: a transformer overloaded at good voltage is not its
//! concern, and the comparison shows what that costs.

use super::{Outcome, Policy, simulate_at};
use crate::engine::SetupError;
use crate::grid::Topology;
use crate::model::{Connection, DeviceKind};
use crate::rules::Selection;
use serde::Serialize;

/// The controller's state.
pub(crate) struct Vfbr {
    /// Households with a wallbox, most voltage-sensitive first.
    order: Vec<usize>,
    pub(crate) suspended: Vec<bool>,
}

const V_LIM: f64 = 0.95;
const HYSTERESIS: f64 = 0.005;

impl Vfbr {
    pub(crate) fn new(topo: &Topology, connections: &[Connection]) -> Self {
        let mut order: Vec<(usize, f64)> = connections
            .iter()
            .enumerate()
            .filter(|(_, c)| c.devices.iter().any(|d| d.kind == DeviceKind::ChargingPoint))
            .map(|(i, c)| (i, topo.voltage_sensitivity(&c.node, &c.node)))
            .collect();
        order.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        Self { order: order.into_iter().map(|(i, _)| i).collect(), suspended: vec![false; connections.len()] }
    }

    fn group(&self, of: usize) -> usize {
        of.div_ceil(10).max(1)
    }

    /// One 15-minute decision on the lowest bus voltage observed.
    pub(crate) fn control(&mut self, v_min: f64) {
        if v_min < V_LIM {
            let running: Vec<usize> = self.order.iter().copied().filter(|&i| !self.suspended[i]).collect();
            for &i in running.iter().take(self.group(self.order.len())) {
                self.suspended[i] = true;
            }
        } else if v_min >= V_LIM + HYSTERESIS {
            let held: Vec<usize> = self.order.iter().rev().copied().filter(|&i| self.suspended[i]).collect();
            for &i in held.iter().take(self.group(held.len())) {
                self.suspended[i] = false;
            }
        }
    }
}

/// One reference day under three policies.
#[derive(Debug, Clone, Serialize)]
pub struct Comparison {
    /// The day.
    pub day: String,
    /// No control.
    pub none: Outcome,
    /// Voltage-feedback backoff and restoration.
    pub voltage_feedback: Outcome,
    /// The FMS.
    pub fms: Outcome,
    /// The grid comes first: `fms` with fewer congested minutes (thermal or voltage), or as few
    /// and less curtailment; `baseline` the reverse; `tie` when both are equal.
    pub verdict: &'static str,
}

impl Comparison {
    /// kWh curtailed per congested minute avoided against no control, per policy (`None` if it
    /// avoided none).
    #[must_use]
    pub fn cost_per_minute(&self, o: &Outcome) -> Option<f64> {
        let avoided = self.none.congested_minutes - o.congested_minutes;
        (avoided > 0.0).then_some(o.curtailed_kwh / avoided)
    }
}

/// Run `day` without control, with VFBR and with the FMS, on the same feeder and weather.
///
/// # Errors
/// If the generated feeder does not fit together (a bug).
pub fn compare(day: &super::Day, seed: u64) -> Result<Comparison, SetupError> {
    let feeder = super::Feeder::generate(seed, day.shape, day.metered);
    let run = |policy| simulate_at(day, &feeder, seed, policy, Selection::Netzbereich, 1.0, None, None).map(|s| s.outcome);
    let (none, voltage_feedback, fms) = (run(Policy::Off)?, run(Policy::VoltageFeedback)?, run(Policy::Fms)?);
    let key = |o: &Outcome| (o.congested_minutes, (o.curtailed_kwh * 10.0).round());
    let verdict = match key(&fms).partial_cmp(&key(&voltage_feedback)) {
        Some(std::cmp::Ordering::Less) => "fms",
        Some(std::cmp::Ordering::Greater) => "baseline",
        _ => "tie",
    };
    Ok(Comparison { day: day.name.into(), none, voltage_feedback, fms, verdict })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn it_backs_off_by_tenths_and_restores_in_reverse() {
        let mut v = Vfbr { order: (0..20).collect(), suspended: vec![false; 20] };
        v.control(0.94);
        assert_eq!(v.suspended.iter().filter(|s| **s).count(), 2);
        assert!(v.suspended[0] && v.suspended[1], "most sensitive first");
        v.control(0.952);
        assert_eq!(v.suspended.iter().filter(|s| **s).count(), 2, "inside the hysteresis nothing moves");
        v.control(0.96);
        assert_eq!(v.suspended.iter().filter(|s| **s).count(), 1);
        assert!(v.suspended[0] && !v.suspended[1], "the least sensitive of the held returns first");
    }
}
