//! One read-only synthetic RTU on loopback, followed by a station outage, in plaintext or
//! behind IEC 62351-3 mutual TLS.
use clap::Args;
use iec60870::{
    AsyncServer, AsyncServerHandle,
    prelude::{CommandRequest, CommonAddress, Cp56Time2a, Database, Decision, Ioa, ServerEvent},
    time::TimeZone,
    tls::{SecurityEvent, TlsServerConfig},
};
use jiff::Timestamp;
use std::{error::Error, net::Ipv4Addr, time::Duration};

/// Rehearse a feeder overload and loss of station telemetry.
#[derive(Args)]
pub(super) struct Station {
    /// Loopback listener port. Zero selects an available port.
    #[arg(long, default_value_t = 0)]
    port: u16,
    /// Backdate measurements to exercise the existing five-minute freshness limit promptly.
    #[arg(long, default_value_t = 0, value_parser = clap::value_parser!(u16).range(0..=299))]
    sample_age_secs: u16,
    /// Hold the raised load this long, publishing every two seconds, before the outage.
    #[arg(long, default_value_t = 2, value_parser = clap::value_parser!(u64).range(2..=3600))]
    hold_secs: u64,
    /// Serve IEC 62351-3 mutual TLS with the station directory iec104-identities created.
    #[arg(long)]
    tls_dir: Option<std::path::PathBuf>,
    /// The station clock for CP56Time2a: `utc`, `cet-cest` or `±HH:MM`, as the point map's
    /// `time_zone` names it.
    #[arg(long, default_value = "utc")]
    tz: TimeZone,
}

fn publish(handle: &AsyncServerHandle, kw: f32, station: &Station) -> Result<(), Box<dyn Error>> {
    let millis = Timestamp::now().as_millisecond() - i64::from(station.sample_age_secs) * 1000;
    let time = Cp56Time2a::from_unix_millis_in(millis.try_into()?, station.tz).ok_or("clock outside the CP56 calendar")?;
    for address in [100, 101] {
        handle.update_at(CommonAddress(1), Ioa(address), kw, time)?;
    }
    Ok(())
}

pub(super) async fn run(station: Station) -> Result<(), Box<dyn Error>> {
    let mut db = Database::new();
    for address in [100, 101] {
        db.insert(CommonAddress(1), Ioa(address), 0.0_f32);
    }
    let address = (Ipv4Addr::LOCALHOST, station.port);
    let server = match &station.tls_dir {
        Some(dir) => {
            let tls = TlsServerConfig::from_pem_files(dir.join("ca.pem"), dir.join("cert.pem"), dir.join("key.pem"))?.on_event(|event| match event {
                SecurityEvent::Established { version, suite, key_exchange, .. } => eprintln!("IEC 62351-3: {version} · {suite} · {key_exchange}"),
                other => eprintln!("IEC 62351-3: {other:?}"),
            });
            iec60870::Server::builder().tls(tls).bind_async(address, db).await?
        }
        None => AsyncServer::bind(address, db).await?,
    };
    let handle = server.handle();
    eprintln!("IEC 104 station at {}", handle.local_addr());
    let serving = tokio::spawn(server.run(|_: &CommandRequest| Decision::Refuse));
    loop {
        match handle.next_event(Duration::from_secs(60)).await {
            Some(ServerEvent::Started(_)) => break,
            _ if serving.is_finished() => {
                serving.await??;
                return Err("station stopped before data transfer began".into());
            }
            _ => {}
        }
    }
    publish(&handle, 8.0, &station)?;
    tokio::time::sleep(Duration::from_secs(2)).await;
    for _ in 0..station.hold_secs / 2 {
        publish(&handle, 25.0, &station)?;
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    handle.shutdown();
    serving.await??;
    Ok(())
}
