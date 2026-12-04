//! Sequential at-least-once delivery for an immutable source, resumable across restarts.
use super::{Result, model::Review};
use crate::hex;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use reqwest::{Client, Url, redirect::Policy};
use serde_json::json;
use sha2::{Digest, Sha256};
use standardwebhooks::Webhook;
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
    let signers =
        signers("FMS_WEBHOOK_SECRET", &std::env::var("FMS_WEBHOOK_SECRET").map_err(|_| "Set FMS_WEBHOOK_SECRET to whsec_ followed by a base64 key")?)?;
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
                let sig = match signers.iter().map(|w| w.sign(&id, ts, bytes.as_bytes())).collect::<std::result::Result<Vec<_>, _>>() {
                    Ok(signatures) => signatures.join(" "),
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
                if sent.is_ok_and(|v| v.status().is_success()) {
                    metrics.attempt("delivered");
                    break;
                }
                metrics.attempt("retry");
                eprintln!("Webhook {id} pending; retry in {delay}s");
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

/// The Standard Webhooks keys in the variable `var`: one or more `whsec_` secrets separated by
/// spaces, each a base64 key of 24 to 64 bytes. During a rotation, list the new and the old
/// secret; a sender signs with each, a receiver accepts any of them. Errors name the variable,
/// never the value.
pub(crate) fn signers(var: &str, value: &str) -> Result<Vec<Webhook>> {
    let secrets: Vec<&str> = value.split_whitespace().collect();
    if secrets.is_empty() || secrets.len() > 4 {
        return Err(format!("{var} holds one to four whsec_ secrets separated by spaces").into());
    }
    secrets
        .into_iter()
        .map(|secret| {
            let key = STANDARD.decode(secret.strip_prefix("whsec_").ok_or_else(|| format!("{var}: expected whsec_ secrets"))?)?;
            if !(24..=64).contains(&key.len()) {
                return Err(format!("A webhook signing key has {} bytes; Standard Webhooks asks for 24 to 64", key.len()).into());
            }
            Ok(Webhook::from_bytes(key)?)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Standard Webhooks reference vector, and a rotation that signs with both secrets.
    #[test]
    fn signs_as_the_specification_and_rotates_with_several_secrets() -> Result<()> {
        let id = "msg_p5jXN8AQM9LWM0D4loKWxJek";
        let body = br#"{"test": 2432232314}"#;
        let [reference] = signers("FMS_WEBHOOK_SECRET", "whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw")?.try_into().map_err(|_| "one signer")?;
        assert_eq!(reference.sign(id, 1_614_265_330, body)?, "v1,g0hM9SsE+OTPJTGt/tmIKtSyZlE3uFJELVlNIOLJ1OE=");
        let next = format!("whsec_{}", STANDARD.encode([7u8; 32]));
        let both = signers("FMS_WEBHOOK_SECRET", &format!("{next} whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw"))?;
        let header = both.iter().map(|w| w.sign(id, 1_614_265_330, body)).collect::<std::result::Result<Vec<_>, _>>()?.join(" ");
        assert!(header.ends_with(" v1,g0hM9SsE+OTPJTGt/tmIKtSyZlE3uFJELVlNIOLJ1OE="), "{header}");
        let mut headers = axum::http::HeaderMap::new();
        headers.insert("webhook-id", id.parse()?);
        headers.insert("webhook-timestamp", "1614265330".parse()?);
        headers.insert("webhook-signature", header.parse()?);
        for w in &both {
            w.verify_with_timestamp(body, &headers, 1_614_265_330)?;
        }
        for bad in [
            "",
            "whsec_",
            &format!("whsec_{}", STANDARD.encode([1u8; 16])),
            &format!("whsec_{}", STANDARD.encode([1u8; 65])),
            "MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw",
        ] {
            assert!(signers("FMS_WEBHOOK_SECRET", bad).is_err(), "{bad:?}");
        }
        Ok(())
    }
}
