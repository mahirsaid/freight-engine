use std::collections::HashMap;
use std::sync::Arc;

use arc_swap::ArcSwap;
use freight_api::provider_admin::{
    ProviderAdminError, ProviderAdminPort, ProviderMetadataDto, SecretAction,
    UpdateProviderCommand,
};
use sqlx::PgPool;

use crate::http::{GeoEndpoints, ProviderEndpoint};
use crate::postgres::{PgProviderConfigStore, ProviderStoreError, SecretUpdate};
use crate::provider_crypto::{ProviderCipher, ProviderCryptoError};

const KEY_FREIGHTVIEW: &str = "freightview";
const KEY_GEO_RDI: &str = "geo_rdi";
const KEY_GEO_ROUTING: &str = "geo_routing";
const KEY_PAYMENT_SERVICE: &str = "payment_service";

#[derive(Clone)]
pub struct LiveProviderAdmin {
    pool: PgPool,
    store: PgProviderConfigStore,
    cipher: Option<ProviderCipher>,
    freightview: Arc<ArcSwap<ProviderEndpoint>>,
    geo: Arc<ArcSwap<GeoEndpoints>>,
    payments: Arc<ArcSwap<ProviderEndpoint>>,
}

impl LiveProviderAdmin {
    pub fn new(
        pool: PgPool,
        cipher: Option<ProviderCipher>,
        freightview: Arc<ArcSwap<ProviderEndpoint>>,
        geo: Arc<ArcSwap<GeoEndpoints>>,
        payments: Arc<ArcSwap<ProviderEndpoint>>,
    ) -> Self {
        Self {
            store: PgProviderConfigStore::new(pool.clone()),
            pool,
            cipher,
            freightview,
            geo,
            payments,
        }
    }

    /// Loads persisted DB overrides into the live `ArcSwap` handles on startup.
    pub async fn apply_startup_overrides(&self) -> Result<usize, ProviderStoreError> {
        let Some(ref cipher) = self.cipher else {
            let existing = self.store.list_metadata().await?;
            if !existing.is_empty() {
                tracing::warn!(
                    count = existing.len(),
                    "CONFIG_ENCRYPTION_KEY is not set; skipping saved DB provider overrides"
                );
            }
            return Ok(0);
        };

        let loaded = self.store.load_all_decrypted(cipher).await?;
        let mut applied = 0usize;

        for (key, endpoint) in loaded {
            match key.as_str() {
                KEY_FREIGHTVIEW => {
                    self.freightview.store(Arc::new(endpoint));
                    applied += 1;
                }
                KEY_PAYMENT_SERVICE => {
                    self.payments.store(Arc::new(endpoint));
                    applied += 1;
                }
                KEY_GEO_RDI => {
                    let cur = self.geo.load();
                    self.geo.store(Arc::new(GeoEndpoints {
                        rdi_endpoint: endpoint.base_url,
                        truck_routing_endpoint: cur.truck_routing_endpoint.clone(),
                        api_key: endpoint.secret.or_else(|| cur.api_key.clone()),
                    }));
                    applied += 1;
                }
                KEY_GEO_ROUTING => {
                    let cur = self.geo.load();
                    self.geo.store(Arc::new(GeoEndpoints {
                        rdi_endpoint: cur.rdi_endpoint.clone(),
                        truck_routing_endpoint: endpoint.base_url,
                        api_key: endpoint.secret.or_else(|| cur.api_key.clone()),
                    }));
                    applied += 1;
                }
                other => {
                    tracing::debug!(provider_key = other, "ignoring unknown DB provider config");
                }
            }
        }

        Ok(applied)
    }

    fn default_display_name(key: &str) -> Option<&'static str> {
        match key {
            KEY_FREIGHTVIEW => Some("Freightview Rates & Dispatch"),
            KEY_GEO_RDI => Some("Geo RDI Endpoint & Key"),
            KEY_GEO_ROUTING => Some("Geo Truck Routing Endpoint"),
            KEY_PAYMENT_SERVICE => Some("Payment & Escrow Service"),
            _ => None,
        }
    }

    fn live_snapshot_dto(&self, key: &str) -> Option<ProviderMetadataDto> {
        let display_name = Self::default_display_name(key)?.to_string();
        let (base_url, has_secret) = match key {
            KEY_FREIGHTVIEW => {
                let ep = self.freightview.load();
                (ep.base_url.clone(), ep.secret.is_some())
            }
            KEY_GEO_RDI => {
                let ep = self.geo.load();
                (ep.rdi_endpoint.clone(), ep.api_key.is_some())
            }
            KEY_GEO_ROUTING => {
                let ep = self.geo.load();
                (ep.truck_routing_endpoint.clone(), ep.api_key.is_some())
            }
            KEY_PAYMENT_SERVICE => {
                let ep = self.payments.load();
                (ep.base_url.clone(), ep.secret.is_some())
            }
            _ => return None,
        };

        Some(ProviderMetadataDto {
            provider_key: key.to_string(),
            display_name,
            base_url,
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
        let payload = serde_json::json!({
            "provider_key": provider_key,
            "display_name": display_name,
            "base_url": base_url,
            "secret_changed": secret_changed,
            "updated_by": updated_by,
        });

        sqlx::query(
            r#"
            INSERT INTO shipment_audit_log (order_id, shipment_id, event_kind, bol_sha256_hex, payload_json)
            VALUES (NULL, NULL, 'ops.provider_config_updated', NULL, $1)
            "#,
        )
        .bind(payload)
        .execute(&self.pool)
        .await?;

        Ok(())
    }
}

impl ProviderAdminPort for LiveProviderAdmin {
    async fn list_providers(&self) -> Result<Vec<ProviderMetadataDto>, ProviderAdminError> {
        let db_rows = self
            .store
            .list_metadata()
            .await
            .map_err(|e| ProviderAdminError::Storage(e.to_string()))?;

        let mut by_key: HashMap<String, ProviderMetadataDto> = db_rows
            .into_iter()
            .map(|row| {
                let key = row.provider_key.clone();
                let dto = ProviderMetadataDto {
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

        let ordered_keys = [
            KEY_FREIGHTVIEW,
            KEY_GEO_RDI,
            KEY_GEO_ROUTING,
            KEY_PAYMENT_SERVICE,
        ];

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
        cmd: UpdateProviderCommand,
    ) -> Result<ProviderMetadataDto, ProviderAdminError> {
        let default_name = Self::default_display_name(provider_key)
            .ok_or_else(|| ProviderAdminError::UnknownProvider(provider_key.to_string()))?;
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
            KEY_FREIGHTVIEW => {
                self.freightview.store(Arc::new(resolved.endpoint.clone()));
            }
            KEY_PAYMENT_SERVICE => {
                self.payments.store(Arc::new(resolved.endpoint.clone()));
            }
            KEY_GEO_RDI => {
                let cur = self.geo.load();
                self.geo.store(Arc::new(GeoEndpoints {
                    rdi_endpoint: resolved.endpoint.base_url.clone(),
                    truck_routing_endpoint: cur.truck_routing_endpoint.clone(),
                    api_key: resolved.endpoint.secret.clone(),
                }));
            }
            KEY_GEO_ROUTING => {
                let cur = self.geo.load();
                self.geo.store(Arc::new(GeoEndpoints {
                    rdi_endpoint: cur.rdi_endpoint.clone(),
                    truck_routing_endpoint: resolved.endpoint.base_url.clone(),
                    api_key: resolved
                        .endpoint
                        .secret
                        .clone()
                        .or_else(|| cur.api_key.clone()),
                }));
            }
            _ => return Err(ProviderAdminError::UnknownProvider(provider_key.to_string())),
        }

        self.write_audit_event(
            provider_key,
            &resolved.metadata.display_name,
            &resolved.metadata.base_url,
            secret_changed,
            &resolved.metadata.updated_by,
        )
        .await
        .map_err(|e| ProviderAdminError::Storage(e.to_string()))?;

        Ok(ProviderMetadataDto {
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

fn map_store_error(err: ProviderStoreError) -> ProviderAdminError {
    match err {
        ProviderStoreError::Crypto(ProviderCryptoError::MissingMasterKey)
        | ProviderStoreError::Crypto(ProviderCryptoError::InvalidMasterKey(_)) => {
            ProviderAdminError::CryptoUnavailable(err.to_string())
        }
        ProviderStoreError::Crypto(ProviderCryptoError::InvalidUrl(_)) => {
            ProviderAdminError::InvalidInput(err.to_string())
        }
        ProviderStoreError::Crypto(other) => ProviderAdminError::Storage(other.to_string()),
        ProviderStoreError::Db(db) => ProviderAdminError::Storage(db.to_string()),
    }
}