//! `fms` — run the reference days, compute floors, verify evidence, produce the publication.

mod bench;
mod forecast;
mod four_wire;
mod proof;
mod publication;
mod rotation;
mod timing;

use clap::{Parser, Subcommand, ValueEnum};
use fms_core::evidence::{Log, Outcome, documentation};
use fms_core::model::{Connection, ConnectionId, ControlMode, Device, DeviceKind, SrId};
use fms_core::rules::RuleSet;
use fms_core::sim::{self, Report};
use fms_core::units::Kw;
use jiff::civil::date;
use std::io::IsTerminal;
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(name = "fms", version, about = "A Flexibilitätsmanagementsystem: the DSO side of § 14a EnWG", long_about = None)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// List the reference days.
    Days,
    /// Run a reference day (or `all`) with and without the FMS and show what happened.
    Sim {
        /// The day, e.g. `cold-snap`; `all` runs every day as a summary table.
        #[arg(default_value = "cold-snap")]
        day: String,
        /// Seed for the feeder and the weather noise.
        #[arg(long, default_value_t = 1)]
        seed: u64,
        /// Print the report as JSON.
        #[arg(long)]
        json: bool,
        /// Write evidence, connections, report, telemetry, dated register and monthly review manifest here.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Who is drawn on: every SteuVE of the Netzbereich (Ziff. 4.3) or only those behind the asset.
        #[arg(long, value_enum, default_value_t = Scope::Netzbereich)]
        selection: Scope,
    },
    /// Compute a connection's Mindestleistung under BK6-22-300.
    Floor {
        /// Direct control or one value for an EMS.
        #[arg(long, value_enum, default_value_t = Mode::Ems)]
        mode: Mode,
        /// Devices as `kind:kW`, e.g. `heat-pump:9 wallbox:11 cooling:3 storage:5`.
        #[arg(required = true)]
        devices: Vec<String>,
    },
    /// Verify an evidence log's hash chain, print its tree head, and check it against an anchor.
    Verify {
        /// The `evidence.jsonl` file.
        log: PathBuf,
        /// The head hash anchored elsewhere; a chain can prove its prefix, only this proves its end.
        #[arg(long)]
        expect_head: Option<String>,
        /// A tree head `SIZE:ROOT` recorded elsewhere: the log must extend it.
        #[arg(long, value_name = "SIZE:ROOT")]
        anchor: Option<fms_core::transparency::TreeHead>,
    },
    /// Prove one record without the rest of the log, or that the log only grew (RFC 9162).
    /// Prints the proof as JSON.
    Prove {
        /// The `evidence.jsonl` file.
        log: PathBuf,
        /// The record to prove, by sequence number.
        #[arg(long, conflicts_with = "extends", required_unless_present = "extends")]
        record: Option<u64>,
        /// Prove the log extends its first SIZE records.
        #[arg(long, value_name = "SIZE")]
        extends: Option<u64>,
        /// Prove the record in this signed checkpoint (from `fms checkpoint`): a C2SP proof.
        #[arg(long, value_name = "NOTE", requires = "log_key")]
        checkpoint: Option<PathBuf>,
        /// The log's verifier key file, as `fms keygen` wrote it (`KEY.vkey`).
        #[arg(long, value_name = "VKEY_FILE", requires = "checkpoint")]
        log_key: Option<PathBuf>,
    },
    /// Check a proof from `fms prove` offline, against what you trust from elsewhere; exit 1 if it fails.
    CheckProof {
        /// The proof (JSON).
        proof: PathBuf,
        /// For an unsigned proof: the tree head `SIZE:ROOT`, as published.
        #[arg(long, value_name = "SIZE:ROOT")]
        head: Option<fms_core::transparency::TreeHead>,
        /// For a consistency proof: the earlier tree head.
        #[arg(long, value_name = "SIZE:ROOT", requires = "head")]
        old: Option<fms_core::transparency::TreeHead>,
        /// For a signed proof: the log's verifier keys, one C2SP vkey a line; each must have signed.
        #[arg(long, value_name = "VKEY_FILE")]
        log_key: Option<PathBuf>,
        /// The witnesses' verifier keys, one C2SP vkey a line.
        #[arg(long, value_name = "VKEY_FILE", requires = "log_key")]
        witnesses: Option<PathBuf>,
        /// How many of the witnesses must have cosigned (default: all).
        #[arg(long, requires = "witnesses")]
        quorum: Option<usize>,
    },
    /// Make a signing key for checkpoints and, beside it as `KEY.vkey`, the post-quantum
    /// verifier key (ML-DSA-44) to publish.
    Keygen {
        /// Where to write the secret key (never overwritten; mode 0600).
        #[arg(long, value_name = "KEY")]
        out: PathBuf,
        /// The log's name in its checkpoints, e.g. `fms.example-dso.de/evidence`.
        #[arg(long)]
        origin: String,
    },
    /// Sign the log's tree head as a C2SP checkpoint and print it. The state directory remembers
    /// the last one and refuses a log that is shorter or rewritten.
    Checkpoint {
        /// The `evidence.jsonl` file.
        log: PathBuf,
        /// The log's name in the checkpoint, e.g. `fms.example-dso.de/evidence`.
        #[arg(long)]
        origin: String,
        /// The signing key file from `fms keygen`.
        #[arg(long)]
        key: PathBuf,
        /// The publisher's state directory (created on first use); keep it off the log's backups.
        #[arg(long)]
        state: PathBuf,
    },
    /// Review a single reporting month or export an approved field aggregate.
    #[command(subcommand)]
    Publish(publication::Command),
    /// Explain a connection’s recorded limits and the intervals supported by the evidence.
    Explain {
        /// The `evidence.jsonl` file.
        log: PathBuf,
        /// The connection.
        connection: String,
    },
    /// Time each limit from the grid result to the MSB and its answer (Ziff. 4.2: five minutes).
    /// Exit 1 if a first issue took longer than 300 s.
    Timing {
        /// The `evidence.jsonl` file.
        log: PathBuf,
        /// Print the rows and the summary as JSON.
        #[arg(long)]
        json: bool,
        /// Print the site's timing page instead; only from a log whose limits met a commissioned MSB.
        #[arg(long, requires = "measured_at", conflicts_with = "json")]
        page: bool,
        /// Where the run was recorded, named on the page (e.g. `musterstadt: fms → mako → imsys`).
        #[arg(long)]
        measured_at: Option<String>,
    },
    /// Clear an overload only one conductor sees by moving chargers to another phase (Ziff. 7.1 c,
    /// Netzoptimierung), from a station's per-phase currents: how many; with --chargers which ones,
    /// or which to measure first; with --moved-at whether it helped. Exit 1 if there is something
    /// left to do.
    Rotation {
        /// CSV `timestamp_utc,station,asset,rated_a,i_l1_a,i_l2_a,i_l3_a` (`fms bench phases --export` writes one).
        file: PathBuf,
        /// The charger register: CSV
        /// `charger,station,assets,conductors,amps,phase,measured_by,measured_on,measured_with`,
        /// the last four empty until somebody measured.
        #[arg(long, conflicts_with = "moved_at")]
        chargers: Option<PathBuf>,
        /// When the last charger was moved: compare the currents before and after.
        #[arg(long, value_name = "TIMESTAMP")]
        moved_at: Option<jiff::Timestamp>,
        /// Output format.
        #[arg(long, value_enum, default_value_t = rotation::Format::Text)]
        format: rotation::Format,
        /// The share of the rating at which the balanced view acts (FNN Hinweis 2c; BK6-22-300's rule set: 0.9).
        #[arg(long, default_value_t = RuleSet::current().trigger)]
        trigger: f64,
    },
    /// Measure fms against physics, measured feeders and other methods.
    #[command(subcommand)]
    Bench(bench::Command),
    /// Check an SR-ID (steuerbare Ressource) and its check digit.
    SrId {
        /// The ID, e.g. `C1137355923`, or ten characters to compute the check digit for.
        id: String,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum Scope {
    Netzbereich,
    Downstream,
}

impl From<Scope> for fms_core::rules::Selection {
    fn from(s: Scope) -> Self {
        match s {
            Scope::Netzbereich => fms_core::rules::Selection::Netzbereich,
            Scope::Downstream => fms_core::rules::Selection::Downstream,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum Mode {
    Ems,
    Direct,
}

pub(crate) struct Style {
    on: bool,
}

impl Style {
    fn detect() -> Style {
        Style { on: std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none() }
    }
    fn paint(&self, code: &str, s: &str) -> String {
        if self.on { format!("\x1b[{code}m{s}\x1b[0m") } else { s.to_owned() }
    }
    pub(crate) fn bold(&self, s: &str) -> String {
        self.paint("1", s)
    }
    pub(crate) fn dim(&self, s: &str) -> String {
        self.paint("2", s)
    }
    pub(crate) fn good(&self, s: &str) -> String {
        self.paint("32", s)
    }
    pub(crate) fn bad(&self, s: &str) -> String {
        self.paint("31", s)
    }
    fn accent(&self, s: &str) -> String {
        self.paint("36", s)
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let st = Style::detect();
    match run(cli.cmd, &st) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("{} {e}", st.bad("error:"));
            ExitCode::from(2)
        }
    }
}

fn run(cmd: Cmd, st: &Style) -> Result<ExitCode, String> {
    match cmd {
        Cmd::Bench(command) => bench::run(command, st),
        Cmd::Days => {
            for d in sim::days() {
                println!("{}  {}", st.accent(&format!("{:<20}", d.name)), d.title);
            }
            println!("\n{}", st.dim("Run one with `fms sim <day>`, or all of them with `fms sim all`."));
            Ok(ExitCode::SUCCESS)
        }
        Cmd::Sim { day, seed, json, out, selection } => {
            if day == "all" {
                if out.is_some() {
                    return Err("--out requires a single reference day".into());
                }
                let mut rows = Vec::new();
                for d in sim::days() {
                    rows.push(sim::run_with(&d, seed, selection.into()).map_err(|e| e.to_string())?.report);
                }
                if json {
                    println!("{}", serde_json::to_string_pretty(&rows).map_err(|e| e.to_string())?);
                } else {
                    summary(&rows, st);
                }
                let ok = rows.iter().all(|r| r.floor_violations == 0 && r.below_minimum == 0);
                return Ok(if ok { ExitCode::SUCCESS } else { ExitCode::FAILURE });
            }
            let d = sim::day(&day).ok_or_else(|| format!("no day called {day:?} — `fms days` lists them"))?;
            let run = sim::run_with(&d, seed, selection.into()).map_err(|e| e.to_string())?;
            if let Some(dir) = out {
                std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                std::fs::write(dir.join("evidence.jsonl"), run.log.to_jsonl()).map_err(|e| e.to_string())?;
                std::fs::write(dir.join("connections.json"), serde_json::to_string_pretty(&run.connections).map_err(|e| e.to_string())?)
                    .map_err(|e| e.to_string())?;
                std::fs::write(dir.join("report.json"), serde_json::to_string_pretty(&run.report).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
                publication::write_simulation_inputs(&dir, &run).map_err(|e| e.to_string())?;
                let mut points = String::new();
                let scope = match selection {
                    Scope::Netzbereich => "netzbereich",
                    Scope::Downstream => "downstream",
                };
                for point in &run.replay {
                    use std::fmt::Write;
                    let b = &point.baseline;
                    let c = &point.controlled;
                    writeln!(points, "fms_reference,day={},seed={},selection={} baseline_loading_pct={},controlled_loading_pct={},baseline_min_pu={},controlled_min_pu={},baseline_congested={}i,controlled_congested={}i,commands={}i {}",
                        d.name, seed, scope, b.loading_percent, c.loading_percent, b.min_voltage_pu, c.min_voltage_pu, u8::from(b.congested), u8::from(c.congested), c.commands, point.at.as_nanosecond()).map_err(|e| e.to_string())?;
                }
                std::fs::write(dir.join("telemetry.lp"), points).map_err(|e| e.to_string())?;
                eprintln!(
                    "{} wrote evidence.jsonl, connections.json, report.json, telemetry.lp, register.json and reporting-month.json to {}",
                    st.good("✓"),
                    dir.display()
                );
            }
            if json {
                println!("{}", serde_json::to_string_pretty(&run.report).map_err(|e| e.to_string())?);
            } else {
                report(&run.report, st);
            }
            Ok(if run.report.floor_violations == 0 && run.report.below_minimum == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE })
        }
        Cmd::Floor { mode, devices } => {
            let on = date(2026, 1, 1);
            let mut devs = Vec::new();
            for (i, spec) in devices.iter().enumerate() {
                let (kind, kw) = spec.split_once(':').ok_or_else(|| format!("{spec:?}: expected kind:kW, e.g. heat-pump:9"))?;
                let kind = match kind {
                    "heat-pump" | "hp" | "wp" => DeviceKind::HeatPump,
                    "wallbox" | "ev" | "charging-point" => DeviceKind::ChargingPoint,
                    "cooling" | "klima" => DeviceKind::Cooling,
                    "storage" | "battery" => DeviceKind::Storage,
                    other => return Err(format!("unknown device kind {other:?} (heat-pump, wallbox, cooling, storage)")),
                };
                let kw: f64 = kw.replace(',', ".").parse().map_err(|_| format!("{spec:?}: {kw:?} is not a number of kW"))?;
                devs.push(Device {
                    participates_from: None,
                    operator: String::new(),
                    id: format!("{}{}", kind.label().replace(' ', "-"), i + 1),
                    kind,
                    nominal: Kw(kw),
                    commissioned: date(2025, 1, 1),
                    opted_in: false,
                    exempt: false,
                });
            }
            let c = Connection {
                id: ConnectionId::from("cli"),
                resource: None,
                node: "N".into(),
                mode: match mode {
                    Mode::Ems => ControlMode::Ems,
                    Mode::Direct => ControlMode::Direct,
                },
                area: String::new(),
                postcode: String::new(),
                devices: devs,
                relay_only: false,
                failsafe: None,
                failsafe_for: jiff::SignedDuration::from_hours(2),
                fuse: Kw(100.0),
            };
            let rules = RuleSet::current();
            let steuve = c.steuve(on, rules.grouping);
            for s in &steuve {
                println!("  {} {:<18} {}", st.good("●"), s.id, st.dim(&format!("{} · {:.1} kW", s.kind.label(), s.nominal.0)));
            }
            for d in c.devices.iter().filter(|d| !steuve.iter().any(|s| s.id.split('+').any(|p| p == d.id))) {
                println!("  {} {:<18} {}", st.dim("○"), d.id, st.dim(&format!("{} · {:.1} kW — not a SteuVE (≤ 4.2 kW)", d.kind.label(), d.nominal.0)));
            }
            match rules.floor(&c, on) {
                Some(f) => {
                    println!("\n  Mindestleistung  {}", st.bold(&format!("{:.2} kW", f.total.round_w().0)));
                    println!("  {}", st.dim(&f.explanation));
                }
                None => println!("\n  {}", st.dim("No SteuVE — § 14a does not apply to this connection.")),
            }
            Ok(ExitCode::SUCCESS)
        }
        Cmd::Prove { log, record, extends, checkpoint, log_key } => proof::prove(&log, record, extends, checkpoint.as_deref().zip(log_key.as_deref())),
        Cmd::CheckProof { proof: file, head, old, log_key, witnesses, quorum } => {
            proof::check(&file, &proof::Trust { head, old, log_key, witnesses, quorum }, st)
        }
        Cmd::Keygen { out, origin } => proof::keygen(&out, &origin, st),
        Cmd::Checkpoint { log, origin, key, state } => proof::checkpoint(&log, &origin, &key, &state, st),
        Cmd::Verify { log, expect_head, anchor } => {
            let text = read(&log)?;
            match Log::from_jsonl(&text) {
                Ok(l) => {
                    if let Some(h) = expect_head
                        && h.trim() != l.head()
                    {
                        let known = l.records().iter().position(|r| r.hash == h.trim());
                        match known {
                            Some(i) => println!(
                                "{} the anchored head is record {}; the log continues to {} — later records are not covered by the anchor",
                                st.paint("33", "!"),
                                i + 1,
                                l.records().len()
                            ),
                            None => println!("{} the anchored head is not in this log — records were removed from its end, or it is another log", st.bad("✗")),
                        }
                        return Ok(ExitCode::FAILURE);
                    }
                    println!("{} {} records, chain intact", st.good("✓"), l.records().len());
                    println!("  head       {}", st.dim(l.head()));
                    println!("  tree head  {}", st.dim(&fms_core::transparency::head(&l).to_string()));
                    let anchored = anchor.is_none_or(|a| proof::anchor(&l, &a, st));
                    Ok(if anchored { ExitCode::SUCCESS } else { ExitCode::FAILURE })
                }
                Err(b) => {
                    println!("{} {b}", st.bad("✗ broken at"));
                    Ok(ExitCode::FAILURE)
                }
            }
        }
        Cmd::Publish(action) => publication::run(action).map_err(|e| e.to_string()),
        Cmd::Rotation { file, chargers, moved_at, format, trigger } => rotation::run(&file, chargers.as_deref(), moved_at, format, trigger, st),
        Cmd::Timing { log, json, page, measured_at } => {
            let l = Log::from_jsonl(&read(&log)?).map_err(|b| format!("evidence log broken at {b}"))?;
            let t = timing::timing(&l);
            if page {
                print!("{}", timing::page(&t, measured_at.as_deref().unwrap_or_default(), l.records().len(), l.head())?);
            } else if json {
                println!("{}", serde_json::to_string_pretty(&t).map_err(|e| e.to_string())?);
            } else {
                timing::print(&t, st);
            }
            Ok(if t.summary_over() == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE })
        }
        Cmd::Explain { log, connection } => {
            let l = Log::from_jsonl(&read(&log)?).map_err(|b| format!("evidence log broken at {b}"))?;
            let until = l.records().last().map_or(jiff::Timestamp::UNIX_EPOCH, |r| r.at);
            let ivs = documentation(&l, &ConnectionId(connection.clone()), until);
            if ivs.is_empty() {
                let mut orders = l
                    .records()
                    .iter()
                    .filter_map(|r| match &r.event {
                        fms_core::engine::Output::Command(c) if c.connection.0 == connection && c.attempt == 1 => Some((r.seq, c)),
                        _ => None,
                    })
                    .peekable();
                if orders.peek().is_none() {
                    println!("No original limit is recorded for {}.", st.bold(&connection));
                } else {
                    println!("Recorded limits for {}. The log establishes no positive-duration interval.", st.bold(&connection));
                    for (seq, command) in orders {
                        println!(
                            "  Record #{seq} · {} · ceiling {:.3} kW · floor {:.3} kW · {}",
                            command.decided_at,
                            command.limit.0,
                            command.floor.0,
                            constraint_location(&command.reason)
                        );
                    }
                }
                return Ok(ExitCode::SUCCESS);
            }
            println!("{} — {} reductions\n", st.bold(&connection), ivs.iter().filter(|iv| iv.counts()).count());
            let tz = fms_core::time::berlin();
            for iv in &ivs {
                let (s, e) = (iv.start.to_zoned_datetime(tz.clone()), iv.end.to_zoned_datetime(tz.clone()));
                let proof = match (iv.outcome, iv.confirmed) {
                    (Outcome::Refused, _) => st.paint("31", "refused"),
                    (_, Some(c)) => st.good(&format!("acknowledged {}", c.to_zoned_datetime(tz.clone()).strftime("%H:%M:%S"))),
                    (Outcome::Unresolved, None) => st.paint("33", "unresolved, may have applied"),
                    _ => st.paint("33", "not acknowledged"),
                };
                println!(
                    "  {} {}–{}  {}  floor {:.3} kW  {}  {}  {}",
                    s.strftime("%d.%m."),
                    s.strftime("%H:%M"),
                    e.strftime("%H:%M"),
                    st.bold(&format!("≤ {:.3} kW", iv.limit.0)),
                    iv.floor.0,
                    st.dim(&format!("{:?} · {}", iv.cause, iv.regime.label()).to_lowercase()),
                    st.dim(&format!("{} · {} measurements", constraint_location(&iv.reason), iv.inputs)),
                    proof,
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        Cmd::SrId { id } => {
            if id.len() == 10 {
                let d = SrId::check_digit(&id).map_err(|e| format!("{id}: {e}"))?;
                println!("{id}{d}");
                return Ok(ExitCode::SUCCESS);
            }
            match id.parse::<SrId>() {
                Ok(s) => {
                    println!("{} {s} is a valid SR-ID", st.good("✓"));
                    Ok(ExitCode::SUCCESS)
                }
                Err(e) => {
                    println!("{} {e}", st.bad("✗"));
                    Ok(ExitCode::FAILURE)
                }
            }
        }
    }
}

fn constraint_location(reason: &fms_core::command::Reason) -> String {
    match reason.kind {
        fms_core::state::CongestionKind::Thermal => format!("on {}", reason.asset),
        fms_core::state::CongestionKind::Voltage => {
            let node = reason.voltage_node.as_ref().map_or_else(|| "voltage at unrecorded node".to_owned(), |node| format!("voltage at node {node}"));
            reason.busbar.map_or_else(|| node.clone(), |b| format!("{node} from a busbar measured at {:.3} p.u.", b.pu))
        }
    }
}

/// Input files above this are refused before they are read.
const MAX_INPUT: u64 = 1 << 30;

fn read(path: &std::path::Path) -> Result<String, String> {
    let len = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?.len();
    if len > MAX_INPUT {
        return Err(format!("{}: {len} bytes is above the 1 GiB this tool reads", path.display()));
    }
    std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn check(st: &Style, n: usize) -> String {
    if n == 0 { st.good("0 ✓") } else { st.bad(&format!("{n} ✗")) }
}

fn summary(rows: &[Report], st: &Style) {
    println!(
        "{}",
        st.bold(&format!("{:<20} {:>14} {:>14} {:>9} {:>9} {:>10} {:>7}", "day", "congested min", "peak load %", "commands", "reduced", "kWh cut", "floor"))
    );
    println!("{}", st.dim(&format!("{:<20} {:>14} {:>14}", "", "without → with", "without → with")));
    for r in rows {
        let cmds: usize = r.commands.values().sum();
        let cong = format!("{:>5} → {:<5}", r.without.congested_minutes, r.with.congested_minutes);
        let peak = format!("{:>5.0} → {:<5.0}", r.without.peak_loading_percent, r.with.peak_loading_percent);
        let cong = if r.with.congested_minutes <= r.without.congested_minutes * 0.1 { st.good(&cong) } else { st.bad(&cong) };
        println!(
            "{:<20} {:>14} {:>14} {:>9} {:>9} {:>10.1} {:>7}",
            r.day,
            cong,
            peak,
            cmds,
            r.households_reduced,
            r.curtailed_kwh,
            check(st, r.floor_violations + r.below_minimum)
        );
    }
}

const BLOCKS: [char; 9] = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

fn chart(r: &Report, st: &Style) {
    // Two series over 48 half-hour columns; rows of 10 %, a rule at 100 %.
    let cols: Vec<(f64, f64)> = r
        .series
        .chunks(2)
        .map(|c| {
            let n = c.len() as f64;
            (c.iter().map(|p| p.without).sum::<f64>() / n, c.iter().map(|p| p.with).sum::<f64>() / n)
        })
        .collect();
    let peak = cols.iter().map(|c| c.0.max(c.1)).fold(100.0f64, f64::max);
    // Rows of 20 %, the rule drawn where 100 % falls.
    let per = 20.0;
    let rows = ((peak / per).ceil() as usize).clamp(5, 10);
    for row in (0..rows).rev() {
        let lo = row as f64 * per;
        let top = lo + per;
        let label = if row == rows - 1 || (top - 100.0).abs() < 1e-9 || row == 0 { format!("{top:>4.0}%") } else { "     ".into() };
        let mut line = String::new();
        for &(without, with) in &cols {
            let cell = |v: f64| -> usize { (((v - lo) / per).clamp(0.0, 1.0) * 8.0).round() as usize };
            let (cw, cb) = (cell(with), cell(without));
            let rule = (lo + per - 100.0).abs() < 1e-9;
            let ch = if cw > 0 {
                let c = BLOCKS.get(cw).copied().unwrap_or('█').to_string();
                if with > 100.0 { st.bad(&c) } else { st.accent(&c) }
            } else if cb > 0 {
                st.dim(&BLOCKS.get(cb).copied().unwrap_or('█').to_string().replace(['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'], "░"))
            } else if rule {
                st.dim("┄")
            } else {
                " ".into()
            };
            line.push_str(&ch);
        }
        println!("  {} {}{line}", st.dim(&label), st.dim("│"));
    }
    println!("  {} {}", " ".repeat(5), st.dim(&format!("└{}", "─".repeat(cols.len()))));
    println!("  {}  {}", " ".repeat(5), st.dim("0     3     6     9     12    15    18    21    h"));
    println!("  {}  {} with the FMS   {} without", " ".repeat(5), st.accent("█"), st.dim("░"));
}

fn wrap(s: &str, width: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    for w in s.split_whitespace() {
        let last = lines.last_mut().map_or(0, |l| l.chars().count());
        if last + w.len() + 1 > width && last > 0 {
            lines.push(String::new());
        }
        if let Some(l) = lines.last_mut() {
            if !l.is_empty() {
                l.push(' ');
            }
            l.push_str(w);
        }
    }
    lines
}

fn report(r: &Report, st: &Style) {
    println!();
    println!(
        "  {}  {}",
        st.bold(&r.day),
        st.dim(&format!("{} · seed {} · {} households, {} SteuVE", r.date.strftime("%a %d %b %Y"), r.seed, r.households, r.steuve))
    );
    println!("  {}", r.title);
    for l in wrap(&r.story, 92) {
        println!("  {}", st.dim(&l));
    }
    println!();
    println!("  {}", st.bold("Transformer loading over the day"));
    chart(r, st);
    println!();
    let w = &r.without;
    let f = &r.with;
    println!("  {:<22}{:>16}{:>16}", "", st.dim("without FMS"), st.dim("with FMS"));
    let mark = |good: bool, s: String| if good { st.good(&s) } else { st.bad(&s) };
    println!(
        "  {:<22}{:>16}{:>16}",
        "congested",
        format!("{} min", w.congested_minutes),
        mark(f.congested_minutes <= w.congested_minutes * 0.1, format!("{} min", f.congested_minutes))
    );
    println!(
        "  {:<22}{:>16}{:>16}",
        "peak loading",
        format!("{:.0} % {}", w.peak_loading_percent, w.peak_asset),
        format!("{:.0} % {}", f.peak_loading_percent, f.peak_asset)
    );
    println!("  {:<22}{:>16}{:>16}", "lowest voltage", format!("{:.3} p.u.", w.min_voltage), format!("{:.3} p.u.", f.min_voltage));
    println!("  {:<22}{:>16}{:>16}", "EV energy still owed", format!("{:.1} kWh", w.ev_unserved_kwh), format!("{:.1} kWh", f.ev_unserved_kwh));
    println!();
    let cmds: usize = r.commands.values().sum();
    let parts: Vec<String> = r.commands.iter().map(|(k, v)| format!("{v} {k}")).collect();
    println!(
        "  {:<12} {} {}",
        st.bold("FMS"),
        st.bold(&format!("{cmds} commands")),
        st.dim(&format!(
            "{}{} releases · {} retries",
            if parts.is_empty() { String::new() } else { format!("({}) · ", parts.join(" · ")) },
            r.releases,
            r.retries
        ))
    );
    println!(
        "  {:<12} {} of {} households reduced · {:.1} kWh curtailed · at most {:.1} kWh for one household",
        "", r.households_reduced, r.households, r.curtailed_kwh, r.worst_household_kwh
    );
    println!("  {:<12} below the floor {} · below the EMS's own minimum {}", "", check(st, r.floor_violations), check(st, r.below_minimum));
    let req = format!("FNN 2e asks {:.0} %", r.required_share * 100.0);
    let enough = r.metered_share + 1e-9 >= r.required_share;
    println!(
        "  {:<12} {:.0} % of households metered{} · {} · error {:.1} kW, 95 % interval held {:.0} %",
        st.bold("Grid state"),
        r.metered_share * 100.0,
        match r.ons {
            fms_core::state::MeteringSetup::Feeders => " + every LV feeder at the ONS",
            fms_core::state::MeteringSetup::Transformer => " + the transformer at the ONS",
            fms_core::state::MeteringSetup::None => ", nothing at the ONS",
        },
        if enough { st.good(&req) } else { st.paint("33", &format!("{req} — not determined")) },
        r.estimator_mae_kw,
        r.coverage_95 * 100.0
    );
    if r.rejected > 0 || !r.alarms.is_empty() {
        let a: Vec<String> = r.alarms.iter().map(|(k, v)| format!("{k} ×{v}")).collect();
        println!(
            "  {:<12} {}{}",
            st.bold("Alarms"),
            if r.rejected > 0 { format!("{} measurements refused · ", r.rejected) } else { String::new() },
            a.join(" · ")
        );
    }
    for p in &r.publication {
        println!(
            "  {:<12} {} · {} · {} SteuVE · {:.2} h · intensity {:.2} %",
            st.bold("VNBdigital"),
            p.area,
            p.regime.label(),
            p.steuve,
            p.hours,
            p.intensity_percent
        );
    }
    println!("  {:<12} {} records · rule set {} · head {}…", st.bold("Evidence"), r.records, r.rule_set, r.head.get(..12).unwrap_or(""));
    println!();
}
