use std::net::IpAddr;

use aes_gcm::{
    aead::{Aead, Generate, KeyInit, Payload},
    Aes256Gcm, Key, Nonce,
};
use base64::prelude::*;
use reqwest::Url;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ProviderCryptoError {
    #[error("missing CONFIG_ENCRYPTION_KEY environment variable")]
    MissingMasterKey,
    #[error("invalid master key (expected base64-encoded 32-byte key): {0}")]
    InvalidMasterKey(String),
    #[error("invalid nonce length")]
    InvalidNonce,
    #[error("encryption failed")]
    EncryptFailed,
    #[error("decryption failed (wrong key, tampered data, or mismatched provider AAD)")]
    DecryptFailed,
    #[error("invalid provider URL: {0}")]
    InvalidUrl(String),
}

#[derive(Debug, Clone)]
pub struct EncryptedSecret {
    pub ciphertext: Vec<u8>,
    pub nonce: Vec<u8>,
    pub hint: String,
}

#[derive(Clone)]
pub struct ProviderCipher {
    cipher: Aes256Gcm,
}

impl ProviderCipher {
    pub fn from_env() -> Result<Self, ProviderCryptoError> {
        let raw = std::env::var("CONFIG_ENCRYPTION_KEY")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .ok_or(ProviderCryptoError::MissingMasterKey)?;
        Self::from_base64_key(&raw)
    }

    pub fn from_base64_key(encoded: &str) -> Result<Self, ProviderCryptoError> {
        let bytes = BASE64_STANDARD
            .decode(encoded.trim())
            .map_err(|e| ProviderCryptoError::InvalidMasterKey(e.to_string()))?;
        let key_arr: [u8; 32] = bytes
            .try_into()
            .map_err(|_| ProviderCryptoError::InvalidMasterKey("must decode to 32 bytes".into()))?;
        let key = Key::<Aes256Gcm>::from(key_arr);
        Ok(Self {
            cipher: Aes256Gcm::new(&key),
        })
    }

    pub fn encrypt_secret(
        &self,
        provider_key: &str,
        plaintext: &str,
    ) -> Result<EncryptedSecret, ProviderCryptoError> {
        let nonce = Nonce::generate();
        let ciphertext = self
            .cipher
            .encrypt(
                &nonce,
                Payload {
                    msg: plaintext.as_bytes(),
                    aad: provider_key.as_bytes(),
                },
            )
            .map_err(|_| ProviderCryptoError::EncryptFailed)?;

        Ok(EncryptedSecret {
            ciphertext,
            nonce: nonce.to_vec(),
            hint: mask_secret_hint(plaintext),
        })
    }

    pub fn decrypt_secret(
        &self,
        provider_key: &str,
        ciphertext: &[u8],
        nonce_bytes: &[u8],
    ) -> Result<String, ProviderCryptoError> {
        let nonce_arr: [u8; 12] = nonce_bytes
            .try_into()
            .map_err(|_| ProviderCryptoError::InvalidNonce)?;
        let nonce = Nonce::from(nonce_arr);
        let plaintext = self
            .cipher
            .decrypt(
                &nonce,
                Payload {
                    msg: ciphertext,
                    aad: provider_key.as_bytes(),
                },
            )
            .map_err(|_| ProviderCryptoError::DecryptFailed)?;

        String::from_utf8(plaintext).map_err(|_| ProviderCryptoError::DecryptFailed)
    }
}

pub fn mask_secret_hint(secret: &str) -> String {
    let char_count = secret.chars().count();
    if char_count < 8 {
        return String::from("••••");
    }
    let tail: String = secret
        .chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("••••{tail}")
}

pub fn validate_provider_url(raw: &str) -> Result<String, ProviderCryptoError> {
    let trimmed = raw.trim();
    let parsed = Url::parse(trimmed).map_err(|e| ProviderCryptoError::InvalidUrl(e.to_string()))?;

    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(ProviderCryptoError::InvalidUrl(
            "embedded credentials in URL are not allowed".into(),
        ));
    }

    let scheme = parsed.scheme();
    let host = parsed
        .host_str()
        .ok_or_else(|| ProviderCryptoError::InvalidUrl("missing host".into()))?;

    let is_loopback_host = host.eq_ignore_ascii_case("localhost")
        || host
            .trim_matches(|c| c == '[' || c == ']')
            .parse::<IpAddr>()
            .map(|ip| ip.is_loopback())
            .unwrap_or(false);

    match scheme {
        "https" => {
            if let Ok(ip) = host
                .trim_matches(|c| c == '[' || c == ']')
                .parse::<IpAddr>()
            {
                if !is_loopback_host && is_blocked_non_public_ip(ip) {
                    return Err(ProviderCryptoError::InvalidUrl(
                        "private, link-local, or unspecified IP not allowed".into(),
                    ));
                }
            }
        }
        "http" if is_loopback_host => {}
        "http" => {
            return Err(ProviderCryptoError::InvalidUrl(
                "plaintext http is only permitted for loopback dev hosts".into(),
            ));
        }
        other => {
            return Err(ProviderCryptoError::InvalidUrl(format!(
                "unsupported scheme '{other}'"
            )));
        }
    }

    Ok(trimmed.trim_end_matches('/').to_string())
}

fn is_blocked_non_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_multicast()
                || v4.is_broadcast()
        }
        IpAddr::V6(v6) => {
            v6.is_unspecified()
                || v6.is_multicast()
                || v6.is_unique_local()
                || v6.is_unicast_link_local()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_KEY_B64: &str = "MDEyMzQ1Njc4OWFiY2RlZjAxMjM0NTY3ODlhYmNkZWY="; // 32 bytes

    #[test]
    fn encrypt_decrypt_roundtrip_and_aad_isolation() {
        let cipher = ProviderCipher::from_base64_key(TEST_KEY_B64).unwrap();
        let enc1 = cipher
            .encrypt_secret("freightview", "fv_live_secret_9876")
            .unwrap();
        let enc2 = cipher
            .encrypt_secret("freightview", "fv_live_secret_9876")
            .unwrap();

        assert_ne!(enc1.nonce, enc2.nonce);
        assert_eq!(enc1.hint, "••••9876");

        let plain = cipher
            .decrypt_secret("freightview", &enc1.ciphertext, &enc1.nonce)
            .unwrap();
        assert_eq!(plain, "fv_live_secret_9876");

        // Swapping ciphertext to another provider_key must fail GCM authentication.
        assert!(cipher
            .decrypt_secret("geo", &enc1.ciphertext, &enc1.nonce)
            .is_err());
    }

    #[test]
    fn url_validation_blocks_ssrf_and_allows_https_or_loopback() {
        assert_eq!(
            validate_provider_url("https://api.freightview.com/").unwrap(),
            "https://api.freightview.com"
        );
        assert_eq!(
            validate_provider_url("http://127.0.0.1:9999").unwrap(),
            "http://127.0.0.1:9999"
        );
        assert!(validate_provider_url("http://169.254.169.254/latest/meta-data").is_err());
        assert!(validate_provider_url("https://169.254.169.254/latest").is_err());
        assert!(validate_provider_url("https://10.0.0.5/api").is_err());
        assert!(validate_provider_url("https://user:pass@api.freightview.com").is_err());
        assert!(validate_provider_url("http://api.freightview.com").is_err());
    }
}
