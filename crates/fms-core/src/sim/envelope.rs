//! Operating envelopes for an unbalanced feeder, connection by connection.
//!
//! An envelope tells an aggregator how much power it may move behind the station without asking
//! again. A box gives each connection its own number, so every number must hold while every
//! neighbour takes theirs. A polytope hands over the limits themselves: one line per conductor and
//! per node phase that can bind, in the powers of the connections behind it. A car on L1 then uses
//! the room a neighbour on L2 never could.
//!
//! The voltage rows are gridflow's sensitivities at the operating point, one column per phase; the
//! conductor rows are Kirchhoff's current law. Both are linear and the feeder is not, so the rows
//! are pulled in until an exact four-wire power flow of points on their boundary finds nothing
//! within 1 % of a limit. That is a check on many points, not a proof for all of them.
//!
//! Everything here is a computation on the simulator's truth, for a bench. Nothing is commanded.

use super::{Feeder, PhaseError, PhaseLoad, PhaseTruth, Prng, Unbalance, WINTER, Wiring, base_kw, heat_share, memberships, nominal_of};
use crate::delivery::{Delivery, judge};
use crate::grid::Topology;
use crate::model::{DeviceKind, NodeId};
use crate::rules::V_EARLIEST;
use gridflow::{Complex64, Options, SensitivityOptions, Side, SitePhase, Solution, Terminal};
use serde::Serialize;
use std::collections::BTreeMap;

const PHASES: [Terminal; 3] = [Terminal::A, Terminal::B, Terminal::C];
/// Random boundary points solved exactly per round of tightening, and the most rounds.
const PROBES: (usize, usize) = (96, 8);
/// What every row keeps free of its limit, for the points no probe hit.
const MARGIN: f64 = 0.01;

/// A connection whose power the aggregator may move, 0 up to `max_kw`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Site {
    /// The connection.
    pub id: String,
    /// Where.
    pub node: NodeId,
    /// Its phases.
    pub wiring: Wiring,
    /// The most it draws, kW.
    pub max_kw: f64,
}

/// One limit that can bind: `Σ per_kw · kW ≤ room`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Facet {
    /// What binds: a conductor, or a node's phase voltage.
    pub limit: String,
    /// Per site, the share of the limit one kW uses up; negative where it relieves it.
    pub per_kw: Vec<f64>,
    /// The share of the limit left at the operating point.
    pub room: f64,
}

/// What the sites may draw together on top of the operating point's load.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Envelope {
    /// The sites, in the facets' order.
    pub sites: Vec<Site>,
    /// The polytope's rows that can bind within the sites' own maxima.
    pub facets: Vec<Facet>,
    /// The box: each site's own limit, kW, safe whatever the others draw within theirs.
    pub box_kw: Vec<f64>,
}

/// One row before pruning: the facet and where to read its value from a solved flow.
struct Row {
    facet: Facet,
    reads: Reads,
}

enum Reads {
    /// A line's phase conductor (or its neutral, when that carries more).
    Conductor(i64, Terminal),
    /// A phase of the transformer.
    Transformer(Terminal),
    /// A node's phase voltage to neutral.
    Voltage(i64, Terminal),
}

struct Limits<'a> {
    truth: &'a PhaseTruth,
    v_min: f64,
    /// Lines that leave the busbar.
    heads: Vec<i64>,
    transformer_a: f64,
}

impl Limits<'_> {
    /// How much of the limit `r` is in use, 1 at the limit.
    fn used(&self, s: &Solution, r: &Reads) -> f64 {
        match r {
            Reads::Conductor(line, t) => {
                let of = |t| s.loading(*line, Side::From, t).unwrap_or(0.0);
                of(*t).max(of(Terminal::N))
            }
            Reads::Transformer(t) => {
                self.heads.iter().map(|l| s.current(*l, Side::From, *t).unwrap_or_default()).sum::<Complex64>().norm() / self.transformer_a
            }
            // The band between nominal and the limit is the voltage's rating.
            Reads::Voltage(node, t) => (1.0 - s.u_neutral_pu(*node, *t).unwrap_or(1.0)) / (1.0 - self.v_min),
        }
    }
}

fn shares(w: Wiring) -> [f64; 3] {
    match w {
        Wiring::Three => [1.0 / 3.0; 3],
        Wiring::One(p) => std::array::from_fn(|i| f64::from(i == p.index())),
        Wiring::Shares(s) => s,
    }
}

fn with_sites(base: &[PhaseLoad], sites: &[Site], kw: &[f64]) -> Vec<PhaseLoad> {
    let extra = sites.iter().zip(kw).map(|(s, kw)| PhaseLoad { device: s.id.clone(), node: s.node.clone(), kw: *kw, wiring: Some(s.wiring) });
    base.iter().cloned().chain(extra).collect()
}

/// The envelope of `sites` on top of `base`: every conductor within its rating, neutral and
/// transformer included, and every phase voltage at or above `v_min` p.u. `None` when the
/// operating point already breaks a limit: there is no room to hand out.
///
/// # Errors
/// [`PhaseError`] when gridflow refuses the model or an operating point does not converge.
pub fn envelope(truth: &PhaseTruth, base: &[PhaseLoad], sites: &[Site], v_min: f64, seed: u64) -> Result<Option<Envelope>, PhaseError> {
    let spec = truth.spec().clone();
    let u_phase = spec.v_nom_kv * 1000.0 / 3f64.sqrt();
    let bus = &spec.transformer.node;
    let ids = truth.line_ids();
    let limits = Limits {
        truth,
        v_min,
        heads: spec.lines.iter().zip(ids).filter(|(l, _)| l.from == *bus).map(|(_, id)| *id).collect(),
        transformer_a: spec.transformer.rating.0 * 1000.0 / (3.0 * u_phase),
    };
    let nodes: std::collections::BTreeSet<i64> = sites.iter().filter_map(|s| truth.id_of(&s.node)).collect();
    let grid = truth.grid(base)?;
    let s = grid.sensitivities(&SensitivityOptions { nodes: Some(nodes.into_iter().collect()), phase: SitePhase::Each, ..SensitivityOptions::default() })?;

    // Nodes beyond each line, for Kirchhoff's rows.
    let parent: BTreeMap<&NodeId, usize> = spec.lines.iter().enumerate().map(|(i, l)| (&l.to, i)).collect();
    let behind = |line: usize, node: &NodeId| {
        let mut at = Some(node);
        while let Some(n) = at {
            match parent.get(n) {
                Some(i) if *i == line => return true,
                Some(i) => at = spec.lines.get(*i).map(|l| &l.from),
                None => return false,
            }
        }
        false
    };
    let mut rows: Vec<Row> = Vec::new();
    let mut push = |limit: String, reads: Reads, per_kw: Vec<f64>| {
        let room = 1.0 - MARGIN - limits.used(&s.solution, &reads);
        rows.push(Row { facet: Facet { limit, per_kw, room }, reads });
    };
    // Amperes per kW at the lowest voltage the envelope allows would be too careful: at 0.95 p.u.
    // the exact check corrects what is left.
    let amps = 1000.0 / (0.95 * u_phase * truth.power_factor());
    for (k, t) in PHASES.iter().enumerate() {
        let on = |site: &Site| shares(site.wiring)[k];
        for (i, (l, id)) in spec.lines.iter().zip(ids).enumerate() {
            let rated = l.rating.0 * 1000.0 / (3.0 * u_phase);
            let per_kw = sites.iter().map(|x| if behind(i, &x.node) { on(x) * amps / rated } else { 0.0 }).collect();
            push(format!("{} L{}", l.id, k + 1), Reads::Conductor(*id, *t), per_kw);
        }
        push(format!("{} L{}", spec.transformer.id, k + 1), Reads::Transformer(*t), sites.iter().map(|x| on(x) * amps / limits.transformer_a).collect());
        for node in spec.lines.iter().map(|l| &l.to) {
            let Some(id) = truth.id_of(node) else { continue };
            let Some(row) = s.row(id, *t) else { continue };
            let band = (1.0 - v_min) * u_phase;
            let per_kw = sites
                .iter()
                .map(|x| {
                    let of = |(t, share): (&Terminal, f64)| {
                        let column = truth.id_of(&x.node).and_then(|n| s.column(n, Some(*t)));
                        share * column.and_then(|c| s.du_dp.get(c * s.rows() + row)).copied().unwrap_or(0.0)
                    };
                    -PHASES.iter().zip(shares(x.wiring)).map(of).sum::<f64>() * 1000.0 / band
                })
                .collect();
            push(format!("{node} L{} voltage", k + 1), Reads::Voltage(id, *t), per_kw);
        }
    }
    if rows.iter().any(|r| r.facet.room <= 0.0) {
        return Ok(None);
    }

    // Pull each row in by what an exact power flow of boundary points finds over its limit.
    let mut rng = Prng::new(seed.wrapping_mul(977).wrapping_add(5));
    for _ in 0..PROBES.1 {
        let mut clean = true;
        // Each limit's own worst point first (everything that uses it up at its maximum, nothing
        // that relieves it), then requests at random.
        let aimed: Vec<Vec<f64>> = rows.iter().map(|r| aim(&r.facet, sites)).filter(|w| w.iter().any(|x| *x > 0.0)).collect();
        let mut wants: Vec<Vec<f64>> = Vec::with_capacity(aimed.len() + PROBES.0);
        for w in aimed {
            if !wants.contains(&w) {
                wants.push(w);
            }
        }
        wants.extend((0..PROBES.0).map(|_| draw(sites, &mut rng)));
        for want in wants {
            let facets: Vec<&Facet> = rows.iter().map(|r| &r.facet).collect();
            let kw = fill(&facets, &want, false);
            let solution = limits.truth.grid(&with_sites(base, sites, &kw))?.solve(&Options::default())?;
            for r in &mut rows {
                let over = limits.used(&solution, &r.reads) - (1.0 - MARGIN);
                if over > 1e-6 {
                    clean = false;
                    r.facet.room -= over;
                }
            }
        }
        if clean {
            break;
        }
    }
    if rows.iter().any(|r| r.facet.room <= 0.0) {
        return Ok(None);
    }
    // A row that holds with every site at its maximum never binds: the aggregator need not know it.
    let facets: Vec<Facet> =
        rows.into_iter().map(|r| r.facet).filter(|f| f.per_kw.iter().zip(sites).map(|(a, s)| a.max(0.0) * s.max_kw).sum::<f64>() > f.room).collect();
    let max: Vec<f64> = sites.iter().map(|s| s.max_kw).collect();
    let box_kw = fill(&facets.iter().collect::<Vec<_>>(), &max, true);
    Ok(Some(Envelope { sites: sites.to_vec(), facets, box_kw }))
}

/// The request that strains `f` most: its users at their maximum, everyone else at nothing.
fn aim(f: &Facet, sites: &[Site]) -> Vec<f64> {
    f.per_kw.iter().zip(sites).map(|(a, s)| if *a > 0.0 { s.max_kw } else { 0.0 }).collect()
}

/// A request at random: a random share of the sites, each at a random part of its maximum.
fn draw(sites: &[Site], rng: &mut Prng) -> Vec<f64> {
    let on = rng.uniform();
    sites.iter().map(|s| if rng.uniform() < on { s.max_kw * rng.uniform().sqrt() } else { 0.0 }).collect()
}

/// Raise every site towards what it wants at the same pace; when a row binds, the sites that use
/// it up stop where they are and the others go on. `worst` counts no relief from a neighbour: the
/// result then holds whatever the others draw below their own number.
fn fill(facets: &[&Facet], want: &[f64], worst: bool) -> Vec<f64> {
    let coefficient = |f: &Facet, i: usize| {
        let a = f.per_kw.get(i).copied().unwrap_or(0.0);
        if worst { a.max(0.0) } else { a }
    };
    let mut share = vec![0.0_f64; want.len()];
    let mut active: Vec<bool> = want.iter().map(|w| *w > 0.0).collect();
    let mut level = 0.0_f64;
    while active.iter().any(|a| *a) {
        // How far the active sites can rise together before a row binds.
        let mut next = 1.0_f64;
        let mut binding: Option<&Facet> = None;
        for f in facets {
            let (mut held, mut slope) = (0.0, 0.0);
            for (i, w) in want.iter().enumerate() {
                let a = coefficient(f, i) * w;
                if active.get(i) == Some(&true) { slope += a } else { held += a * share.get(i).copied().unwrap_or(0.0) }
            }
            if slope > 1e-12 {
                let at = ((f.room - held) / slope).max(level);
                if at < next {
                    (next, binding) = (at, Some(*f));
                }
            }
        }
        level = next;
        for (i, (s, on)) in share.iter_mut().zip(active.iter_mut()).enumerate() {
            if *on {
                *s = level;
                *on = binding.is_some_and(|f| coefficient(f, i) <= 0.0);
            }
        }
    }
    want.iter().zip(&share).map(|(w, s)| w * s).collect()
}

impl Envelope {
    /// The most of `want` (kW per site) that fits the polytope, every site raised at one pace.
    #[must_use]
    pub fn within(&self, want: &[f64]) -> Vec<f64> {
        fill(&self.facets.iter().collect::<Vec<_>>(), want, false)
    }

    /// The most of `want` that fits the box.
    #[must_use]
    pub fn within_box(&self, want: &[f64]) -> Vec<f64> {
        want.iter().zip(&self.box_kw).map(|(w, b)| w.min(*b)).collect()
    }

    /// Whether `kw` lies in the polytope.
    #[must_use]
    pub fn admits(&self, kw: &[f64]) -> bool {
        self.facets.iter().all(|f| f.per_kw.iter().zip(kw).map(|(a, x)| a * x).sum::<f64>() <= f.room + 1e-9)
    }
}

/// How an aggregator that stays inside an envelope fared through the evening.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Dispatch {
    /// `none`, `box` or `polytope`.
    pub envelope: &'static str,
    /// Minutes with a conductor above its rating or a phase voltage below the band.
    pub congested_minutes: f64,
    /// The most loaded conductor or phase voltage of the evening, per cent of its limit.
    pub peak_percent: f64,
    /// Energy the cars still owed at midnight, kWh.
    pub unserved_kwh: f64,
    /// The station's request, judged.
    pub delivery: Option<Delivery>,
}

/// Box against polytope on one feeder and evening.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Comparison {
    /// The feeder's seed.
    pub seed: u64,
    /// Charging points an aggregator moves.
    pub sites: usize,
    /// The envelope at the evening's peak, for the aggregator.
    pub envelope: Option<Envelope>,
    /// Requests drawn at random against that envelope, each solved exactly.
    pub requests: usize,
    /// The mean share of a request's power the box and the polytope let through.
    pub served_box: f64,
    /// See `served_box`.
    pub served_polytope: f64,
    /// Points the box or the polytope let through that an exact power flow finds over a limit.
    pub unsafe_box: usize,
    /// See `unsafe_box`.
    pub unsafe_polytope: usize,
    /// The largest excess of such a point, per cent of its limit.
    pub worst_excess_percent: f64,
    /// The evening without a request, then with it under no envelope, the box and the polytope.
    pub evening: Vec<Dispatch>,
}

/// The evening: quarter hours from 17:00 to midnight, the station's request from 18:00 to 20:00.
const EVENING: (f64, usize, std::ops::Range<usize>) = (17.0, 28, 4..12);
const STEP_H: f64 = 0.25;
/// Fresh requests the envelope at the peak is tried on.
const REQUESTS: usize = 200;

/// Compare box and polytope on the estate that charges on single phases: how much of an
/// aggregator's wish each lets through, whether it is safe, and how an evening with a station
/// request goes. The station asks the aggregator to keep the transformer at `cap` of its rating
/// from 18:00 to 20:00.
///
/// # Errors
/// If the generated feeder does not fit together (a bug) or gridflow cannot solve it.
pub fn compare(seed: u64, cap: f64) -> Result<Comparison, PhaseError> {
    let shape = super::Shape { heat_pumps: 0.3, wallboxes: 0.2, wallboxes_last_branch: 0.85, ..WINTER };
    let feeder = Feeder::generate(seed, shape, 0.3);
    let topo = Topology::new(feeder.grid.clone()).map_err(|_| PhaseError::Input("the generated feeder is not radial"))?;
    let unbalance = Unbalance { single_phase_charging: 0.7, on_l1: 0.6, uneven_base: true, worst_phase_station: false, rotated: false };
    let members = memberships(&feeder, seed, &unbalance);
    let truth = PhaseTruth::new(&topo, &feeder.lengths_m, 1.0);
    // An envelope that stays above the earliest § 14a trigger never leads to a limit.
    let v_min = V_EARLIEST.0;
    let mut rng = Prng::new(seed.wrapping_mul(389).wrapping_add(23));

    // The cars are the sites; everything else is the operating point.
    let mut sites = Vec::new();
    let mut cars = Vec::new();
    for ((c, hh), m) in feeder.connections.iter().zip(&feeder.households).zip(&members) {
        let nominal = nominal_of(c, DeviceKind::ChargingPoint);
        if nominal > 0.0 {
            let (wiring, max_kw) = m.charging.map_or((Wiring::Three, nominal), |p| (Wiring::One(p), super::SINGLE_PHASE_CHARGING_KW.min(nominal)));
            sites.push(Site { id: c.id.0.clone(), node: c.node.clone(), wiring, max_kw });
            cars.push((hh.ev_arrival, hh.ev_need));
        }
    }
    let base: Vec<Vec<PhaseLoad>> = (0..EVENING.1)
        .map(|s| {
            let h = EVENING.0 + s as f64 * STEP_H;
            let mut loads = Vec::new();
            for ((c, hh), m) in feeder.connections.iter().zip(&feeder.households).zip(&members) {
                let kw = base_kw(h) * hh.base_scale * (1.0 + 0.12 * rng.sym());
                let hp = nominal_of(c, DeviceKind::HeatPump) * heat_share(8.0, h);
                loads.push(PhaseLoad { device: c.id.0.clone(), node: c.node.clone(), kw, wiring: Some(m.base) });
                loads.push(PhaseLoad { device: c.id.0.clone(), node: c.node.clone(), kw: hp, wiring: Some(Wiring::Three) });
            }
            loads
        })
        .collect();
    let envelopes: Vec<Option<Envelope>> =
        base.iter().zip(0..).map(|(b, s)| envelope(&truth, b, &sites, v_min, seed.wrapping_add(s))).collect::<Result<_, PhaseError>>()?;

    // The worst conductor or phase voltage, 1 at its limit, and the station's kW.
    let judge_flow = |loads: &[PhaseLoad]| -> Result<(f64, f64), PhaseError> {
        let f = truth.flows(loads)?;
        let lines = f.worst.line.iter().zip(&feeder.grid.lines).map(|(kw, l)| kw.abs() / l.rating.0);
        let volts = f.worst.voltage.values().map(|v| (1.0 - v) / (1.0 - v_min));
        Ok((lines.chain(volts).fold(f.worst.transformer.abs() / feeder.grid.transformer.rating.0, f64::max), f.seen.transformer))
    };

    let peak = 8; // 19:00
    let mut out = Comparison {
        seed,
        sites: sites.len(),
        envelope: envelopes.get(peak).cloned().flatten(),
        requests: 0,
        served_box: 0.0,
        served_polytope: 0.0,
        unsafe_box: 0,
        unsafe_polytope: 0,
        worst_excess_percent: 0.0,
        evening: Vec::new(),
    };
    if let (Some(e), Some(base)) = (&out.envelope, base.get(peak)) {
        let mut fresh = Prng::new(seed.wrapping_mul(7919).wrapping_add(101));
        for _ in 0..REQUESTS {
            let want = draw(&sites, &mut fresh);
            let total: f64 = want.iter().sum();
            if total <= 0.0 {
                continue;
            }
            out.requests += 1;
            for (kw, served, bad) in
                [(e.within_box(&want), &mut out.served_box, &mut out.unsafe_box), (e.within(&want), &mut out.served_polytope, &mut out.unsafe_polytope)]
            {
                *served += kw.iter().sum::<f64>() / total;
                let (worst, _) = judge_flow(&with_sites(base, &sites, &kw))?;
                *bad += usize::from(worst > 1.0);
                out.worst_excess_percent = out.worst_excess_percent.max((worst - 1.0) * 100.0);
            }
        }
        let n = out.requests.max(1) as f64;
        (out.served_box, out.served_polytope) = (out.served_box / n, out.served_polytope / n);
    }

    // The evening, four times. The first is the baseline the request is judged against.
    let cap_kw = cap * feeder.grid.transformer.rating.0;
    let mut baseline: Vec<f64> = Vec::new();
    for name in ["no request", "none", "box", "polytope"] {
        let mut left: Vec<f64> = cars.iter().map(|(_, need)| *need).collect();
        let (mut metered, mut congested, mut worst_of) = (Vec::with_capacity(EVENING.1), 0.0, 0.0_f64);
        for (s, (base, envelope)) in base.iter().zip(&envelopes).enumerate() {
            let h = EVENING.0 + s as f64 * STEP_H;
            let want: Vec<f64> = sites
                .iter()
                .zip(&cars)
                .zip(&left)
                .map(|((site, (arrival, _)), left)| if h >= *arrival { site.max_kw.min(left / STEP_H) } else { 0.0 })
                .collect();
            let mut kw = match (name, envelope) {
                ("box", Some(e)) => e.within_box(&want),
                ("polytope", Some(e)) => e.within(&want),
                ("box" | "polytope", None) => vec![0.0; want.len()],
                _ => want,
            };
            if name != "no request" && EVENING.2.contains(&s) {
                // The station's request: what the cars may draw together, shared in proportion.
                let fixed: f64 = base.iter().map(|l| l.kw).sum();
                let sum: f64 = kw.iter().sum();
                let budget = (cap_kw - fixed).max(0.0);
                if sum > budget {
                    kw.iter_mut().for_each(|x| *x *= budget / sum);
                }
            }
            let (worst, station) = judge_flow(&with_sites(base, &sites, &kw))?;
            congested += if worst > 1.0 { STEP_H * 60.0 } else { 0.0 };
            worst_of = worst_of.max(worst);
            metered.push(station);
            for (l, x) in left.iter_mut().zip(&kw) {
                *l = (*l - x * STEP_H).max(0.0);
            }
        }
        let delivery = if name == "no request" {
            baseline = metered;
            None
        } else {
            let requested: Vec<f64> = baseline.get(EVENING.2).unwrap_or(&[]).iter().map(|b| (b - cap_kw).max(0.0)).collect();
            judge(&baseline, &metered, &requested, EVENING.2, STEP_H)
        };
        out.evening.push(Dispatch { envelope: name, congested_minutes: congested, peak_percent: worst_of * 100.0, unserved_kwh: left.iter().sum(), delivery });
    }
    Ok(out)
}
