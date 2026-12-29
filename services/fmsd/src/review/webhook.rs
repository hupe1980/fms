//! Sequential at-least-once delivery for an immutable source, resumable across restarts.
use super::{Result, model::Review};
use crate::hex;
use fms_service::webhook::Keys;
use reqwest::{Client, Url, redirect::Policy};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    fs::{File, OpenOptions},
    io::Write,
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

pub fn start(s: Arc<Review>, url: String, path: PathBuf, base: String, metrics: super::Metrics) -> Result<()> {
    let target = Url::parse(&url)?;
    if !(target.scheme() == "https" || target.scheme() == "http" && matches!(target.host_str(), Some("127.0.0.1" | "[::1]")))
        || !target.username().is_empty()
        || target.password().is_some()
    {
        return Err("Webhook requires HTTPS or literal loopback HTTP, without embedded credentials".into());
    }
    let secret = fms_service::secret("FMS_WEBHOOK_SECRET")?.ok_or("Set FMS_WEBHOOK_SECRET (or FMS_WEBHOOK_SECRET_FILE) to whsec_ followed by a base64 key")?;
    let keys = Keys::parse("FMS_WEBHOOK_SECRET", secret.expose())?;
    let lock = OpenOptions::new().create(true).truncate(false).write(true).open(path.with_added_extension("lock"))?;
    lock.try_lock().map_err(|_| "Delivery checkpoint is already in use")?;
    let first_hash = s.log.records().first().map_or("", |r| r.hash.as_str());
    let identity = s.input_sha256.as_deref().unwrap_or(first_hash);
    let source = if s.input_sha256.is_some() { format!("urn:fms:input:{identity}") } else { format!("urn:fms:replay:{identity}") };
    let prefix = hex(&Sha256::digest(format!("{}\n{}\n{}\n{}", url, s.feeder, s.mode, identity)));
    let event_id = |seq: u64, id: &str, kind: &str| format!("{id}.{seq}.{kind}");
    let start = match std::fs::read_to_string(&path) {
        Ok(text) => {
            let (owner, last) = text.trim().split_once(' ').ok_or("Invalid delivery checkpoint")?;
            if owner != prefix {
                return Err("Checkpoint belongs to a different receiver or source".into());
            }
            s.events
                .iter()
                .position(|(seq, idx, kind)| {
                    s.incidents.get(*idx).is_some_and(|i| s.record(*seq).is_some_and(|r| format!("{}:{}", event_id(*seq, &i.id, kind), r.hash) == last))
                })
                .ok_or("Checkpoint missing from verified snapshot")?
                + 1
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => 0,
        Err(e) => return Err(e.into()),
    };
    let client = Client::builder().redirect(Policy::none()).timeout(Duration::from_secs(10)).build()?;
    use std::sync::atomic::Ordering;
    s.delivery_enabled.store(true, Ordering::Relaxed);
    s.delivered.store(start, Ordering::Relaxed);
    metrics.backlog(s.events.len().saturating_sub(start));
    tokio::spawn(async move {
        let _lock = lock;
        for (seq, idx, kind) in s.events.iter().skip(start) {
            let (Some(i), Some(r)) = (s.incidents.get(*idx), s.record(*seq)) else { return };
            let id = event_id(*seq, &i.id, kind);
            let data = json!({"incident_id":i.id,"feeder":s.feeder,"source_mode":s.mode,"url":format!("{base}/incidents/{}",i.id)});
            let bytes = match super::events::envelope(&format!("de.fms.incident.{kind}"), &id, &source, &i.id, r.at, data, None, &super::events::Actor::Service)
            {
                Ok(event) => event.to_string(),
                Err(e) => {
                    eprintln!("Webhook stopped: {e}");
                    return;
                }
            };
            let mut delay = 1;
            loop {
                let ts = jiff::Timestamp::now().as_second();
                let sig = match keys.sign(&id, ts, bytes.as_bytes()) {
                    Ok(header) => header,
                    Err(e) => {
                        eprintln!("Webhook stopped: {e}");
                        return;
                    }
                };
                let sent = client
                    .post(target.clone())
                    .header("content-type", "application/cloudevents+json")
                    .header("webhook-id", &id)
                    .header("webhook-timestamp", ts.to_string())
                    .header("webhook-signature", sig)
                    .body(bytes.clone())
                    .send()
                    .await;
                // An event is never skipped, so the operator must see why the queue stands.
                let why = match sent {
                    Ok(v) if v.status().is_success() => {
                        metrics.attempt("delivered");
                        break;
                    }
                    Ok(v) => match v.status().as_u16() {
                        s @ (401 | 403) => {
                            format!("HTTP {s}: the receiver does not accept the signature; check the whsec_ secret on both sides and the clocks")
                        }
                        s @ (404 | 410) => format!("HTTP {s}: check the webhook URL"),
                        s @ 300..=399 => format!("HTTP {s}: redirects are not followed; give the final URL"),
                        s => format!("HTTP {s}"),
                    },
                    // Without the URL: it may hold a token.
                    Err(e) => e.without_url().to_string(),
                };
                metrics.attempt("retry");
                eprintln!("Webhook {id} not delivered ({why}); the events after it wait. Retry in {delay}s");
                tokio::time::sleep(Duration::from_secs(delay)).await;
                delay = (delay * 2).min(60);
            }
            let tmp = path.with_added_extension("tmp");
            let checkpoint = (|| -> std::io::Result<()> {
                let mut f = File::create(&tmp)?;
                write!(f, "{prefix} {id}:{}", r.hash)?;
                f.sync_all()?;
                drop(f);
                std::fs::rename(tmp, &path)
            })();
            if let Err(e) = checkpoint {
                eprintln!("Webhook checkpoint failed; delivery stopped: {e}");
                return;
            }
            let delivered = s.delivered.fetch_add(1, Ordering::Relaxed) + 1;
            metrics.backlog(s.events.len().saturating_sub(delivered));
        }
        eprintln!("Webhook replay caught up");
    });
    Ok(())
}
