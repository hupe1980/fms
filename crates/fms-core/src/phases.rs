//! Phase imbalance as a grid measure, not a controller.
//!
//! § 14a's minimum of 4,2 kW (Ziff. 4.5.1) lies above a single-phase car's 3,7 kW, so no limit
//! reaches the cars that overload one conductor while the mean phase is fine. What clears such
//! an overload is rotating phases at installation, a Netzoptimierung that BK6-22-300 Anlage 1
//! Ziff. 7.1 c asks the DSO to document. This module reads what a station reports per phase,
//! finds the minutes only one conductor sees, and proposes the smallest rotation that clears
//! them. It never commands anything.
//!
//! The proposal rests on two assumptions, printed with every result (engineering judgement ⚠):
//! a single-phase charger draws [`CHARGER_A`] (16 A, 3,7 kW at 230 V), and each moved charger
//! draws it in every minute it would hurt (on its new phase) and only in the overloaded minutes
//! (on its old one). VDE-AR-N 4100 bounds single-phase connection at 4.6 kVA and, since
//! 2026, asks for alternating phases from a site's second charger on (🌐 operators' summaries; the
//! rule itself is behind a paywall).

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use std::fmt;

/// A single-phase charger's current, A: 16 A at 230 V, 3,7 kW (engineering judgement ⚠).
pub const CHARGER_A: f64 = 16.0;

/// The most chargers a proposal moves on one asset; beyond that the asset needs reinforcement.
pub const MAX_MOVES: usize = 12;

/// What is printed with every result.
pub const ASSUMPTIONS: [&str; 2] = [
    "⚠ engineering judgement: a single-phase charger draws 16 A (3.7 kW at 230 V); a moved charger is assumed to draw it whenever that hurts its new phase, and only in the overloaded minutes on its old one",
    "⚠ from grid operators' summaries, not the text itself: VDE-AR-N 4100 bounds single-phase connection at 4.6 kVA and since 2026 asks for alternating phases from a site's second charger on",
];

/// One phase conductor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Phase {
    /// L1.
    L1,
    /// L2.
    L2,
    /// L3.
    L3,
}

impl Phase {
    /// All three, in order.
    pub const ALL: [Phase; 3] = [Phase::L1, Phase::L2, Phase::L3];

    /// This phase's entry of a per-phase triple.
    #[must_use]
    pub fn of(self, a: [f64; 3]) -> f64 {
        let [l1, l2, l3] = a;
        match self {
            Phase::L1 => l1,
            Phase::L2 => l2,
            Phase::L3 => l3,
        }
    }

    /// This phase's entry of a per-phase triple, to change.
    pub fn slot<T>(self, a: &mut [T; 3]) -> &mut T {
        let [l1, l2, l3] = a;
        match self {
            Phase::L1 => l1,
            Phase::L2 => l2,
            Phase::L3 => l3,
        }
    }

    /// 0, 1 or 2.
    #[must_use]
    pub fn index(self) -> usize {
        match self {
            Phase::L1 => 0,
            Phase::L2 => 1,
            Phase::L3 => 2,
        }
    }
}

impl fmt::Display for Phase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Phase::L1 => "L1",
            Phase::L2 => "L2",
            Phase::L3 => "L3",
        })
    }
}

/// One reading of an asset's three phase currents, A.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Reading {
    /// When.
    pub at: Timestamp,
    /// L1, L2, L3.
    pub amps: [f64; 3],
}

/// What a station reports for one asset (its transformer or a feeder head), per phase.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Series {
    /// The station.
    pub station: String,
    /// The asset.
    pub asset: String,
    /// Its rated current per conductor, A.
    pub rated_a: f64,
    /// Its readings, oldest first.
    pub readings: Vec<Reading>,
}

/// What the station's data says about the asset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    /// No conductor above its rating.
    WithinRating,
    /// Only when the mean phase reaches the trigger: the balanced view sees it and § 14a
    /// control acts. Where the floors cannot hold it, the evidence log argues for Netzausbau.
    Controlled,
    /// One conductor above its rating while the mean phase stays below the trigger: rotate
    /// (Ziff. 7.1 c, Netzoptimierung).
    Rotate,
    /// Phase-only, and no rotation of at most [`MAX_MOVES`] chargers clears it: reinforce
    /// (Ziff. 7.1 c, Netzausbau).
    Reinforce,
}

/// Chargers that go from one phase to another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shift {
    /// The phase they leave.
    pub from: Phase,
    /// The phase they go to.
    pub to: Phase,
    /// How many; never zero.
    pub chargers: usize,
}

impl fmt::Display for Shift {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}→{}", self.chargers, self.from, self.to)
    }
}

/// Chargers moved off the overloaded phases.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rotation {
    /// Which way, and how many.
    pub shifts: Vec<Shift>,
    /// After the move, per cent of the rating: the worst conductor in the overloaded readings,
    /// and the receiving phases in every reading.
    pub peak_percent_after: f64,
}

impl Rotation {
    /// Chargers moved.
    #[must_use]
    pub fn moved(&self) -> usize {
        self.shifts.iter().map(|s| s.chargers).sum()
    }
}

impl fmt::Display for Rotation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let n = self.moved();
        let list: Vec<String> = self.shifts.iter().map(Shift::to_string).collect();
        write!(f, "move {n} single-phase charger{}: {}", if n == 1 { "" } else { "s" }, list.join(", "))
    }
}

/// One asset's assessment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Assessment {
    /// The station.
    pub station: String,
    /// The asset.
    pub asset: String,
    /// Its rated current per conductor, A.
    pub rated_a: f64,
    /// Minutes the readings cover.
    pub minutes: f64,
    /// Minutes a conductor was above its rating while the mean phase stayed below the trigger:
    /// what the balanced view does not see.
    pub phase_only_minutes: f64,
    /// Minutes the mean phase reached the trigger: § 14a control sees them.
    pub balanced_minutes: f64,
    /// The share of the rating at which the balanced view acts (the rule set's trigger).
    pub trigger: f64,
    /// The margin a rotation keeps below the rating (the rule set's, 5 %).
    pub margin: f64,
    /// The highest loading per phase, per cent.
    pub peak_percent: [f64; 3],
    /// The highest mean-phase loading, per cent.
    pub peak_mean_percent: f64,
    /// The verdict.
    pub verdict: Verdict,
    /// The smallest rotation that clears every phase-only minute, for [`Verdict::Rotate`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<Rotation>,
}

fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

/// The minutes each reading stands for: up to the next, but at most twice the median, so a gap in
/// the data is not counted; the last as long as the median (a lone reading, one minute).
fn durations(r: &[Reading]) -> Vec<f64> {
    let mut d: Vec<f64> = r.iter().zip(r.iter().skip(1)).map(|(a, b)| b.at.duration_since(a.at).as_secs_f64() / 60.0).collect();
    let mut sorted = d.clone();
    sorted.sort_by(f64::total_cmp);
    let median = sorted.get(sorted.len() / 2).copied().unwrap_or(1.0);
    for x in &mut d {
        *x = x.min(2.0 * median);
    }
    if !r.is_empty() {
        d.push(median);
    }
    d
}

fn mean(a: &[f64; 3]) -> f64 {
    a.iter().sum::<f64>() / 3.0
}

fn worst(a: &[f64; 3]) -> f64 {
    a.iter().copied().fold(f64::NEG_INFINITY, f64::max)
}

impl Series {
    /// The lowest mean-phase current at which a conductor was above its rating while the mean
    /// stayed below the trigger, A.
    pub(crate) fn phase_only_from(&self, trigger: f64) -> Option<f64> {
        let over = self.readings.iter().map(|r| &r.amps).filter(|a| worst(a) > self.rated_a && mean(a) < trigger * self.rated_a);
        over.map(mean).min_by(f64::total_cmp)
    }

    /// Minutes the mean phase carried at least `amps`.
    pub(crate) fn minutes_from(&self, amps: f64) -> f64 {
        let mut r = self.readings.clone();
        r.sort_by_key(|r| r.at);
        r.iter().zip(durations(&r)).filter(|(r, _)| mean(&r.amps) >= amps).map(|(_, d)| d).sum()
    }
}

/// The highest current of each conductor in the readings the balanced view does not control: those
/// where a conductor is above its rating, and the calm ones. A move shifts both by a constant.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Peaks {
    hurt: [f64; 3],
    calm: [f64; 3],
    rated: f64,
    /// Per cent of the rating a move may load a conductor to.
    aim: f64,
}

impl Peaks {
    pub(crate) fn of(s: &Series, trigger: f64, margin: f64) -> Peaks {
        let mut p = Peaks { hurt: [f64::NEG_INFINITY; 3], calm: [f64::NEG_INFINITY; 3], rated: s.rated_a, aim: 100.0 * (1.0 - margin) };
        for a in s.readings.iter().map(|r| &r.amps).filter(|a| mean(a) < trigger * s.rated_a) {
            let side = if worst(a) > s.rated_a { &mut p.hurt } else { &mut p.calm };
            for (m, x) in side.iter_mut().zip(a) {
                *m = m.max(*x);
            }
        }
        p
    }

    /// The phases above the aim while a conductor is overloaded: chargers have to leave them.
    pub(crate) fn too_high(&self) -> Vec<Phase> {
        Phase::ALL.into_iter().filter(|p| p.of(self.hurt) / self.rated * 100.0 > self.aim).collect()
    }

    /// The worst conductor, per cent of the rating, once `minus` has left and `plus` has arrived;
    /// `None` when a receiving conductor passes the aim or, with `clear`, an overload is left. What
    /// leaves is counted in the overloaded readings only, what arrives in all. The second number
    /// decides between equals: the smaller, the more even the conductors.
    pub(crate) fn after(&self, minus: [f64; 3], plus: [f64; 3], clear: bool) -> Option<(f64, f64)> {
        let mut peak: f64 = 0.0;
        let mut uneven = 0.0;
        for p in Phase::ALL {
            let hurt = (p.of(self.hurt) - p.of(minus) + p.of(plus)) / self.rated * 100.0;
            let calm = (p.of(self.calm) + p.of(plus)) / self.rated * 100.0;
            if p.of(plus) > 0.0 {
                if hurt.max(calm) > self.aim {
                    return None;
                }
                peak = peak.max(calm);
            }
            if clear && hurt > self.aim {
                return None;
            }
            peak = peak.max(hurt);
            uneven += hurt.max(0.0).powi(2);
        }
        Some((round1(peak), uneven.round()))
    }
}

/// Assess one asset from its per-phase readings. `trigger` is the share of the rating at which
/// the balanced view acts and `margin` what a rotation keeps below the rating: the rule set's
/// (0,9 and 0,05 under BK6-22-300), so a rotation aims where a § 14a reduction would.
#[must_use]
pub fn assess(s: &Series, trigger: f64, margin: f64) -> Assessment {
    let rated = s.rated_a;
    let mut readings: Vec<Reading> = s.readings.clone();
    readings.sort_by_key(|r| r.at);
    let dur = durations(&readings);
    let (mut phase_only, mut balanced, mut minutes) = (0.0, 0.0, 0.0);
    let mut peak = [0.0f64; 3];
    let mut peak_mean: f64 = 0.0;
    for (r, d) in readings.iter().zip(&dur) {
        minutes += d;
        for (p, a) in peak.iter_mut().zip(r.amps) {
            *p = p.max(a / rated * 100.0);
        }
        peak_mean = peak_mean.max(mean(&r.amps) / rated * 100.0);
        let seen = mean(&r.amps) >= trigger * rated;
        if seen {
            if worst(&r.amps) > rated {
                balanced += d;
            }
        } else if worst(&r.amps) > rated {
            phase_only += d;
        }
    }
    let verdict_and_rotation = if phase_only > 0.0 {
        match rotation(&Peaks::of(s, trigger, margin)) {
            Some(r) => (Verdict::Rotate, Some(r)),
            None => (Verdict::Reinforce, None),
        }
    } else if balanced > 0.0 {
        (Verdict::Controlled, None)
    } else {
        (Verdict::WithinRating, None)
    };
    Assessment {
        station: s.station.clone(),
        asset: s.asset.clone(),
        rated_a: rated,
        minutes: round1(minutes),
        phase_only_minutes: round1(phase_only),
        balanced_minutes: round1(balanced),
        trigger,
        margin,
        peak_percent: peak.map(round1),
        peak_mean_percent: round1(peak_mean),
        verdict: verdict_and_rotation.0,
        rotation: verdict_and_rotation.1,
    }
}

/// Every way to split `n` over `slots`, the first slots filled first.
pub(crate) fn splits(n: usize, slots: usize, each: &mut impl FnMut(&[usize])) {
    fn go(left: usize, k: usize, part: &mut Vec<usize>, each: &mut impl FnMut(&[usize])) {
        let Some(last) = part.len().checked_sub(1) else { return };
        if k == last {
            if let Some(p) = part.get_mut(k) {
                *p = left;
            }
            each(part);
            return;
        }
        for take in (0..=left).rev() {
            if let Some(p) = part.get_mut(k) {
                *p = take;
            }
            go(left - take, k + 1, part, each);
        }
    }
    go(n, 0, &mut vec![0; slots], each);
}

/// The fewest chargers off the phases that are too high, spread so that the worst conductor
/// afterwards is lowest and within the aim; `None` if [`MAX_MOVES`] do not get there. Readings the
/// balanced view controls are left to § 14a.
fn rotation(peaks: &Peaks) -> Option<Rotation> {
    let ways: Vec<(Phase, Phase)> =
        peaks.too_high().into_iter().flat_map(|from| Phase::ALL.into_iter().filter(move |to| *to != from).map(move |to| (from, to))).collect();
    for n in 1..=MAX_MOVES {
        let mut best: Option<((f64, f64), Vec<usize>)> = None;
        splits(n, ways.len(), &mut |counts| {
            let (mut minus, mut plus) = ([0.0; 3], [0.0; 3]);
            for ((from, to), k) in ways.iter().zip(counts) {
                *from.slot(&mut minus) += *k as f64 * CHARGER_A;
                *to.slot(&mut plus) += *k as f64 * CHARGER_A;
            }
            if let Some(peak) = peaks.after(minus, plus, true)
                && best.as_ref().is_none_or(|(b, _)| peak < *b)
            {
                best = Some((peak, counts.to_vec()));
            }
        });
        if let Some(((peak_percent_after, _), counts)) = best {
            let shifts = ways.iter().zip(counts).filter(|(_, k)| *k > 0).map(|((from, to), chargers)| Shift { from: *from, to: *to, chargers }).collect();
            return Some(Rotation { shifts, peak_percent_after });
        }
    }
    None
}

/// Why a station file was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CsvError {
    /// 1-based line.
    pub line: usize,
    /// What is wrong.
    pub why: String,
}

impl fmt::Display for CsvError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.why)
    }
}

impl std::error::Error for CsvError {}

/// The header of a station's per-phase export.
pub const CSV_HEADER: &str = "timestamp_utc,station,asset,rated_a,i_l1_a,i_l2_a,i_l3_a";

/// Read a station's per-phase export: [`CSV_HEADER`], one row per asset and reading. Assets keep
/// the order of their first row.
///
/// # Errors
/// The first malformed line: a wrong header, a bad timestamp, a non-finite or negative current,
/// a rating that is not positive or changes within an asset.
pub fn from_csv(text: &str) -> Result<Vec<Series>, CsvError> {
    let mut lines = text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty());
    let err = |line: usize, why: String| CsvError { line: line + 1, why };
    match lines.next() {
        Some((_, h)) if h.trim() == CSV_HEADER => {}
        Some((i, h)) => return Err(err(i, format!("expected the header {CSV_HEADER:?}, found {:?}", h.trim()))),
        None => return Err(err(0, "empty file".into())),
    }
    let mut out: Vec<Series> = Vec::new();
    for (i, l) in lines {
        let f: Vec<&str> = l.split(',').map(str::trim).collect();
        let [at, station, asset, rated, a1, a2, a3] = f[..] else {
            return Err(err(i, format!("expected 7 fields, found {}", f.len())));
        };
        let at: Timestamp = at.parse().map_err(|e| err(i, format!("timestamp {at:?}: {e}")))?;
        let num = |name: &str, v: &str| -> Result<f64, CsvError> {
            let x: f64 = v.parse().map_err(|_| err(i, format!("{name} {v:?} is not a number")))?;
            if x.is_finite() && x >= 0.0 { Ok(x) } else { Err(err(i, format!("{name} {v:?} must be finite and not negative"))) }
        };
        let rated = num("rated_a", rated)?;
        if rated <= 0.0 {
            return Err(err(i, "rated_a must be positive".into()));
        }
        let amps = [num("i_l1_a", a1)?, num("i_l2_a", a2)?, num("i_l3_a", a3)?];
        if station.is_empty() || asset.is_empty() {
            return Err(err(i, "station and asset must not be empty".into()));
        }
        match out.iter_mut().find(|s| s.station == station && s.asset == asset) {
            Some(s) if (s.rated_a - rated).abs() > 1e-9 => {
                return Err(err(i, format!("{station}/{asset}: rated_a changes from {} to {rated}", s.rated_a)));
            }
            Some(s) => s.readings.push(Reading { at, amps }),
            None => out.push(Series { station: station.into(), asset: asset.into(), rated_a: rated, readings: vec![Reading { at, amps }] }),
        }
    }
    Ok(out)
}

/// The export [`from_csv`] reads.
#[must_use]
pub fn to_csv(series: &[Series]) -> String {
    let mut s = format!("{CSV_HEADER}\n");
    for x in series {
        for r in &x.readings {
            s.push_str(&format!("{},{},{},{},{:.1},{:.1},{:.1}\n", r.at, x.station, x.asset, x.rated_a, r.amps[0], r.amps[1], r.amps[2]));
        }
    }
    s
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use jiff::SignedDuration;

    fn series(rows: &[[f64; 3]]) -> Series {
        let t0: Timestamp = "2026-01-15T16:00:00Z".parse().unwrap();
        Series {
            station: "ONS-7".into(),
            asset: "F2".into(),
            rated_a: 275.0,
            readings: rows.iter().enumerate().map(|(i, a)| Reading { at: t0 + SignedDuration::from_mins(5 * i64::try_from(i).unwrap()), amps: *a }).collect(),
        }
    }

    #[test]
    fn a_balanced_asset_within_its_rating_needs_nothing() {
        let a = assess(&series(&[[200.0, 210.0, 205.0], [250.0, 240.0, 245.0]]), 0.9, 0.05);
        assert_eq!(a.verdict, Verdict::WithinRating);
        assert_eq!(a.minutes, 10.0);
    }

    #[test]
    fn one_phase_over_while_the_mean_is_within_is_rotated_with_the_fewest_chargers() {
        // L1 at 330 A (120 %), the others light: down to 95 % (261 A) is 69 A, so five 16 A
        // chargers off L1.
        let a = assess(&series(&[[200.0, 150.0, 140.0], [330.0, 180.0, 160.0], [310.0, 170.0, 150.0]]), 0.9, 0.05);
        assert_eq!(a.verdict, Verdict::Rotate);
        assert_eq!(a.phase_only_minutes, 10.0);
        let r = a.rotation.unwrap();
        assert!(r.shifts.iter().all(|s| s.from == Phase::L1));
        assert_eq!(r.moved(), 5);
        assert!(r.peak_percent_after <= 95.0);
        assert_eq!(r.to_string(), "move 5 single-phase chargers: 2 L1→L2, 3 L1→L3");
    }

    #[test]
    fn a_rotation_that_would_overload_a_receiving_phase_at_any_time_is_not_proposed() {
        // L2 is at 270 A on its own at another time: it can take no charger.
        let a = assess(&series(&[[300.0, 120.0, 150.0], [100.0, 270.0, 100.0]]), 0.9, 0.05);
        let r = a.rotation.unwrap();
        // 300 A down to 261 A: three chargers, all to L3.
        assert_eq!(r.shifts, vec![Shift { from: Phase::L1, to: Phase::L3, chargers: 3 }]);
    }

    #[test]
    fn two_overloaded_phases_are_both_relieved() {
        // Each is over at another time; the third has room for both.
        let a = assess(&series(&[[300.0, 200.0, 100.0], [200.0, 300.0, 100.0]]), 0.9, 0.05);
        assert_eq!(a.verdict, Verdict::Rotate);
        let to_l3 = |from| Shift { from, to: Phase::L3, chargers: 3 };
        assert_eq!(a.rotation.unwrap().shifts, vec![to_l3(Phase::L1), to_l3(Phase::L2)]);
    }

    #[test]
    fn a_mean_phase_at_the_trigger_is_left_to_para_14a() {
        let a = assess(&series(&[[300.0, 290.0, 280.0]]), 0.9, 0.05);
        assert_eq!(a.verdict, Verdict::Controlled);
        assert_eq!(a.balanced_minutes, 1.0, "a lone reading stands for a minute");
        assert!(a.rotation.is_none());
        // Below the trigger the same conductor is phase-only.
        let a = assess(&series(&[[300.0, 200.0, 200.0]]), 0.9, 0.05);
        assert_eq!(a.verdict, Verdict::Rotate);
    }

    #[test]
    fn a_gap_in_the_data_is_not_counted_as_overload() {
        let mut s = series(&[[300.0, 100.0, 100.0], [300.0, 100.0, 100.0], [100.0, 100.0, 100.0], [100.0, 100.0, 100.0]]);
        for r in &mut s.readings[2..] {
            r.at += SignedDuration::from_hours(48);
        }
        assert_eq!(assess(&s, 0.9, 0.05).phase_only_minutes, 15.0, "five minutes, and ten at most into the gap");
    }

    #[test]
    fn more_than_twelve_chargers_is_reinforcement() {
        let a = assess(&series(&[[275.0 + 13.0 * 16.0, 0.0, 0.0]]), 0.9, 0.05);
        assert_eq!(a.verdict, Verdict::Reinforce);
    }

    #[test]
    fn the_csv_round_trips_and_refuses_what_it_cannot_read() {
        let s = series(&[[300.0, 120.0, 150.0], [100.0, 270.0, 100.0]]);
        let text = to_csv(std::slice::from_ref(&s));
        assert_eq!(from_csv(&text).unwrap(), vec![s]);
        assert_eq!(from_csv("a,b\n").unwrap_err().line, 1);
        let bad = format!("{CSV_HEADER}\n2026-01-15T16:00:00Z,ONS,F1,275,-1,0,0\n");
        assert!(from_csv(&bad).unwrap_err().why.contains("not negative"));
        let changes = format!("{CSV_HEADER}\n2026-01-15T16:00:00Z,ONS,F1,275,1,0,0\n2026-01-15T16:05:00Z,ONS,F1,300,1,0,0\n");
        assert_eq!(from_csv(&changes).unwrap_err().line, 3);
        let zero = format!("{CSV_HEADER}\n2026-01-15T16:00:00Z,ONS,F1,0,1,0,0\n");
        assert_eq!(from_csv(&zero).unwrap_err().line, 2);
        let inf = format!("{CSV_HEADER}\n2026-01-15T16:00:00Z,ONS,F1,275,inf,0,0\n");
        assert_eq!(from_csv(&inf).unwrap_err().line, 2);
    }
}
