//! `fms bench forecast`: day-ahead feeder-head load forecasts scored with probcast against its
//! baselines and, when its forecasts are given, an open foundation model (AI20).
//!
//! fms's forecast (`fms`) is built in three layers, each deterministic and readable, as everything on the control path is:
//! 1. a calendar profile (`fms-profile`): for each quarter hour, the median of the same local time
//!    on the last four weeks' days of the same kind, widened by those days' deviations;
//! 2. a least-squares correction of the profile's own errors on up to the last eight weeks: an
//!    offset, how the errors of the issue day's morning, the last complete day and the last week
//!    persist, and with `--weather`, per six-hour block, kW per K and per 100 W/m² of departure from
//!    the weather its days had; its quantiles come from what the corrected median still missed;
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
/// Days back the correction fits on, where metered: two months, within one season.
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

/// Hourly weather as forecast (temperature, global radiation), linear in between, and when each
/// value was available.
#[derive(Debug)]
pub(crate) struct Weather {
    start: Timestamp,
    hours: Vec<Hour>,
}

/// One hour's temperature (°C), radiation (W/m²), and when both were available.
#[derive(Debug, Clone, Copy)]
struct Hour {
    values: [f64; 2],
    available: Timestamp,
}

impl Weather {
    /// Temperature (°C) and radiation (W/m²) at `t`, available once both hours around it are;
    /// `None` outside the file or across a gap.
    fn at(&self, t: Timestamp) -> Option<Hour> {
        let h = t.duration_since(self.start).as_secs_f64() / 3600.0;
        if h < 0.0 {
            return None;
        }
        let i = h.floor() as usize;
        // The last hour holds for the hour after it.
        let a = self.hours.get(i)?;
        let b = self.hours.get(i + 1).unwrap_or(a);
        let w = h.fract();
        // The hour before midnight belongs to the day it starts in: it holds rather than lean on the
        // next day's value, which comes out a day later.
        let b = if b.available > a.available { a } else { b };
        let (x, y) = (a.values, b.values);
        let v = [x[0] + w * (y[0] - x[0]), x[1] + w * (y[1] - x[1])];
        v.iter().all(|x| x.is_finite()).then_some(Hour { values: v, available: a.available })
    }

    /// The weather as probcast covariates on the 15-minute grid, `temperature` (°C) and
    /// `radiation` (W/m²), each published when it was available: probcast hides a value from any
    /// forecast issued earlier.
    pub(crate) fn covariates(&self) -> probcast::Result<Covariates> {
        let quarters = (self.hours.len() + 1) * 4;
        let (mut temperature, mut radiation) = (Vec::with_capacity(quarters), Vec::with_capacity(quarters));
        for q in 0..quarters {
            let start = self.start.checked_add(jiff::SignedDuration::from_mins(i64::from(STEP) * q as i64))?;
            let Some(Hour { values: [t, g], available }) = self.at(start) else { continue };
            temperature.push(Reading { start, published_at: available, value: t });
            radiation.push(Reading { start, published_at: available, value: g });
        }
        Covariates::new([("temperature", Publications::new(temperature)?), ("radiation", Publications::new(radiation)?)])
    }
}

/// The profile corrected for what it cannot know: by least squares over its own median errors on
/// up to the last `FIT_DAYS` metered days, an offset, how the issue day's morning error persists,
/// how the last complete day's and the last week's errors at the same hour do, and with weather,
/// per six-hour block of the day, kW per K of temperature departure and kW per 100 W/m² of
/// radiation departure. The day's quantiles move by the fit. Twelve coefficients a planner can
/// read, refitted every day; no learned weights.
#[derive(Default)]
pub(crate) struct Corrected {
    /// The profile's medians for a past day depend only on that day's cutoff: computed once. What
    /// was metered depends on the caller's cutoff and is read each time.
    medians: Cache<Option<std::sync::Arc<Medians>>>,
    /// A day's weather departures, computed once: there is one value per hour, available by the gate
    /// of its own day, so whichever task asks for a day it may read reads the same. A task that
    /// reads no weather (a stress run's) bypasses the cache.
    departures: Cache<std::sync::Arc<Departures>>,
    /// A complete day's smoothed errors by local quarter hour, computed once: they are read only from two days on, when
    /// the day is metered in full whatever the caller's cutoff.
    errors: Cache<Option<std::sync::Arc<Vec<f64>>>>,
    /// Whether the weather is read. Without it the departures are zero and so are their
    /// coefficients.
    weather: bool,
}

/// Per date, computed once per series.
type Cache<T> = std::sync::Mutex<std::collections::BTreeMap<Date, T>>;
/// A past day and the profile's median per quarter hour.
type Medians = (Day, Vec<f64>);
/// Temperature and radiation departure per quarter hour.
type Departures = Vec<Option<[f64; 2]>>;
/// A training quarter hour: its local quarter hour, features and the profile's error.
type Sample = (usize, [f64; PARAMS], f64);

/// Six-hour blocks of the local day the weather coefficients vary over.
const BLOCKS: usize = 4;
const PARAMS: usize = 4 + 2 * BLOCKS;
/// Quarter hours on each side a recent day's error is averaged over: two hours, so it says how the
/// day ran and not what one kettle did.
const SMOOTH: usize = 8;

/// Quarter hours on the clock face. A day of a clock change has 92 or 100 of its own: days are
/// compared by what the clock showed, not by counting from midnight.
const CLOCK: usize = 96;

/// The local quarter hour of each step of `day`, `0..`[`CLOCK`].
fn clock(day: &Day) -> Vec<usize> {
    day.starts()
        .map(|t| {
            let t = day.tz().to_datetime(t);
            usize::try_from(i32::from(t.hour()) * 4 + i32::from(t.minute()) / 15).unwrap_or(0)
        })
        .collect()
}

/// A day's profile medians and what was metered.
struct Seen {
    medians: Vec<f64>,
    observed: Vec<f64>,
}

impl Corrected {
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

    /// The profile's error per local quarter hour of `date`, averaged over [`SMOOTH`] on each side; NaN
    /// where nothing was metered around it.
    fn smoothed(&self, task: &Task<'_>, date: Date) -> Option<std::sync::Arc<Vec<f64>>> {
        if let Some(known) = self.errors.lock().ok()?.get(&date) {
            return known.clone();
        }
        let smooth = self.seen(task, date).map(|(day, seen)| {
            let e: Vec<f64> = seen.observed.iter().zip(&seen.medians).map(|(y, m)| y - m).collect();
            let around = |i: usize| {
                let near = e.get(i.saturating_sub(SMOOTH)..(i + SMOOTH + 1).min(e.len())).unwrap_or(&[]);
                mean(near.iter().copied())
            };
            let on = clock(&day);
            std::sync::Arc::new((0..CLOCK).map(|c| mean(on.iter().enumerate().filter(|(_, o)| **o == c).map(|(i, _)| around(i)))).collect())
        });
        self.errors.lock().ok()?.insert(date, smooth.clone());
        smooth
    }

    /// How the profile has been missing lately, as the issuer at 10:00 the day before `date` knows
    /// it: per quarter hour the error of the last complete day, and the mean of the week up to it.
    fn lately(&self, task: &Task<'_>, date: Date, clock: &[usize]) -> Vec<[f64; 2]> {
        let days: Vec<_> = (2..=8).map(|k| date.checked_sub(jiff::Span::new().days(k)).ok().and_then(|d| self.smoothed(task, d))).collect();
        let at = |d: &Option<std::sync::Arc<Vec<f64>>>, i: usize| d.as_ref().and_then(|e| e.get(i).copied()).unwrap_or(f64::NAN);
        clock
            .iter()
            .map(|&i| {
                let week = mean(days.iter().map(|d| at(d, i)));
                let last = days.first().map_or(f64::NAN, |d| at(d, i));
                let week = if week.is_finite() { week } else { 0.0 };
                [if last.is_finite() { last } else { week }, week]
            })
            .collect()
    }

    /// How the weather at each quarter hour of `day` differs from its mean at the same local time
    /// on the days the profile reads for `day`: what the profile, built from those days, cannot
    /// know. Only weather available at the task's issue is read.
    fn departures(&self, task: &Task<'_>, day: &Day) -> std::sync::Arc<Departures> {
        if !self.weather {
            return std::sync::Arc::new(vec![Some([0.0; 2]); day.len()]);
        }
        if !task.covariates {
            return std::sync::Arc::new(Self::depart(task, day));
        }
        let mut cache = self.departures.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        cache.entry(day.date()).or_insert_with(|| std::sync::Arc::new(Self::depart(task, day))).clone()
    }

    fn depart(task: &Task<'_>, day: &Day) -> Departures {
        let at = |t: Timestamp| Some([task.covariate("temperature", t)?, task.covariate("radiation", t)?]);
        let lag_days: Vec<std::collections::BTreeMap<usize, Timestamp>> = lags(day.date())
            .into_iter()
            .filter_map(|k| {
                let d = day.date().checked_sub(jiff::Span::new().days(k)).ok()?;
                let lag = Day::range(d, d, day.tz(), STEP).ok()?.into_iter().next()?;
                Some(clock(&lag).into_iter().zip(lag.starts()).collect())
            })
            .collect();
        clock(day)
            .iter()
            .zip(day.starts())
            .map(|(on, t)| {
                let now = at(t)?;
                let seen: Vec<[f64; 2]> = lag_days.iter().filter_map(|l| at(*l.get(on)?)).collect();
                let n = seen.len() as f64;
                (n > 0.0).then(|| {
                    let [t, g] = seen.iter().fold([0.0, 0.0], |[t, g], [a, b]| [t + a, g + b]);
                    [now[0] - t / n, now[1] - g / n]
                })
            })
            .collect()
    }

    fn row(departures: &[Option<[f64; 2]>], lately: &[[f64; 2]], i: usize, on: usize, morning: f64) -> Option<[f64; PARAMS]> {
        let [dt, dg] = (*departures.get(i)?)?;
        let block = (on * BLOCKS / CLOCK).min(BLOCKS - 1);
        let mut x = [0.0; PARAMS];
        x[0] = 1.0;
        x[1] = morning;
        [x[2], x[3]] = *lately.get(i)?;
        if let Some([t, g]) = x.get_mut(4 + 2 * block..6 + 2 * block).and_then(|s| <&mut [f64; 2]>::try_from(s).ok()) {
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
            let clock = clock(day);
            let lately = self.lately(task, d, &clock);
            for (i, ((y, m), on)) in seen.observed.iter().zip(&seen.medians).zip(&clock).enumerate() {
                let Some(x) = Self::row(&departures, &lately, i, *on, morning) else { continue };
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
                rows.push((*on, x, y - m));
            }
        }
        solve(xtx, xty).map(|b| (b, rows))
    }
}

impl Forecaster for Corrected {
    fn name(&self) -> &str {
        "fms-corrected"
    }

    fn forecast(&self, task: &Task<'_>) -> probcast::Result<Quantiles> {
        let none = |why: String| probcast::Error::no_forecast(self.name(), task.day, why);
        let base = Profile.forecast(task)?;
        let mid = task.levels.iter().position(|l| (l - 0.5).abs() < 1e-9).ok_or_else(|| none("no median level".into()))?;
        let (beta, training) = self.fit(task).ok_or_else(|| none("too little load, or weather, to fit".into()))?;
        // What the corrected median still missed, by slot: its spread is the forecast's.
        let residual = |x: &[f64; PARAMS], e: f64| e - x.iter().zip(beta).map(|(x, b)| x * b).sum::<f64>();
        let levels: Vec<f64> = task.levels.iter().collect();
        let yesterday = task.day.date().yesterday().map_err(|e| none(e.to_string()))?;
        let morning =
            self.seen(task, yesterday).and_then(|(day, seen)| Self::morning(&day, &seen)).ok_or_else(|| none("nothing metered on the issue day".into()))?;
        let departures = self.departures(task, task.day);
        let clock = clock(task.day);
        let lately = self.lately(task, task.day.date(), &clock);
        let mut rows = Vec::with_capacity(task.day.len());
        for (i, (row, on)) in base.rows().zip(&clock).enumerate() {
            let x = Self::row(&departures, &lately, i, *on, morning).ok_or_else(|| none(format!("no weather for quarter hour {i}")))?;
            let shift: f64 = x.iter().zip(beta).map(|(x, b)| x * b).sum();
            let center = row.get(mid).copied().unwrap_or(f64::NAN) + shift;
            let mut near: Vec<f64> =
                training.iter().filter(|(j, _, _)| j.abs_diff(*on) <= POOL).map(|(_, x, e)| residual(x, *e)).filter(|r| r.is_finite()).collect();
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

/// The weather file's header, as `scripts/day-ahead-weather.py` writes it.
const WEATHER_HEADER: &str = "timestamp_utc,available_at,temperature_c,radiation_w_m2";

/// Reads [`WEATHER_HEADER`]: hourly, increasing, each value with the time it was available.
pub(crate) fn read_weather(path: &Path) -> Result<Weather, String> {
    let text = crate::bench::read_bounded(path)?;
    let mut lines = text.lines().enumerate();
    if lines.next().map(|(_, l)| l.trim()) != Some(WEATHER_HEADER) {
        return Err(format!(
            "{}:1: expected the header {WEATHER_HEADER}: weather without the time it was available cannot be scored day-ahead",
            path.display()
        ));
    }
    let mut start: Option<Timestamp> = None;
    let mut hours: Vec<Hour> = Vec::new();
    for (i, line) in lines.filter(|(_, l)| !l.trim().is_empty()) {
        let at = |what: &str| format!("{}:{}: {what}", path.display(), i + 1);
        let f: Vec<&str> = line.trim().split(',').collect();
        let [t, available, temp, rad] = f.as_slice() else { return Err(at("expected four fields")) };
        let t: Timestamp = t.parse().map_err(|e| at(&format!("timestamp: {e}")))?;
        let available: Timestamp = available.parse().map_err(|e| at(&format!("available_at: {e}")))?;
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
        hours.resize(idx, Hour { values: [f64::NAN; 2], available });
        hours.push(Hour { values: v, available });
    }
    let start = start.ok_or_else(|| format!("{}: no rows", path.display()))?;
    Ok(Weather { start, hours })
}

/// Public holidays in Baden-Württemberg (FeederBW is Netze BW's; Feiertagsgesetz § 1): they load a
/// feeder like a Sunday.
fn holiday(d: Date) -> bool {
    // Days from Easter Sunday: Good Friday, Easter Monday, Ascension, Whit Monday, Corpus Christi.
    let from_easter = easter(d.year()).and_then(|e| e.until(d).ok()).map(|s| s.get_days());
    [(1, 1), (1, 6), (5, 1), (10, 3), (11, 1), (12, 25), (12, 26)].contains(&(d.month(), d.day()))
        || from_easter.is_some_and(|k| [-2, 1, 39, 50, 60].contains(&k))
}

/// Easter Sunday in the Gregorian calendar (Anonymous Gregorian algorithm).
fn easter(year: i16) -> Option<Date> {
    let y = i32::from(year);
    let (a, b, c) = (y % 19, y / 100, y % 100);
    let h = (19 * a + b - b / 4 - (b - (b + 8) / 25 + 1) / 3 + 15) % 30;
    let l = (32 + 2 * (b % 4) + 2 * (c / 4) - h - c % 4) % 7;
    let n = h + l - 7 * ((a + 11 * h + 22 * l) / 451) + 114;
    Date::new(year, i8::try_from(n / 31).ok()?, i8::try_from(n % 31 + 1).ok()?).ok()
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

/// The mean of the finite values; NaN of none.
fn mean(values: impl Iterator<Item = f64>) -> f64 {
    let (sum, n) = values.filter(|x| x.is_finite()).fold((0.0, 0.0), |(s, n), x| (s + x, n + 1.0));
    sum / n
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

pub(crate) fn run(loads: &[std::path::PathBuf], open_model: &[std::path::PathBuf], weather: Option<&Path>, json: bool, st: &Style) -> Result<ExitCode, String> {
    if !open_model.is_empty() && open_model.len() != loads.len() {
        return Err("give one --open-model file per --load file, in the same order".into());
    }
    let levels = Levels::deciles();
    let tz = berlin();
    // With an open model, it is the reference: fms's relative score and its interval say whether
    // fms beats it, loses to it, or cannot be told apart from it on these days.
    let alarm = PeakClassification::new(ALARM.0, ALARM.1).and_then(|m| m.with_tails(0.1, 0.9)).map_err(|e| e.to_string())?;
    let board = Board::new(CUTOFF).with_peak_classification(alarm).map_err(|e| e.to_string())?;
    // Without one, the last week's same day: every scored day counts, none is spent choosing.
    let mut board = board.with_reference(if open_model.is_empty() { "naive-week" } else { "open-model" });
    let mut span: Option<(Date, Date)> = None;
    let mut uncalibrated = 0usize;
    let loaded: Vec<(String, Timestamp, Vec<f64>)> = loads
        .iter()
        .map(|p| {
            let name = p.file_stem().and_then(|s| s.to_str()).unwrap_or("feeder").trim_end_matches("-15min").to_owned();
            read_load(p).map(|(s, v)| (name, s, v))
        })
        .collect::<Result<_, _>>()?;
    let covariates = weather.map(|p| read_weather(p)?.covariates().map_err(|e| e.to_string())).transpose()?;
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
        let corrected = Corrected { weather: covariates.is_some(), ..Corrected::default() };
        let inner: &dyn Forecaster = &corrected;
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
        board.run(name, &models, history, &days, &levels).map_err(|e| e.to_string())?;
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
                "relative": r.relative.as_ref().map(|e| e.value), "skill": r.skill.as_ref().map(|e| e.value), "calibration": r.calibration,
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
            "weather": weather.is_some(),
        });
        println!("{}", serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())?);
    } else {
        let (a, b) = span.unwrap_or((date(1970, 1, 1), date(1970, 1, 1)));
        println!("{}", st.bold(&format!("Feeder load forecast · day-ahead, issued 10:00 · {a} to {b} · {} feeders · probcast", ranking.series)));
        println!(
            "{}",
            st.dim(&format!(
                "Loss relative to {} (lower is better; 95 % interval from {} paired day resamples). WIS over deciles; peak: the median's error at the observed daily maximum.{}",
                if open_given { "open-model" } else { "naive-week" },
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
                    "  fms forecast {uncalibrated} feeder-days without recalibration: fewer than {} of the last {} days could be replayed.",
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
                    "No open model's forecasts given (--open-model): the baseline to beat is not run. scripts/chronos-baseline.py writes them for Chronos-3."
                )
            );
        }
        println!(
            "{}",
            st.dim(&if weather.is_none() {
                "No weather (--weather): AI20 names forecast weather as the input that decides. Holidays: Baden-Württemberg's.".to_owned()
            } else {
                "Weather: as forecast, each value hidden until it was available; every model reads the same. vanilla: Hong's weather regression (pooled-vanilla, without month terms, on less than a year). Holidays: Baden-Württemberg's.".to_owned()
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
    fn weather_is_read_hourly_interpolated_and_refused_without_its_time() {
        let dir = std::env::temp_dir().join(format!("fms-weather-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("w.csv");
        let write = |rows: &str| std::fs::write(&file, format!("{WEATHER_HEADER}\n{rows}\n")).unwrap();
        write("2025-01-01T21:00:00Z,2024-12-31T09:00:00Z,0,0\n2025-01-01T22:00:00Z,2024-12-31T09:00:00Z,4,100\n2025-01-01T23:00:00Z,2025-01-01T09:00:00Z,8,0");
        let w = read_weather(&file).unwrap();
        let at = |t: &str| w.at(t.parse().unwrap()).map(|h| (h.values, h.available.to_string()));
        assert_eq!(at("2025-01-01T21:15:00Z"), Some(([1.0, 25.0], "2024-12-31T09:00:00Z".into())));
        // The day's last hour does not lean on the next day's value, which was not out yet.
        assert_eq!(at("2025-01-01T22:45:00Z"), Some(([4.0, 100.0], "2024-12-31T09:00:00Z".into())));
        // The last hour holds for the hour after it, and no longer.
        assert_eq!(at("2025-01-01T23:45:00Z"), Some(([8.0, 0.0], "2025-01-01T09:00:00Z".into())));
        assert_eq!(at("2025-01-02T00:00:00Z"), None);
        write("2025-01-01T00:00:00Z,2024-12-31T09:00:00Z,80,0");
        assert!(read_weather(&file).unwrap_err().contains(":2: temperature must lie"));
        write("2025-01-01T00:00:00Z,2024-12-31T09:00:00Z,0,0\n2025-01-01T00:30:00Z,2024-12-31T09:00:00Z,0,0");
        assert!(read_weather(&file).unwrap_err().contains(":3: not on the hourly grid"));
        std::fs::write(&file, "timestamp_utc,temperature_c,radiation_w_m2\n2025-01-01T00:00:00Z,0,0\n").unwrap();
        assert!(read_weather(&file).unwrap_err().contains("without the time it was available"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// fms's correction reads only weather published by its issue: the same values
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
        let weathered = || Corrected { weather: true, ..Corrected::default() };
        assert!(weathered().forecast(&task.with_covariates(&early)).is_ok());
        let err = weathered().forecast(&task.with_covariates(&late)).map(|_| ()).unwrap_err().to_string();
        assert!(err.contains("no weather for quarter hour"), "{err}");
    }

    #[test]
    fn baden_wuerttemberg_s_holidays_move_with_easter() {
        assert_eq!([2024, 2025, 2026, 2038].map(|y| easter(y).unwrap()), [date(2024, 3, 31), date(2025, 4, 20), date(2026, 4, 5), date(2038, 4, 25)]);
        let in_2025 = [(1, 1), (1, 6), (4, 18), (4, 21), (5, 1), (5, 29), (6, 9), (6, 19), (10, 3), (11, 1), (12, 25), (12, 26)];
        let mut found = Vec::new();
        let mut d = date(2025, 1, 1);
        while d.year() == 2025 {
            if holiday(d) {
                found.push((d.month(), d.day()));
            }
            d = d.tomorrow().unwrap();
        }
        assert_eq!(found, in_2025);
    }

    #[test]
    fn a_clock_change_day_is_forecast_with_weather_and_calibrates() {
        for (target, len) in [(date(2025, 3, 30), 92), (date(2025, 10, 26), 100)] {
            let tz = berlin();
            let first = Day::new(target.checked_sub(jiff::Span::new().days(60)).unwrap(), tz.clone(), STEP).unwrap();
            // The load follows the clock on the wall; so must the forecast.
            let shape = |t: Timestamp| f64::from(berlin().to_datetime(t).hour());
            let start = |i: usize| first.start().checked_add(jiff::SignedDuration::from_mins(15 * i as i64)).unwrap();
            let n = 75 * 96;
            let values: Vec<f64> = (0..n).map(|i| shape(start(i))).collect();
            let readings = |v: fn(usize) -> f64| {
                Publications::new((0..n).map(|i| Reading { start: start(i), published_at: first.start(), value: v(i) }).collect::<Vec<_>>()).unwrap()
            };
            let weather = Covariates::new([("temperature", readings(|i| (i % 7) as f64)), ("radiation", readings(|i| (i % 5) as f64))]).unwrap();
            let history = Series::new(first.start(), STEP, &values).unwrap();
            let levels = Levels::deciles();
            let corrected = Corrected { weather: true, ..Corrected::default() };
            let conformal = Conformal::new(&corrected, CALIBRATION.0).and_then(|c| c.within(CALIBRATION.1)).unwrap();
            let day = Day::new(target, tz.clone(), STEP).unwrap();
            assert_eq!(day.len(), len);
            let next = Day::new(target.checked_add(jiff::Span::new().days(3)).unwrap(), tz, STEP).unwrap();
            for day in [day, next] {
                let task = CUTOFF.task(history, &day, &levels).unwrap().with_covariates(&weather);
                let q = conformal.forecast(&task).unwrap();
                for (row, t) in q.rows().zip(day.starts()) {
                    assert!((row[4] - shape(t)).abs() < 0.2, "{} {t}: {row:?}", day.date());
                }
            }
        }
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
