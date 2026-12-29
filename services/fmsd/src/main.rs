//! Feeder commissioning, shadow telemetry and the FMS operator service.

mod cim;
mod cluster;
mod connection;
mod coverage;
mod dispatch;
mod erasure;
mod feeder_view;
mod flex;
mod inbox;
mod ingress;
mod intake;
mod market;
mod monitor;
mod ops;
mod plant_check;
mod profiles;
mod recording;
mod review;
mod trends;

use clap::{Parser, Subcommand, ValueEnum};
use fms_core::evidence::Log;
use sha2::{Digest, Sha256};
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(version, about)]
struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Clone, Copy, ValueEnum)]
enum Example {
    /// Synthetic CGMES 3.0 equipment extract for import-cim.
    CimFeeder,
    /// Commissioned kW limits and the LV boundary for the CIM feeder example.
    CimBindings,
    /// Where the CIM feeder's equipment lies (CGMES 3.0 GeographicalLocation-EU).
    CimLocations,
    /// Mixed direct/EMS feeder with a 25 kW premises observation.
    Baseline,
    /// The same export with the controllable share corrected: 21 of the 25 kW
    Corrected,
    /// Commissioned feeder model for the IEC 104 shadow exercise.
    TelemetryModel,
    /// Address, unit and direction of the two IEC 104 lab points.
    TelemetryMap,
    /// Two-branch feeder with a voltage drop at west-end and two decision ticks.
    VoltageDrop,
    /// Commissioned active-power point for the voltage-drop feeder.
    VoltageMap,
    /// Signed transformer and premises power across a meter outage.
    FeederTrends,
    /// A synthetic plant follows its requested injection setpoint.
    PlantResponse,
    /// The plant acknowledges the same instruction but stays at its prior output.
    PlantNoResponse,
    /// The plant acknowledges the instruction and its response measurement is missing.
    PlantMissing,
    /// A battery switches from feed-in to a charging setpoint.
    PlantBattery,
    /// A dated follow-up to the Linden no-response check on work order WO-2026-017.
    PlantRetest,
    /// Two stations, each with an independently hosted desk.
    Stations,
    /// A day-ahead congestion forecast for the baseline feeder's transformer, for flex request.
    FlexForecast,
    /// An aggregator's flex-offer@1 event answering that request, for flex order.
    FlexOffer,
    /// The aggregator's D-Prognosis for the heat-pump order, for flex settle.
    FlexDPrognosis,
    /// The aggregator's flex-prognosis@1 event for the day of the heat-pump order, for flex settle.
    FlexPrognosis,
    /// The metered power during the heat-pump order, for flex settle.
    FlexActual,
}

#[derive(Subcommand)]
enum Command {
    /// Write a synthetic example for a supported workflow.
    Example {
        case: Example,
        /// Create a new local file.
        #[arg(long)]
        out: PathBuf,
    },
    /// Review a CGMES 3.0 radial feeder and optionally create its FMS commissioning model.
    ImportCim(cim::Options),
    /// Observe a commissioned IEC 104 station and record shadow decisions.
    Monitor(monitor::Options),
    /// Match controller orders to independent receiver observations offline.
    ReconcileIngress(ingress::Options),
    /// Answer an erasure@1 event with what fms still holds: none-held, anonymised or retained.
    Erasure(erasure::Options),
    /// Serve the market partners: flex-register@1 to pinned certificates, and an inbox for the
    /// aggregators' signed offers and prognoses.
    Market(market::Options),
    /// Ask the local flexibility market before § 14a control has to act: request, order, settle.
    #[command(subcommand)]
    Flex(flex::Command),
    /// Open the read-only operator workspace on loopback.
    Serve(review::Options),
    /// Check commissioning data and explain each target floor on a Berlin civil date.
    Commission {
        bundle: PathBuf,
        /// Decision date, e.g. 2026-01-15.
        #[arg(long)]
        on: jiff::civil::Date,
    },
    /// Replay a feeder export or a monitor's recording and print the run report as JSON.
    ReplayInput {
        /// The export file, or the recording's directory.
        bundle: PathBuf,
        /// Begin a recording at the file that holds this instant, from the state it states.
        #[arg(long)]
        since: Option<jiff::Timestamp>,
        /// Verify the exact export bytes against an independently recorded digest.
        #[arg(long)]
        expect_sha256: Option<String>,
        /// Verify the replayed evidence against the recording's head before writing output.
        #[arg(long)]
        expect_head: Option<String>,
        /// Atomically save the resulting chain to a new JSON Lines file.
        #[arg(long)]
        evidence: Option<PathBuf>,
    },
    /// Locate the first changed decision or observation in two offline feeder exports.
    Compare(intake::compare::Options),
    /// Exit 0 when the ops listener at ADDR answers /readyz with 200: a container healthcheck
    /// for an image without a shell.
    Probe {
        /// The --ops-listen address.
        #[arg(default_value = "127.0.0.1:9464")]
        addr: std::net::SocketAddr,
    },
    /// Verify an evidence log and print its dispatch records as JSON Lines.
    Shadow {
        /// Path to evidence.jsonl from an FMS reference day.
        log: PathBuf,
    },
}

fn check_anchor(value: &str, expected: Option<&str>, role: &str) -> Result<(), Box<dyn std::error::Error>> {
    if expected.is_some_and(|anchor| !anchor.eq_ignore_ascii_case(value)) {
        return Err(format!("{role} anchor mismatch").into());
    }
    Ok(())
}

fn run(args: Args) -> Result<ExitCode, Box<dyn std::error::Error>> {
    let log = match args.command {
        Command::Example { case, out } => {
            let model;
            let bytes: &[u8] = match case {
                Example::CimFeeder => include_bytes!("../../../crates/fms-adapters/fixtures/cim/feeder.xml"),
                Example::CimBindings => include_bytes!("../../../crates/fms-adapters/fixtures/cim/bindings.json"),
                Example::CimLocations => include_bytes!("../../../crates/fms-adapters/fixtures/cim/locations.xml"),
                Example::TelemetryMap => include_bytes!("../fixtures/iec104-map.json"),
                Example::VoltageDrop => include_bytes!("../fixtures/voltage-drop.json"),
                Example::VoltageMap => include_bytes!("../fixtures/voltage-map.json"),
                Example::FeederTrends => include_bytes!("../fixtures/feeder-trends.json"),
                Example::TelemetryModel => {
                    let mut manifest: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(fms_adapters::feeder_export::MIXED_FEEDER)?;
                    manifest.remove("rows");
                    model = serde_json::to_vec_pretty(&manifest)?;
                    &model
                }
                Example::PlantResponse => plant_check::example(plant_check::PlantCase::Response),
                Example::PlantNoResponse => plant_check::example(plant_check::PlantCase::NoResponse),
                Example::PlantMissing => plant_check::example(plant_check::PlantCase::Missing),
                Example::PlantBattery => plant_check::example(plant_check::PlantCase::Battery),
                Example::PlantRetest => include_bytes!("../fixtures/plant-check/retest.json"),
                Example::Stations => include_bytes!("../fixtures/stations.json"),
                Example::FlexForecast => include_bytes!("../fixtures/flex-forecast.json"),
                Example::FlexOffer => include_bytes!("../fixtures/flex-offer.json"),
                Example::FlexDPrognosis => include_bytes!("../fixtures/flex-d-prognosis.json"),
                Example::FlexPrognosis => include_bytes!("../fixtures/flex-prognosis.json"),
                Example::FlexActual => include_bytes!("../fixtures/flex-actual.json"),
                Example::Baseline => fms_adapters::feeder_export::MIXED_FEEDER,
                Example::Corrected => fms_adapters::feeder_export::MIXED_FEEDER_CORRECTED,
            };
            intake::write_new(&out, bytes).map_err(|err| format!("cannot create example at {out:?}: {err}"))?;
            let kind = match case {
                Example::CimFeeder => "CGMES 3.0 equipment file",
                Example::CimBindings => "CIM commissioning bindings",
                Example::CimLocations => "CGMES 3.0 geographical location file",
                Example::Stations => "station directory",
                Example::PlantResponse | Example::PlantNoResponse | Example::PlantMissing | Example::PlantBattery | Example::PlantRetest => {
                    "plant-check record"
                }
                Example::TelemetryMap | Example::VoltageMap => "point map",
                Example::FlexForecast => "congestion forecast",
                Example::FlexOffer => "flex-offer@1 event",
                Example::FlexPrognosis => "flex-prognosis@1 event",
                Example::FlexDPrognosis | Example::FlexActual => "metered series",
                _ => "feeder export",
            };
            writeln!(io::stdout().lock(), "Synthetic {kind} · SHA-256 {}", hex(&Sha256::digest(bytes)))?;
            return Ok(ExitCode::SUCCESS);
        }
        Command::ImportCim(options) => return cim::run(&options),
        Command::Monitor(options) => {
            // The group's heartbeats run beside the decisions, never behind them.
            tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?.block_on(monitor::run(options))?;
            return Ok(ExitCode::SUCCESS);
        }
        Command::ReconcileIngress(options) => return Ok(ingress::run(options)),
        Command::Erasure(options) => return erasure::run(&options),
        Command::Flex(command) => return flex::run(&command),
        Command::Market(options) => {
            tokio::runtime::Builder::new_current_thread().enable_all().build()?.block_on(market::serve(options))?;
            return Ok(ExitCode::SUCCESS);
        }
        Command::Compare(options) => return intake::compare::run(options),
        Command::Probe { addr } => return Ok(if ops::ready(addr) { ExitCode::SUCCESS } else { ExitCode::FAILURE }),
        Command::Serve(options) => {
            return tokio::runtime::Builder::new_current_thread().enable_all().build()?.block_on(review::serve(options)).map(|()| ExitCode::SUCCESS);
        }
        Command::Commission { bundle, on } => {
            let mut output = io::stdout().lock();
            match intake::commission(&bundle, on) {
                Ok(report) => writeln!(output, "{}", serde_json::to_string_pretty(&report)?)?,
                Err(e) => {
                    writeln!(output, "{}", serde_json::json!({"status":"needs-review","diagnostic":e.to_string()}))?;
                    return Err(e);
                }
            }
            return Ok(ExitCode::SUCCESS);
        }
        Command::ReplayInput { bundle, since, expect_sha256, expect_head, evidence } => {
            let run = intake::replay(&bundle, expect_sha256.as_deref(), since).map_err(|e| format!("{}: {e}", bundle.display()))?;
            check_anchor(run.log.head(), expect_head.as_deref(), "replay evidence head")?;
            if let Some(path) = evidence {
                intake::write_evidence(&path, &run.log)?;
            }
            writeln!(io::stdout().lock(), "{}", serde_json::to_string_pretty(&run.report)?)?;
            return Ok(ExitCode::SUCCESS);
        }
        Command::Shadow { log } => log,
    };
    let text = std::fs::read_to_string(&log).map_err(|e| format!("{}: {e}", log.display()))?;
    let verified = Log::from_jsonl(&text).map_err(|e| format!("{}: {e}", log.display()))?;
    let mut output = io::BufWriter::new(io::stdout().lock());
    for record in fms_adapters::shadow_dispatches(&verified) {
        serde_json::to_writer(&mut output, record)?;
        output.write_all(b"\n")?;
    }
    output.flush()?;
    Ok(ExitCode::SUCCESS)
}

/// Lowercase hex of a digest.
pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn main() -> ExitCode {
    // reqwest carries no TLS provider of its own. aws-lc-rs offers the X25519MLKEM768 hybrid
    // first, so a webhook receiver that speaks it gets post-quantum key exchange.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    match run(Args::parse()) {
        Ok(code) => code,
        Err(err) => {
            eprintln!("fmsd: {err}");
            ExitCode::FAILURE
        }
    }
}
