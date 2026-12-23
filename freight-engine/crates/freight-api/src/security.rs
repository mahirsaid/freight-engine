use std::fmt::{Debug, Formatter, Result as FmtResult};
use std::future::Future;

use hmac::{Hmac, Mac};
use sha2::Sha256;
use subtle::ConstantTimeEq;

use crate::error::ApiError;

type HmacSha256 = Hmac<Sha256>;

#[derive(Clone)]
pub struct RedactedSecret(String);

impl RedactedSecret {
    #[must_use]
    pub fn new(raw: String) -> Self {
        Self(raw)
    }

    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl Debug for RedactedSecret {
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        f.write_str("RedactedSecret([REDACTED])")
    }
}

pub trait WebhookLedgerPort: Send + Sync {
    /// Atomically claims `event_id` for processing. Returns `Ok(true)` if new,
    /// `Ok(false)` if this event was already processed (replay protection).
    fn claim_event(&self, event_id: &str) -> impl Future<Output = Result<bool, ApiError>> + Send;
}

/// Verifies `HMAC-SHA256("{timestamp}.{raw_body}")` in constant time and
/// enforces a bounded replay window (`max_skew_secs`).
pub fn verify_webhook_signature(
    secret: &RedactedSecret,
    timestamp_header: Option<&str>,
    signature_header: Option<&str>,
    raw_body: &[u8],
    now_unix_secs: u64,
    max_skew_secs: u64,
) -> Result<(), ApiError> {
    let ts_str = timestamp_header.ok_or(ApiError::UnauthorizedWebhook {
        reason: "missing X-Webhook-Timestamp header",
    })?;
    let sig_str = signature_header.ok_or(ApiError::UnauthorizedWebhook {
        reason: "missing X-Webhook-Signature header",
    })?;

    let ts: u64 = ts_str
        .trim()
        .parse()
        .map_err(|_| ApiError::UnauthorizedWebhook {
            reason: "invalid X-Webhook-Timestamp header",
        })?;

    if now_unix_secs.abs_diff(ts) > max_skew_secs {
        return Err(ApiError::UnauthorizedWebhook {
            reason: "webhook timestamp outside allowed replay window",
        });
    }

    let hex_part = sig_str
        .trim()
        .strip_prefix("sha256=")
        .unwrap_or(sig_str.trim());
    let expected_bytes = decode_hex_32(hex_part).ok_or(ApiError::UnauthorizedWebhook {
        reason: "malformed webhook signature hex",
    })?;

    let mut mac = HmacSha256::new_from_slice(secret.expose().as_bytes()).map_err(|_| {
        ApiError::UnauthorizedWebhook {
            reason: "invalid webhook signing key configuration",
        }
    })?;
    mac.update(ts_str.trim().as_bytes());
    mac.update(b".");
    mac.update(raw_body);
    let computed = mac.finalize().into_bytes();

    if computed.as_slice().ct_eq(&expected_bytes).unwrap_u8() != 1 {
        return Err(ApiError::UnauthorizedWebhook {
            reason: "webhook HMAC signature mismatch",
        });
    }

    Ok(())
}

fn decode_hex_32(hex: &str) -> Option<[u8; 32]> {
    let bytes = hex.as_bytes();
    if bytes.len() != 64 {
        return None;
    }

    let (pairs, _) = bytes.as_chunks::<2>();
    let mut out = [0_u8; 32];
    for (idx, chunk) in pairs.iter().enumerate() {
        let hi = hex_nibble(chunk[0])?;
        let lo = hex_nibble(chunk[1])?;
        out[idx] = (hi << 4) | lo;
    }
    Some(out)
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use hmac::{Hmac, Mac};
    use sha2::Sha256;

    use super::{verify_webhook_signature, RedactedSecret};
    use crate::error::ApiError;

    fn sign(secret: &str, ts: &str, body: &[u8]) -> String {
        let mut mac = match Hmac::<Sha256>::new_from_slice(secret.as_bytes()) {
            Ok(m) => m,
            Err(err) => panic!("failed to init hmac: {err}"),
        };
        mac.update(ts.as_bytes());
        mac.update(b".");
        mac.update(body);
        let bytes = mac.finalize().into_bytes();
        let mut hex = String::from("sha256=");
        for b in bytes {
            use std::fmt::Write;
            let _ = write!(hex, "{b:02x}");
        }
        hex
    }

    #[test]
    fn valid_signature_passes_and_redacts_secret_in_debug() {
        let secret = RedactedSecret::new(String::from("super_secret_wh_key"));
        assert_eq!(format!("{secret:?}"), "RedactedSecret([REDACTED])");

        let body = br#"{"status_code":"DELIVERED"}"#;
        let sig = sign("super_secret_wh_key", "1700000100", body);

        let res = verify_webhook_signature(
            &secret,
            Some("1700000100"),
            Some(&sig),
            body,
            1_700_000_120,
            300,
        );
        assert!(res.is_ok());
    }

    #[test]
    fn stale_timestamp_or_tampered_body_is_rejected() {
        let secret = RedactedSecret::new(String::from("super_secret_wh_key"));
        let body = br#"{"status_code":"DELIVERED"}"#;
        let sig = sign("super_secret_wh_key", "1700000000", body);

        let stale = verify_webhook_signature(
            &secret,
            Some("1700000000"),
            Some(&sig),
            body,
            1_700_000_500,
            300,
        );
        assert!(matches!(stale, Err(ApiError::UnauthorizedWebhook { .. })));

        let tampered = verify_webhook_signature(
            &secret,
            Some("1700000000"),
            Some(&sig),
            br#"{"status_code":"PICKED_UP"}"#,
            1_700_000_050,
            300,
        );
        assert!(matches!(
            tampered,
            Err(ApiError::UnauthorizedWebhook { .. })
        ));
    }
}
