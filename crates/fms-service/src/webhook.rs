//! Standard Webhooks: sign a delivery with every current secret, and verify one against
//! several, before its body is parsed. A rotation lists the new and the old secret; a sender
//! signs with each, a receiver accepts any of them.
use axum::http::HeaderMap;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use standardwebhooks::Webhook;

/// How far a delivery's `webhook-timestamp` may be from the receiver's clock, in seconds.
pub const TOLERANCE_SECONDS: i64 = 300;

/// One to four `whsec_` secrets.
pub struct Keys(Vec<Webhook>);

impl std::fmt::Debug for Keys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Keys({} secrets)", self.0.len())
    }
}

impl Keys {
    /// The secrets in `value`, separated by spaces, each `whsec_` and a base64 key of 24 to 64
    /// bytes. Errors name `var`, never the value.
    pub fn parse(var: &str, value: &str) -> Result<Keys, String> {
        let secrets: Vec<&str> = value.split_whitespace().collect();
        if secrets.is_empty() || secrets.len() > 4 {
            return Err(format!("{var} holds one to four whsec_ secrets separated by spaces"));
        }
        let keys = secrets
            .into_iter()
            .map(|secret| {
                let key = secret
                    .strip_prefix("whsec_")
                    .and_then(|b| STANDARD.decode(b).ok())
                    .ok_or_else(|| format!("{var}: expected whsec_ followed by a base64 key"))?;
                if !(24..=64).contains(&key.len()) {
                    return Err(format!("{var}: a signing key has {} bytes; Standard Webhooks asks for 24 to 64", key.len()));
                }
                Webhook::from_bytes(key).map_err(|e| format!("{var}: {e}"))
            })
            .collect::<Result<_, _>>()?;
        Ok(Keys(keys))
    }

    /// The `webhook-signature` header of `body` sent as `id` at `timestamp`: one signature
    /// per secret, separated by spaces.
    pub fn sign(&self, id: &str, timestamp: i64, body: &[u8]) -> Result<String, String> {
        let signatures = self.0.iter().map(|w| w.sign(id, timestamp, body)).collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?;
        Ok(signatures.join(" "))
    }

    /// Whether any secret verifies `body` under `headers` at `now` (Unix seconds). Check the
    /// headers with [`check`] first; it says why a delivery is refused.
    pub fn verify(&self, body: &[u8], headers: &HeaderMap, now: i64) -> bool {
        self.0.iter().any(|w| w.verify_with_timestamp(body, headers, now).is_ok())
    }
}

/// The three headers are present and the timestamp is within [`TOLERANCE_SECONDS`] of `now`.
/// The message says what to fix and is safe to return to the sender.
pub fn check(headers: &HeaderMap, now: i64) -> Result<(), String> {
    for name in ["webhook-id", "webhook-timestamp", "webhook-signature"] {
        if headers.get(name).is_none() {
            return Err(format!("{name} is missing: sign the delivery with Standard Webhooks"));
        }
    }
    let ts = headers.get("webhook-timestamp").and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<i64>().ok());
    match ts {
        None => Err("webhook-timestamp is not a number of seconds".into()),
        Some(ts) if now.abs_diff(ts) > TOLERANCE_SECONDS.unsigned_abs() => {
            Err(format!("webhook-timestamp is {} s from the receiver's clock; at most {TOLERANCE_SECONDS} s are accepted", now.saturating_sub(ts)))
        }
        Some(_) => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REFERENCE: &str = "whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw";

    /// The Standard Webhooks reference vector, and a rotation that signs with both secrets.
    #[test]
    fn signs_as_the_specification_and_rotates() -> Result<(), Box<dyn std::error::Error>> {
        let (id, body, ts) = ("msg_p5jXN8AQM9LWM0D4loKWxJek", br#"{"test": 2432232314}"#, 1_614_265_330);
        assert_eq!(Keys::parse("S", REFERENCE)?.sign(id, ts, body)?, "v1,g0hM9SsE+OTPJTGt/tmIKtSyZlE3uFJELVlNIOLJ1OE=");
        let next = format!("whsec_{}", STANDARD.encode([7u8; 32]));
        let header = Keys::parse("S", &format!("{next} {REFERENCE}"))?.sign(id, ts, body)?;
        let mut headers = HeaderMap::new();
        headers.insert("webhook-id", id.parse()?);
        headers.insert("webhook-timestamp", ts.to_string().parse()?);
        headers.insert("webhook-signature", header.parse()?);
        check(&headers, ts)?;
        assert!(Keys::parse("S", REFERENCE)?.verify(body, &headers, ts), "the old secret still verifies");
        assert!(Keys::parse("S", &next)?.verify(body, &headers, ts), "and the new one");
        let retired = format!("whsec_{}", STANDARD.encode([9u8; 32]));
        assert!(!Keys::parse("S", &retired)?.verify(body, &headers, ts));
        assert!(check(&headers, ts + 301).is_err_and(|e| e.contains("301 s")));
        headers.remove("webhook-signature");
        assert!(check(&headers, ts).is_err_and(|e| e.starts_with("webhook-signature is missing")));
        for bad in ["", "whsec_", &format!("whsec_{}", STANDARD.encode([1u8; 16])), &format!("whsec_{}", STANDARD.encode([1u8; 65])), "MfKQ9r8G"] {
            assert!(Keys::parse("S", bad).is_err_and(|e| e.starts_with("S") && !e.contains("MfKQ")), "{bad:?}");
        }
        Ok(())
    }
}
