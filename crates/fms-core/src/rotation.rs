//! From "move five chargers off L1" to which five, and whether it helped.
//!
//! [`phases::assess`](crate::phases::assess) says how many chargers have to leave a phase. Which
//! ones depends on where each charger hangs, and that is measured on site with a phase finder that
//! takes its reference at the station. This module reads those measurements ([`Charger`]), names the
//! chargers to move or, where too few are known, the ones to measure ([`plan`]), and compares the
//! station's currents before and after the move ([`effect`]).
//!
//! Nothing here guesses a phase, and nothing is sent to a device.

use crate::phases::{Assessment, CHARGER_A, MAX_MOVES, Peaks, Phase, Series, Verdict, assess, splits};
use jiff::Timestamp;
use jiff::civil::Date;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fmt;

/// The most minutes at the load that overloaded the asset before the move that [`effect`] asks for
/// before it calls the asset cleared (engineering judgement ⚠: one evening's peak).
pub const PROOF_MINUTES: f64 = 120.0;

/// The highest charger current a register may hold, A.
pub const MAX_CHARGER_A: f64 = 32.0;

/// The conductors a charger is connected with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(into = "u8", try_from = "u8")]
pub enum Conductors {
    /// One phase conductor.
    One,
    /// All three. A car that charges on one phase loads the conductor on the charger's L1.
    Three,
}

impl From<Conductors> for u8 {
    fn from(c: Conductors) -> u8 {
        match c {
            Conductors::One => 1,
            Conductors::Three => 3,
        }
    }
}

impl TryFrom<u8> for Conductors {
    type Error = String;
    fn try_from(n: u8) -> Result<Self, String> {
        match n {
            1 => Ok(Conductors::One),
            3 => Ok(Conductors::Three),
            n => Err(format!("a charger has 1 or 3 phase conductors, not {n}")),
        }
    }
}

/// A phase somebody measured on site.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Measured {
    /// The station's conductor that the charger's L1 terminal hangs on.
    pub phase: Phase,
    /// Who measured: a company or a role. A person's name is personal data.
    pub by: String,
    /// The day.
    pub on: Date,
    /// The instrument.
    pub with: String,
}

/// One charger of the register.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Charger {
    /// The operator's identifier.
    pub id: String,
    /// Its station.
    pub station: String,
    /// The station's assets that carry it, named as in the station's data: its feeder and the
    /// transformer.
    pub assets: Vec<String>,
    /// Its phase conductors.
    pub conductors: Conductors,
    /// What a car draws from it on one phase, A.
    pub amps: f64,
    /// Its phase, once measured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measured: Option<Measured>,
}

impl Charger {
    fn hangs_on(&self, station: &str, asset: &str) -> bool {
        self.station == station && self.assets.iter().any(|a| a == asset)
    }
}

/// One charger to move.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Move {
    /// The charger.
    pub charger: String,
    /// The conductor its L1 terminal leaves.
    pub from: Phase,
    /// The conductor its L1 terminal goes to.
    pub to: Phase,
    /// Its phase conductors.
    pub conductors: Conductors,
    /// Its current, A.
    pub amps: f64,
}

impl Move {
    /// What changes at a three-phase charger, told by the house's own terminals: each one and the
    /// terminal whose wire it gets. All three turn by the same step, so the rotating field keeps
    /// its direction. `None` for a single conductor: it goes to [`to`](Move::to).
    #[must_use]
    pub fn terminals(&self) -> Option<[(Phase, Phase); 3]> {
        let step = (self.to.index() + 3 - self.from.index()) % 3;
        let wire = |t: Phase| Phase::ALL.into_iter().cycle().nth(t.index() + step).unwrap_or(t);
        (self.conductors == Conductors::Three).then(|| Phase::ALL.map(|t| (t, wire(t))))
    }
}

/// What to do about one asset whose verdict is [`Verdict::Rotate`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "step")]
pub enum Step {
    /// These moves clear it. Empty when the moves of another asset of the station already do.
    Move {
        /// The chargers.
        moves: Vec<Move>,
        /// The worst conductor afterwards, per cent of the rating.
        peak_percent_after: f64,
    },
    /// Too few chargers are known to hang on the overloaded phases: measure until each has enough.
    Measure {
        /// What each overloaded phase lacks.
        phases: Vec<Lack>,
        /// Chargers whose phase nobody measured, the largest current first.
        next: Vec<String>,
    },
    /// The register cannot clear it, even if every charger without a measurement hung where it
    /// would help.
    Short {
        /// The overloaded phases.
        phases: Vec<Phase>,
        /// Chargers measured on them.
        found: usize,
    },
}

/// Chargers an overloaded phase has to give away.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lack {
    /// The overloaded phase.
    pub phase: Phase,
    /// Chargers needed on it.
    pub needed: usize,
    /// Chargers measured on it.
    pub found: usize,
}

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Step::Move { moves, .. } if moves.is_empty() => f.write_str("the station's other moves clear it"),
            Step::Move { moves, .. } => {
                let list: Vec<String> = moves.iter().map(|m| format!("{} {}→{}", m.charger, m.from, m.to)).collect();
                write!(f, "move {}", list.join(", "))
            }
            Step::Measure { phases, next } => {
                let list: Vec<String> = phases.iter().map(|l| format!("{} chargers on {} are needed, {} known", l.needed, l.phase, l.found)).collect();
                write!(f, "measure: {}; {} without a measurement", list.join("; "), next.len())
            }
            Step::Short { phases, found } => {
                let list: Vec<String> = phases.iter().map(Phase::to_string).collect();
                write!(f, "the register is short: {found} chargers known on {}, and the unmeasured ones would not do either", list.join(" and "))
            }
        }
    }
}

/// The step for one asset.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssetPlan {
    /// The station.
    pub station: String,
    /// The asset.
    pub asset: String,
    /// What to do.
    #[serde(flatten)]
    pub step: Step,
}

/// Why a plan was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownAsset {
    /// The charger.
    pub charger: String,
    /// The asset the station's data does not have.
    pub asset: String,
}

impl fmt::Display for UnknownAsset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "charger {}: its station reports no asset {:?}", self.charger, self.asset)
    }
}

impl std::error::Error for UnknownAsset {}

/// Name the chargers to move, or to measure, for every asset that needs a rotation. A charger moves
/// once; the assets with the fewest chargers come first (then the smallest), and their moves count
/// for the assets above them. No move loads a conductor of any asset past the aim.
/// Chargers of stations that `series` does not hold are left out.
///
/// # Errors
/// A charger names an asset its station does not report.
pub fn plan(series: &[Series], chargers: &[Charger], trigger: f64, margin: f64) -> Result<Vec<AssetPlan>, UnknownAsset> {
    let assets: Vec<(Assessment, Peaks)> = series.iter().map(|s| (assess(s, trigger, margin), Peaks::of(s, trigger, margin))).collect();
    for c in chargers.iter().filter(|c| series.iter().any(|s| s.station == c.station)) {
        if let Some(asset) = c.assets.iter().find(|a| !series.iter().any(|s| s.station == c.station && s.asset == **a)) {
            return Err(UnknownAsset { charger: c.id.clone(), asset: asset.clone() });
        }
    }
    let behind = |a: &Assessment| chargers.iter().filter(|c| c.hangs_on(&a.station, &a.asset)).count();
    let mut order: Vec<usize> = (0..assets.len()).collect();
    order.sort_by(|i, j| match (assets.get(*i), assets.get(*j)) {
        (Some((a, _)), Some((b, _))) => behind(a).cmp(&behind(b)).then(a.rated_a.total_cmp(&b.rated_a)),
        _ => std::cmp::Ordering::Equal,
    });

    let mut done: Vec<Turn<'_>> = Vec::new();
    let mut steps: Vec<(usize, AssetPlan)> = Vec::new();
    for i in order {
        let Some((a, peaks)) = assets.get(i) else { continue };
        if a.verdict != Verdict::Rotate {
            continue;
        }
        let free = |c: &&Charger| c.hangs_on(&a.station, &a.asset) && !done.iter().any(|m| m.0.id == c.id);
        let mut free: Vec<&Charger> = chargers.iter().filter(free).collect();
        free.sort_by(|x, y| y.amps.total_cmp(&x.amps).then_with(|| x.id.cmp(&y.id)));
        let high = peaks.too_high();
        let known: Vec<_> = free.iter().filter_map(|c| c.measured.as_ref().filter(|m| high.contains(&m.phase)).map(|m| (*c, vec![m.phase]))).collect();
        let unknown: Vec<_> = free.iter().filter(|c| c.measured.is_none()).map(|c| (*c, high.clone())).collect();
        let found = |p: Phase| known.iter().filter(|(_, on)| on.contains(&p)).count();
        let step = if let Some((moves, peak)) = search(&assets, a, &known, &done) {
            done.extend(moves.iter().copied());
            let moves = moves.into_iter().map(|(c, from, to)| Move { charger: c.id.clone(), from, to, conductors: c.conductors, amps: c.amps }).collect();
            Step::Move { moves, peak_percent_after: peak }
        } else {
            // Would it do if the chargers nobody measured hung where they help?
            let all: Vec<_> = known.iter().chain(&unknown).cloned().collect();
            match search(&assets, a, &all, &done) {
                Some((moves, _)) => {
                    let phases = high.iter().map(|p| Lack { phase: *p, needed: moves.iter().filter(|m| m.1 == *p).count(), found: found(*p) });
                    Step::Measure { phases: phases.filter(|l| l.needed > l.found).collect(), next: unknown.iter().map(|(c, _)| c.id.clone()).collect() }
                }
                None => Step::Short { found: high.iter().map(|p| found(*p)).sum(), phases: high },
            }
        };
        steps.push((i, AssetPlan { station: a.station.clone(), asset: a.asset.clone(), step }));
    }
    steps.sort_by_key(|(i, _)| *i);
    Ok(steps.into_iter().map(|(_, s)| s).collect())
}

/// Combinations tried before a search gives up: chargers of many different currents and circuits
/// at one station would otherwise take minutes.
const MAX_TRIES: usize = 2_000_000;

/// A charger, the phase its L1 leaves and the one it goes to.
type Turn<'a> = (&'a Charger, Phase, Phase);

/// The fewest of `candidates` — each with the phases it may be on — that clear `target`, and where
/// each goes, so that the worst conductor afterwards is lowest. Chargers of the same current on
/// the same assets are interchangeable: the first in the list goes first.
fn search<'a>(
    assets: &[(Assessment, Peaks)],
    target: &Assessment,
    candidates: &[(&'a Charger, Vec<Phase>)],
    done: &[Turn<'a>],
) -> Option<(Vec<Turn<'a>>, f64)> {
    // The worst conductor of the target after `moves`, if every asset they touch allows it.
    let after = |moves: &[Turn<'_>]| -> Option<(f64, f64)> {
        let mut peak = (0.0, 0.0);
        for (a, peaks) in assets.iter().filter(|(a, _)| a.station == target.station) {
            let (mut minus, mut plus) = ([0.0; 3], [0.0; 3]);
            for (c, from, to) in done.iter().chain(moves).filter(|(c, ..)| c.hangs_on(&a.station, &a.asset)) {
                *from.slot(&mut minus) += c.amps;
                *to.slot(&mut plus) += c.amps;
            }
            let is_target = a.asset == target.asset;
            let p = peaks.after(minus, plus, is_target)?;
            if is_target {
                peak = p;
            }
        }
        Some(peak)
    };
    let alike = |x: &(&Charger, Vec<Phase>), y: &(&Charger, Vec<Phase>)| x.0.amps == y.0.amps && x.0.assets == y.0.assets && x.1 == y.1;
    let mut groups: Vec<Vec<&(&'a Charger, Vec<Phase>)>> = Vec::new();
    for c in candidates {
        match groups.iter_mut().find(|g| g.first().is_some_and(|first| alike(first, c))) {
            Some(g) => g.push(c),
            None => groups.push(vec![c]),
        }
    }
    let mut ways: Vec<(usize, Phase, Phase)> = Vec::new();
    for (g, group) in groups.iter().enumerate() {
        for from in group.first().map_or(&[][..], |c| &c.1) {
            ways.extend(Phase::ALL.into_iter().filter(|to| to != from).map(|to| (g, *from, to)));
        }
    }
    if let Some((peak, _)) = after(&[]) {
        return Some((Vec::new(), peak));
    }
    let mut tries = 0;
    for n in 1..=candidates.len().min(MAX_MOVES) {
        let mut best: Option<((f64, f64), Vec<Turn<'a>>)> = None;
        splits(n, ways.len(), &mut |counts| {
            tries += 1;
            let mut used = vec![0; groups.len()];
            let mut moves: Vec<Turn<'a>> = Vec::with_capacity(n);
            for ((g, from, to), k) in ways.iter().zip(counts) {
                let (Some(used), Some(group)) = (used.get_mut(*g), groups.get(*g)) else { return };
                let Some(picked) = group.get(*used..*used + k) else { return };
                *used += k;
                moves.extend(picked.iter().map(|c| (c.0, *from, *to)));
            }
            if tries <= MAX_TRIES
                && let Some(peak) = after(&moves)
                && best.as_ref().is_none_or(|(b, _)| peak < *b)
            {
                best = Some((peak, moves));
            }
        });
        if let Some(((peak, _), moves)) = best {
            return Some((moves, peak));
        }
        if tries > MAX_TRIES {
            break;
        }
    }
    None
}

/// Whether a move helped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Outcome {
    /// The asset had no overload that only one conductor sees before the move.
    NothingToClear,
    /// It carried the load that overloaded it before, long enough, and no conductor was above its
    /// rating while the mean phase stayed below the trigger.
    Cleared,
    /// A conductor was still, or again, above its rating.
    NotCleared,
    /// No overload yet, but too little load to say.
    TooEarly,
}

/// One asset before and after a move.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Effect {
    /// Before the move.
    pub before: Assessment,
    /// Since the move.
    pub after: Assessment,
    /// The mean-phase loading from which the asset was overloaded before, per cent.
    pub load_percent: f64,
    /// Minutes since the move at that load or above.
    pub comparable_minutes: f64,
    /// The minutes asked for: half as long as the overload lasted before, at most
    /// [`PROOF_MINUTES`]. Half, because the feeder draws a little less once its phases are even.
    pub needed_minutes: f64,
    /// What follows.
    pub outcome: Outcome,
}

/// Compare an asset before `moved_at` with the time since; `None` when either side has no reading.
#[must_use]
pub fn effect(s: &Series, moved_at: Timestamp, trigger: f64, margin: f64) -> Option<Effect> {
    let (after, before): (Vec<_>, Vec<_>) = s.readings.iter().partition(|r| r.at >= moved_at);
    if after.is_empty() || before.is_empty() {
        return None;
    }
    let part = |readings| Series { readings, ..s.clone() };
    let (before, since) = (part(before), part(after));
    let (b, a) = (assess(&before, trigger, margin), assess(&since, trigger, margin));
    let load = before.phase_only_from(trigger);
    let comparable = load.map_or(0.0, |x| since.minutes_from(x));
    let needed = (b.phase_only_minutes / 2.0).min(PROOF_MINUTES);
    let outcome = if a.phase_only_minutes > 0.0 {
        Outcome::NotCleared
    } else if load.is_none() {
        Outcome::NothingToClear
    } else if comparable >= needed {
        Outcome::Cleared
    } else {
        Outcome::TooEarly
    };
    Some(Effect {
        load_percent: load.map_or(0.0, |x| (x / s.rated_a * 1000.0).round() / 10.0),
        before: b,
        after: a,
        comparable_minutes: comparable.round(),
        needed_minutes: needed,
        outcome,
    })
}

/// The header of the charger register.
pub const CHARGERS_HEADER: &str = "charger,station,assets,conductors,amps,phase,measured_by,measured_on,measured_with";

/// Read a charger register: [`CHARGERS_HEADER`], one row per charger. `assets` are separated by
/// spaces; an empty `amps` is [`CHARGER_A`]; the four measurement fields are all filled or all
/// empty. A spreadsheet's semicolons, decimal commas, byte-order mark and `31.12.2026` dates are
/// read too.
///
/// # Errors
/// The first malformed line.
pub fn chargers_from_csv(text: &str) -> Result<Vec<Charger>, crate::phases::CsvError> {
    let err = |line: usize, why: String| crate::phases::CsvError { line: line + 1, why };
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text.lines().enumerate().filter(|(_, l)| !l.trim_matches([' ', ';', ',', '\r']).is_empty());
    let Some((i, head)) = lines.next() else { return Err(err(0, "empty file".into())) };
    let sep = if head.contains(';') { ';' } else { ',' };
    if head.split(sep).map(str::trim).collect::<Vec<_>>().join(",") != CHARGERS_HEADER {
        return Err(err(i, format!("expected the header {CHARGERS_HEADER:?}, found {:?}", head.trim())));
    }
    let mut out: Vec<Charger> = Vec::new();
    let mut ids = BTreeSet::new();
    for (i, l) in lines {
        let f: Vec<&str> = l.split(sep).map(str::trim).collect();
        let [id, station, assets, conductors, amps, phase, by, on, with] = f[..] else {
            return Err(err(i, format!("expected 9 fields, found {}", f.len())));
        };
        if id.is_empty() || station.is_empty() || assets.is_empty() {
            return Err(err(i, "charger, station and assets must not be empty".into()));
        }
        if !ids.insert(id) {
            return Err(err(i, format!("charger {id} is listed twice")));
        }
        let conductors =
            conductors.parse::<u8>().map_err(|_| format!("conductors {conductors:?} is not 1 or 3")).and_then(Conductors::try_from).map_err(|e| err(i, e))?;
        let amps = if amps.is_empty() {
            CHARGER_A
        } else {
            let x = if sep == ';' { amps.replace(',', ".") } else { amps.to_owned() };
            x.parse()
                .ok()
                .filter(|a| *a > 0.0 && *a <= MAX_CHARGER_A)
                .ok_or_else(|| err(i, format!("amps {amps:?} is not a current above 0 and up to {MAX_CHARGER_A} A")))?
        };
        let measured = match [phase, by, on, with] {
            ["", "", "", ""] => None,
            [_, by, on, with] if [phase, by, on, with].iter().all(|x| !x.is_empty()) => Some(Measured {
                phase: match phase {
                    "L1" => Phase::L1,
                    "L2" => Phase::L2,
                    "L3" => Phase::L3,
                    _ => return Err(err(i, format!("phase {phase:?} is not L1, L2 or L3"))),
                },
                by: by.into(),
                on: day(on).ok_or_else(|| err(i, format!("measured_on {on:?} is not a date like 2026-12-31")))?,
                with: with.into(),
            }),
            _ => return Err(err(i, "a measurement has phase, measured_by, measured_on and measured_with, or none of them".into())),
        };
        let assets = assets.split_whitespace().map(str::to_owned).collect();
        out.push(Charger { id: id.into(), station: station.into(), assets, conductors, amps, measured });
    }
    if out.is_empty() {
        return Err(err(i, "no charger below the header".into()));
    }
    Ok(out)
}

/// `2026-12-31`, or what a German spreadsheet makes of it: `31.12.2026`.
fn day(s: &str) -> Option<Date> {
    if let [d, m, y] = s.split('.').collect::<Vec<_>>()[..] {
        return Date::new(y.parse().ok()?, m.parse().ok()?, d.parse().ok()?).ok();
    }
    s.parse().ok()
}

/// The register [`chargers_from_csv`] reads.
#[must_use]
pub fn chargers_to_csv(chargers: &[Charger]) -> String {
    let mut s = format!("{CHARGERS_HEADER}\n");
    for c in chargers {
        let m = c.measured.as_ref().map_or_else(|| ",,,".to_owned(), |m| format!("{},{},{},{}", m.phase, m.by, m.on, m.with));
        s.push_str(&format!("{},{},{},{},{},{m}\n", c.id, c.station, c.assets.join(" "), u8::from(c.conductors), c.amps));
    }
    s
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::phases::Reading;
    use Phase::{L1, L2, L3};
    use jiff::SignedDuration;

    const T0: &str = "2026-01-15T16:00:00Z";

    fn series(asset: &str, rated_a: f64, rows: &[[f64; 3]]) -> Series {
        let t0: Timestamp = T0.parse().unwrap();
        let readings = rows.iter().zip(0i64..).map(|(a, i)| Reading { at: t0 + SignedDuration::from_mins(5 * i), amps: *a }).collect();
        Series { station: "ONS-7".into(), asset: asset.into(), rated_a, readings }
    }

    fn charger(id: &str, assets: &str, phase: Option<Phase>) -> Charger {
        Charger {
            id: id.into(),
            station: "ONS-7".into(),
            assets: assets.split(' ').map(str::to_owned).collect(),
            conductors: Conductors::Three,
            amps: 16.0,
            measured: phase.map(|phase| Measured { phase, by: "Netzservice".into(), on: "2026-01-20".parse().unwrap(), with: "phase finder".into() }),
        }
    }

    fn step(series: &[Series], chargers: &[Charger]) -> Step {
        plan(series, chargers, 0.9, 0.05).unwrap()[0].step.clone()
    }

    /// 300 A on L1 at a 275 A feeder: down to 95 % takes three chargers, as `assess` says.
    fn feeder() -> Series {
        series("F2", 275.0, &[[300.0, 120.0, 150.0], [100.0, 100.0, 100.0]])
    }

    #[test]
    fn the_plan_names_measured_chargers_on_the_overloaded_phase_only() {
        let chargers = [
            charger("C1", "F2", Some(L2)),
            charger("C2", "F2", Some(L1)),
            charger("C3", "F2", None),
            charger("C4", "F2", Some(L1)),
            charger("C5", "F1", Some(L1)),
            charger("C6", "F2", Some(L1)),
        ];
        let s = [feeder(), series("F1", 275.0, &[[10.0; 3], [10.0; 3]])];
        let Step::Move { moves, peak_percent_after } = step(&s, &chargers) else { panic!() };
        assert_eq!(moves.iter().map(|m| m.charger.as_str()).collect::<Vec<_>>(), ["C2", "C4", "C6"]);
        assert!(moves.iter().all(|m| m.from == L1 && m.to != L1) && peak_percent_after <= 95.0);
    }

    #[test]
    fn too_few_measurements_ask_for_more_and_too_few_chargers_say_so() {
        let mut chargers = vec![charger("C1", "F2", Some(L1)), charger("C2", "F2", None), charger("C3", "F2", None), charger("C4", "F2", Some(L3))];
        chargers[2].amps = 20.0;
        let Step::Measure { phases, next } = step(&[feeder()], &chargers) else { panic!() };
        assert_eq!(phases, [Lack { phase: L1, needed: 3, found: 1 }]);
        assert_eq!(next, ["C3", "C2"], "the largest first");
        assert_eq!(step(&[feeder()], &chargers[..2]), Step::Short { phases: vec![L1], found: 1 });
    }

    /// 276 A on L1 take one charger off, but L3 and L2 have room for a small one only.
    #[test]
    fn the_smaller_charger_goes_where_the_larger_does_not_fit() {
        let s = series("F2", 275.0, &[[276.0, 200.0, 200.0], [200.0, 240.0, 240.0]]);
        let mut chargers = [charger("big", "F2", Some(L1)), charger("small", "F2", Some(L1))];
        chargers[0].amps = 32.0;
        let Step::Move { moves, .. } = step(&[s], &chargers) else { panic!() };
        assert_eq!(moves.iter().map(|m| m.charger.as_str()).collect::<Vec<_>>(), ["small"]);
    }

    #[test]
    fn two_overloaded_phases_give_away_chargers_of_their_own() {
        let s = series("F2", 275.0, &[[300.0, 200.0, 100.0], [200.0, 300.0, 100.0]]);
        let on = |phase: Phase, n: usize| (0..n).map(move |i| charger(&format!("{phase}-{i}"), "F2", Some(phase)));
        let all: Vec<_> = on(L1, 3).chain(on(L2, 3)).collect();
        let Step::Move { moves, .. } = step(std::slice::from_ref(&s), &all) else { panic!() };
        assert!(moves.len() == 6 && moves.iter().all(|m| m.to == L3 && m.charger.starts_with(&m.from.to_string())), "{moves:?}");
        let mut some: Vec<_> = on(L1, 3).chain(on(L2, 1)).collect();
        some.extend([charger("X1", "F2", None), charger("X2", "F2", None)]);
        let Step::Measure { phases, .. } = step(&[s], &some) else { panic!() };
        assert_eq!(phases, [Lack { phase: L2, needed: 3, found: 1 }]);
    }

    /// The transformer is over as well; what leaves the feeder's L1 leaves the transformer's too.
    #[test]
    fn a_feeders_moves_count_for_the_transformer_above_it() {
        let t = series("T1", 577.0, &[[590.0, 300.0, 300.0], [100.0; 3]]);
        let chargers: Vec<Charger> = (1..=4).map(|i| charger(&format!("C{i}"), "F2 T1", Some(L1))).collect();
        let p = plan(&[t, feeder()], &chargers, 0.9, 0.05).unwrap();
        assert_eq!((p[0].asset.as_str(), p[1].asset.as_str()), ("T1", "F2"), "in the order of the station's data");
        let moves = |s: &Step| if let Step::Move { moves, .. } = s { moves.len() } else { 99 };
        assert_eq!((moves(&p[0].step), moves(&p[1].step)), (0, 3));
    }

    /// L2 of the transformer is full at another time, so the feeder's chargers may only go to L3.
    #[test]
    fn a_move_never_fills_a_conductor_of_another_asset() {
        let t = series("T1", 577.0, &[[300.0, 200.0, 200.0], [100.0, 545.0, 100.0]]);
        let chargers: Vec<Charger> = (1..=3).map(|i| charger(&format!("C{i}"), "F2 T1", Some(L1))).collect();
        let p = plan(&[feeder(), t], &chargers, 0.9, 0.05).unwrap();
        let Step::Move { moves, .. } = &p[0].step else { panic!("{p:?}") };
        assert!(moves.iter().all(|m| m.to == L3), "{moves:?}");
    }

    #[test]
    fn a_three_phase_charger_turns_all_conductors_and_keeps_the_rotating_field() {
        let m = |from, to, conductors| Move { charger: "C".into(), from, to, conductors, amps: 16.0 }.terminals();
        assert_eq!(m(L1, L2, Conductors::Three), Some([(L1, L2), (L2, L3), (L3, L1)]));
        assert_eq!(m(L1, L3, Conductors::Three), Some([(L1, L3), (L2, L1), (L3, L2)]));
        assert_eq!(m(L3, L2, Conductors::One), None);
    }

    #[test]
    fn the_effect_waits_for_the_load_that_hurt_before() {
        let at = |k: i64| T0.parse::<Timestamp>().unwrap() + SignedDuration::from_mins(5 * k);
        let run = |after: &[[f64; 3]]| {
            let rows: Vec<[f64; 3]> = [[300.0, 120.0, 150.0], [100.0; 3]].iter().chain(after).copied().collect();
            effect(&series("F2", 275.0, &rows), at(2), 0.9, 0.05).unwrap().outcome
        };
        assert_eq!(run(&[[100.0; 3], [120.0; 3]]), Outcome::TooEarly);
        assert_eq!(run(&[[250.0, 160.0, 170.0], [100.0; 3]]), Outcome::Cleared);
        assert_eq!(run(&[[280.0, 160.0, 170.0], [100.0; 3]]), Outcome::NotCleared);
        let quiet = series("F1", 275.0, &[[100.0; 3], [110.0; 3], [100.0; 3]]);
        assert_eq!(effect(&quiet, at(1), 0.9, 0.05).unwrap().outcome, Outcome::NothingToClear);
        assert!(effect(&quiet, at(9), 0.9, 0.05).is_none(), "nothing since the move");
    }

    #[test]
    fn the_register_round_trips_and_reads_a_german_spreadsheet() {
        let all = vec![charger("C1", "F2 T1", Some(L1)), charger("C2", "F2 T1", None)];
        assert_eq!(chargers_from_csv(&chargers_to_csv(&all)).unwrap(), all);
        let excel = format!("\u{feff}{}\r\nC1;ONS-7;F2 T1;1;14,5;L2;Netzservice;20.01.2026;m.PAD\r\n;;;;;;;;\r\n", CHARGERS_HEADER.replace(',', ";"));
        let c = &chargers_from_csv(&excel).unwrap()[0];
        assert_eq!((c.amps, c.conductors, c.measured.as_ref().unwrap().on.to_string().as_str()), (14.5, Conductors::One, "2026-01-20"));
    }

    #[test]
    fn a_register_with_a_mistake_is_refused_by_line() {
        for (row, why) in [
            ("C1,ONS-7,F2,2,16,,,,", "1 or 3"),
            ("C1,ONS-7,F2,3,NaN,,,,", "amps"),
            ("C1,ONS-7,F2,3,64,,,,", "amps"),
            ("C1,ONS-7,F2,3,16,L4,a,2026-01-20,b", "L1, L2 or L3"),
            ("C1,ONS-7,F2,3,16,L1,,,", "or none of them"),
            ("C1,ONS-7,F2,3,16,L1,a,31.02.2026,b", "not a date"),
            ("C1,ONS-7,F2,3,16", "9 fields"),
            ("C1,,F2,3,16,,,,", "must not be empty"),
        ] {
            let e = chargers_from_csv(&format!("{CHARGERS_HEADER}\n{row}\n")).unwrap_err();
            assert!(e.line == 2 && e.why.contains(why), "{row}: {e}");
        }
        let twice = format!("{CHARGERS_HEADER}\nC1,S,F,3,,,,,\nC1,S,F,3,,,,,\n");
        assert_eq!(chargers_from_csv(&twice).unwrap_err().line, 3);
        assert!(chargers_from_csv(CHARGERS_HEADER).unwrap_err().why.contains("no charger"));
        let e = plan(&[feeder()], &[charger("C1", "F9", None)], 0.9, 0.05).unwrap_err();
        assert!(e.to_string().contains("F9"));
    }
}
