//! `fms bench`: measure the decision core against physics and against measured feeders.
use crate::Style;
use clap::Subcommand;
use fms_core::engine::Output;
use fms_core::phases::{Assessment, Verdict};
use fms_core::sim::{self, Accuracy, Day, STEPS_PER_DAY, Shape};
use fms_core::state::MeteringSetup;
use jiff::civil::Date;
use jiff::{SignedDuration, Timestamp};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// FNN Hinweis Netzzustandsermittlung §6: P99 bounds on minute values.
const CURRENT_BOUND: f64 = 0.10;
const VOLTAGE_BOUND: f64 = 0.02;

#[derive(Subcommand)]
pub enum Command {
    /// The estimator against an AC power flow, per FNN Hinweis Netzzustandsermittlung §6: P99 of
    /// the current error within 10 % of the rating, of the voltage error within 2 % of U_n.
    Accuracy {
        /// The reference day.
        #[arg(long, default_value = "cold-snap")]
        day: String,
        /// Seeds (feeders) per configuration.
        #[arg(long, default_value_t = 3, value_parser = clap::value_parser!(u64).range(1..=50))]
        seeds: u64,
        /// cos φ of every load in the AC truth (the estimator assumes 1).
        #[arg(long, default_value_t = 1.0)]
        power_factor: f64,
        /// Print the rows as JSON.
        #[arg(long)]
        json: bool,
    },
    /// The FMS against a voltage-feedback baseline (VFBR, arXiv:2611.33300) and no control, per
    /// reference day: congested minutes (thermal or voltage), bus-time samples below the rule
    /// set's band and below 0.95 p.u., curtailed kWh and its price per congested minute avoided.
    /// The grid comes first: fewer congested minutes win, curtailment breaks a tie. Exit 1 if the
    /// baseline wins a day.
    Baseline {
        /// The reference day, or `all`.
        #[arg(long, default_value = "all")]
        day: String,
        /// The feeder seed.
        #[arg(long, default_value_t = 1)]
        seed: u64,
        /// Print the comparisons as JSON.
        #[arg(long)]
        json: bool,
    },
    /// The balanced view against the four-wire truth (gridflow, TN-C-S): minutes a conductor or
    /// a phase voltage is out of limits while the mean phase is not, which observation would
    /// have seen them, and what reading the station's worst phase or rotating the phases does.
    /// Then the rotation planned from the station's per-phase currents and the chargers' measured
    /// phases, carried out on the truth. Exit 1 if it leaves an overload only one conductor sees.
    Phases {
        /// The reference day.
        #[arg(long, default_value = "single-phase-evening")]
        day: String,
        /// Seeds (feeders).
        #[arg(long, default_value_t = 3, value_parser = clap::value_parser!(u64).range(1..=50))]
        seeds: u64,
        /// Every load symmetric: the negative control.
        #[arg(long)]
        symmetric: bool,
        /// Print the reports as JSON, each household's wiring included.
        #[arg(long)]
        json: bool,
        /// Write each seed's files for `fms rotation` here: `station-seed<N>.csv` without control,
        /// `moved-seed<N>.csv` after the moves, and the register `chargers-seed<N>.csv`.
        #[arg(long)]
        export: Option<PathBuf>,
    },
    /// The estimator on households somebody measured, per phase, that no profile has seen: errors
    /// in volts against the mean phase, each phase and the customer's meter; and what the
    /// station's phases say.
    Households {
        /// CSV `timestamp_utc,station_l1,station_l2,station_l3,<house>_l1,…`: volts at the station,
        /// watts at the houses (`scripts/wpuq-excerpt.py`).
        file: PathBuf,
        /// Where the measurements come from, printed with every result.
        #[arg(long)]
        source: String,
        /// The seed of the synthetic feeder.
        #[arg(long, default_value_t = 1)]
        seed: u64,
        /// Print the reports as JSON.
        #[arg(long)]
        json: bool,
    },
    /// The weakest fault at each branch's end, on the grid and on inverters: does the fuse melt,
    /// and would fms take the current for load? Exit 1 if it would.
    Faults {
        /// The feeder seed.
        #[arg(long, default_value_t = 1)]
        seed: u64,
        /// Print the faults as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Operating envelopes for an aggregator on an unbalanced feeder: one number per connection
    /// (box) against the limits themselves (polytope), each checked by an exact power flow, and an
    /// evening with a station request, judged by delivery and rebound. Exit 1 if an envelope lets
    /// an unsafe point through.
    Envelope {
        /// Seeds (feeders).
        #[arg(long, default_value_t = 3, value_parser = clap::value_parser!(u64).range(1..=20))]
        seeds: u64,
        /// What the station asks for from 18:00 to 20:00: the share of the transformer's rating.
        #[arg(long, default_value_t = 0.5, value_parser = share)]
        cap: f64,
        /// Print the comparisons as JSON.
        #[arg(long)]
        json: bool,
        /// Write each feeder's 19:00 envelope here as JSON, for an aggregator.
        #[arg(long, value_name = "DIR")]
        export: Option<PathBuf>,
    },
    /// Day-ahead feeder-head load forecasts scored with probcast: fms's forecast against
    /// probcast's baselines, and an open model's recorded forecasts when given.
    /// Ranks by weighted interval score; prints peak error and 80 % coverage. Exit 1 if an open
    /// model was given and fms does not beat it.
    Forecast {
        /// 15-minute CSV `timestamp_utc,p_kw` (`scripts/feederbw-excerpt.py --quarter-hours`); repeat per feeder.
        #[arg(long = "load", required = true)]
        loads: Vec<PathBuf>,
        /// The open model's forecasts for the same feeder, `issued_at,target_utc,q0.1,…,q0.9`
        /// (`scripts/chronos-baseline.py`); one per `--load`, in order.
        #[arg(long = "open-model")]
        open_model: Vec<PathBuf>,
        /// The region's hourly weather as forecast, `timestamp_utc,available_at,temperature_c,radiation_w_m2`
        /// (`scripts/day-ahead-weather.py`). No model reads a value before it was available; give
        /// the open model the same file.
        #[arg(long)]
        weather: Option<PathBuf>,
        /// Print the ranking as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Limits on a measured feeder-head load: a synthetic feeder sized from the feeder's master
    /// data, its household base loads scaled so the uncontrolled feeder draws the measured power,
    /// run with and without the FMS, one simulated day per local day of the file.
    Feeder {
        /// CSV `timestamp_utc,p_kw`, one row per minute (as `scripts/feederbw-excerpt.py` writes it).
        #[arg(long)]
        load: PathBuf,
        /// FeederBW `feeder_metadata.csv` (housing units, heat-pump, charging and PV kW).
        #[arg(long)]
        meta: PathBuf,
        /// The feeder number in the metadata; by default the digits of the load file's name.
        #[arg(long)]
        feeder: Option<u32>,
        /// Rating of the synthetic station, kVA (FeederBW publishes none).
        #[arg(long, default_value_t = 250.0)]
        transformer_kva: f64,
        /// Seed of the synthetic feeder.
        #[arg(long, default_value_t = 1)]
        seed: u64,
        /// Folder for `run.jsonl` and `summary.json`.
        #[arg(long)]
        out: PathBuf,
    },
}

/// The three radial configurations of FNN Hinweis 2e, Table 1, each at its required share.
const CONFIGURATIONS: [(&str, MeteringSetup, f64); 3] =
    [("feeders + 15 %", MeteringSetup::Feeders, 0.15), ("transformer + 30 %", MeteringSetup::Transformer, 0.30), ("none + 70 %", MeteringSetup::None, 0.70)];

/// The sparse field study fms is compared with: a real 50-node Danish LV feeder (400 kVA,
/// 10.4/0.4 kV), per-phase voltage meters at 6 of 50 nodes (12 %), 15-minute values, scored at
/// three withheld nodes on four dates (arXiv 2609.29315, Table 1, CC BY 4.0). Its estimator
/// (MSLP) and the single-stage LP it improves on, in volts phase to neutral.
const FIELD: FieldResult = FieldResult {
    source: "arXiv 2609.29315, Table 1: real 50-node Danish LV feeder, voltage meters at 12 % of nodes, 15 min, 4 dates",
    mslp_mae_v: (0.641, 0.867),
    mslp_rmse_v: (0.842, 1.141),
    mslp_max_v: (3.437, 7.581),
    lp_rmse_v: (0.999, 1.377),
};

#[derive(serde::Serialize)]
struct FieldResult {
    source: &'static str,
    mslp_mae_v: (f64, f64),
    mslp_rmse_v: (f64, f64),
    mslp_max_v: (f64, f64),
    lp_rmse_v: (f64, f64),
}

/// The field study's sparsity in fms's terms: the station measured, 12 % of households metered.
/// Below FNN's required 30 %: fms does not limit on it, but it still estimates.
const SPARSE: (&str, MeteringSetup, f64) = ("transformer + 12 % ¹", MeteringSetup::Transformer, 0.12);

#[derive(serde::Serialize)]
struct Row {
    configuration: &'static str,
    seed: u64,
    #[serde(flatten)]
    accuracy: Accuracy,
    pass: bool,
}

pub fn run(cmd: Command, st: &Style) -> Result<ExitCode, String> {
    match cmd {
        Command::Accuracy { day, seeds, power_factor, json } => accuracy(&day, seeds, power_factor, json, st),
        Command::Baseline { day, seed, json } => baseline(&day, seed, json, st),
        Command::Phases { day, seeds, symmetric, json, export } => phases(&day, seeds, symmetric, json, export.as_deref(), st),
        Command::Households { file, source, seed, json } => crate::four_wire::households(&file, &source, seed, json, st),
        Command::Faults { seed, json } => crate::four_wire::faults(seed, json, st),
        Command::Envelope { seeds, cap, json, export } => crate::four_wire::envelope(seeds, cap, json, export.as_deref(), st),
        Command::Forecast { loads, open_model, weather, json } => crate::forecast::run(&loads, &open_model, weather.as_deref(), json, st),
        Command::Feeder { load, meta, feeder, transformer_kva, seed, out } => feeder_run(&load, &meta, feeder, transformer_kva, seed, &out, st),
    }
}

fn accuracy(day: &str, seeds: u64, power_factor: f64, json: bool, st: &Style) -> Result<ExitCode, String> {
    if !(0.1..=1.0).contains(&power_factor) {
        return Err("--power-factor is a cos φ between 0.1 and 1".into());
    }
    let d = sim::day(day).ok_or_else(|| format!("no day called {day:?} — `fms days` lists them"))?;
    let mut rows = Vec::new();
    for (configuration, ons, share) in CONFIGURATIONS.into_iter().chain([SPARSE]) {
        for seed in 1..=seeds {
            let accuracy = sim::accuracy(&d, seed, ons, share, power_factor).map_err(|e| e.to_string())?;
            let pass = accuracy.current_p99 <= CURRENT_BOUND && accuracy.voltage_p99 <= VOLTAGE_BOUND;
            rows.push(Row { configuration, seed, accuracy, pass });
        }
    }
    // FNN's bounds judge the configurations FNN names; the sparse row is a comparison only.
    let judged = |r: &&Row| r.configuration != SPARSE.0;
    if json {
        let doc = serde_json::json!({ "rows": rows, "field": FIELD });
        println!("{}", serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())?);
    } else {
        println!("{}", st.bold(&format!("Grid state accuracy · {day} · cos φ {power_factor} · AC truth (gridflow)")));
        println!("{}", st.dim("  configuration          seed   current P99 (≤ 10 %)   voltage P99 (≤ 2 %)      voltage error MAE / RMSE / max"));
        for r in &rows {
            let verdict = if !judged(&r) {
                st.dim("·")
            } else if r.pass {
                st.good("✓")
            } else {
                st.bad("✗")
            };
            println!(
                "  {:<22} {:>4}   {:>10.2} %            {:>9.3} %         {verdict}   {:>6.2} / {:.2} / {:.2} V",
                r.configuration,
                r.seed,
                r.accuracy.current_p99 * 100.0,
                r.accuracy.voltage_p99 * 100.0,
                r.accuracy.voltage_mae_v,
                r.accuracy.voltage_rmse_v,
                r.accuracy.voltage_max_v
            );
        }
        let sparse: Vec<&Row> = rows.iter().filter(|r| !judged(r)).collect();
        let worst = |f: fn(&Row) -> f64| sparse.iter().map(|r| f(r)).fold(0.0, f64::max);
        println!();
        println!(
            "  {} fms, sparse: RMSE up to {:.2} V, max up to {:.2} V. Field (MSLP): RMSE {:.2}–{:.2} V, max {:.2}–{:.2} V; its single-stage LP: RMSE {:.2}–{:.2} V.",
            st.bold("¹"),
            worst(|r| r.accuracy.voltage_rmse_v),
            worst(|r| r.accuracy.voltage_max_v),
            FIELD.mslp_rmse_v.0,
            FIELD.mslp_rmse_v.1,
            FIELD.mslp_max_v.0,
            FIELD.mslp_max_v.1,
            FIELD.lp_rmse_v.0,
            FIELD.lp_rmse_v.1
        );
        println!("{}", st.dim(&format!("    {}.", FIELD.source)));
        println!("{}", st.dim("    Not like for like, and the synthetic truth flatters fms: its loads follow the profiles the estimator assumes, the feeder is balanced, its meters report power (no voltage) and every node is scored. The field figure is the one to meet on an operator's feeder. 12 % is below FNN's 30 %: fms estimates but would not limit."));
    }
    Ok(if rows.iter().filter(judged).all(|r| r.pass) { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}

/// Largest load or metadata file read.
const MAX_FILE: u64 = 64 * 1024 * 1024;

pub(crate) fn read_bounded(path: &Path) -> Result<String, String> {
    let len = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?.len();
    if len > MAX_FILE {
        return Err(format!("{}: {len} bytes, more than 64 MiB", path.display()));
    }
    std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// The load file: strictly increasing UTC minutes with a finite power each.
fn read_load(path: &Path) -> Result<Vec<(Timestamp, f64)>, String> {
    let text = read_bounded(path)?;
    let mut lines = text.lines().enumerate();
    if lines.next().map(|(_, l)| l.trim()) != Some("timestamp_utc,p_kw") {
        return Err(format!("{}:1: expected the header timestamp_utc,p_kw", path.display()));
    }
    let mut rows: Vec<(Timestamp, f64)> = Vec::new();
    for (i, line) in lines {
        let at = |what: &str| format!("{}:{}: {what}", path.display(), i + 1);
        let (t, p) = line.trim().split_once(',').ok_or_else(|| at("expected timestamp_utc,p_kw"))?;
        let t: Timestamp = t.parse().map_err(|e| at(&format!("timestamp: {e}")))?;
        let p: f64 = p.parse().map_err(|e| at(&format!("p_kw: {e}")))?;
        if !p.is_finite() || p.abs() > 100_000.0 {
            return Err(at("p_kw must be finite and within ±100 MW"));
        }
        if rows.last().is_some_and(|&(last, _)| t <= last) {
            return Err(at("timestamps must increase"));
        }
        rows.push((t, p));
    }
    if rows.is_empty() {
        return Err(format!("{}: no rows", path.display()));
    }
    Ok(rows)
}

/// The feeder's master data in effect on `on` (else its earliest row).
fn read_meta(path: &Path, feeder: u32, on: Date) -> Result<(usize, f64, f64, f64), String> {
    let text = read_bounded(path)?;
    let mut lines = text.lines();
    let header: Vec<&str> = lines.next().unwrap_or_default().split(',').collect();
    let col = |name: &str| header.iter().position(|h| *h == name).ok_or_else(|| format!("{}: no column {name}", path.display()));
    let (f, d, units, hp, ev, pv) =
        (col("feeder")?, col("date")?, col("housing_units_count")?, col("heat_pumps_kW")?, col("EV_chargers_kW")?, col("PV_systems_kW")?);
    let mut best: Option<(Date, (usize, f64, f64, f64))> = None;
    for (i, line) in lines.enumerate() {
        let cells: Vec<&str> = line.split(',').collect();
        let cell = |c: usize| cells.get(c).copied().ok_or_else(|| format!("{}:{}: short row", path.display(), i + 2));
        if cell(f)?.parse::<u32>().ok() != Some(feeder) {
            continue;
        }
        let bad = |what: &str| format!("{}:{}: {what}", path.display(), i + 2);
        let date: Date = cell(d)?.parse().map_err(|_| bad("date"))?;
        let kw = |c: usize| cell(c)?.parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0).ok_or_else(|| bad("kW must be finite and ≥ 0"));
        let row = (cell(units)?.parse().map_err(|_| bad("housing_units_count"))?, kw(hp)?, kw(ev)?, kw(pv)?);
        let better = match best {
            None => true,
            Some((b, _)) => (date <= on && (b > on || date > b)) || (b > on && date < b),
        };
        if better {
            best = Some((date, row));
        }
    }
    best.map(|(_, r)| r).ok_or_else(|| format!("{}: no rows for feeder {feeder}", path.display()))
}

/// One local day of five-minute feeder-head means, kW.
type Head = Box<[f64; STEPS_PER_DAY]>;

/// Five-minute means per local day; a day joins the run when at least 90 % of its intervals hold
/// a measurement, and an empty interval repeats the one before. Returns the days and the
/// intervals filled that way.
/// A share above 0 and up to 1.
fn share(s: &str) -> Result<f64, String> {
    s.parse::<f64>().ok().filter(|v| *v > 0.0 && *v <= 1.0).ok_or_else(|| "expected a share above 0 and up to 1".into())
}

fn days_of(rows: &[(Timestamp, f64)]) -> (Vec<(Date, Head)>, Vec<Date>, usize) {
    let tz = fms_core::time::berlin();
    let (Some(first), Some(last)) = (rows.first(), rows.last()) else { return (Vec::new(), Vec::new(), 0) };
    let (mut day, end) = (first.0.to_zoned_datetime(tz.clone()).date(), last.0.to_zoned_datetime(tz.clone()).date());
    let step = SignedDuration::from_mins(5);
    let (mut out, mut skipped, mut filled) = (Vec::new(), Vec::new(), 0);
    let mut i = 0;
    while day <= end {
        let Ok(start) = day.to_zoned_datetime(tz.clone()).map(|z| z.timestamp()) else { break };
        let Ok(next) = day.tomorrow() else { break };
        // A simulated day has 24 hours: the two of a clock change are left out, not bent.
        let hours = next.to_zoned_datetime(tz.clone()).map(|z| z.timestamp().duration_since(start).as_hours());
        if hours.ok() != Some(24) {
            skipped.push(day);
            day = next;
            continue;
        }
        let mut head = Box::new([0.0; STEPS_PER_DAY]);
        let (mut have, mut gaps, mut prev) = (0, 0, None);
        for (s, slot) in head.iter_mut().enumerate() {
            let from = start.saturating_add(step * i32::try_from(s).unwrap_or(0)).unwrap_or(start);
            let to = from.saturating_add(step).unwrap_or(from);
            while rows.get(i).is_some_and(|r| r.0 < from) {
                i += 1;
            }
            let (mut sum, mut n) = (0.0, 0);
            while let Some(&(_, p)) = rows.get(i).filter(|r| r.0 < to) {
                sum += p;
                n += 1;
                i += 1;
            }
            if n > 0 {
                *slot = sum / f64::from(n);
                have += 1;
                prev = Some(*slot);
            } else {
                gaps += 1;
                *slot = prev.unwrap_or(f64::NAN);
            }
        }
        // A leading gap takes the first measured interval.
        if let Some(first) = head.iter().copied().find(|v| !v.is_nan()) {
            head.iter_mut().filter(|v| v.is_nan()).for_each(|v| *v = first);
        }
        if have * 10 >= STEPS_PER_DAY * 9 {
            filled += gaps;
            out.push((day, head));
        } else {
            skipped.push(day);
        }
        day = next;
    }
    (out, skipped, filled)
}

#[derive(serde::Serialize, Default)]
struct Pair {
    with: f64,
    without: f64,
}

#[allow(clippy::too_many_lines)]
fn feeder_run(load: &Path, meta: &Path, feeder: Option<u32>, transformer_kva: f64, seed: u64, out: &Path, st: &Style) -> Result<ExitCode, String> {
    if !(16.0..=2500.0).contains(&transformer_kva) {
        return Err("--transformer-kva is between 16 and 2500".into());
    }
    let feeder = match feeder {
        Some(f) => f,
        None => load
            .file_stem()
            .and_then(|s| s.to_str())
            .map(|s| s.chars().filter(char::is_ascii_digit).collect::<String>())
            .and_then(|d| d.parse().ok())
            .ok_or("name the feeder with --feeder")?,
    };
    let rows = read_load(load)?;
    let (days, skipped, filled) = days_of(&rows);
    let first = days.first().map(|d| d.0).ok_or("no local day with 90 % of its five-minute intervals measured")?;
    let (units, hp, ev, pv) = read_meta(meta, feeder, first)?;
    let shape = Shape::from_metadata(units, hp, ev, pv, transformer_kva);
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let file = std::fs::File::create(out.join("run.jsonl")).map_err(|e| e.to_string())?;
    let mut w = std::io::BufWriter::new(file);
    let (mut minutes, mut peak, mut curtailed, mut worst) = (Pair::default(), Pair::default(), 0.0, 0.0_f64);
    let (mut commands, mut floor_violations, mut households) = (0, 0, 0);
    let (mut measured, mut drawn) = (0.0, 0.0);
    for (date, head) in &days {
        let day = Day {
            name: "feeder",
            title: "Measured feeder head",
            story: "Real load at the feeder head, synthetic topology behind it.",
            date: *date,
            temperature: 0.0,
            shape,
            metered: 0.30,
            ons: MeteringSetup::Transformer,
            praeventiv: false,
            outage: None,
            lying: false,
            loss: 0.0,
            phases: None,
            dip: None,
            shared_pv: sim::SHARED_PV,
        };
        let run = sim::run_measured(&day, seed, head).map_err(|e| e.to_string())?;
        let r = &run.report;
        minutes.with += r.with.congested_minutes;
        minutes.without += r.without.congested_minutes;
        peak.with = peak.with.max(r.with.peak_loading_percent);
        peak.without = peak.without.max(r.without.peak_loading_percent);
        curtailed += r.curtailed_kwh;
        worst = worst.max(r.worst_household_kwh);
        commands += r.commands.values().sum::<usize>();
        floor_violations += r.floor_violations;
        households = r.households;
        let mut issued = run.log.records().iter().filter_map(|rec| match &rec.event {
            Output::Command(c) => Some((rec.at, c)),
            _ => None,
        });
        let mut next = issued.next();
        for (p, kw) in run.replay.iter().zip(head.iter()) {
            measured += kw;
            drawn += p.baseline.loading_percent / 100.0 * transformer_kva;
            let mut cmds = Vec::new();
            while let Some((_, c)) = next.filter(|(at, _)| *at <= p.at) {
                cmds.push(serde_json::json!({
                    "target": c.connection, "limit_kw": c.limit.0, "floor_kw": c.floor.0,
                    "cause": c.reason.cause, "asset": c.reason.asset,
                }));
                next = issued.next();
            }
            let line = serde_json::json!({
                "t": p.at, "head_kw": (kw * 1000.0).round() / 1000.0,
                "loading_percent": (p.controlled.loading_percent * 10.0).round() / 10.0,
                "without_percent": (p.baseline.loading_percent * 10.0).round() / 10.0,
                "min_voltage_pu": (p.controlled.min_voltage_pu * 10000.0).round() / 10000.0,
                "congested": p.controlled.congested, "congested_without": p.baseline.congested,
                "commands": cmds,
            });
            writeln!(w, "{line}").map_err(|e| e.to_string())?;
        }
    }
    w.flush().map_err(|e| e.to_string())?;
    let ratio = if measured > 0.0 { (drawn / measured * 1000.0).round() / 1000.0 } else { 0.0 };
    let summary = serde_json::json!({
        "load": format!("FeederBW F{feeder} (Treutlein et al., Sci Data 13, 1283, 2026; CC BY 4.0)"),
        "topology": "synthetic",
        "transformer_kva": transformer_kva,
        "households": households,
        "metadata": { "housing_units": units, "heat_pumps_kw": hp, "charging_kw": ev, "pv_kwp": pv },
        "assumed_temperature_c": 0.0,
        "days": days.len(),
        "skipped_days": skipped,
        "filled_intervals": filled,
        // Uncontrolled synthetic energy over measured: above 1 where the synthetic heat pumps and
        // wallboxes alone draw more than the feeder head measured (base load cannot go below zero).
        "uncontrolled_energy_ratio": ratio,
        "congested_minutes": minutes,
        "peak_loading_percent": peak,
        "curtailed_kwh": (curtailed * 10.0).round() / 10.0,
        "worst_household_day_kwh": worst,
        "floor_violations": floor_violations,
        "commands": commands,
    });
    let text = serde_json::to_string_pretty(&summary).map_err(|e| e.to_string())?;
    std::fs::write(out.join("summary.json"), format!("{text}\n")).map_err(|e| e.to_string())?;
    println!(
        "{}",
        st.bold(&format!("FeederBW F{feeder} · {} days · real load, synthetic topology ({households} households, {transformer_kva} kVA)", days.len()))
    );
    println!("  congested minutes   {:>7} without FMS   {:>7} with", minutes.without, minutes.with);
    println!("  peak loading        {:>6.1} %             {:>6.1} %", peak.without, peak.with);
    println!("  uncontrolled energy {ratio:.2} × measured");
    println!("  curtailed {curtailed:.1} kWh · {commands} commands · floor violations {floor_violations}");
    println!("{}", st.dim(&format!("  wrote run.jsonl and summary.json to {}", out.display())));
    Ok(if floor_violations == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}

fn baseline(day: &str, seed: u64, json: bool, st: &Style) -> Result<ExitCode, String> {
    let days: Vec<Day> = if day == "all" {
        sim::days().into_iter().filter(|d| !d.praeventiv).collect()
    } else {
        vec![sim::day(day).ok_or_else(|| format!("no day called {day:?} — `fms days` lists them"))?]
    };
    let rows = days.iter().map(|d| sim::compare(d, seed).map_err(|e| e.to_string())).collect::<Result<Vec<_>, _>>()?;
    let lost = rows.iter().filter(|r| r.verdict == "baseline").count();
    if json {
        println!("{}", serde_json::to_string_pretty(&rows).map_err(|e| e.to_string())?);
        return Ok(if lost == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE });
    }
    let pct = |v: f64| format!("{:.1} %", v * 100.0);
    println!("{}", st.bold("FMS vs voltage-feedback backoff and restoration (VFBR) vs no control"));
    println!(
        "{}",
        st.dim("The grid comes first: fewer congested minutes win, curtailment breaks a tie. VFBR reads voltage only and holds suspended households at their floor.")
    );
    println!();
    println!(
        "{}",
        st.dim(&format!("{:<20} {:<6} {:>10} {:>7} {:>7} {:>11} {:>12}   {}", "day", "policy", "congested", "band", "<0.95", "curtailed", "kWh/min", ""))
    );
    for r in &rows {
        for (name, o) in [("none", &r.none), ("vfbr", &r.voltage_feedback), ("fms", &r.fms)] {
            let verdict = match (name, r.verdict) {
                ("fms", "fms") => st.good("✓ fms"),
                ("fms", "baseline") => st.bad("✗ baseline"),
                ("fms", other) => st.dim(other),
                _ => String::new(),
            };
            let price = r.cost_per_minute(o).map_or_else(|| "–".to_owned(), |v| format!("{v:.1}"));
            println!(
                "{:<20} {:<6} {:>10} {:>7} {:>7} {:>11} {:>12}   {verdict}",
                if name == "none" { r.day.as_str() } else { "" },
                name,
                format!("{:.0} min", o.congested_minutes),
                pct(o.voltage_band_share),
                pct(o.below_095_share),
                format!("{:.1} kWh", o.curtailed_kwh),
                if name == "none" { String::new() } else { price }
            );
        }
    }
    println!();
    let won = rows.iter().filter(|r| r.verdict == "fms").count();
    println!("FMS better on {won} of {} days · baseline better on {lost}", rows.len());
    Ok(if lost == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}

fn phases(day: &str, seeds: u64, symmetric: bool, json: bool, export: Option<&Path>, st: &Style) -> Result<ExitCode, String> {
    let d = sim::day(day).ok_or_else(|| format!("no day called {day:?} — `fms days` lists them"))?;
    let unbalance = symmetric.then_some(sim::Unbalance::SYMMETRIC);
    let reports = (1..=seeds).map(|seed| sim::phases(&d, seed, unbalance).map_err(|e| e.to_string())).collect::<Result<Vec<_>, _>>()?;
    if let Some(dir) = export {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        for r in &reports {
            let mut files = vec![("station", fms_core::phases::to_csv(&r.readings)), ("chargers", fms_core::rotation::chargers_to_csv(&r.chargers))];
            files.extend(r.rotation.as_ref().map(|c| ("moved", fms_core::phases::to_csv(&c.readings))));
            for (name, text) in files {
                let path = dir.join(format!("{name}-seed{}.csv", r.seed));
                std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
            }
        }
    }
    let needs = |a: &Assessment| matches!(a.verdict, Verdict::Rotate | Verdict::Reinforce);
    let unresolved = reports.iter().filter(|r| r.station.iter().any(needs) && !r.rotation.as_ref().is_some_and(sim::RotationCheck::clears)).count();
    let code = if unresolved == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE };
    if json {
        println!("{}", serde_json::to_string_pretty(&reports).map_err(|e| e.to_string())?);
        return Ok(code);
    }
    let Some(first) = reports.first() else { return Ok(code) };
    let u = first.phases.unbalance;
    println!("{}", st.bold(&format!("Phases · {day} · four-wire truth (gridflow, TN-C-S)")));
    let wiring = if u == sim::Unbalance::SYMMETRIC {
        "Every load symmetric: the negative control.".to_owned()
    } else {
        format!(
            "{:.0} % of the cars charge on one phase at {} kW, {:.0} % of those on L1; base load {}. Neutral earthed at each customer through {} Ω.",
            u.single_phase_charging * 100.0,
            sim::SINGLE_PHASE_CHARGING_KW,
            u.on_l1 * 100.0,
            if u.uneven_base { "spread unevenly" } else { "symmetric" },
            first.phases.customer_earthing_ohm
        )
    };
    println!("{}", st.dim(&wiring));
    println!(
        "{}",
        st.dim("Hidden: out of limits on a conductor or phase voltage while the mean phase is within. Seen by the station's per-phase current, a gateway's phase voltage, or neither.")
    );
    println!();
    println!(
        "{}",
        st.dim(&format!(
            "{:<4} {:<18} {:>9} {:>8} {:>8} {:>8} {:>7} {:>10} {:>8} {:>8} {:>7}",
            "seed", "run", "congested", "hidden", "station", "gateway", "unseen", "conductor", "neutral", "phase V", "unbal."
        ))
    );
    let min = |v: f64| format!("{v:.0} min");
    for r in &reports {
        let p = &r.phases;
        let runs =
            [("none", Some(&p.without)), ("fms", Some(&p.with)), ("fms, per-phase RTU", p.with_phase_station.as_ref()), ("rotated, none", p.rotated.as_ref())];
        for (k, (name, t)) in runs.into_iter().enumerate() {
            let Some(t) = t else { continue };
            let hidden = if name == "fms" && t.hidden_minutes > 0.0 {
                st.bad(&format!("{:>8}", min(t.hidden_minutes)))
            } else {
                format!("{:>8}", min(t.hidden_minutes))
            };
            println!(
                "{:<4} {:<18} {:>9} {hidden} {:>8} {:>8} {:>7} {:>10} {:>8} {:>8} {:>7}",
                if k == 0 { r.seed.to_string() } else { String::new() },
                name,
                min(t.four_wire_minutes),
                min(t.station_minutes),
                min(t.gateway_minutes),
                min(t.unseen_minutes),
                format!("{:.1} %", t.peak_conductor_percent),
                format!("{:.1} %", t.peak_neutral_percent),
                format!("{:.3}", t.min_phase_voltage),
                format!("{:.1} %", t.max_unbalance_percent),
            );
        }
    }
    let left = reports.iter().filter(|r| r.phases.with.hidden_minutes > 0.0).count();
    println!();
    if left == 0 {
        println!("{}", st.good(&format!("The FMS left no hidden minute on {seeds} seed(s).")));
    } else {
        println!(
            "{}",
            st.dim(&format!("The FMS left hidden minutes on {left} of {seeds} seed(s): § 14a's 4.2 kW minimum is above a single-phase car's 3.7 kW."))
        );
    }

    println!();
    println!("{}", st.bold("Rotation · planned from the station's per-phase currents and each charger's phase, carried out on the truth without control"));
    if !reports.iter().flat_map(|r| &r.station).any(needs) {
        println!("{}", st.good("No station asset has a conductor above its rating that the balanced view does not see."));
    }
    let peaks = |a: &Assessment| a.peak_percent.map(|p| format!("{p:.0}")).join("/");
    for r in &reports {
        for a in r.station.iter().filter(|a| needs(a)) {
            let step = r.rotation.iter().flat_map(|c| &c.plan).find(|p| p.asset == a.asset);
            let what =
                step.map_or_else(|| format!("reinforce: no rotation of at most {} chargers clears it", fms_core::phases::MAX_MOVES), |p| p.step.to_string());
            let after = r.rotation.iter().flat_map(|c| &c.after).find(|x| x.asset == a.asset).unwrap_or(a);
            let outcome = format!("{} %, {:.0} min phase-only", peaks(after), after.phase_only_minutes);
            println!("{:<4} {:<6} L1/L2/L3 {} %, {:.0} min phase-only  {what}", r.seed, a.asset, peaks(a), a.phase_only_minutes);
            println!(
                "{:<4} {:<6} → {}",
                "",
                "",
                if after.phase_only_minutes > 0.0 { st.bad(&format!("{outcome} ✗")) } else { st.good(&format!("{outcome} ✓")) }
            );
        }
    }
    println!();
    for line in fms_core::phases::ASSUMPTIONS {
        println!("{}", st.dim(line));
    }
    println!(
        "{}",
        st.dim(&format!("⚠ engineering judgement: the truth earths the neutral at each customer through {} Ω.", first.phases.customer_earthing_ohm))
    );
    if let Some(dir) = export {
        println!("{}", st.dim(&format!("Station currents and charger registers written to {}; `fms rotation` reads them.", dir.display())));
    }
    Ok(code)
}
