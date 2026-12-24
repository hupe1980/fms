//! What needs the four-wire feeder: measured households, faults and operating envelopes.

use crate::Style;
use fms_core::phases::{ASSUMPTIONS, Verdict};
use fms_core::sim::{self, Measured, PhaseTruth};
use fms_core::state::MeteringSetup;
use jiff::Timestamp;
use std::path::Path;
use std::process::ExitCode;

/// The longest file read: a year of quarter hours.
const MAX_ROWS: usize = 366 * 96;
/// The most values it may span, gaps included: 160 MB.
const MAX_CELLS: usize = 20_000_000;

/// A file of per-phase series: `timestamp_utc,station_l1,station_l2,station_l3,<name>_l1,…`.
struct Wide {
    start: Timestamp,
    step_min: i64,
    station: Vec<[f64; 3]>,
    /// Per meter its phases, by step.
    meters: Vec<(String, Vec<[f64; 3]>)>,
}

/// Read `path`; an empty cell is a gap, and so is a missing row.
fn read_wide(path: &Path) -> Result<Wide, String> {
    let text = crate::bench::read_bounded(path)?;
    let mut lines = text.lines().enumerate();
    let header: Vec<&str> = lines.next().map(|(_, l)| l.trim().split(',').collect()).unwrap_or_default();
    let head = |why: String| format!("{}:1: {why}", path.display());
    let Some(("timestamp_utc", names)) = header.split_first().map(|(a, b)| (*a, b)) else {
        return Err(head("expected the header timestamp_utc,station_l1,station_l2,station_l3,<meter>_l1,…".into()));
    };
    let mut groups: Vec<(String, usize)> = Vec::new();
    for column in names {
        let (name, k) = column.rsplit_once("_l").ok_or_else(|| head(format!("{column}: a column is called <meter>_l1, _l2 or _l3")))?;
        let seen = groups.iter().any(|(g, _)| g == name);
        match groups.last_mut() {
            Some((last, n)) if last == name && k == (*n + 1).to_string() && *n < 3 => *n += 1,
            _ if k == "1" && !seen => groups.push((name.to_owned(), 1)),
            _ => return Err(head(format!("{column}: a meter's columns stand together, _l1 first, each once"))),
        }
    }
    if groups.first() != Some(&("station".to_owned(), 3)) {
        return Err(head("the first three columns are the station's: station_l1,station_l2,station_l3".into()));
    }
    if let Some((name, n)) = groups.iter().find(|(_, n)| *n != 3) {
        return Err(head(format!("{name} has {n} of the three phases")));
    }
    let mut rows: Vec<(Timestamp, Vec<f64>)> = Vec::new();
    for (i, line) in lines.filter(|(_, l)| !l.trim().is_empty()) {
        let at = |what: String| format!("{}:{}: {what}", path.display(), i + 1);
        let mut cells = line.trim().split(',');
        let t: Timestamp = cells.next().unwrap_or_default().parse().map_err(|e| at(format!("timestamp: {e}")))?;
        let values = cells
            .map(|c| match c {
                "" => Ok(f64::NAN),
                c => c.parse::<f64>().ok().filter(|v| v.is_finite()).ok_or_else(|| at(format!("{c:?} is not a number"))),
            })
            .collect::<Result<Vec<f64>, _>>()?;
        if values.len() != names.len() {
            return Err(at(format!("expected {} fields", names.len() + 1)));
        }
        if rows.last().is_some_and(|(last, _)| *last >= t) {
            return Err(at("not after the previous row".into()));
        }
        rows.push((t, values));
    }
    let (Some((start, _)), Some((second, _))) = (rows.first(), rows.get(1)) else { return Err(format!("{}: fewer than two rows", path.display())) };
    let step = rows.iter().zip(rows.iter().skip(1)).map(|(a, b)| b.0.duration_since(a.0).as_secs()).min().unwrap_or(0);
    if step == 0 || step % 60 != 0 {
        return Err(format!("{}: the rows are not whole minutes apart ({start}, {second})", path.display()));
    }
    let slot = |t: Timestamp| t.duration_since(*start).as_secs();
    let n = usize::try_from(rows.last().map_or(0, |(t, _)| slot(*t)) / step).unwrap_or(usize::MAX).saturating_add(1);
    if n > MAX_ROWS {
        return Err(format!("{}: {n} steps; at most {MAX_ROWS}", path.display()));
    }
    if n.saturating_mul(names.len()) > MAX_CELLS {
        return Err(format!("{}: {n} steps of {} columns; at most {MAX_CELLS} values", path.display(), names.len()));
    }
    let mut grid = vec![vec![f64::NAN; n]; names.len()];
    for (t, values) in &rows {
        if slot(*t) % step != 0 {
            return Err(format!("{}: {t} is off the {}-minute grid of the first row", path.display(), step / 60));
        }
        let at = usize::try_from(slot(*t) / step).unwrap_or(usize::MAX);
        for (column, v) in grid.iter_mut().zip(values) {
            if let Some(cell) = column.get_mut(at) {
                *cell = *v;
            }
        }
    }
    let mut grid = grid.into_iter();
    let mut meters: Vec<(String, Vec<[f64; 3]>)> = groups.into_iter().map(|(name, k)| (name, triples(&grid.by_ref().take(k).collect::<Vec<_>>()))).collect();
    let station = meters.remove(0).1;
    Ok(Wide { start: *start, step_min: step / 60, station, meters })
}

/// Three columns as one triple per step.
fn triples(columns: &[Vec<f64>]) -> Vec<[f64; 3]> {
    let n = columns.first().map_or(0, Vec::len);
    (0..n).map(|i| std::array::from_fn(|k| columns.get(k).and_then(|c| c.get(i)).copied().unwrap_or(f64::NAN))).collect()
}

/// `fms bench households`.
pub(crate) fn households(file: &Path, source: &str, seed: u64, json: bool, st: &Style) -> Result<ExitCode, String> {
    let wide = read_wide(file)?;
    let mut houses = Vec::with_capacity(wide.meters.len());
    for (name, watts) in wide.meters {
        if watts.iter().flatten().any(|v| v.is_nan()) {
            return Err(format!("{}: {name} has a gap", file.display()));
        }
        houses.push((name, watts.into_iter().map(|w| w.map(|x| x / 1000.0)).collect()));
    }
    if wide.station.iter().flatten().any(|v| v.is_nan()) {
        return Err(format!("{}: the station's voltage has a gap", file.display()));
    }
    let measured = Measured { start: wide.start, step_min: wide.step_min, station_v: wide.station, houses };
    // The metering FNN Hinweis Netzzustandsermittlung, Table 1, asks for, and the sparser one.
    let setups = [("transformer, 30 %", MeteringSetup::Transformer, 0.3), ("feeder heads, 15 %", MeteringSetup::Feeders, 0.15)];
    let reports = std::thread::scope(|s| {
        let runs: Vec<_> = setups.iter().map(|(_, ons, metered)| s.spawn(|| sim::households(&measured, seed, *ons, *metered))).collect();
        runs.into_iter().map(|r| r.join().map_err(|_| "a run stopped".to_owned())?.map_err(|e| e.to_string())).collect::<Result<Vec<_>, String>>()
    })?;
    if json {
        let doc = serde_json::json!({"source": source, "seed": seed, "assumptions": ASSUMPTIONS,
            "runs": setups.iter().zip(&reports).map(|((name, ..), r)| serde_json::json!({"metering": name, "report": r})).collect::<Vec<_>>()});
        println!("{}", serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())?);
        return Ok(ExitCode::SUCCESS);
    }
    let Some(first) = reports.first() else { return Ok(ExitCode::SUCCESS) };
    println!(
        "{}",
        st.bold(&format!(
            "Measured households · {} houses behind {} connections · {} steps of {} min",
            first.houses, first.connections, first.steps, measured.step_min
        ))
    );
    println!(
        "{}",
        st.dim(&format!("Loads and busbar voltage: {source}. The feeder's topology is synthetic (seed {seed}); the truth is four-wire (gridflow)."))
    );
    println!("{}", st.dim("The profiles have never seen these houses. Errors in volts, phase to neutral: mean absolute / RMS / P99 / largest."));
    println!();
    println!(
        "{}",
        st.dim(&format!(
            "  {:<20} {:<26} {:<26} {:<26} {:<26} {:>11}",
            "metering", "against the mean phase", "against each phase", "at the customer's meter", "… with the busbar read", "P99 current"
        ))
    );
    for ((name, ..), r) in setups.iter().zip(&reports) {
        let cell = |e: &sim::VoltError| format!("{:.2} / {:.2} / {:.2} / {:.2}", e.mae_v, e.rmse_v, e.p99_v, e.max_v);
        println!(
            "  {name:<20} {:<26} {:<26} {:<26} {:<26} {:>9.1} %",
            cell(&r.mean_phase),
            cell(&r.each_phase),
            cell(&r.at_the_meter),
            cell(&r.with_busbar),
            r.current_p99 * 100.0
        );
    }
    println!();
    println!("{}", st.dim("At the customer's meter the busbar moves as the station measured it. Told nothing, the estimator holds it at 230 V; told the three phase voltages (class 0.5), it follows."));
    println!(
        "  phase voltages {:.3} to {:.3} p.u. below a nominal busbar · unbalance up to {:.1} % (EN 50160: 2 %)",
        first.phase_voltage.0, first.phase_voltage.1, first.unbalance_percent
    );
    println!();
    println!("{}", st.bold("Rotation · from the station's per-phase currents"));
    for a in &first.station {
        let peak = a.peak_percent.map(|p| format!("{p:.0}")).join(" / ");
        let line = format!("  {:<8} L1 / L2 / L3 peak {peak} % of its rating", a.asset);
        match (&a.verdict, &a.rotation) {
            (Verdict::Rotate, Some(r)) => println!("{line}: {}", st.bad(&r.to_string())),
            (Verdict::Reinforce, _) => println!("{line}: {}", st.bad("no rotation clears it")),
            _ => println!("{line}"),
        }
    }
    for a in ASSUMPTIONS {
        println!("{}", st.dim(&format!("  {a}")));
    }
    Ok(ExitCode::SUCCESS)
}

/// A station fuse's rating is the cable's; it melts within hours at this multiple of it.
const FUSE_MELTS: f64 = 1.6;

/// `fms bench faults`: exit 1 when a fault the fuse leaves standing would make fms limit someone.
pub(crate) fn faults(seed: u64, json: bool, st: &Style) -> Result<ExitCode, String> {
    let day = sim::day("cold-snap").ok_or("no reference day")?;
    let feeder = sim::Feeder::generate(seed, day.shape, day.metered);
    let topo = fms_core::grid::Topology::new(feeder.grid.clone()).map_err(|e| format!("{e:?}"))?;
    let truth = PhaseTruth::new(&topo, &feeder.lengths_m, 1.0);
    let kva = feeder.grid.transformer.rating.0 * 1000.0;
    // A 4 % transformer behind a stiff grid; the same feeder on inverters that give 1.5 times
    // their rating and no more.
    let cases =
        [("grid, bolted", kva / 0.04, 0.0), ("grid, 0.5 Ω", kva / 0.04, 0.5), ("inverters, bolted", kva * 1.5, 0.0), ("inverters, 0.5 Ω", kva * 1.5, 0.5)];
    let trigger = fms_core::rules::RuleSet::current().trigger;
    let mut rows = Vec::new();
    for (name, sk, ohm) in cases {
        for (node, amps) in truth.weakest_faults(sk, ohm).map_err(|e| e.to_string())? {
            // The feeder head on the way there: the fuse, and what the station's instrument reads.
            let mut at = node.clone();
            let mut head = None;
            while let Some(l) = feeder.grid.lines.iter().find(|l| l.to == at) {
                (head, at) = (Some(l), l.from.clone());
            }
            let Some(head) = head else { continue };
            let rated = head.rating.0 * 1000.0 / (3f64.sqrt() * feeder.grid.v_nom_kv * 1000.0);
            let (fuse, seen) = (amps / rated, amps / 3.0 / rated);
            rows.push((name, node.to_string(), head.id.clone(), rated, amps, fuse >= FUSE_MELTS, seen));
        }
    }
    let mistaken = rows.iter().filter(|r| !r.5 && r.6 >= trigger).count();
    let code = if mistaken == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE };
    if json {
        let doc: Vec<_> = rows
            .iter()
            .map(|(case, node, head, rated, amps, melts, seen)| {
                serde_json::json!({"case": case, "node": node, "feeder": head, "rated_a": rated, "fault_a": amps, "fuse_melts": melts, "balanced_loading": seen})
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())?);
        return Ok(code);
    }
    println!("{}", st.bold(&format!("Faults · one phase to neutral at each branch's end · seed {seed}")));
    println!("{}", st.dim("Smallest current by IEC 60909-0 (gridflow; c = 0.90, 80 °C). Seen: the mean phase, which is all a balanced instrument reports."));
    println!("{}", st.dim("⚠ from memory, not checked against the text: a gG fuse needs about 1.6 times its rating to melt at all; whether it clears in time is another question."));
    println!();
    println!("{}", st.dim(&format!("  {:<18} {:<8} {:<7} {:>8} {:>8} {:>8}  {}", "source", "end", "fuse", "rated", "fault", "seen", "")));
    for (case, node, head, rated, amps, melts, seen) in &rows {
        let verdict = if *melts {
            st.dim("the fuse melts")
        } else if *seen >= trigger {
            st.bad("the fuse holds and fms would take it for load")
        } else {
            st.bad("the fuse holds; fms sees no congestion")
        };
        println!("  {case:<18} {node:<8} {head:<7} {rated:>6.0} A {amps:>6.0} A {:>6.0} %  {verdict}", seen * 100.0);
    }
    println!();
    let standing = rows.iter().filter(|r| !r.5).count();
    println!("{standing} of {} faults leave the fuse whole. fms is no protection: it neither detects a fault nor clears one.", rows.len());
    if mistaken > 0 {
        println!("{}", st.bad(&format!("{mistaken} of them read as congestion: fms would limit customers for a fault.")));
    }
    Ok(code)
}

/// `fms bench envelope`: exit 1 when the polytope lets an unsafe point through.
pub(crate) fn envelope(seeds: u64, cap: f64, json: bool, export: Option<&Path>, st: &Style) -> Result<ExitCode, String> {
    let rows = std::thread::scope(|s| {
        let runs: Vec<_> = (1..=seeds).map(|seed| s.spawn(move || sim::compare_envelopes(seed, cap))).collect();
        runs.into_iter().map(|r| r.join().map_err(|_| "a run stopped".to_owned())?.map_err(|e| e.to_string())).collect::<Result<Vec<_>, String>>()
    })?;
    if let Some(dir) = export {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        for r in &rows {
            let path = dir.join(format!("envelope-seed{}.json", r.seed));
            let text = serde_json::to_string_pretty(&r.envelope).map_err(|e| e.to_string())?;
            std::fs::write(&path, format!("{text}\n")).map_err(|e| format!("{}: {e}", path.display()))?;
        }
    }
    let wrong: usize = rows.iter().map(|r| r.unsafe_polytope + r.unsafe_box).sum();
    let code = if wrong == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE };
    if json {
        println!("{}", serde_json::to_string_pretty(&rows).map_err(|e| e.to_string())?);
        return Ok(code);
    }
    println!("{}", st.bold("Operating envelopes · an estate charging on single phases · box against polytope"));
    println!("{}", st.dim("At 19:00, an aggregator's requests at random: the share of the power each envelope lets through, and points an exact four-wire power flow finds over a limit."));
    println!();
    println!("{}", st.dim(&format!("  {:<5} {:>5} {:>7} {:>9} {:>10} {:>9} {:>8}", "seed", "cars", "limits", "box", "polytope", "requests", "unsafe")));
    for r in &rows {
        let Some(e) = &r.envelope else {
            println!("  {:<5} {:>5}  {}", r.seed, r.sites, st.dim("the feeder is over a limit without the cars: no envelope"));
            continue;
        };
        let bad = r.unsafe_box + r.unsafe_polytope;
        println!(
            "  {:<5} {:>5} {:>7} {:>7.1} % {:>8.1} % {:>9} {}",
            r.seed,
            r.sites,
            e.facets.len(),
            r.served_box * 100.0,
            r.served_polytope * 100.0,
            r.requests,
            if bad == 0 { st.good(&format!("{bad:>8}")) } else { st.bad(&format!("{bad:>8} (by up to {:.2} %)", r.worst_excess_percent)) }
        );
    }
    println!();
    println!("{}", st.bold(&format!("The evening · the station asks for at most {:.0} % of the transformer, 18:00 to 20:00", cap * 100.0)));
    println!("{}", st.dim("Delivered against requested energy, intervals below 0.9 of the request, and what came back above the baseline by midnight (arXiv 2612.21909, Eqs. 65–69)."));
    println!();
    println!(
        "{}",
        st.dim(&format!(
            "  {:<5} {:<11} {:>9} {:>7} {:>9} {:>9} {:>6} {:>8} {:>9} {:>10}",
            "seed", "envelope", "congested", "peak", "requested", "delivered", "short", "tracking", "rebound", "unserved"
        ))
    );
    for r in &rows {
        for (k, d) in r.evening.iter().enumerate() {
            let seed = if k == 0 { r.seed.to_string() } else { String::new() };
            let minutes = format!("{:>5.0} min", d.congested_minutes);
            let minutes = if d.congested_minutes > 0.0 { st.bad(&minutes) } else { st.good(&minutes) };
            let judged = d.delivery.map_or_else(
                || format!("{:>9} {:>9} {:>6} {:>8} {:>9}", "–", "–", "–", "–", "–"),
                |x| {
                    let ratio = x.ratio.map_or_else(|| "–".to_owned(), |q| format!("{:.0} %", q * 100.0));
                    format!(
                        "{:>9} {ratio:>9} {:>6} {:>8} {:>9}",
                        format!("{:.0} kWh", x.requested_kwh),
                        x.short_intervals,
                        format!("{:.1} kW", x.tracking_rmse_kw),
                        format!("{:.0} kWh", x.rebound_kwh)
                    )
                },
            );
            println!("  {seed:<5} {:<11} {minutes} {:>5.0} % {judged} {:>10}", d.envelope, d.peak_percent, format!("{:.0} kWh", d.unserved_kwh));
        }
    }
    Ok(code)
}
