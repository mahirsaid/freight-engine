//use async_trait::async_trait;
use std::future::Future;
 use std::pin::Pin;
use freight_api::error::ApiError;
use freight_api::security::WebhookLedgerPort;
use freight_api::state::{FeatureToggles, OperationalSettings, OpsSettingsStore};
use freight_domain::ids::{OrderId, PartnerId, QuoteId, ShipmentId};
use freight_orchestrator::error::QuoteStoreError;
use freight_orchestrator::ports::{LockedQuoteSnapshot, QuoteStorePort};
use partner_index::error::PartnerError;
use partner_index::lookup::{
    PartnerCandidate, PartnerQueryPort, PartnerSearchQuery, UnloadCapability,
};
use crate::http::ProviderEndpoint;
use crate::provider_crypto::{validate_provider_url, ProviderCipher, ProviderCryptoError};
use freight_api::security::RedactedSecret;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use freight_domain::checkout::OrderCommand;
use freight_worker::error::WorkerError;
use freight_worker::jobs::{
    AuditSinkPort, ClaimedOutboxJob, GateAccessPort, OutboxJobPayload, OutboxStorePort,
};
use serde_json::Value;
use site_eval::cache::{CachedGeoEntry, GeoCacheStore};
use site_eval::error::SiteError;
use site_eval::port::{DestinationAddress, RawGeoSignals};
use sqlx::types::Json;
use sqlx::{PgPool, Row};

//use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone)]
pub struct PgGeoCacheStore {
    pub pool: PgPool,
}

impl GeoCacheStore for PgGeoCacheStore {
    async fn get_cached(
        &self,
        address: &DestinationAddress,
        trailer_ft: u8,
    ) -> Result<Option<CachedGeoEntry>, SiteError> {
        let key = build_geo_cache_key(address, trailer_ft);
        let row = sqlx::query(
            "SELECT signals_json, expires_at_unix_secs
             FROM geo_hazard_cache
             WHERE cache_key = $1",
        )
        .bind(&key)
        .fetch_optional(&self.pool)
        .await
        .map_err(|err| SiteError::CacheFailure {
            detail: err.to_string(),
        })?;

        let Some(row) = row else {
            return Ok(None);
        };

        let signals: Json<RawGeoSignals> =
            row.try_get("signals_json")
                .map_err(|err| SiteError::CacheFailure {
                    detail: err.to_string(),
                })?;
        let expires_i64: i64 =
            row.try_get("expires_at_unix_secs")
                .map_err(|err| SiteError::CacheFailure {
                    detail: err.to_string(),
                })?;
        let expires_at_unix_secs = u64::try_from(expires_i64).unwrap_or(0);

        Ok(Some(CachedGeoEntry {
            signals: signals.0,
            expires_at_unix_secs,
        }))
    }

    async fn put_cached(
        &self,
        address: &DestinationAddress,
        trailer_ft: u8,
        entry: &CachedGeoEntry,
    ) -> Result<(), SiteError> {
        let key = build_geo_cache_key(address, trailer_ft);
        let expires_i64 = i64::try_from(entry.expires_at_unix_secs).unwrap_or(i64::MAX);

        sqlx::query(
            "INSERT INTO geo_hazard_cache (cache_key, signals_json, expires_at_unix_secs)
             VALUES ($1, $2, $3)
             ON CONFLICT (cache_key) DO UPDATE
             SET signals_json = EXCLUDED.signals_json,
                 expires_at_unix_secs = EXCLUDED.expires_at_unix_secs,
                 updated_at = NOW()",
        )
        .bind(&key)
        .bind(Json(&entry.signals))
        .bind(expires_i64)
        .execute(&self.pool)
        .await
        .map_err(|err| SiteError::CacheFailure {
            detail: err.to_string(),
        })?;

        Ok(())
    }
}

#[derive(Clone)]
pub struct PgQuoteStore {
    pub pool: PgPool,
}

impl QuoteStorePort for PgQuoteStore {
    async fn save_snapshot(&self, snapshot: &LockedQuoteSnapshot) -> Result<(), QuoteStoreError> {
        let expires_i64 = i64::try_from(snapshot.quote.expires_at_unix_secs).unwrap_or(i64::MAX);

        sqlx::query(
            "INSERT INTO quote_snapshots (quote_id, snapshot_json, expires_at_unix_secs)
             VALUES ($1, $2, $3)",
        )
        .bind(snapshot.quote.quote_id.0)
        .bind(Json(snapshot))
        .bind(expires_i64)
        .execute(&self.pool)
        .await
        .map_err(|err| QuoteStoreError::Backend {
            detail: err.to_string(),
        })?;

        Ok(())
    }

    async fn load_snapshot(
        &self,
        quote_id: QuoteId,
    ) -> Result<LockedQuoteSnapshot, QuoteStoreError> {
        let row = sqlx::query("SELECT snapshot_json FROM quote_snapshots WHERE quote_id = $1")
            .bind(quote_id.0)
            .fetch_optional(&self.pool)
            .await
            .map_err(|err| QuoteStoreError::Backend {
                detail: err.to_string(),
            })?;

        let Some(row) = row else {
            return Err(QuoteStoreError::NotFound { quote_id });
        };

        let snapshot: Json<LockedQuoteSnapshot> =
            row.try_get("snapshot_json")
                .map_err(|err| QuoteStoreError::Backend {
                    detail: err.to_string(),
                })?;

        Ok(snapshot.0)
    }
}

#[derive(Clone)]
pub struct PgWebhookLedger {
    pub pool: PgPool,
}

impl WebhookLedgerPort for PgWebhookLedger {
    async fn claim_event(&self, event_id: &str) -> Result<bool, ApiError> {
        let res = sqlx::query(
            "INSERT INTO webhook_event_ledger (event_id)
             VALUES ($1)
             ON CONFLICT (event_id) DO NOTHING",
        )
        .bind(event_id)
        .execute(&self.pool)
        .await
        .map_err(|err| ApiError::LedgerFailure {
            detail: err.to_string(),
        })?;

        Ok(res.rows_affected() == 1)
    }
}

#[derive(Clone)]
pub struct PgPartnerIndex {
    pub pool: PgPool,
}

impl PartnerQueryPort for PgPartnerIndex {
    async fn find_partners(
        &self,
        query: &PartnerSearchQuery,
    ) -> Result<Vec<PartnerCandidate>, PartnerError> {
        let radius_meters = f64::from(query.max_radius_miles) * 1_609.34;
        let min_weight = i32::try_from(query.min_weight_capacity_lbs).unwrap_or(i32::MAX);

        let rows = sqlx::query(
            "SELECT
                p.partner_id,
                p.business_name,
                p.capabilities,
                p.max_weight_lbs,
                p.estimated_base_fee_cents,
                p.verified_insurance,
                COALESCE(
                    ROUND(ST_Distance(p.location, c.centroid) / 1609.34)::INTEGER,
                    0
                ) AS distance_miles
             FROM unloading_partners p
             LEFT JOIN postal_centroids c
               ON c.country_code = $1 AND c.postal_code = $2
             WHERE p.country_code = $1
               AND p.verified_insurance = TRUE
               AND p.max_weight_lbs >= $3
               AND (
                   (c.centroid IS NOT NULL AND ST_DWithin(p.location, c.centroid, $4))
                   OR (c.centroid IS NULL AND p.postal_code = $2)
               )
             ORDER BY distance_miles ASC, p.estimated_base_fee_cents ASC
             LIMIT 25",
        )
        .bind(query.country_code.trim())
        .bind(query.postal_code.trim())
        .bind(min_weight)
        .bind(radius_meters)
        .fetch_all(&self.pool)
        .await
        .map_err(|err| PartnerError::LookupFailed {
            detail: err.to_string(),
        })?;

        let mut candidates = Vec::with_capacity(rows.len());
        for row in rows {
            let partner_uuid: Uuid =
                row.try_get("partner_id")
                    .map_err(|err| PartnerError::LookupFailed {
                        detail: err.to_string(),
                    })?;
            let business_name: String =
                row.try_get("business_name")
                    .map_err(|err| PartnerError::LookupFailed {
                        detail: err.to_string(),
                    })?;
            let capabilities: Json<Vec<UnloadCapability>> =
                row.try_get("capabilities")
                    .map_err(|err| PartnerError::LookupFailed {
                        detail: err.to_string(),
                    })?;
            let max_weight_i32: i32 =
                row.try_get("max_weight_lbs")
                    .map_err(|err| PartnerError::LookupFailed {
                        detail: err.to_string(),
                    })?;
            let estimated_base_fee_cents: i64 =
                row.try_get("estimated_base_fee_cents").map_err(|err| {
                    PartnerError::LookupFailed {
                        detail: err.to_string(),
                    }
                })?;
            let verified_insurance: bool =
                row.try_get("verified_insurance")
                    .map_err(|err| PartnerError::LookupFailed {
                        detail: err.to_string(),
                    })?;
            let distance_i32: i32 =
                row.try_get("distance_miles")
                    .map_err(|err| PartnerError::LookupFailed {
                        detail: err.to_string(),
                    })?;

            candidates.push(PartnerCandidate {
                partner_id: PartnerId::from(partner_uuid),
                business_name,
                distance_miles: u16::try_from(distance_i32).unwrap_or(u16::MAX),
                capabilities: capabilities.0,
                max_weight_lbs: u32::try_from(max_weight_i32).unwrap_or(0),
                estimated_base_fee_cents,
                verified_insurance,
            });
        }

        Ok(candidates)
    }
}

#[derive(Clone)]
pub struct PgAuditLog {
    pub pool: PgPool,
}

impl PgAuditLog {
    pub async fn append_entry(
        &self,
        order_id: Option<OrderId>,
        shipment_id: Option<ShipmentId>,
        event_kind: &str,
        bol_sha256_hex: Option<&str>,
        payload: &Value,
    ) -> Result<(), sqlx::Error> {
        sqlx::query(
            "INSERT INTO shipment_audit_log
             (order_id, shipment_id, event_kind, bol_sha256_hex, payload_json)
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(order_id.map(|id| id.0))
        .bind(shipment_id.map(|id| id.0))
        .bind(event_kind)
        .bind(bol_sha256_hex)
        .bind(Json(payload))
        .execute(&self.pool)
        .await?;

        Ok(())
    }
}

fn build_geo_cache_key(address: &DestinationAddress, trailer_ft: u8) -> String {
    format!(
        "{}:{}:{}:{}",
        address.country_code.trim().to_ascii_lowercase(),
        address.postal_code.trim().to_ascii_lowercase(),
        address.street.trim().to_ascii_lowercase(),
        trailer_ft
    )
}
impl AuditSinkPort for PgAuditLog {
    async fn record_command_audit(&self, command: &OrderCommand) -> Result<(), WorkerError> {
        let payload = serde_json::to_value(command).map_err(|err| WorkerError::AuditFailure {
            detail: err.to_string(),
        })?;

        let (shipment_id, event_kind) = match command {
            OrderCommand::RecordTrackingMilestone { shipment_id, .. } => {
                (Some(*shipment_id), "TRACKING_MILESTONE")
            }
            OrderCommand::MarkDeliveryCompletedAndScrubGateCodes { shipment_id, .. } => {
                (Some(*shipment_id), "DELIVERY_COMPLETED_GATE_SCRUB")
            }
        };

        self.append_entry(None, shipment_id, event_kind, None, &payload)
            .await
            .map_err(|err| WorkerError::AuditFailure {
                detail: err.to_string(),
            })
    }
}

#[derive(Clone)]
pub struct PgOutboxStore {
    pub pool: PgPool,
}

impl OutboxStorePort for PgOutboxStore {
    async fn enqueue(
        &self,
        payload: &OutboxJobPayload,
        run_at_unix_secs: u64,
    ) -> Result<Uuid, WorkerError> {
        let job_id = Uuid::new_v4();
        let run_at_i64 = i64::try_from(run_at_unix_secs).unwrap_or(i64::MAX);

        sqlx::query(
            "INSERT INTO outbox_jobs (job_id, job_kind, payload_json, next_attempt_at_unix_secs)
             VALUES ($1, $2, $3, $4)",
        )
        .bind(job_id)
        .bind(payload.kind_name())
        .bind(Json(payload))
        .bind(run_at_i64)
        .execute(&self.pool)
        .await
        .map_err(|err| WorkerError::StoreFailure {
            detail: err.to_string(),
        })?;

        Ok(job_id)
    }

    async fn claim_due_batch(
        &self,
        now_unix_secs: u64,
        limit: u16,
    ) -> Result<Vec<ClaimedOutboxJob>, WorkerError> {
        let now_i64 = i64::try_from(now_unix_secs).unwrap_or(i64::MAX);
        let limit_i64 = i64::from(limit);

        let rows = sqlx::query(
            "WITH due AS (
                SELECT job_id
                FROM outbox_jobs
                WHERE (status = 'PENDING' AND next_attempt_at_unix_secs <= $1)
                   OR (status = 'PROCESSING' AND updated_at < NOW() - INTERVAL '5 minutes')
                ORDER BY next_attempt_at_unix_secs ASC
                LIMIT $2
                FOR UPDATE SKIP LOCKED
             )
             UPDATE outbox_jobs j
             SET status = 'PROCESSING', updated_at = NOW()
             FROM due
             WHERE j.job_id = due.job_id
             RETURNING j.job_id, j.payload_json, j.attempts, j.max_attempts",
        )
        .bind(now_i64)
        .bind(limit_i64)
        .fetch_all(&self.pool)
        .await
        .map_err(|err| WorkerError::StoreFailure {
            detail: err.to_string(),
        })?;

        let mut jobs = Vec::with_capacity(rows.len());
        for row in rows {
            let job_id: Uuid = row
                .try_get("job_id")
                .map_err(|err| WorkerError::StoreFailure {
                    detail: err.to_string(),
                })?;
            let payload: Json<OutboxJobPayload> =
                row.try_get("payload_json")
                    .map_err(|err| WorkerError::StoreFailure {
                        detail: err.to_string(),
                    })?;
            let attempts_i32: i32 =
                row.try_get("attempts")
                    .map_err(|err| WorkerError::StoreFailure {
                        detail: err.to_string(),
                    })?;
            let max_attempts_i32: i32 =
                row.try_get("max_attempts")
                    .map_err(|err| WorkerError::StoreFailure {
                        detail: err.to_string(),
                    })?;

            jobs.push(ClaimedOutboxJob {
                job_id,
                payload: payload.0,
                attempts: u32::try_from(attempts_i32).unwrap_or(0),
                max_attempts: u32::try_from(max_attempts_i32).unwrap_or(8),
            });
        }

        Ok(jobs)
    }

    async fn mark_completed(&self, job_id: Uuid) -> Result<(), WorkerError> {
        sqlx::query(
            "UPDATE outbox_jobs
             SET status = 'COMPLETED', updated_at = NOW()
             WHERE job_id = $1",
        )
        .bind(job_id)
        .execute(&self.pool)
        .await
        .map_err(|err| WorkerError::StoreFailure {
            detail: err.to_string(),
        })?;

        Ok(())
    }

    async fn reschedule_or_dead_letter(
        &self,
        job_id: Uuid,
        next_attempt_unix_secs: u64,
        dead_letter: bool,
        error_msg: &str,
    ) -> Result<(), WorkerError> {
        let next_i64 = i64::try_from(next_attempt_unix_secs).unwrap_or(i64::MAX);

        sqlx::query(
            "UPDATE outbox_jobs
             SET status = CASE WHEN $4 THEN 'DEAD_LETTER' ELSE 'PENDING' END,
                 attempts = attempts + 1,
                 next_attempt_at_unix_secs = $2,
                 last_error = $3,
                 updated_at = NOW()
             WHERE job_id = $1",
        )
        .bind(job_id)
        .bind(next_i64)
        .bind(error_msg)
        .bind(dead_letter)
        .execute(&self.pool)
        .await
        .map_err(|err| WorkerError::StoreFailure {
            detail: err.to_string(),
        })?;

        Ok(())
    }
}

#[derive(Clone)]
pub struct PgGateAccessStore {
    pub pool: PgPool,
}

impl GateAccessPort for PgGateAccessStore {
    async fn scrub_gate_codes(
        &self,
        shipment_id: ShipmentId,
        _completed_at_unix_secs: u64,
    ) -> Result<(), WorkerError> {
        sqlx::query(
            "UPDATE shipment_gate_access
             SET site_or_gate_contact = '[REDACTED]',
                 gate_window = '[REDACTED]',
                 scrubbed_at = NOW()
             WHERE shipment_id = $1 AND scrubbed_at IS NULL",
        )
        .bind(shipment_id.0)
        .execute(&self.pool)
        .await
        .map_err(|err| WorkerError::GateScrubFailure {
            detail: err.to_string(),
        })?;

        Ok(())
    }
}

#[derive(Clone)]
pub struct PgOpsSettingsStore {
    pool: PgPool,
}

impl PgOpsSettingsStore {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

impl OpsSettingsStore for PgOpsSettingsStore {
    fn get<'a>(
        &'a self,
    ) -> Pin<Box<dyn Future<Output = Result<OperationalSettings, String>> + Send + 'a>> {
        Box::pin(async move {
            let row = sqlx::query(
                r#"
                SELECT
                    quote_ttl_minutes,
                    strictest_item_inheritance,
                    ltl_to_flatbed_cutoff_lbs,
                    enable_parade_db_search,
                    enable_puck_builder,
                    enable_flagsmith_sync
                FROM public.ops_settings
                WHERE id = 1
                "#,
            )
            .fetch_one(&self.pool)
            .await
            .map_err(|e| e.to_string())?;

            Ok(OperationalSettings {
                quote_ttl_minutes: row
                    .try_get("quote_ttl_minutes")
                    .map_err(|e| e.to_string())?,
                strictest_item_inheritance: row
                    .try_get("strictest_item_inheritance")
                    .map_err(|e| e.to_string())?,
                ltl_to_flatbed_cutoff_lbs: row
                    .try_get("ltl_to_flatbed_cutoff_lbs")
                    .map_err(|e| e.to_string())?,
                feature_toggles: FeatureToggles {
                    enable_parade_db_search: row
                        .try_get("enable_parade_db_search")
                        .map_err(|e| e.to_string())?,
                    enable_puck_builder: row
                        .try_get("enable_puck_builder")
                        .map_err(|e| e.to_string())?,
                    enable_flagsmith_sync: row
                        .try_get("enable_flagsmith_sync")
                        .map_err(|e| e.to_string())?,
                },
            })
        })
    }

    fn update<'a>(
        &'a self,
        settings: &'a OperationalSettings,
    ) -> Pin<Box<dyn Future<Output = Result<OperationalSettings, String>> + Send + 'a>> {
        Box::pin(async move {
            sqlx::query(
                r#"
                INSERT INTO public.ops_settings (
                    id, quote_ttl_minutes, strictest_item_inheritance,
                    ltl_to_flatbed_cutoff_lbs, enable_parade_db_search,
                    enable_puck_builder, enable_flagsmith_sync, updated_at
                )
                VALUES (1, $1, $2, $3, $4, $5, $6, NOW())
                ON CONFLICT (id) DO UPDATE SET
                    quote_ttl_minutes = EXCLUDED.quote_ttl_minutes,
                    strictest_item_inheritance = EXCLUDED.strictest_item_inheritance,
                    ltl_to_flatbed_cutoff_lbs = EXCLUDED.ltl_to_flatbed_cutoff_lbs,
                    enable_parade_db_search = EXCLUDED.enable_parade_db_search,
                    enable_puck_builder = EXCLUDED.enable_puck_builder,
                    enable_flagsmith_sync = EXCLUDED.enable_flagsmith_sync,
                    updated_at = NOW()
                "#,
            )
            .bind(settings.quote_ttl_minutes)
            .bind(settings.strictest_item_inheritance)
            .bind(settings.ltl_to_flatbed_cutoff_lbs)
            .bind(settings.feature_toggles.enable_parade_db_search)
            .bind(settings.feature_toggles.enable_puck_builder)
            .bind(settings.feature_toggles.enable_flagsmith_sync)
            .execute(&self.pool)
            .await
            .map_err(|e| e.to_string())?;

            self.get().await
        })
    }
}
#[derive(Debug, Error)]
pub enum ProviderStoreError {
    #[error("database error: {0}")]
    Db(#[from] sqlx::Error),
    #[error("crypto or URL validation error: {0}")]
    Crypto(#[from] ProviderCryptoError),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderMetadata {
    pub provider_key: String,
    pub display_name: String,
    pub base_url: String,
    pub has_secret: bool,
    pub secret_hint: Option<String>,
    pub updated_by: String,
    pub updated_at_unix_secs: i64,
}

#[derive(Debug, Clone)]
pub enum SecretUpdate {
    KeepExisting,
    Replace(String),
    Clear,
}

#[derive(Clone)]
pub struct ResolvedProviderConfig {
    pub metadata: ProviderMetadata,
    pub endpoint: ProviderEndpoint,
}

#[derive(Clone)]
pub struct PgProviderConfigStore {
    pub pool: PgPool,
}

impl PgProviderConfigStore {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub async fn list_metadata(&self) -> Result<Vec<ProviderMetadata>, ProviderStoreError> {
        let rows = sqlx::query(
            r#"
            SELECT
                provider_key,
                display_name,
                base_url,
                (encrypted_secret IS NOT NULL) AS has_secret,
                secret_hint,
                updated_by,
                EXTRACT(EPOCH FROM updated_at)::BIGINT AS updated_at_unix_secs
            FROM api_provider_configs
            ORDER BY provider_key ASC
            "#,
        )
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter()
            .map(|r| {
                Ok(ProviderMetadata {
                    provider_key: r.try_get("provider_key")?,
                    display_name: r.try_get("display_name")?,
                    base_url: r.try_get("base_url")?,
                    has_secret: r.try_get("has_secret")?,
                    secret_hint: r.try_get("secret_hint")?,
                    updated_by: r.try_get("updated_by")?,
                    updated_at_unix_secs: r.try_get("updated_at_unix_secs")?,
                })
            })
            .collect()
    }

    pub async fn load_all_decrypted(
        &self,
        cipher: &ProviderCipher,
    ) -> Result<Vec<(String, ProviderEndpoint)>, ProviderStoreError> {
        let rows = sqlx::query(
            r#"
            SELECT provider_key, base_url, encrypted_secret, nonce
            FROM api_provider_configs
            ORDER BY provider_key ASC
            "#,
        )
        .fetch_all(&self.pool)
        .await?;

        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            let key: String = r.try_get("provider_key")?;
            let base_url: String = r.try_get("base_url")?;
            let ct: Option<Vec<u8>> = r.try_get("encrypted_secret")?;
            let nonce: Option<Vec<u8>> = r.try_get("nonce")?;
            let secret = match (ct, nonce) {
                (Some(c), Some(n)) => Some(RedactedSecret::new(
                    cipher.decrypt_secret(&key, &c, &n)?,
                )),
                _ => None,
            };
            out.push((key, ProviderEndpoint { base_url, secret }));
        }
        Ok(out)
    }

    pub async fn upsert_provider(
        &self,
        cipher: Option<&ProviderCipher>,
        provider_key: &str,
        display_name: &str,
        raw_base_url: &str,
        secret_update: SecretUpdate,
        updated_by: &str,
    ) -> Result<ResolvedProviderConfig, ProviderStoreError> {
        let clean_url = validate_provider_url(raw_base_url)?;

        let (new_ct, new_nonce, new_hint, clear_secret) = match secret_update {
            SecretUpdate::KeepExisting => (None, None, None, false),
            SecretUpdate::Clear => (None, None, None, true),
            SecretUpdate::Replace(plain) => {
                let cipher = cipher.ok_or(ProviderCryptoError::MissingMasterKey)?;
                let enc = cipher.encrypt_secret(provider_key, &plain)?;
                (
                    Some(enc.ciphertext),
                    Some(enc.nonce),
                    Some(enc.hint),
                    false,
                )
            }
        };

        let row = sqlx::query(
            r#"
            INSERT INTO api_provider_configs (
                provider_key, display_name, base_url, encrypted_secret, nonce, secret_hint, updated_by, updated_at
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, NOW())
            ON CONFLICT (provider_key) DO UPDATE SET
                display_name     = EXCLUDED.display_name,
                base_url         = EXCLUDED.base_url,
                encrypted_secret = CASE
                    WHEN $8 THEN NULL
                    ELSE COALESCE(EXCLUDED.encrypted_secret, api_provider_configs.encrypted_secret)
                END,
                nonce            = CASE
                    WHEN $8 THEN NULL
                    ELSE COALESCE(EXCLUDED.nonce, api_provider_configs.nonce)
                END,
                secret_hint      = CASE
                    WHEN $8 THEN NULL
                    ELSE COALESCE(EXCLUDED.secret_hint, api_provider_configs.secret_hint)
                END,
                updated_by       = EXCLUDED.updated_by,
                updated_at       = NOW()
            RETURNING
                provider_key,
                display_name,
                base_url,
                encrypted_secret,
                nonce,
                secret_hint,
                updated_by,
                EXTRACT(EPOCH FROM updated_at)::BIGINT AS updated_at_unix_secs
            "#,
        )
        .bind(provider_key)
        .bind(display_name)
        .bind(&clean_url)
        .bind(new_ct.as_deref())
        .bind(new_nonce.as_deref())
        .bind(new_hint.as_deref())
        .bind(updated_by)
        .bind(clear_secret)
        .fetch_one(&self.pool)
        .await?;

        let ct: Option<Vec<u8>> = row.try_get("encrypted_secret")?;
        let nonce: Option<Vec<u8>> = row.try_get("nonce")?;
        let secret = match (ct.as_deref(), nonce.as_deref()) {
            (Some(c), Some(n)) => {
                let cipher = cipher.ok_or(ProviderCryptoError::MissingMasterKey)?;
                Some(RedactedSecret::new(
                    cipher.decrypt_secret(provider_key, c, n)?,
                ))
            }
            _ => None,
        };

        let metadata = ProviderMetadata {
            provider_key: row.try_get("provider_key")?,
            display_name: row.try_get("display_name")?,
            base_url: row.try_get("base_url")?,
            has_secret: ct.is_some(),
            secret_hint: row.try_get("secret_hint")?,
            updated_by: row.try_get("updated_by")?,
            updated_at_unix_secs: row.try_get("updated_at_unix_secs")?,
        };

        Ok(ResolvedProviderConfig {
            metadata,
            endpoint: ProviderEndpoint {
                base_url: clean_url,
                secret,
            },
        })
    }
}