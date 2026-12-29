//! Did an aggregator deliver what the grid operator asked of it, and what came back afterwards?
//!
//! Energy is judged against the baseline, the station's load without the request: the delivery
//! ratio and the rebound of Wang & Parisio (arXiv 2612.21909, Eqs. 66–69), with their 0.9 of the
//! request in every interval, plus how closely the delivery tracked the request.

use serde::Serialize;
use std::ops::Range;

/// The share of the request each interval owes (arXiv 2612.21909, Eq. 65).
pub const MIN_INTERVAL: f64 = 0.9;

/// A judged delivery.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Delivery {
    /// Energy asked for, kWh.
    pub requested_kwh: f64,
    /// Energy the load fell below the baseline in the service window, kWh.
    pub delivered_kwh: f64,
    /// Delivered over requested energy; `None` when nothing was requested.
    pub ratio: Option<f64>,
    /// The root mean square of delivered less requested power over the window, kW.
    pub tracking_rmse_kw: f64,
    /// Intervals that delivered less than [`MIN_INTERVAL`] of their request.
    pub short_intervals: usize,
    /// Energy above the baseline after the window, kWh.
    pub rebound_kwh: f64,
    /// The largest power above the baseline after the window, kW.
    pub rebound_peak_kw: f64,
}

/// Judge the metered load against its baseline, both in kW per step of `step_h` hours, for the
/// reduction `requested` (kW, one value per step of `window`). Everything after the window counts
/// as the time a rebound may show. `None` when the series do not cover the window, are not of one
/// length, or hold a value that is not finite.
#[must_use]
pub fn judge(baseline: &[f64], metered: &[f64], requested: &[f64], window: Range<usize>, step_h: f64) -> Option<Delivery> {
    let finite = |v: &[f64]| v.iter().all(|x| x.is_finite());
    if baseline.len() != metered.len() || requested.len() != window.len() || !finite(baseline) || !finite(metered) || !finite(requested) || step_h <= 0.0 {
        return None;
    }
    let less: Vec<f64> = baseline.get(window.clone())?.iter().zip(metered.get(window.clone())?).map(|(b, m)| b - m).collect();
    let after: Vec<f64> = metered.iter().zip(baseline).skip(window.end).map(|(m, b)| (m - b).max(0.0)).collect();
    let requested_kwh = requested.iter().sum::<f64>() * step_h;
    let delivered_kwh = less.iter().sum::<f64>() * step_h;
    let n = less.len().max(1) as f64;
    Some(Delivery {
        requested_kwh,
        delivered_kwh,
        ratio: (requested_kwh > 0.0).then_some(delivered_kwh / requested_kwh),
        tracking_rmse_kw: (less.iter().zip(requested).map(|(d, r)| (d - r).powi(2)).sum::<f64>() / n).sqrt(),
        short_intervals: less.iter().zip(requested).filter(|(d, r)| **r > 0.0 && **d + 1e-9 < MIN_INTERVAL * **r).count(),
        rebound_kwh: after.iter().sum::<f64>() * step_h,
        rebound_peak_kw: after.iter().copied().fold(0.0, f64::max),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delivery_and_rebound_are_judged_against_the_baseline() {
        let baseline = [100.0, 100.0, 100.0, 80.0, 80.0];
        // Asked for 20 kW twice; the first interval gives 20, the second 10; 15 kW come back.
        let d = judge(&baseline, &[100.0, 80.0, 90.0, 95.0, 70.0], &[20.0, 20.0], 1..3, 0.25);
        let want = Delivery {
            requested_kwh: 10.0,
            delivered_kwh: 7.5,
            ratio: Some(0.75),
            tracking_rmse_kw: 50.0_f64.sqrt(),
            short_intervals: 1,
            rebound_kwh: 3.75,
            rebound_peak_kw: 15.0,
        };
        assert_eq!(d, Some(want));
    }

    #[test]
    fn an_interval_nobody_was_asked_in_is_not_short() {
        let d = judge(&[10.0, 10.0], &[11.0, 8.0], &[0.0, 2.0], 0..2, 0.25);
        assert_eq!(d.map(|d| d.short_intervals), Some(0));
    }

    #[test]
    fn a_gap_or_a_window_outside_the_series_is_not_judged() {
        assert_eq!(judge(&[1.0, f64::NAN], &[1.0, 1.0], &[1.0], 0..1, 0.25), None);
        assert_eq!(judge(&[1.0, 1.0], &[1.0, 1.0], &[1.0], 2..3, 0.25), None);
        assert_eq!(judge(&[1.0, 1.0], &[1.0], &[1.0], 0..1, 0.25), None);
        assert_eq!(judge(&[1.0, 1.0], &[1.0, 1.0], &[0.0], 0..1, 0.25).and_then(|d| d.ratio), None);
    }
}
