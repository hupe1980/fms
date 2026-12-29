//! Sweep register and order changes on half-open intervals in the requested Berlin month.
use super::{Manifest, Outcome, RegisterSpan, Window};
use fms_core::{
    evidence::{Log, issued_intervals},
    rules::Regime,
};
use jiff::Timestamp;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default, Serialize)]
pub(super) struct Counts {
    pub registered_peak: usize,
    pub distinct_controlled: usize,
    pub concurrent_peak: usize,
}

#[derive(Default)]
struct Changes<'a> {
    leave: Vec<&'a RegisterSpan>,
    join: Vec<&'a RegisterSpan>,
    stop: Vec<String>,
    start: Vec<(String, Regime, f64, u64)>,
}

#[derive(Default)]
struct Target<'a> {
    units: BTreeMap<&'a str, &'a RegisterSpan>,
    pending_units: BTreeSet<&'a str>,
    order: Option<(Regime, f64, u64)>,
    installed: f64,
    local: usize,
}
impl Target<'_> {
    fn reduction(&self) -> (usize, f64) {
        match self.order {
            Some((_, limit, _)) if self.local > 0 && self.installed > limit => (self.local, self.installed - limit),
            _ => (0, 0.0),
        }
    }
}

pub(super) fn aggregate(
    m: &Manifest,
    register: &[RegisterSpan],
    log: &Log,
    month: Window,
    days: f64,
    blockers: &mut BTreeSet<String>,
) -> Result<(Counts, Option<Statistics>), String> {
    let mut events: BTreeMap<Timestamp, Changes> = BTreeMap::new();
    let mut postcodes = BTreeSet::new();
    let mut units: Vec<_> = register.iter().collect();
    units.sort_by_key(|r| (&r.unit, r.from));
    let mut previous: Option<&RegisterSpan> = None;
    for r in units {
        if r.unit.trim().is_empty()
            || r.target.trim().is_empty()
            || r.area.trim().is_empty()
            || r.until <= r.from
            || !(0.0..=1e12).contains(&r.installed_kw)
            || r.installed_kw == 0.0
        {
            return Err("invalid register span, identifier or installed kW".into());
        }
        if previous.is_some_and(|p| p.unit == r.unit && p.until > r.from) {
            return Err(format!("overlapping register spans for unit {:?}", r.unit));
        }
        previous = Some(r);
        let (from, until) = (r.from.max(month.from), r.until.min(month.until));
        if from >= until {
            continue;
        }
        if r.area == m.area {
            if r.postcode.len() != 5 || !r.postcode.bytes().all(|b| b.is_ascii_digit()) {
                blockers.insert("register contains an invalid five-digit PLZ".into());
            }
            postcodes.insert(r.postcode.clone());
        }
        events.entry(from).or_default().join.push(r);
        events.entry(until).or_default().leave.push(r);
    }
    let mut attestations = BTreeMap::new();
    let mut receipts = BTreeSet::new();
    for a in &m.executions {
        if a.reference.trim().is_empty() || !receipts.insert(&a.reference) || attestations.insert(a.command_seq, a).is_some() {
            return Err("duplicate or empty execution evidence reference".into());
        }
    }
    for iv in issued_intervals(log, Timestamp::MAX) {
        if iv.start >= month.until || iv.end <= month.from {
            continue;
        }
        let interval = if m.origin == super::Origin::Field {
            match attestations.remove(&iv.command_seq) {
                // The recorded refusal is the evidence that nothing was carried out.
                None if !iv.counts() => continue,
                Some(a) if !iv.counts() && !matches!(a.outcome, Outcome::NotExecuted) => {
                    blockers.insert(format!("command {} was refused, but its execution is attested", iv.command_seq));
                    continue;
                }
                None => {
                    blockers.insert(format!("execution evidence missing for command {}", iv.command_seq));
                    continue;
                }
                Some(a) => match a.outcome {
                    Outcome::NotExecuted => continue,
                    Outcome::Executed { from, until } if from >= iv.start && until <= iv.end && from < until => Window { from, until },
                    _ => return Err(format!("execution interval outside issued window for command {}", iv.command_seq)),
                },
            }
        } else if iv.counts() {
            Window { from: iv.start, until: iv.end }
        } else {
            continue;
        };
        let (from, until) = (interval.from.max(month.from), interval.until.min(month.until));
        if from >= until {
            continue;
        }
        events.entry(from).or_default().start.push((iv.connection.0.clone(), iv.regime, iv.limit.0, iv.command_seq));
        events.entry(until).or_default().stop.push(iv.connection.0);
    }
    if !attestations.is_empty() {
        return Err("execution reference does not match a reportable command in this month".into());
    }
    let mut targets = BTreeMap::<String, Target>::new();
    let mut distinct = BTreeSet::new();
    let mut contributing_commands = BTreeSet::new();
    let (mut registered, mut reduced) = (0usize, 0usize);
    let (mut installed, mut cut, mut hours, mut intensity) = (0.0, 0.0, 0.0, 0.0);
    let mut regimes = BTreeSet::new();
    let mut counts = Counts::default();
    let mut prev = month.from;
    for (at, c) in events {
        let elapsed = at.duration_since(prev).as_secs_f64() / 3600.0;
        if reduced > 0 && installed > 0.0 {
            hours += elapsed;
            intensity += 100.0 * cut / installed * elapsed / (24.0 * days);
        }
        prev = at;
        let touched: BTreeSet<_> =
            c.leave.iter().chain(&c.join).map(|r| r.target.clone()).chain(c.stop.iter().cloned()).chain(c.start.iter().map(|r| r.0.clone())).collect();
        for id in &touched {
            if let Some(t) = targets.get(id) {
                let (n, k) = t.reduction();
                reduced -= n;
                cut -= k;
            }
        }
        for r in c.leave {
            let t = targets.get_mut(&r.target).ok_or("missing registered target")?;
            t.units.remove(r.unit.as_str());
            t.pending_units.remove(r.unit.as_str());
            t.installed -= r.installed_kw;
            if r.area == m.area {
                registered -= 1;
                installed -= r.installed_kw;
                t.local -= 1;
            }
            if t.units.is_empty() {
                t.installed = 0.0
            }
        }
        for r in c.join {
            let t = targets.entry(r.target.clone()).or_default();
            t.units.insert(&r.unit, r);
            t.installed += r.installed_kw;
            if r.area == m.area {
                t.pending_units.insert(&r.unit);
                registered += 1;
                installed += r.installed_kw;
                t.local += 1;
            }
        }
        for id in c.stop {
            if let Some(t) = targets.get_mut(&id) {
                t.order = None
            }
        }
        for (id, regime, limit, seq) in c.start {
            targets.entry(id).or_default().order = Some((regime, limit, seq));
        }
        for id in touched {
            let Some(t) = targets.get_mut(&id) else { continue };
            if t.order.is_some() && t.units.is_empty() {
                blockers.insert(format!("target {id:?} has no registration at {at}"));
            }
            if t.local > 0 && t.local != t.units.len() {
                return Err(format!("target {id:?} spans multiple areas at {at}"));
            }
            let (n, k) = t.reduction();
            reduced += n;
            cut += k;
            if n > 0
                && let Some((regime, _, seq)) = t.order
            {
                regimes.insert(regime);
                contributing_commands.insert(seq);
                distinct.extend(std::mem::take(&mut t.pending_units));
            }
        }
        counts.registered_peak = counts.registered_peak.max(registered);
        counts.concurrent_peak = counts.concurrent_peak.max(reduced);
    }
    counts.distinct_controlled = distinct.len();
    let Some(regime) = regimes.iter().find(|r| **r == Regime::Netzorientiert).or(regimes.first()).copied() else { return Ok((counts, None)) };
    if let Some(plan) = &m.plan
        && !plan.measure.allowed(regime)
    {
        blockers.insert("area measure is incompatible with the control regime".into());
    }
    let rounded = |v: f64| (v * 100.0).round() / 100.0;
    let cap = if regime == Regime::Praeventiv { 62.0 } else { 744.0 };
    if rounded(hours) > cap || rounded(intensity) > 100.0 {
        blockers.insert("duration or intensity exceeds the BDEW plausibility bound".into());
    }
    Ok((
        counts,
        Some(Statistics {
            contributing_commands,
            postcodes: postcodes.into_iter().collect(),
            regime,
            hours: rounded(hours),
            intensity_percent: rounded(intensity),
        }),
    ))
}

#[derive(Serialize)]
pub(super) struct Statistics {
    pub contributing_commands: BTreeSet<u64>,
    pub postcodes: Vec<String>,
    pub regime: Regime,
    pub hours: f64,
    pub intensity_percent: f64,
}
