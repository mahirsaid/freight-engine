use freight_api::error::ApiError;
use freight_api::security::WebhookLedgerPort;
use freight_domain::ids::{OrderId, PartnerId, QuoteId, ShipmentId};
use freight_orchestrator::error::QuoteStoreError;
use freight_orchestrator::ports::{LockedQuoteSnapshot, QuoteStorePort};
use partner_index::error::PartnerError;
use partner_index::lookup::{
    PartnerCandidate, PartnerQueryPort, PartnerSearchQuery, UnloadCapability,
};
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

    async fn load_snapshot(&self, quote_id: QuoteId) -> Result<LockedQuoteSnapshot, QuoteStoreError> {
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
                row.try_get("estimated_base_fee_cents")
                    .map_err(|err| PartnerError::LookupFailed {
                        detail: err.to_string(),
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
            let job_id: Uuid =
                row.try_get("job_id")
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