//! Local protocol peers for IEC 104, Control Measures and OpenADR rehearsals.
mod capture;
mod feeder;
mod iec104_station;
#[cfg(test)]
mod mock_msb;
mod msb_lab;
mod msb_wire;

use clap::{Parser, Subcommand};
use std::{path::PathBuf, process::ExitCode};

#[derive(Parser)]
#[command(version, about)]
struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Serve two time-tagged active-power points on loopback, raise load and disconnect.
    Iec104Station(iec104_station::Station),
    /// Publish a site import cap to a local VTN and write the measured rehearsal as JSON.
    OpenadrSiteCap {
        /// Acknowledge the cap while the simulated actuator fails to reduce load.
        #[arg(long)]
        missed: bool,
    },
    /// Create two short-lived mutual TLS identities for the development exchange.
    MsbIdentities {
        /// New private directory for the controller and MSB role directories.
        #[arg(long)]
        out: PathBuf,
    },
    /// Create three nodes for `fmsd monitor --cluster` on loopback, with short-lived identities.
    ClusterIdentities {
        /// New private directory.
        #[arg(long)]
        out: std::path::PathBuf,
        /// The first node's port; the others follow.
        #[arg(long, default_value_t = 9441)]
        first_port: u16,
    },
    /// Create short-lived IEC 62351-3 identities for the IEC 104 master (fmsd) and station.
    Iec104Identities {
        /// New private directory for the master and station role directories.
        #[arg(long)]
        out: PathBuf,
    },
    /// Run the independent local Control Measures development peer.
    MsbPeer(msb_lab::Peer),
    /// Deliver a synthetic commissioned limit and release to the local MSB peer.
    DispatchDemo(msb_lab::Dispatch),
}

fn run(command: Command) -> Result<(), Box<dyn std::error::Error>> {
    match command {
        Command::Iec104Station(station) => tokio::runtime::Builder::new_current_thread().enable_all().build()?.block_on(iec104_station::run(station)),
        Command::OpenadrSiteCap { missed } => {
            let record = tokio::runtime::Builder::new_current_thread().enable_all().build()?.block_on(fms_lab::rehearse_site_cap(missed))?;
            println!("{}", serde_json::to_string_pretty(&record)?);
            Ok(())
        }
        Command::MsbIdentities { out } => msb_lab::identities::generate(&out),
        Command::ClusterIdentities { out, first_port } => msb_lab::identities::cluster(&out, first_port),
        Command::Iec104Identities { out } => msb_lab::identities::issue(&out, &["master", "station"]),
        Command::MsbPeer(peer) => tokio::runtime::Builder::new_current_thread().enable_all().build()?.block_on(msb_lab::peer(peer)),
        Command::DispatchDemo(options) => tokio::runtime::Builder::new_current_thread().enable_all().build()?.block_on(msb_lab::dispatch(options)),
    }
}

fn main() -> ExitCode {
    // reqwest carries no TLS provider of its own; the lab uses aws-lc-rs with the
    // X25519MLKEM768 hybrid, as fmsd does.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    match run(Args::parse().command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("fms-lab: {err}");
            ExitCode::FAILURE
        }
    }
}
