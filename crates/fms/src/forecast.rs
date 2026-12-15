//! `fms bench forecast`: day-ahead feeder-head load forecasts scored with probcast against its
//! baselines and, when its forecasts are given, an open foundation model (AI20).
//!
//! fms's forecast (`fms`) is built in three layers, each deterministic and readable, as everything on the control path is:
//! 1. a calendar profile (`fms-profile`): for each quarter hour, the median of the same local time
//!    on the last four weeks' days of the same kind, widened by those days' deviations;
//! 2. with `--weather`, a least-squares correction of the profile's own errors on up to the last eight
//!    weeks: an offset, how the issue day's morning error persists, and per six-hour block kW per K
//!    and per 100 W/m² of departure from the weather its days had; its quantiles come from what
//!    the corrected median still missed;
//! 3. conformal recalibration (probcast's `Conformal`, tracked) on its own forecasts of the last
//!    14 fully metered days, each replayed at its own issue, so each level is covered as often as
//!    it says.
//!
//! With `--weather`, Hong's vanilla regression (probcast's `Vanilla`) is the weather baseline, and
//! every model reads the weather through probcast's covariates: only what was available at issue.

use crate::Style;
use fms_core::time::berlin;
use jiff::Timestamp;
use jiff::civil::{Date, Weekday, date};
use probcast::{
    Archive, Board, CalendarClimatology, Conformal, Covariates, Cutoff, Day, Forecaster, Levels, Metric, PeakClassification, PooledVanilla, Publications,
    Quantiles, Reading, Series, Task, Vanilla,
};
use std::path::Path;
use std::process::ExitCode;

/// Issued at 10:00 the day before delivery, from metered load: a day-ahead congestion request.
const CUTOFF: Cutoff = Cutoff::Metered(10, 0);
/// Days of history fms's profile looks back.
const LOOKBACK: i32 = 28;
/// Days back the weather correction fits on, where metered: two months, within one season.
const FIT_DAYS: i32 = 56;
/// Quarter hours on each side pooled into one quantile.
const POOL: usize = 4;
/// Days of history every model needs before a day is scored: probcast's window and a week's lag.
const WARMUP: i64 = probcast::WINDOW_DAYS as i64 + 7;
const STEP: u16 = 15;
/// Days of the same kind the calendar baseline needs per quarter hour (probcast's default is 7 in 56).
const CALENDAR_MIN: usize = 4;

/// A model under the name the bench reports it by.
/// fms's forecast: recalibrated where the history allows, else as it stands. Meter gaps are
/// routine; too few complete days to recalibrate must not leave a feeder without a forecast.
struct Fallback<'a> {
    calibrated: &'a dyn Forecaster,
    raw: &'a dyn Forecaster,
    /// Days forecast without recalibration.
    fell_back: std::cell::Cell<usize>,
}

impl Forecaster for Fallback<'_> {
    fn name(&self) -> &str {
        "fms"
    }

    fn forecast(&self, task: &Task<'_>) -> probcast::Result<Quantiles> {
        match self.calibrated.forecast(task) {
            Err(probcast::Error::NoForecast { .. }) => {
                let raw = self.raw.forecast(task)?;
                self.fell_back.set(self.fell_back.get() + 1);
                Ok(raw)
            }
            other => other,
        }
    }
}

/// Days probcast's `Conformal` recalibrates fms on, and the days back it may look for them.
const CALIBRATION: (usize, usize) = (14, 21);
/// The share of a day's quarter hours that must be metered for it to calibrate on: meter
/// gaps are routine, and 92 of 96 still say how the forecast missed that day.
const MIN_OBSERVED: f64 = 0.95;
/// Adaptive conformal tracking's step (Angelopoulos, Candès & Tibshirani 2023): each level's
/// shift follows how often it was missed day by day, so the intervals follow a drifting season.
const TRACKING: f64 = 0.05;

/// Hourly weather at a feeder (temperature, global radiation), linear in between.
#[derive(Debug)]
pub(crate) struct Weather {
    start: Timestamp,
    hours: Vec<[f64; 2]>,
}

impl Weather {
    /// Temperature (°C) and radiation (W/m²) at `t`; `None` outside the file or across a gap.
    fn at(&self, t: Timestamp) -> Option<[f64; 2]> {
        let h = t.duration_since(self.start).as_secs_f64() / 3600.0;
        if h < 0.0 {
            return None;
        }
        let i = h.floor() as usize;
        // The last hour holds for the hour after it.
        let a = self.hours.get(i)?;
        let b = self.hours.get(i + 1).unwrap_or(a);
        let w = h.fract();
        let v = [a[0] + w * (b[0] - a[0]), a[1] + w * (b[1] - a[1])];
        v.iter().all(|x| x.is_finite()).then_some(v)
    }

    /// The weather as probcast covariates on the 15-minute grid, `temperature` (°C) and
    /// `radiation` (W/m²). FeederBW's weather carries no publication time: every value counts as
    /// known from the file's first hour, which is an upper bound for every model that reads it.
    pub(crate) fn covariates(&self) -> probcast::Result<Covariates> {
        let quarters = (self.hours.len() + 1) * 4;
        let (mut temperature, mut radiation) = (Vec::with_capacity(quarters), Vec::with_capacity(quarters));
        for q in 0..quarters {
            let start = self.start.checked_add(jiff::SignedDuration::from_mins(i64::from(STEP) * q as i64))?;
            let Some([t, g]) = self.at(start) else { continue };
            temperature.push(Reading { start, published_at: self.start, value: t });
            radiation.push(Reading { start, published_at: self.start, value: g });
        }
        Covariates::new([("temperature", Publications::new(temperature)?), ("radiation", Publications::new(radiation)?)])
    }
}

/// The profile corrected for what it cannot know: by least squares over its own median errors on
/// up to the last `FIT_DAYS` fully metered days, an offset, how the morning's error before the cutoff
/// persists, and per six-hour block of the day kW per K of temperature departure and kW per
/// 100 W/m² of radiation departure. The day's quantiles move by the fit. Ten coefficients a
/// planner can read, refitted every day; no learned weights.
#[derive(Default)]
pub(crate) struct WithWeather {
    /// The profile's medians for a past day depend only on that day's cutoff: computed once. What
    /// was metered depends on the caller's cutoff and is read each time.
    medians: Cache<Option<std::sync::Arc<Medians>>>,
    /// A day's weather departures, computed once: the bench's weather is all published before the
    /// first issue (`Weather::covariates`), so what a task may read of it does not depend on the
    /// issue. A task that reads no weather (a stress run's) bypasses the cache.
    departures: Cache<std::sync::Arc<Departures>>,
}

/// Per date, computed once per series.
type Cache<T> = std::sync::Mutex<std::collections::BTreeMap<Date, T>>;
/// A past day and the profile's median per quarter hour.
type Medians = (Day, Vec<f64>);
/// Temperature and radiation departure per quarter hour.
type Departures = Vec<Option<[f64; 2]>>;
/// A training quarter hour: its slot, features and the profile's error.
type Sample = (usize, [f64; PARAMS], f64);

/// Six-hour blocks of the local day the weather coefficients vary over.
const BLOCKS: usize = 4;
const PARAMS: usize = 2 + 2 * BLOCKS;

/// A day's profile medians and what was metered.
struct Seen {
    medians: Vec<f64>,
    observed: Vec<f64>,
}

impl WithWeather {
    fn seen(&self, task: &Task<'_>, date: Date) -> Option<(Day, Seen)> {
        let cached = {
            let mut cache = self.medians.lock().ok()?;
            cache.entry(date).or_insert_with(|| Self::medians(task, date).map(std::sync::Arc::new)).clone()?
        };
        let (day, medians) = (cached.0.clone(), cached.1.clone());
        let observed = task.history.on(&day);
        Some((day, Seen { medians, observed }))
    }

    fn medians(task: &Task<'_>, date: Date) -> Option<(Day, Vec<f64>)> {
        let day = Day::range(date, date, task.day.tz(), STEP).ok()?.into_iter().next()?;
        let mid = task.levels.iter().position(|l| (l - 0.5).abs() < 1e-9)?;
        let past = CUTOFF.task(task.history, &day, task.levels).ok()?;
        let q = Profile.forecast(&past).ok()?;
        Some((day, q.rows().map(|r| r.get(mid).copied().unwrap_or(f64::NAN)).collect()))
    }

    /// The profile's mean error on `day` before the cutoff of the day after it: what an issuer
    /// at 10:00 sees of today's anomaly.
    fn morning(day: &Day, seen: &Seen) -> Option<f64> {
        let cutoff = CUTOFF.issued_at(&Day::range(day.date().tomorrow().ok()?, day.date().tomorrow().ok()?, day.tz(), STEP).ok()?.into_iter().next()?).ok()?;
        let errors: Vec<f64> =
            day.starts().zip(seen.observed.iter().zip(&seen.medians)).filter(|(t, _)| *t < cutoff).map(|(_, (y, m))| y - m).filter(|e| e.is_finite()).collect();
        (errors.len() >= 8).then(|| errors.iter().sum::<f64>() / errors.len() as f64)
    }

    /// How the weather at each quarter hour of `day` differs from its mean at the same local time
    /// on the days the profile reads for `day`: what the profile, built from those days, cannot
    /// know. Only weather available at the task's issue is read.
    fn departures(&self, task: &Task<'_>, day: &Day) -> std::sync::Arc<Departures> {
        if !task.covariates {
            return std::sync::Arc::new(Self::depart(task, day));
        }
        let mut cache = self.departures.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        cache.entry(day.date()).or_insert_with(|| std::sync::Arc::new(Self::depart(task, day))).clone()
    }

    fn depart(task: &Task<'_>, day: &Day) -> Departures {
        let at = |t: Timestamp| Some([task.covariate("temperature", t)?, task.covariate("radiation", t)?]);
        let lag_days: Vec<Vec<Timestamp>> = lags(day.date())
            .into_iter()
            .filter_map(|k| {
                let d = day.date().checked_sub(jiff::Span::new().days(k)).ok()?;
                let lag = Day::range(d, d, day.tz(), STEP).ok()?.into_iter().next()?;
                (lag.len() == day.len()).then(|| lag.starts().collect())
            })
            .collect();
        day.starts()
            .enumerate()
            .map(|(i, t)| {
                let now = at(t)?;
                let seen: Vec<[f64; 2]> = lag_days.iter().filter_map(|l| at(*l.get(i)?)).collect();
                let n = seen.len() as f64;
                (n > 0.0).then(|| {
                    let [t, g] = seen.iter().fold([0.0, 0.0], |[t, g], [a, b]| [t + a, g + b]);
                    [now[0] - t / n, now[1] - g / n]
                })
            })
            .collect()
    }

    fn row(departures: &[Option<[f64; 2]>], len: usize, i: usize, morning: f64) -> Option<[f64; PARAMS]> {
        let [dt, dg] = (*departures.get(i)?)?;
        let block = (i * BLOCKS / len.max(1)).min(BLOCKS - 1);
        let mut x = [0.0; PARAMS];
        x[0] = 1.0;
        x[1] = morning;
        if let Some([t, g]) = x.get_mut(2 + 2 * block..4 + 2 * block).and_then(|s| <&mut [f64; 2]>::try_from(s).ok()) {
            *t = dt;
            *g = dg / 100.0;
        }
        Some(x)
    }

    /// The coefficients, and per training quarter hour its slot, features and the profile's error.
    fn fit(&self, task: &Task<'_>) -> Option<([f64; PARAMS], Vec<Sample>)> {
        let mut rows: Vec<Sample> = Vec::new();
        let mut xtx = [[0.0_f64; PARAMS]; PARAMS];
        let mut xty = [0.0_f64; PARAMS];
        let target = task.day.date();
        for k in 2..FIT_DAYS + 2 {
            let Ok(d) = target.checked_sub(jiff::Span::new().days(k)) else { continue };
            let (Some(now), Some(before)) = (self.seen(task, d), d.yesterday().ok().and_then(|y| self.seen(task, y))) else {
                continue;
            };
            let ((day, seen), (before, seen_before)) = (&now, &before);
            let Some(morning) = Self::morning(before, seen_before) else { continue };
            let departures = self.departures(task, day);
            for (i, (y, m)) in seen.observed.iter().zip(&seen.medians).enumerate() {
                let Some(x) = Self::row(&departures, day.len(), i, morning) else { continue };
                if !(y - m).is_finite() {
                    continue;
                }
                for (r, xr) in xtx.iter_mut().zip(x) {
                    for (c, xc) in r.iter_mut().zip(x) {
                        *c += xr * xc;
                    }
                }
                for (t, xr) in xty.iter_mut().zip(x) {
                    *t += xr * (y - m);
                }
                rows.push((i, x, y - m));
            }
        }
        solve(xtx, xty).map(|b| (b, rows))
    }
}

impl Forecaster for WithWeather {
    fn name(&self) -> &str {
        "fms-weather"
    }

    fn forecast(&self, task: &Task<'_>) -> probcast::Result<Quantiles> {
        let none = |why: String| probcast::Error::no_forecast(self.name(), task.day, why);
        let base = Profile.forecast(task)?;
        let mid = task.levels.iter().position(|l| (l - 0.5).abs() < 1e-9).ok_or_else(|| none("no median level".into()))?;
        let (beta, training) = self.fit(task).ok_or_else(|| none("too little weather and load to fit".into()))?;
        // What the corrected median still missed, by slot: its spread is the forecast's.
        let residual = |x: &[f64; PARAMS], e: f64| e - x.iter().zip(beta).map(|(x, b)| x * b).sum::<f64>();
        let levels: Vec<f64> = task.levels.iter().collect();
        let yesterday = task.day.date().yesterday().map_err(|e| none(e.to_string()))?;
        let morning =
            self.seen(task, yesterday).and_then(|(day, seen)| Self::morning(&day, &seen)).ok_or_else(|| none("nothing metered on the issue day".into()))?;
        let departures = self.departures(task, task.day);
        let mut rows = Vec::with_capacity(task.day.len());
        for (i, row) in base.rows().enumerate() {
            let x = Self::row(&departures, task.day.len(), i, morning).ok_or_else(|| none(format!("no weather for quarter hour {i}")))?;
            let shift: f64 = x.iter().zip(beta).map(|(x, b)| x * b).sum();
            let center = row.get(mid).copied().unwrap_or(f64::NAN) + shift;
            let mut near: Vec<f64> =
                training.iter().filter(|(j, _, _)| j.abs_diff(i) <= POOL).map(|(_, x, e)| residual(x, *e)).filter(|r| r.is_finite()).collect();
            near.sort_by(f64::total_cmp);
            rows.push(levels.iter().map(|l| center + quantile7(&near, *l)).collect::<Vec<f64>>());
        }
        Quantiles::from_rows(task.levels.clone(), rows)
    }
}

/// Solves the normal equations by Gaussian elimination with partial pivoting and a small ridge,
/// so a block without radiation (night) stays well posed; `None` when it is singular.
#[expect(clippy::indexing_slicing, reason = "every index runs below N")]
fn solve<const N: usize>(mut m: [[f64; N]; N], mut y: [f64; N]) -> Option<[f64; N]> {
    let scale = (0..N).map(|i| m[i][i]).fold(0.0_f64, f64::max).max(1.0);
    for (i, row) in m.iter_mut().enumerate().skip(1) {
        row[i] += 1e-6 * scale;
    }
    for col in 0..N {
        let pivot = (col..N).max_by(|a, b| m[*a][col].abs().total_cmp(&m[*b][col].abs()))?;
        if m[pivot][col].abs() < 1e-12 {
            return None;
        }
        m.swap(col, pivot);
        y.swap(col, pivot);
        for r in col + 1..N {
            let f = m[r][col] / m[col][col];
            for c in col..N {
                m[r][c] -= f * m[col][c];
            }
            y[r] -= f * y[col];
        }
    }
    let mut x = [0.0; N];
    for r in (0..N).rev() {
        let s: f64 = (r + 1..N).map(|c| m[r][c] * x[c]).sum();
        x[r] = (y[r] - s) / m[r][r];
    }
    x.iter().all(|v| v.is_finite()).then_some(x)
}

/// Reads `timestamp_utc,temperature_c,radiation_w_m2`, hourly and increasing.
pub(crate) fn read_weather(path: &Path) -> Result<Weather, String> {
    let text = crate::bench::read_bounded(path)?;
    let mut lines = text.lines().enumerate();
    if lines.next().map(|(_, l)| l.trim()) != Some("timestamp_utc,temperature_c,radiation_w_m2") {
        return Err(format!("{}:1: expected the header timestamp_utc,temperature_c,radiation_w_m2", path.display()));
    }
    let mut start: Option<Timestamp> = None;
    let mut hours: Vec<[f64; 2]> = Vec::new();
    for (i, line) in lines.filter(|(_, l)| !l.trim().is_empty()) {
        let at = |what: &str| format!("{}:{}: {what}", path.display(), i + 1);
        let f: Vec<&str> = line.trim().split(',').collect();
        let [t, temp, rad] = f.as_slice() else { return Err(at("expected three fields")) };
        let t: Timestamp = t.parse().map_err(|e| at(&format!("timestamp: {e}")))?;
        let v = [temp.parse::<f64>().map_err(|_| at("temperature_c is not a number"))?, rad.parse::<f64>().map_err(|_| at("radiation_w_m2 is not a number"))?];
        if !v.iter().all(|x| x.is_finite()) || !(-60.0..=60.0).contains(&v[0]) || !(0.0..=1500.0).contains(&v[1]) {
            return Err(at("temperature must lie in −60…60 °C and radiation in 0…1500 W/m²"));
        }
        let s = *start.get_or_insert(t);
        let secs = t.duration_since(s).as_secs();
        if secs % 3600 != 0 {
            return Err(at("not on the hourly grid of the first row"));
        }
        let idx = usize::try_from(secs / 3600).map_err(|_| at("before the first row"))?;
        if idx < hours.len() {
            return Err(at("not after the previous row"));
        }
        if idx >= MAX_SLOTS / 4 {
            return Err(at("more than four years after the first row"));
        }
        hours.resize(idx, [f64::NAN, f64::NAN]);
        hours.push(v);
    }
    let start = start.ok_or_else(|| format!("{}: no rows", path.display()))?;
    Ok(Weather { start, hours })
}

/// Public holidays in Baden-Württemberg (FeederBW is Netze BW's) within the benchmark's reach;
/// they load a feeder like a Sunday.
fn holiday(d: Date) -> bool {
    [(1, 1), (1, 6), (12, 25), (12, 26)].contains(&(d.month(), d.day()))
}

fn kind(d: Date) -> u8 {
    match d.weekday() {
        _ if holiday(d) => 2,
        Weekday::Saturday => 1,
        Weekday::Sunday => 2,
        _ => 0,
    }
}

/// The days back the profile reads for `target`: the same kind within the lookback. Saturdays
/// alone are few: they borrow from Sundays when fewer than three are found.
fn lags(target: Date) -> Vec<i32> {
    let kind_of = |k: i32| target.checked_sub(jiff::Span::new().days(k)).map(kind).ok();
    let mut lags: Vec<i32> = (1..=LOOKBACK).filter(|k| kind_of(*k) == Some(kind(target))).collect();
    if kind(target) == 1 && lags.len() < 3 {
        lags.extend((1..=LOOKBACK).filter(|k| kind_of(*k) == Some(2)));
    }
    lags
}

/// fms's calendar profile.
pub(crate) struct Profile;

impl Forecaster for Profile {
    fn name(&self) -> &str {
        "fms-profile"
    }

    fn forecast(&self, task: &Task<'_>) -> probcast::Result<Quantiles> {
        let lags = lags(task.day.date());
        let past: Vec<Vec<f64>> = lags.iter().map(|k| task.history.lagged(task.day, *k)).collect();
        let levels: Vec<f64> = task.levels.iter().collect();
        let n = task.day.len();
        let median = |i: usize| {
            let mut v: Vec<f64> = past.iter().filter_map(|d| d.get(i).copied()).filter(|x| x.is_finite()).collect();
            v.sort_by(f64::total_cmp);
            quantile7(&v, 0.5)
        };
        let medians: Vec<f64> = (0..n).map(median).collect();
        let rows: Vec<Vec<f64>> = (0..n)
            .map(|i| {
                // The location is the quarter hour's own median, so the peak stays sharp; the
                // spread is that of every past day's deviation from its slot's median within an
                // hour around it: five times the samples, so the outer deciles are estimated.
                let near = i.saturating_sub(POOL)..(i + POOL + 1).min(n);
                let mut dev: Vec<f64> = past
                    .iter()
                    .flat_map(|d| near.clone().filter_map(|j| Some(d.get(j).copied()? - medians.get(j).copied()?)))
                    .filter(|x| x.is_finite())
                    .collect();
                dev.sort_by(f64::total_cmp);
                let m = medians.get(i).copied().unwrap_or(f64::NAN);
                levels.iter().map(|p| m + quantile7(&dev, *p)).collect()
            })
            .collect();
        if rows.iter().any(|r| r.iter().any(|x| !x.is_finite())) {
            return Err(probcast::Error::no_forecast(self.name(), task.day, "fewer than one day of the same kind in the last four weeks"));
        }
        Quantiles::from_rows(task.levels.clone(), rows)
    }
}

/// Hyndman & Fan type 7 on sorted values; NaN when empty.
fn quantile7(sorted: &[f64], p: f64) -> f64 {
    let n = sorted.len();
    if n == 0 {
        return f64::NAN;
    }
    let h = (n - 1) as f64 * p;
    let (lo, hi) = (h.floor() as usize, h.ceil() as usize);
    let (a, b) = (sorted.get(lo).copied().unwrap_or(f64::NAN), sorted.get(hi).copied().unwrap_or(f64::NAN));
    a + (h - lo as f64) * (b - a)
}

/// The longest load file the bench reads: four years of quarter hours.
const MAX_SLOTS: usize = 4 * 366 * 96;

/// A load file on the 15-minute grid: (start, values with NaN where a quarter hour is missing).
fn read_load(path: &Path) -> Result<(Timestamp, Vec<f64>), String> {
    let text = crate::bench::read_bounded(path)?;
    let mut lines = text.lines().enumerate();
    if lines.next().map(|(_, l)| l.trim()) != Some("timestamp_utc,p_kw") {
        return Err(format!("{}:1: expected the header timestamp_utc,p_kw", path.display()));
    }
    let mut start: Option<Timestamp> = None;
    let mut values: Vec<f64> = Vec::new();
    for (i, line) in lines.filter(|(_, l)| !l.trim().is_empty()) {
        let at = |what: &str| format!("{}:{}: {what}", path.display(), i + 1);
        let (t, p) = line.trim().split_once(',').ok_or_else(|| at("expected timestamp_utc,p_kw"))?;
        let t: Timestamp = t.parse().map_err(|e| at(&format!("timestamp: {e}")))?;
        let p: f64 = p.parse().map_err(|_| at("p_kw is not a number"))?;
        if !p.is_finite() {
            return Err(at("p_kw must be finite"));
        }
        let s = *start.get_or_insert(t);
        let secs = t.duration_since(s).as_secs();
        if secs % (i64::from(STEP) * 60) != 0 {
            return Err(at("not on the 15-minute grid of the first row"));
        }
        let idx = usize::try_from(secs / (i64::from(STEP) * 60)).map_err(|_| at("before the first row"))?;
        if idx < values.len() {
            return Err(at("not after the previous row"));
        }
        if idx >= MAX_SLOTS {
            return Err(at("more than four years after the first row"));
        }
        values.resize(idx, f64::NAN);
        values.push(p);
    }
    let start = start.ok_or_else(|| format!("{}: no rows", path.display()))?;
    Ok((start, values))
}

/// An open model's forecasts: `issued_at,target_utc,q0.1,…,q0.9`, one row per quarter hour.
fn read_open_model(path: &Path, name: &str, days: &[Day], levels: &Levels) -> Result<Archive, String> {
    let text = crate::bench::read_bounded(path)?;
    let mut lines = text.lines().enumerate();
    let header: Vec<String> = levels.iter().map(|p| format!("q{p}")).collect();
    let want = format!("issued_at,target_utc,{}", header.join(","));
    if lines.next().map(|(_, l)| l.trim().to_owned()) != Some(want.clone()) {
        return Err(format!("{}:1: expected the header {want}", path.display()));
    }
    let mut by_target: std::collections::BTreeMap<Timestamp, (Timestamp, Vec<f64>)> = std::collections::BTreeMap::new();
    for (i, line) in lines.filter(|(_, l)| !l.trim().is_empty()) {
        let at = |what: &str| format!("{}:{}: {what}", path.display(), i + 1);
        let f: Vec<&str> = line.trim().split(',').collect();
        let (Some(issued), Some(target), Some(rest)) = (f.first(), f.get(1), f.get(2..)) else {
            return Err(at("expected issued_at,target_utc and the quantiles"));
        };
        if rest.len() != header.len() {
            return Err(at(&format!("expected {} fields", 2 + header.len())));
        }
        let issued: Timestamp = issued.parse().map_err(|e| at(&format!("issued_at: {e}")))?;
        let target: Timestamp = target.parse().map_err(|e| at(&format!("target_utc: {e}")))?;
        let q = rest.iter().map(|x| x.parse::<f64>().map_err(|_| at("a quantile is not a number"))).collect::<Result<Vec<_>, _>>()?;
        if q.iter().zip(q.iter().skip(1)).any(|(a, b)| a > b) || q.iter().any(|x| !x.is_finite()) {
            return Err(at("quantiles must be finite and not decreasing"));
        }
        if by_target.insert(target, (issued, q)).is_some() {
            return Err(at("a second forecast for the same target_utc"));
        }
    }
    let mut archive = Archive::new(name);
    for day in days {
        let rows: Option<Vec<(Timestamp, Vec<f64>)>> = day.starts().map(|t| by_target.get(&t).cloned()).collect();
        let Some(rows) = rows else { continue };
        let issued = rows.iter().map(|(i, _)| *i).max().unwrap_or(day.start());
        if issued > CUTOFF.issued_at(day).map_err(|e| e.to_string())? {
            return Err(format!("{}: the forecast of {} was issued after the cutoff (10:00 the day before)", path.display(), day.date()));
        }
        let q = Quantiles::from_rows(levels.clone(), rows.into_iter().map(|(_, q)| q)).map_err(|e| e.to_string())?;
        archive.add(day, issued, q).map_err(|e| e.to_string())?;
    }
    Ok(archive)
}

/// Peak alarms as Kaas et al. (2026, arXiv 2607.01966) score them: the hour's rolling mean above
/// 40 % of the feeder's largest observed load.
const ALARM: (u16, f64) = (60, 0.4);

/// True, false and missed alarms.
type Alarms = (usize, usize, usize);

/// Pooled consumption alarms of one model over every feeder: (median, 90 % quantile), as
/// (true, false, missed) alarms, and the hour windows left out for a missing quarter hour. `None`
/// when a feeder has a day without the model's forecast.
fn alarms(board: &Board, series: &[String], model: &str) -> Option<([Alarms; 2], usize)> {
    let mut sum = [(0, 0, 0); 2];
    let mut skipped = 0;
    for s in series {
        let reports = [board.median_peak_classification(s, model).ok()?, board.peak_classification(s, model).ok()?];
        skipped += reports[0].skipped_windows;
        for (acc, r) in sum.iter_mut().zip(reports) {
            *acc = (acc.0 + r.consumer.tp, acc.1 + r.consumer.fp, acc.2 + r.consumer.fn_);
        }
    }
    Some((sum, skipped))
}

/// F1 = 2 TP / (2 TP + FP + FN); `None` when there was nothing to alarm on and no alarm.
fn f1((tp, fp, missed): Alarms) -> Option<f64> {
    let d = 2 * tp + fp + missed;
    (d > 0).then(|| (2 * tp) as f64 / d as f64)
}

pub(crate) fn run(
    loads: &[std::path::PathBuf],
    open_model: &[std::path::PathBuf],
    weather: &[std::path::PathBuf],
    json: bool,
    st: &Style,
) -> Result<ExitCode, String> {
    if !open_model.is_empty() && open_model.len() != loads.len() {
        return Err("give one --open-model file per --load file, in the same order".into());
    }
    if !weather.is_empty() && weather.len() != loads.len() {
        return Err("give one --weather file per --load file, in the same order".into());
    }
    let levels = Levels::deciles();
    let tz = berlin();
    // With an open model, it is the reference: fms's relative score and its interval say whether
    // fms beats it, loses to it, or cannot be told apart from it on these days.
    let alarm = PeakClassification::new(ALARM.0, ALARM.1).and_then(|m| m.with_tails(0.1, 0.9)).map_err(|e| e.to_string())?;
    let board = Board::new().with_peak_classification(alarm);
    let mut board = if open_model.is_empty() { board } else { board.with_reference("open-model") };
    let mut span: Option<(Date, Date)> = None;
    let mut uncalibrated = 0usize;
    let loaded: Vec<(String, Timestamp, Vec<f64>)> = loads
        .iter()
        .map(|p| {
            let name = p.file_stem().and_then(|s| s.to_str()).unwrap_or("feeder").trim_end_matches("-15min").to_owned();
            read_load(p).map(|(s, v)| (name, s, v))
        })
        .collect::<Result<_, _>>()?;
    for (k, (name, start, values)) in loaded.iter().enumerate() {
        let history = Series::new(*start, STEP, values).map_err(|e| e.to_string())?;
        let first = tz.to_datetime(*start).date().checked_add(jiff::Span::new().days(WARMUP)).map_err(|e| e.to_string())?;
        let end = start.checked_add(jiff::SignedDuration::from_mins(i64::from(STEP) * values.len() as i64)).map_err(|e| e.to_string())?;
        let last = tz.to_datetime(end).date().yesterday().map_err(|e| e.to_string())?;
        if last < first {
            return Err(format!("{name}: {} days of history; the bench needs more than {WARMUP}", values.len() / 96));
        }
        span = Some(span.map_or((first, last), |(a, b)| (a.min(first), b.max(last))));
        let days = Day::range(first, last, &tz, STEP).map_err(|e| e.to_string())?;
        let open = match open_model.get(k) {
            Some(p) => Some(read_open_model(p, "open-model", &days, &levels)?),
            None => None,
        };
        // The window every model has: the warm-up. Five weeks hold five Saturdays and at least five
        // Sundays or holidays, so the calendar baseline forecasts every scored day.
        let calendar = CalendarClimatology::new(kind).with_window(WARMUP as i32, CALENDAR_MIN).map_err(|e| e.to_string())?;
        let covariates = weather.get(k).map(|p| read_weather(p)?.covariates().map_err(|e| e.to_string())).transpose()?;
        let with_weather = WithWeather::default();
        let inner: &dyn Forecaster = if covariates.is_some() { &with_weather } else { &Profile };
        // fms's forecast: the profile, corrected for the weather when it is given, recalibrated.
        let conformal = Conformal::new(inner, CALIBRATION.0)
            .and_then(|c| c.within(CALIBRATION.1))
            .and_then(|c| c.with_min_observed(MIN_OBSERVED))
            .and_then(|c| c.tracked(TRACKING))
            .map_err(|e| e.to_string())?;
        let named = Fallback { calibrated: &conformal, raw: inner, fell_back: std::cell::Cell::new(0) };
        let mut models: Vec<&dyn Forecaster> = vec![&Profile, &calendar];
        models.extend(CUTOFF.baselines().iter().map(|b| b as &dyn Forecaster));
        // With weather, every model that reads it sees what was available at its issue, and Hong's
        // vanilla regression is the weather baseline to beat: with month terms on a year of history,
        // pooled across months on less (as probcast advises: a month it has barely seen extrapolates).
        let hong: &dyn Forecaster = if values.len() >= 365 * 96 { &Vanilla } else { &PooledVanilla };
        let bound = covariates.as_ref().map(|c| (c.bind(&named), c.bind(hong)));
        match &bound {
            Some((fms, hong)) => models.extend([fms as &dyn Forecaster, hong as &dyn Forecaster]),
            None => models.push(&named),
        }
        if let Some(o) = &open {
            models.push(o);
        }
        board.run(name, &models, history, &days, &levels, CUTOFF).map_err(|e| e.to_string())?;
        uncalibrated += named.fell_back.get();
    }
    let ranking = board.rank(Metric::Wis).map_err(|e| e.to_string())?;
    // A congestion request turns on the day's peak: the median's error at the observed maximum,
    // ranked with the same pairing and interval as WIS.
    let peaks = board.rank(Metric::PeakAtObserved).map_err(|e| e.to_string())?;
    let feeders: Vec<String> = loaded.iter().map(|(n, _, _)| n.clone()).collect();
    let alarm_of = |m: &str| alarms(&board, &feeders, m);
    let skipped = ranking.rows.iter().find_map(|r| alarm_of(&r.model)).map_or(0, |(_, s)| s);
    let open_given = !open_model.is_empty();
    let place = |m: &str| ranking.rows.iter().position(|r| r.model == m);
    let fms = |r: &probcast::Ranking| r.rows.iter().find(|r| r.model == "fms").and_then(|r| r.relative);
    // Beats: the whole 95 % interval of loss(fms) / loss(open model) below 1; loses: above 1.
    let verdict = |e: Option<probcast::Estimate>| match (e, open_given) {
        (Some(e), true) if e.high.is_some_and(|h| h < 1.0) => "beats",
        (Some(e), true) if e.low.is_some_and(|l| l > 1.0) => "loses",
        (Some(_), true) => "no-significant-difference",
        (None, true) => "not-scored",
        _ => "not-run",
    };
    let (relative, relative_peak) = (fms(&ranking), fms(&peaks));
    let (versus, versus_peak) = (verdict(relative), verdict(relative_peak));
    let coverage_80 = |r: &probcast::Row| r.coverage.iter().find(|c| (c.nominal - 0.8).abs() < 1e-9).map(|c| c.coverage);
    let fms_beats_open = versus == "beats";
    let fms_first = place("fms") == Some(0);
    if json {
        let doc = serde_json::json!({
            "metric": "WIS",
            "cutoff": "metered@10:00, the day before",
            "span": span.map(|(a, b)| format!("{a}/{b}")),
            "ranking": ranking.rows.iter().map(|r| serde_json::json!({
                "model": r.model, "days": r.days, "failed": r.failed,
                "relative": r.relative.as_ref().map(|e| e.value), "skill": r.skill, "calibration": r.calibration,
                "coverage_80": coverage_80(r),
            })).collect::<Vec<_>>(),
            "failures": ranking.failures.iter().map(|f| serde_json::json!({
                "series": f.series, "model": f.model, "day": f.day.to_string(), "why": f.error.to_string(),
            })).collect::<Vec<_>>(),
            "peak": peaks.rows.iter().map(|r| serde_json::json!({
                "model": r.model, "days": r.days, "mean_kw": r.mean, "relative": r.relative.as_ref().map(|e| e.value),
            })).collect::<Vec<_>>(),
            "uncalibrated_days": uncalibrated,
            "peak_alarms": {
                "window_minutes": ALARM.0, "threshold_share": ALARM.1, "skipped_windows": skipped,
                "models": ranking.rows.iter().map(|r| {
                    let side = |c: (usize, usize, usize)| serde_json::json!({"f1": f1(c), "true": c.0, "false": c.1, "missed": c.2});
                    serde_json::json!({"model": r.model, "scored": alarm_of(&r.model).is_some(),
                        "median": alarm_of(&r.model).map(|([m, _], _)| side(m)), "q90": alarm_of(&r.model).map(|([_, u], _)| side(u))})
                }).collect::<Vec<_>>(),
            },
            "open_model": if open_given {
                let est = |e: Option<probcast::Estimate>| e.map(|e| serde_json::json!({"value": e.value, "low": e.low, "high": e.high}));
                serde_json::json!({"given": true, "fms_beats_it": fms_beats_open, "verdict": versus, "relative_wis": est(relative),
                    "peak_verdict": versus_peak, "relative_peak": est(relative_peak)})
            } else {
                serde_json::json!({"given": false})
            },
            "weather": !weather.is_empty(),
        });
        println!("{}", serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())?);
    } else {
        let (a, b) = span.unwrap_or((date(1970, 1, 1), date(1970, 1, 1)));
        println!("{}", st.bold(&format!("Feeder load forecast · day-ahead, issued 10:00 · {a} to {b} · {} feeders · probcast", ranking.series)));
        println!(
            "{}",
            st.dim(&format!(
                "Loss relative to {} (lower is better; 95 % interval from {} paired day resamples). WIS over deciles; peak: the median's error at the observed daily maximum.{}",
                ranking.reference,
                ranking.resamples,
                " Alarm F1: hours above 40 % of the feeder's maximum, alarmed by the median / the 90 % quantile (higher is better)."
            ))
        );
        println!();
        let alarm_head = format!("  {:>11}", "alarm F1");
        println!("{}", st.dim(&format!("  {:<22} {:>5}  {:<21}  {:<21}{alarm_head}  {:>9}", "model", "days", "WIS", "peak error", "80 % cover")));
        let cell = |e: Option<probcast::Estimate>| e.map_or_else(|| "–".to_owned(), |e| e.to_string());
        for r in &ranking.rows {
            let peak = peaks.rows.iter().find(|p| p.model == r.model).and_then(|p| p.relative);
            let score = |c| f1(c).map_or_else(|| "–".to_owned(), |f| format!("{f:.2}"));
            let alarm = match alarm_of(&r.model) {
                None => format!("  {:>11}", "–"),
                Some(([m, u], _)) => format!("  {:>11}", format!("{} / {}", score(m), score(u))),
            };
            let line = format!(
                "  {:<22} {:>5}  {:<21}  {:<21}{}  {:>9}",
                r.model,
                r.days,
                cell(r.relative),
                cell(peak),
                alarm,
                coverage_80(r).map_or_else(|| "–".to_owned(), |c| format!("{:.0} %", c * 100.0))
            );
            println!("{}", if r.model == "fms" { st.bold(&line) } else { line });
        }
        let mut failed: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
        for f in &ranking.failures {
            *failed.entry(f.model.as_str()).or_default() += 1;
        }
        if !failed.is_empty() {
            let list = failed.iter().map(|(m, n)| format!("{m} {n}")).collect::<Vec<_>>().join(", ");
            println!("{}", st.dim(&format!("  Feeder-days not forecast: {list}. --json gives each reason.")));
        }
        if skipped > 0 {
            println!("{}", st.dim(&format!("  Alarm F1 leaves out {skipped} hour windows with a missing quarter hour.")));
        }
        let partial: usize = peaks.rows.first().map_or(0, |r| r.audit.iter().map(|a| a.incomplete_truth).sum());
        if uncalibrated > 0 {
            println!(
                "{}",
                st.dim(&format!(
                    "  fms forecast {uncalibrated} feeder-days without recalibration: fewer than {} complete days in the last {}.",
                    CALIBRATION.0, CALIBRATION.1
                ))
            );
        }
        if partial > 0 {
            println!("{}", st.dim(&format!("  Peak scores leave out {partial} feeder-days with a missing quarter hour.")));
        }
        println!();
        if open_given {
            let say = |what: &str, v: &str, e: Option<probcast::Estimate>| {
                let r = e.map_or_else(String::new, |e| format!(" ({what} relative to it {e})"));
                match v {
                    "beats" => st.good(&format!("fms beats the open model{r}.")),
                    "loses" => st.bad(&format!("fms does not beat the open model: it loses{r}.")),
                    "not-scored" => {
                        // probcast's audit says, per feeder, why no loss ratio exists.
                        let why: Vec<String> = ranking
                            .rows
                            .iter()
                            .find(|r| r.model == "fms")
                            .into_iter()
                            .flat_map(|r| &r.audit)
                            .filter_map(|a| a.reason.map(|reason| format!("{}: {reason}", a.series)))
                            .collect();
                        let why = if why.is_empty() { "see the feeder-days not forecast above".to_owned() } else { why.join("; ") };
                        st.bad(&format!("fms is not scored against the open model ({why})."))
                    }
                    _ => st.bad(&format!("fms does not beat the open model: no significant difference{r}.")),
                }
            };
            println!("{}", say("WIS", versus, relative));
            println!("At the daily peak: {}", say("peak error", versus_peak, relative_peak));
        } else {
            println!(
                "{}",
                st.dim(
                    "No open model's forecasts given (--open-model): the baseline to beat is not run. scripts/chronos-baseline.py writes them for Chronos-2."
                )
            );
        }
        println!(
            "{}",
            st.dim(&if weather.is_empty() {
                "No weather (--weather): AI20 names forecast weather as the input that decides. Holidays: Baden-Württemberg's.".to_owned()
            } else {
                "Weather: FeederBW's DWD ICON at 1–3 h lead, better than a day-ahead forecast would be; an upper bound for every model that reads it. vanilla: Hong's weather regression (pooled-vanilla, without month terms, on less than a year). Holidays: Baden-Württemberg's.".to_owned()
            })
        );
        if !fms_first {
            println!("{}", st.dim("fms is not first on this board."));
        }
    }
    Ok(if open_given && !fms_beats_open { ExitCode::FAILURE } else { ExitCode::SUCCESS })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    #[test]
    fn quantiles_are_type_7() {
        assert_eq!(quantile7(&[1.0, 2.0, 3.0, 4.0], 0.5), 2.5);
        assert_eq!(quantile7(&[1.0], 0.9), 1.0);
        assert!(quantile7(&[], 0.5).is_nan());
    }

    #[test]
    fn a_row_years_after_the_first_is_refused_before_it_is_allocated() {
        let dir = std::env::temp_dir().join(format!("fms-forecast-span-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("load.csv");
        std::fs::write(&file, "timestamp_utc,p_kw\n2024-01-01T00:00:00Z,1\n9999-01-01T00:00:00Z,1\n").unwrap();
        let err = read_load(&file).unwrap_err();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(err.contains(":3: more than four years"), "{err}");
    }

    /// One delivery day's deciles, issued at `issued`, as an open-model file; `bend` breaks one row.
    fn open_model_file(issued: &str, bend: Option<(usize, &str)>) -> (std::path::PathBuf, Vec<Day>) {
        let tz = berlin();
        let day = date(2025, 1, 10);
        let days = Day::range(day, day, &tz, STEP).unwrap();
        let mut text = String::from("issued_at,target_utc,q0.1,q0.2,q0.3,q0.4,q0.5,q0.6,q0.7,q0.8,q0.9\n");
        for (i, t) in days[0].starts().enumerate() {
            let row = match bend {
                Some((at, row)) if at == i => row.to_owned(),
                _ => format!("{issued},{t},1,2,3,4,5,6,7,8,9"),
            };
            text.push_str(&row);
            text.push('\n');
        }
        let dir =
            std::env::temp_dir().join(format!("fms-open-model-{}-{}", std::process::id(), text.len() ^ issued.len() ^ bend.map_or(0, |b| b.0 + b.1.len())));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("open.csv");
        std::fs::write(&file, text).unwrap();
        (file, days)
    }

    #[test]
    fn an_open_model_is_refused_when_it_saw_the_day_or_its_quantiles_cross() {
        let levels = Levels::deciles();
        let (ok, days) = open_model_file("2025-01-09T09:00:00Z", None);
        assert!(read_open_model(&ok, "open-model", &days, &levels).is_ok());
        // 10:00 Berlin is 09:00 UTC in January: a minute later it has seen more than fms.
        let (late, days) = open_model_file("2025-01-09T09:01:00Z", None);
        let err = read_open_model(&late, "open-model", &days, &levels).unwrap_err();
        assert!(err.contains("after the cutoff"), "{err}");
        let (crossing, days) = open_model_file("2025-01-09T09:00:00Z", Some((3, "2025-01-09T09:00:00Z,2025-01-09T23:45:00Z,1,2,3,4,5,4,7,8,9")));
        let err = read_open_model(&crossing, "open-model", &days, &levels).unwrap_err();
        assert!(err.contains(":5: quantiles must be finite and not decreasing"), "{err}");
        let (twice, days) = open_model_file("2025-01-09T09:00:00Z", Some((3, "2025-01-09T09:00:00Z,2025-01-09T23:00:00Z,1,2,3,4,5,6,7,8,9")));
        let err = read_open_model(&twice, "open-model", &days, &levels).unwrap_err();
        assert!(err.contains(":5: a second forecast"), "{err}");
    }

    #[test]
    fn weather_is_read_hourly_interpolated_and_refused_out_of_range() {
        let dir = std::env::temp_dir().join(format!("fms-weather-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("w.csv");
        std::fs::write(&file, "timestamp_utc,temperature_c,radiation_w_m2\n2025-01-01T00:00:00Z,0,0\n2025-01-01T01:00:00Z,4,100\n").unwrap();
        let w = read_weather(&file).unwrap();
        let t: Timestamp = "2025-01-01T00:15:00Z".parse().unwrap();
        assert_eq!(w.at(t), Some([1.0, 25.0]));
        // The last hour holds for the hour after it, and no longer.
        assert_eq!(w.at("2025-01-01T01:45:00Z".parse().unwrap()), Some([4.0, 100.0]));
        assert_eq!(w.at("2025-01-01T02:00:00Z".parse().unwrap()), None);
        std::fs::write(&file, "timestamp_utc,temperature_c,radiation_w_m2\n2025-01-01T00:00:00Z,80,0\n").unwrap();
        assert!(read_weather(&file).unwrap_err().contains(":2: temperature must lie"));
        std::fs::write(&file, "timestamp_utc,temperature_c,radiation_w_m2\n2025-01-01T00:00:00Z,0,0\n2025-01-01T00:30:00Z,0,0\n").unwrap();
        assert!(read_weather(&file).unwrap_err().contains(":3: not on the hourly grid"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// fms's weather correction reads only weather published by its issue: the same values
    /// published at the delivery day's midnight, after the 10:00 cutoff, give no forecast.
    #[test]
    fn the_weather_correction_reads_only_weather_published_by_its_issue() {
        let tz = berlin();
        let first = Day::new(date(2025, 1, 1), tz.clone(), STEP).unwrap();
        let values: Vec<f64> = (0..60 * 96).map(|i| 10.0 + f64::from(i % 96) / 10.0 + f64::from(i % 7)).collect();
        let history = Series::new(first.start(), STEP, &values).unwrap();
        let day = Day::new(date(2025, 2, 20), tz, STEP).unwrap();
        let levels = Levels::deciles();
        let task = CUTOFF.task(history, &day, &levels).unwrap();
        let weather = |late: bool| {
            let readings = |value: fn(usize) -> f64| {
                (0..60 * 96)
                    .map(|i| {
                        let start = first.start().checked_add(jiff::SignedDuration::from_mins(15 * i as i64)).unwrap();
                        let published_at = if late && start >= day.start() { day.start() } else { first.start() };
                        Reading { start, published_at, value: value(i) }
                    })
                    .collect::<Vec<_>>()
            };
            Covariates::new([
                ("temperature", Publications::new(readings(|i| (i % 96) as f64 / 20.0)).unwrap()),
                ("radiation", Publications::new(readings(|i| ((i % 96) as f64 - 48.0).abs())).unwrap()),
            ])
            .unwrap()
        };
        let (early, late) = (weather(false), weather(true));
        assert!(WithWeather::default().forecast(&task.with_covariates(&early)).is_ok());
        let err = WithWeather::default().forecast(&task.with_covariates(&late)).unwrap_err().to_string();
        assert!(err.contains("no weather for quarter hour"), "{err}");
    }

    #[test]
    fn a_feeder_with_a_gap_every_day_still_gets_fms_s_forecast() {
        let tz = berlin();
        let first = Day::new(date(2025, 1, 1), tz.clone(), STEP).unwrap();
        // A missing quarter hour on two days of three: the profile finds complete days of each
        // kind, but a Conformal that wants complete days finds too few (14 in the last 21).
        let values: Vec<f64> =
            (0..60 * 96).map(|i| if i % 96 == 40 && (i / 96) % 3 != 0 { f64::NAN } else { 10.0 + f64::from(i % 96) / 10.0 + f64::from(i % 7) }).collect();
        let history = Series::new(first.start(), STEP, &values).unwrap();
        let day = Day::new(date(2025, 2, 20), tz, STEP).unwrap();
        let levels = Levels::deciles();
        let task = CUTOFF.task(history, &day, &levels).unwrap();
        let conformal = Conformal::new(&Profile, CALIBRATION.0).and_then(|c| c.within(CALIBRATION.1)).unwrap();
        assert!(conformal.forecast(&task).is_err(), "probcast's Conformal needs complete days");
        let fms = Fallback { calibrated: &conformal, raw: &Profile, fell_back: std::cell::Cell::new(0) };
        assert_eq!(fms.forecast(&task).unwrap(), Profile.forecast(&task).unwrap());
        assert_eq!(fms.fell_back.get(), 1);
    }

    #[test]
    fn least_squares_recovers_a_known_line() {
        // y = 2 + 3·x over x = 0…3, as normal equations.
        let xs = [0.0, 1.0, 2.0, 3.0];
        let mut m = [[0.0; 2]; 2];
        let mut y = [0.0; 2];
        for x in xs {
            let r = [1.0, x];
            for i in 0..2 {
                for j in 0..2 {
                    m[i][j] += r[i] * r[j];
                }
                y[i] += r[i] * (2.0 + 3.0 * x);
            }
        }
        let [a, b] = solve(m, y).unwrap();
        assert!((a - 2.0).abs() < 1e-4 && (b - 3.0).abs() < 1e-4, "{a} {b}");
        assert!(solve([[0.0; 2]; 2], [1.0, 1.0]).is_none());
    }

    #[test]
    fn holidays_load_like_sundays() {
        assert_eq!(kind(date(2024, 12, 25)), 2);
        assert_eq!(kind(date(2025, 1, 6)), 2);
        assert_eq!(kind(date(2025, 1, 7)), 0);
        assert_eq!(kind(date(2025, 1, 11)), 1);
    }
}
