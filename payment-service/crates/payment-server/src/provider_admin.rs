use std::collections::HashMap;
use std::sync::Arc;

use arc_swap::ArcSwap;
use payment_adapters::postgres::{
    PaymentProviderStoreError, PgPaymentProviderConfigStore, SecretUpdate,
};
use payment_adapters::provider_crypto::{ProviderCipher, ProviderCryptoError};
use payment_adapters::stripe::ProviderEndpoint;
use payment_api::provider_admin::{
    PaymentProviderAdminError, PaymentProviderAdminPort, PaymentProviderMetadataDto,
    SecretAction, UpdatePaymentProviderCommand,
};
use sqlx::PgPool;
use uuid::Uuid;

const KEY_STRIPE: &str = "stripe";
const KEY_TAX: &str = "tax";

#[derive(Clone)]
pub struct LivePaymentProviderAdmin {
    pool: PgPool,
    store: PgPaymentProviderConfigStore,
    cipher: Option<ProviderCipher>,
    stripe: Arc<ArcSwap<ProviderEndpoint>>,
    tax: Arc<ArcSwap<ProviderEndpoint>>,
}

impl LivePaymentProviderAdmin {
    pub fn new(
        pool: PgPool,
        cipher: Option<ProviderCipher>,
        stripe: Arc<ArcSwap<ProviderEndpoint>>,
        tax: Arc<ArcSwap<ProviderEndpoint>>,
    ) -> Self {
        Self {
            store: PgPaymentProviderConfigStore::new(pool.clone()),
            pool,
            cipher,
            stripe,
            tax,
        }
    }

    pub async fn apply_startup_overrides(&self) -> Result<usize, PaymentProviderStoreError> {
        let Some(ref cipher) = self.cipher else {
            let existing = self.store.list_metadata().await?;
            if !existing.is_empty() {
                tracing::warn!(
                    count = existing.len(),
                    "CONFIG_ENCRYPTION_KEY is not set; skipping saved DB payment provider overrides"
                );
            }
            return Ok(0);
        };

        let loaded = self.store.load_all_decrypted(cipher).await?;
        let mut applied = 0usize;

        for (key, endpoint) in loaded {
            match key.as_str() {
                KEY_STRIPE => {
                    self.stripe.store(Arc::new(endpoint));
                    applied += 1;
                }
                KEY_TAX => {
                    self.tax.store(Arc::new(endpoint));
                    applied += 1;
                }
                other => {
                    tracing::debug!(
                        provider_key = other,
                        "ignoring unknown DB payment provider config"
                    );
                }
            }
        }

        Ok(applied)
    }

    fn default_display_name(key: &str) -> Option<&'static str> {
        match key {
            KEY_STRIPE => Some("Stripe Connect Processor"),
            KEY_TAX => Some("Tax & Fee Provider (Avalara / SST)"),
            _ => None,
        }
    }

    fn live_snapshot_dto(&self, key: &str) -> Option<PaymentProviderMetadataDto> {
        let display_name = Self::default_display_name(key)?.to_string();
        let ep = match key {
            KEY_STRIPE => self.stripe.load(),
            KEY_TAX => self.tax.load(),
            _ => return None,
        };
        let has_secret = ep
            .secret
            .as_ref()
            .is_some_and(|s| !s.expose().trim().is_empty());

        Some(PaymentProviderMetadataDto {
            provider_key: key.to_string(),
            display_name,
            base_url: ep.base_url.clone(),
            has_secret,
            secret_hint: has_secret.then(|| String::from("••••(env)")),
            source: String::from("env_default"),
            updated_by: String::from("startup"),
            updated_at_unix_secs: 0,
        })
    }

    async fn write_audit_event(
        &self,
        provider_key: &str,
        display_name: &str,
        base_url: &str,
        secret_changed: bool,
        updated_by: &str,
    ) -> Result<(), sqlx::Error> {
        let detail = format!(
            "provider={provider_key} display_name={display_name} base_url={base_url} secret_changed={secret_changed} updated_by={updated_by}"
        );

        sqlx::query(
            r#"
            INSERT INTO payment_audit_log (payment_id, order_id, event_kind, detail)
            VALUES ($1, $2, 'ops.provider_config_updated', $3)
            "#,
        )
        .bind(Uuid::nil())
        .bind(Uuid::nil())
        .bind(detail)
        .execute(&self.pool)
        .await?;

        Ok(())
    }
}

impl PaymentProviderAdminPort for LivePaymentProviderAdmin {
    async fn list_providers(
        &self,
    ) -> Result<Vec<PaymentProviderMetadataDto>, PaymentProviderAdminError> {
        let db_rows = self
            .store
            .list_metadata()
            .await
            .map_err(|e| PaymentProviderAdminError::Storage(e.to_string()))?;

        let mut by_key: HashMap<String, PaymentProviderMetadataDto> = db_rows
            .into_iter()
            .map(|row| {
                let key = row.provider_key.clone();
                let dto = PaymentProviderMetadataDto {
                    provider_key: row.provider_key,
                    display_name: row.display_name,
                    base_url: row.base_url,
                    has_secret: row.has_secret,
                    secret_hint: row.secret_hint,
                    source: String::from("database"),
                    updated_by: row.updated_by,
                    updated_at_unix_secs: row.updated_at_unix_secs,
                };
                (key, dto)
            })
            .collect();

        let ordered_keys = [KEY_STRIPE, KEY_TAX];
        let mut out = Vec::with_capacity(ordered_keys.len());
        for key in ordered_keys {
            if let Some(db_dto) = by_key.remove(key) {
                out.push(db_dto);
            } else if let Some(default_dto) = self.live_snapshot_dto(key) {
                out.push(default_dto);
            }
        }
        Ok(out)
    }

    async fn update_provider(
        &self,
        provider_key: &str,
        cmd: UpdatePaymentProviderCommand,
    ) -> Result<PaymentProviderMetadataDto, PaymentProviderAdminError> {
        let default_name = Self::default_display_name(provider_key)
            .ok_or_else(|| PaymentProviderAdminError::UnknownProvider(provider_key.to_string()))?;
        let display_name = cmd
            .display_name
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| default_name.to_string());

        let secret_changed = !matches!(cmd.secret_action, SecretAction::KeepExisting);
        let secret_update = match cmd.secret_action {
            SecretAction::KeepExisting => SecretUpdate::KeepExisting,
            SecretAction::Replace(s) => SecretUpdate::Replace(s),
            SecretAction::Clear => SecretUpdate::Clear,
        };

        let resolved = self
            .store
            .upsert_provider(
                self.cipher.as_ref(),
                provider_key,
                &display_name,
                &cmd.base_url,
                secret_update,
                &cmd.updated_by,
            )
            .await
            .map_err(map_store_error)?;

        match provider_key {
            KEY_STRIPE => {
                self.stripe.store(Arc::new(resolved.endpoint));
            }
            KEY_TAX => {
                self.tax.store(Arc::new(resolved.endpoint));
            }
            _ => {
                return Err(PaymentProviderAdminError::UnknownProvider(
                    provider_key.to_string(),
                ));
            }
        }

        self.write_audit_event(
            provider_key,
            &resolved.metadata.display_name,
            &resolved.metadata.base_url,
            secret_changed,
            &resolved.metadata.updated_by,
        )
        .await
        .map_err(|e| PaymentProviderAdminError::Storage(e.to_string()))?;

        Ok(PaymentProviderMetadataDto {
            provider_key: resolved.metadata.provider_key,
            display_name: resolved.metadata.display_name,
            base_url: resolved.metadata.base_url,
            has_secret: resolved.metadata.has_secret,
            secret_hint: resolved.metadata.secret_hint,
            source: String::from("database"),
            updated_by: resolved.metadata.updated_by,
            updated_at_unix_secs: resolved.metadata.updated_at_unix_secs,
        })
    }
}

fn map_store_error(err: PaymentProviderStoreError) -> PaymentProviderAdminError {
    match err {
        PaymentProviderStoreError::Crypto(ProviderCryptoError::MissingMasterKey)
        | PaymentProviderStoreError::Crypto(ProviderCryptoError::InvalidMasterKey(_)) => {
            PaymentProviderAdminError::CryptoUnavailable(err.to_string())
        }
        PaymentProviderStoreError::Crypto(ProviderCryptoError::InvalidUrl(_)) => {
            PaymentProviderAdminError::InvalidInput(err.to_string())
        }
        PaymentProviderStoreError::Crypto(other) => {
            PaymentProviderAdminError::Storage(other.to_string())
        }
        PaymentProviderStoreError::Db(db) => PaymentProviderAdminError::Storage(db.to_string()),
    }
}