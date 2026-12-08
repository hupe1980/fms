//! Probes and metrics for an orchestrator, from fms-service, on a listener of their own:
//! `/livez`, `/readyz` and `/metrics` (OpenMetrics text). They carry counts, never a premises,
//! a reading or a name, and answer nothing else, so the desk stays on loopback behind its token.
pub(crate) use fms_service::ops::{Ops, shutdown, track};
use std::{net::SocketAddr, sync::Arc};

#[derive(clap::Args, Default)]
pub(crate) struct Args {
    /// Serve /livez, /readyz and /metrics on this address, such as 0.0.0.0:9464, for probes
    /// and Prometheus. No token: they carry counts only, and nothing else answers there.
    #[arg(long, value_name = "ADDR")]
    ops_listen: Option<SocketAddr>,
}

/// fmsd's registry, `fms_` prefixed, with what `register` adds. Not ready until [`Ops::ready`].
pub(crate) fn new(command: &'static str, register: impl FnOnce(&mut prometheus_client::registry::Registry)) -> Arc<Ops> {
    Ops::new(fms_service::ops::Build { prefix: "fms", version: env!("CARGO_PKG_VERSION"), command }, register)
}

/// Bind the ops listener when `--ops-listen` is given, and serve it in the background.
pub(crate) async fn listen(args: &Args, ops: &Arc<Ops>) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(addr) = args.ops_listen {
        let at = fms_service::ops::listen(addr, ops).await.map_err(|e| e as Box<dyn std::error::Error>)?;
        eprintln!("Probes and metrics at http://{at}/metrics");
    }
    Ok(())
}

/// Whether the ops listener at `addr` answers `GET /readyz` with 200 within two seconds.
pub(crate) fn ready(addr: SocketAddr) -> bool {
    use std::io::{Read, Write};
    let timeout = std::time::Duration::from_secs(2);
    let Ok(mut stream) = std::net::TcpStream::connect_timeout(&addr, timeout) else { return false };
    let _ = (stream.set_read_timeout(Some(timeout)), stream.set_write_timeout(Some(timeout)));
    let mut head = [0u8; 12];
    stream.write_all(format!("GET /readyz HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n").as_bytes()).is_ok()
        && stream.read_exact(&mut head).is_ok()
        && head.get(9..12) == Some(b"200")
}
