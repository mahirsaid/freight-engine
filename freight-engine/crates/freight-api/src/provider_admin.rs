use std::future::Future;
use std::time::{SystemTime, UNIX_EPOCH};

use argon2::{
    password_hash::{PasswordHash, PasswordVerifier},
    Argon2,
};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use subtle::ConstantTimeEq;
use thiserror::Error;

use crate::security::RedactedSecret;

type HmacSha256 = Hmac<Sha256>;

pub const UNLOCK_TTL_SECS: u64 = 900; // 15 minutes

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderMetadataDto {
    pub provider_key: String,
    pub display_name: String,
    pub base_url: String,
    pub has_secret: bool,
    pub secret_hint: Option<String>,
    pub source: String,
    pub updated_by: String,
    pub updated_at_unix_secs: i64,
}

#[derive(Debug, Clone)]
pub enum SecretAction {
    KeepExisting,
    Replace(String),
    Clear,
}
pub fn constant_time_secret_eq(expected: &RedactedSecret, candidate: &str) -> bool {
    bool::from(expected.expose().as_bytes().ct_eq(candidate.as_bytes()))
}
#[derive(Debug, Clone)]
pub struct UpdateProviderCommand {
    pub display_name: Option<String>,
    pub base_url: String,
    pub secret_action: SecretAction,
    pub updated_by: String,
}

#[derive(Debug, Error)]
pub enum ProviderAdminError {
    #[error("unknown provider key: {0}")]
    UnknownProvider(String),
    #[error("invalid provider update: {0}")]
    InvalidInput(String),
    #[error("encryption unavailable: {0}")]
    CryptoUnavailable(String),
    #[error("storage error: {0}")]
    Storage(String),
}

pub trait ProviderAdminPort: Send + Sync {
    fn list_providers(
        &self,
    ) -> impl Future<Output = Result<Vec<ProviderMetadataDto>, ProviderAdminError>> + Send;

    fn update_provider(
        &self,
        provider_key: &str,
        cmd: UpdateProviderCommand,
    ) -> impl Future<Output = Result<ProviderMetadataDto, ProviderAdminError>> + Send;
}

#[derive(Debug, Error)]
pub enum UnlockError {
    #[error("dev settings password hash is not configured on server")]
    PasswordNotConfigured,
    #[error("invalid password or unlock token")]
    Unauthorized,
}

pub fn verify_dev_password(
    configured_phc_hash: Option<&RedactedSecret>,
    candidate_password: &str,
) -> Result<(), UnlockError> {
    let hash_secret = configured_phc_hash.ok_or(UnlockError::PasswordNotConfigured)?;
    let parsed = PasswordHash::new(hash_secret.expose().trim())
        .map_err(|_| UnlockError::PasswordNotConfigured)?;
    Argon2::default()
        .verify_password(candidate_password.as_bytes(), &parsed)
        .map_err(|_| UnlockError::Unauthorized)
}

pub fn mint_unlock_token(signing_secret: &RedactedSecret) -> Result<(String, u64), UnlockError> {
    let now = now_unix_secs();
    let exp = now.saturating_add(UNLOCK_TTL_SECS);
    let mac = compute_unlock_mac(signing_secret, exp)?;
    let token = format!("{exp}.{}", encode_hex(&mac));
    Ok((token, exp))
}

pub fn verify_unlock_token(
    signing_secret: &RedactedSecret,
    token: &str,
) -> Result<(), UnlockError> {
    let (exp_str, sig_hex) = token
        .trim()
        .split_once('.')
        .ok_or(UnlockError::Unauthorized)?;
    let exp: u64 = exp_str.parse().map_err(|_| UnlockError::Unauthorized)?;
    if now_unix_secs() > exp {
        return Err(UnlockError::Unauthorized);
    }

    let provided = decode_hex_32(sig_hex).ok_or(UnlockError::Unauthorized)?;
    let expected = compute_unlock_mac(signing_secret, exp)?;
    if bool::from(provided.ct_eq(&expected)) {
        Ok(())
    } else {
        Err(UnlockError::Unauthorized)
    }
}

fn compute_unlock_mac(
    signing_secret: &RedactedSecret,
    exp_unix_secs: u64,
) -> Result<[u8; 32], UnlockError> {
    let mut mac = HmacSha256::new_from_slice(signing_secret.expose().as_bytes())
        .map_err(|_| UnlockError::Unauthorized)?;
    mac.update(format!("dev-unlock:{exp_unix_secs}").as_bytes());
    let bytes = mac.finalize().into_bytes();
    let mut out = [0u8; 32];
    out.copy_from_slice(&bytes);
    Ok(out)
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn decode_hex_32(s: &str) -> Option<[u8; 32]> {
    if s.len() != 64 {
        return None;
    }
    let bytes = s.as_bytes();
    let mut out = [0u8; 32];
    for i in 0..32 {
        let hi = from_hex_nibble(bytes[i * 2])?;
        let lo = from_hex_nibble(bytes[i * 2 + 1])?;
        out[i] = (hi << 4) | lo;
    }
    Some(out)
}

fn from_hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
#[cfg(test)]
mod hash_helper_tests {
    use argon2::password_hash::SaltString;
    use argon2::{Argon2, PasswordHasher};
    use rand_core::OsRng;

    #[test]
    #[ignore = "run manually with DEV_PW env var to mint DEV_SETTINGS_PASSWORD_HASH"]
    fn print_dev_password_hash() -> Result<(), Box<dyn std::error::Error>> {
        let pw = std::env::var("DEV_PW")
            .map_err(|_| "set DEV_PW in the environment before running this helper")?;
        if pw.trim().is_empty() {
            return Err("DEV_PW must not be empty".into());
        }

        let salt = SaltString::generate(&mut OsRng);
        let phc = Argon2::default()
            .hash_password(pw.as_bytes(), &salt)
            .map_err(|e| format!("argon2 hash failed: {e}"))?
            .to_string();

        println!("DEV_SETTINGS_PASSWORD_HASH={phc}");
        Ok(())
    }
}