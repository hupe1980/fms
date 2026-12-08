//! A daemon beside fms in one file: probes and metrics, a secret from the environment or a
//! file, a signed CloudEvent once a minute to a receiver, and a clean stop on SIGTERM.
//!
//! ```sh
//! HEARTBEAT_SECRET=whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw \
//! HEARTBEAT_URL=http://127.0.0.1:8788/ \
//! cargo run -p fms-service --example heartbeat
//! ```
use fms_events::{
    Classification, EventType,
    envelope::{Actor, Envelope},
};
use fms_service::{Clock, Error, Ops, ops::Build, secret, webhook::Keys};
use std::{net::SocketAddr, time::Duration};

/// Your own event type: declared once, with its schema and classification.
const HEARTBEAT: EventType = EventType {
    name: "com.example.station.heartbeat",
    dataschema: "https://example.com/schemas/events/v1/com.example.station.heartbeat.json",
    classification: Classification::Internal,
    personal: None,
};

/// A delivery's body and its three Standard Webhooks headers.
type Delivery = (String, [(&'static str, String); 3]);

/// One heartbeat as a signed delivery.
fn delivery(keys: &Keys, clock: &Clock, beat: u64) -> Result<Delivery, Error> {
    let now = clock.now();
    let id = format!("heartbeat-{}", now.as_second());
    let data = serde_json::json!({"beat": beat});
    let event = Envelope::new(&HEARTBEAT, &id, "urn:example:station", "station-1", now, data, Actor::Service).build()?;
    let body = String::from_utf8(fms_events::envelope::to_json(&event))?;
    let signature = keys.sign(&id, now.as_second(), body.as_bytes())?;
    Ok((body, [("webhook-id", id), ("webhook-timestamp", now.as_second().to_string()), ("webhook-signature", signature)]))
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Error> {
    let keys = match secret("HEARTBEAT_SECRET")? {
        Some(s) => Keys::parse("HEARTBEAT_SECRET", s.expose())?,
        None => return Err("set HEARTBEAT_SECRET (or HEARTBEAT_SECRET_FILE) to a whsec_ secret".into()),
    };
    let url = std::env::var("HEARTBEAT_URL").map_err(|_| "set HEARTBEAT_URL to the receiver")?;
    let ops_addr: SocketAddr = std::env::var("HEARTBEAT_OPS").unwrap_or_else(|_| "127.0.0.1:9464".into()).parse()?;
    let beats = prometheus_client::metrics::counter::Counter::<u64>::default();
    let ops = Ops::new(Build { prefix: "heartbeat", version: env!("CARGO_PKG_VERSION"), command: "run" }, |r| {
        r.register("deliveries", "Heartbeats the receiver took", beats.clone());
    });
    let at = fms_service::ops::listen(ops_addr, &ops).await?;
    eprintln!("Probes and metrics at http://{at}/metrics");
    ops.ready();
    let (clock, client) = (Clock::system(), reqwest::Client::new());
    let mut every = tokio::time::interval(Duration::from_secs(60));
    let stop = fms_service::shutdown();
    tokio::pin!(stop);
    for beat in 1.. {
        tokio::select! {
            () = &mut stop => break,
            _ = every.tick() => {}
        }
        let (body, headers) = delivery(&keys, &clock, beat)?;
        let mut request = client.post(&url).header("content-type", "application/cloudevents+json").body(body);
        for (name, value) in headers {
            request = request.header(name, value);
        }
        match request.send().await {
            Ok(r) if r.status().is_success() => {
                beats.inc();
            }
            Ok(r) => eprintln!("heartbeat {beat}: the receiver answered {}", r.status()),
            Err(e) => eprintln!("heartbeat {beat}: {e}"),
        };
    }
    ops.not_ready("stopping");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The delivery verifies with the `standardwebhooks` crate as an independent peer, and
    /// opens as the declared type.
    #[test]
    fn a_heartbeat_verifies_with_standard_webhooks() -> Result<(), Error> {
        let secret = "whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw";
        let clock = Clock::simulated("2026-12-08T09:30:00Z".parse()?);
        let (body, headers) = delivery(&Keys::parse("S", secret)?, &clock, 1)?;
        let mut map = axum::http::HeaderMap::new();
        for (name, value) in headers {
            map.insert(name, value.parse()?);
        }
        standardwebhooks::Webhook::new(secret)?.verify_with_timestamp(body.as_bytes(), &map, clock.now().as_second())?;
        let event = fms_events::envelope::open_as(&HEARTBEAT, body.as_bytes())?;
        assert_eq!(event.subject(), Some("station-1"));
        Ok(())
    }
}
