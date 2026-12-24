use payment_core::error::PaymentCoreError;
use payment_core::ports::{IdempotencyRecord, PaymentLedgerPort};
use payment_domain::ids::{OrderId, PaymentId, QuoteId};
use payment_domain::model::{PaymentRecord, PaymentStatus, ProcessorKind};
use serde_json::Value;
use sqlx::types::Json;
use sqlx::{PgPool, Row};
use uuid::Uuid;
use crate::provider_crypto::{validate_provider_url, ProviderCipher, ProviderCryptoError};
use crate::stripe::ProviderEndpoint;
use payment_domain::secret::RedactedSecret;
use serde::{Deserialize, Serialize};

use thiserror::Error;
#[derive(Clone)]
pub struct PgPaymentLedger {
    pub pool: PgPool,
}

impl PaymentLedgerPort for PgPaymentLedger {
    async fn get_idempotency(
        &self,
        idempotency_key: &str,
    ) -> Result<Option<IdempotencyRecord>, PaymentCoreError> {
        let row = sqlx::query(
            "SELECT request_fingerprint, response_json
             FROM idempotency_records
             WHERE idempotency_key = $1",
        )
        .bind(idempotency_key)
        .fetch_optional(&self.pool)
        .await
        .map_err(|err| PaymentCoreError::LedgerFailure {
            detail: err.to_string(),
        })?;

        let Some(row) = row else {
            return Ok(None);
        };

        let request_fingerprint: String =
            row.try_get("request_fingerprint")
                .map_err(|err| PaymentCoreError::LedgerFailure {
                    detail: err.to_string(),
                })?;
        let response_json: Json<Value> =
            row.try_get("response_json")
                .map_err(|err| PaymentCoreError::LedgerFailure {
                    detail: err.to_string(),
                })?;

        Ok(Some(IdempotencyRecord {
            idempotency_key: String::from(idempotency_key),
            request_fingerprint,
            response_json: response_json.0,
        }))
    }

    async fn load_payment(&self, payment_id: PaymentId) -> Result<PaymentRecord, PaymentCoreError> {
        let row = sqlx::query(
            "SELECT order_id, quote_id, processor, external_auth_ref, amount_cents, status, created_at_unix_secs
             FROM payments
             WHERE payment_id = $1",
        )
        .bind(payment_id.0)
        .fetch_optional(&self.pool)
        .await
        .map_err(|err| PaymentCoreError::LedgerFailure {
            detail: err.to_string(),
        })?;

        let Some(row) = row else {
            return Err(PaymentCoreError::NotFound { payment_id });
        };

        let order_uuid: Uuid = row
            .try_get("order_id")
            .map_err(|err| PaymentCoreError::LedgerFailure {
                detail: err.to_string(),
            })?;
        let quote_uuid: Uuid = row
            .try_get("quote_id")
            .map_err(|err| PaymentCoreError::LedgerFailure {
                detail: err.to_string(),
            })?;
        let proc_str: String =
            row.try_get("processor")
                .map_err(|err| PaymentCoreError::LedgerFailure {
                    detail: err.to_string(),
                })?;
        let external_auth_ref: String =
            row.try_get("external_auth_ref")
                .map_err(|err| PaymentCoreError::LedgerFailure {
                    detail: err.to_string(),
                })?;
        let amount_cents: i64 =
            row.try_get("amount_cents")
                .map_err(|err| PaymentCoreError::LedgerFailure {
                    detail: err.to_string(),
                })?;
        let status_str: String =
            row.try_get("status")
                .map_err(|err| PaymentCoreError::LedgerFailure {
                    detail: err.to_string(),
                })?;
        let created_i64: i64 =
            row.try_get("created_at_unix_secs")
                .map_err(|err| PaymentCoreError::LedgerFailure {
                    detail: err.to_string(),
                })?;

        Ok(PaymentRecord {
            payment_id,
            order_id: OrderId::from(order_uuid),
            quote_id: QuoteId::from(quote_uuid),
            processor: parse_processor(&proc_str)?,
            external_auth_ref,
            amount_cents,
            status: parse_status(&status_str)?,
            created_at_unix_secs: u64::try_from(created_i64).unwrap_or(0),
        })
    }

    async fn insert_authorized_with_idempotency(
        &self,
        record: &PaymentRecord,
        idem: &IdempotencyRecord,
    ) -> Result<(), PaymentCoreError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|err| PaymentCoreError::LedgerFailure {
                detail: err.to_string(),
            })?;

        let created_i64 = i64::try_from(record.created_at_unix_secs).unwrap_or(i64::MAX);

        sqlx::query(
            "INSERT INTO payments
             (payment_id, order_id, quote_id, processor, external_auth_ref, amount_cents, status, created_at_unix_secs)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(record.payment_id.0)
        .bind(record.order_id.0)
        .bind(record.quote_id.0)
        .bind(processor_label(record.processor))
        .bind(&record.external_auth_ref)
        .bind(record.amount_cents)
        .bind(status_label(record.status))
        .bind(created_i64)
        .execute(&mut *tx)
        .await
        .map_err(|err| PaymentCoreError::LedgerFailure {
            detail: err.to_string(),
        })?;

        sqlx::query(
            "INSERT INTO idempotency_records (idempotency_key, request_fingerprint, response_json)
             VALUES ($1, $2, $3)",
        )
        .bind(&idem.idempotency_key)
        .bind(&idem.request_fingerprint)
        .bind(Json(&idem.response_json))
        .execute(&mut *tx)
        .await
        .map_err(|err| PaymentCoreError::LedgerFailure {
            detail: err.to_string(),
        })?;

        sqlx::query(
            "INSERT INTO payment_audit_log (payment_id, order_id, event_kind, detail)
             VALUES ($1, $2, 'PAYMENT_AUTHORIZED', $3)",
        )
        .bind(record.payment_id.0)
        .bind(record.order_id.0)
        .bind(processor_label(record.processor))
        .execute(&mut *tx)
        .await
        .map_err(|err| PaymentCoreError::LedgerFailure {
            detail: err.to_string(),
        })?;

        tx.commit().await.map_err(|err| PaymentCoreError::LedgerFailure {
            detail: err.to_string(),
        })
    }

    async fn mark_captured_with_idempotency(
        &self,
        payment_id: PaymentId,
        order_id: OrderId,
        idem: &IdempotencyRecord,
    ) -> Result<(), PaymentCoreError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|err| PaymentCoreError::LedgerFailure {
                detail: err.to_string(),
            })?;

        sqlx::query(
            "UPDATE payments
             SET status = 'Captured', updated_at = NOW()
             WHERE payment_id = $1 AND order_id = $2",
        )
        .bind(payment_id.0)
        .bind(order_id.0)
        .execute(&mut *tx)
        .await
        .map_err(|err| PaymentCoreError::LedgerFailure {
            detail: err.to_string(),
        })?;

        sqlx::query(
            "INSERT INTO idempotency_records (idempotency_key, request_fingerprint, response_json)
             VALUES ($1, $2, $3)",
        )
        .bind(&idem.idempotency_key)
        .bind(&idem.request_fingerprint)
        .bind(Json(&idem.response_json))
        .execute(&mut *tx)
        .await
        .map_err(|err| PaymentCoreError::LedgerFailure {
            detail: err.to_string(),
        })?;

        sqlx::query(
            "INSERT INTO payment_audit_log (payment_id, order_id, event_kind)
             VALUES ($1, $2, 'PAYMENT_CAPTURED')",
        )
        .bind(payment_id.0)
        .bind(order_id.0)
        .execute(&mut *tx)
        .await
        .map_err(|err| PaymentCoreError::LedgerFailure {
            detail: err.to_string(),
        })?;

        tx.commit().await.map_err(|err| PaymentCoreError::LedgerFailure {
            detail: err.to_string(),
        })
    }

    async fn mark_voided_with_idempotency(
        &self,
        payment_id: PaymentId,
        order_id: OrderId,
        reason: &str,
        idem: &IdempotencyRecord,
    ) -> Result<(), PaymentCoreError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|err| PaymentCoreError::LedgerFailure {
                detail: err.to_string(),
            })?;

        sqlx::query(
            "UPDATE payments
             SET status = 'Voided', void_reason = $3, updated_at = NOW()
             WHERE payment_id = $1 AND order_id = $2",
        )
        .bind(payment_id.0)
        .bind(order_id.0)
        .bind(reason)
        .execute(&mut *tx)
        .await
        .map_err(|err| PaymentCoreError::LedgerFailure {
            detail: err.to_string(),
        })?;

        sqlx::query(
            "INSERT INTO idempotency_records (idempotency_key, request_fingerprint, response_json)
             VALUES ($1, $2, $3)",
        )
        .bind(&idem.idempotency_key)
        .bind(&idem.request_fingerprint)
        .bind(Json(&idem.response_json))
        .execute(&mut *tx)
        .await
        .map_err(|err| PaymentCoreError::LedgerFailure {
            detail: err.to_string(),
        })?;

        sqlx::query(
            "INSERT INTO payment_audit_log (payment_id, order_id, event_kind, detail)
             VALUES ($1, $2, 'PAYMENT_VOIDED', $3)",
        )
        .bind(payment_id.0)
        .bind(order_id.0)
        .bind(reason)
        .execute(&mut *tx)
        .await
        .map_err(|err| PaymentCoreError::LedgerFailure {
            detail: err.to_string(),
        })?;

        tx.commit().await.map_err(|err| PaymentCoreError::LedgerFailure {
            detail: err.to_string(),
        })
    }
}

fn processor_label(kind: ProcessorKind) -> &'static str {
    match kind {
        ProcessorKind::StripeConnect => "StripeConnect",
        ProcessorKind::Adyen => "Adyen",
        ProcessorKind::AchWireEscrow => "AchWireEscrow",
    }
}

fn parse_processor(raw: &str) -> Result<ProcessorKind, PaymentCoreError> {
    match raw {
        "StripeConnect" => Ok(ProcessorKind::StripeConnect),
        "Adyen" => Ok(ProcessorKind::Adyen),
        "AchWireEscrow" => Ok(ProcessorKind::AchWireEscrow),
        other => Err(PaymentCoreError::LedgerFailure {
            detail: format!("unknown processor '{other}' in ledger"),
        }),
    }
}

fn status_label(status: PaymentStatus) -> &'static str {
    match status {
        PaymentStatus::Authorized => "Authorized",
        PaymentStatus::Captured => "Captured",
        PaymentStatus::Voided => "Voided",
        PaymentStatus::Declined => "Declined",
    }
}

fn parse_status(raw: &str) -> Result<PaymentStatus, PaymentCoreError> {
    match raw {
        "Authorized" => Ok(PaymentStatus::Authorized),
        "Captured" => Ok(PaymentStatus::Captured),
        "Voided" => Ok(PaymentStatus::Voided),
        "Declined" => Ok(PaymentStatus::Declined),
        other => Err(PaymentCoreError::LedgerFailure {
            detail: format!("unknown status '{other}' in ledger"),
        }),
    }
}
#[derive(Debug, Error)]
pub enum PaymentProviderStoreError {
    #[error("database error: {0}")]
    Db(#[from] sqlx::Error),
    #[error("crypto or URL validation error: {0}")]
    Crypto(#[from] ProviderCryptoError),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaymentProviderMetadata {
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
pub struct ResolvedPaymentProviderConfig {
    pub metadata: PaymentProviderMetadata,
    pub endpoint: ProviderEndpoint,
}

#[derive(Clone)]
pub struct PgPaymentProviderConfigStore {
    pub pool: PgPool,
}

impl PgPaymentProviderConfigStore {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub async fn list_metadata(
        &self,
    ) -> Result<Vec<PaymentProviderMetadata>, PaymentProviderStoreError> {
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
            FROM payment_provider_configs
            ORDER BY provider_key ASC
            "#,
        )
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter()
            .map(|r| {
                Ok(PaymentProviderMetadata {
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
    ) -> Result<Vec<(String, ProviderEndpoint)>, PaymentProviderStoreError> {
        let rows = sqlx::query(
            r#"
            SELECT provider_key, base_url, encrypted_secret, nonce
            FROM payment_provider_configs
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
    ) -> Result<ResolvedPaymentProviderConfig, PaymentProviderStoreError> {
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
            INSERT INTO payment_provider_configs (
                provider_key, display_name, base_url, encrypted_secret, nonce, secret_hint, updated_by, updated_at
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, NOW())
            ON CONFLICT (provider_key) DO UPDATE SET
                display_name     = EXCLUDED.display_name,
                base_url         = EXCLUDED.base_url,
                encrypted_secret = CASE
                    WHEN $8 THEN NULL
                    ELSE COALESCE(EXCLUDED.encrypted_secret, payment_provider_configs.encrypted_secret)
                END,
                nonce            = CASE
                    WHEN $8 THEN NULL
                    ELSE COALESCE(EXCLUDED.nonce, payment_provider_configs.nonce)
                END,
                secret_hint      = CASE
                    WHEN $8 THEN NULL
                    ELSE COALESCE(EXCLUDED.secret_hint, payment_provider_configs.secret_hint)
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

        let metadata = PaymentProviderMetadata {
            provider_key: row.try_get("provider_key")?,
            display_name: row.try_get("display_name")?,
            base_url: row.try_get("base_url")?,
            has_secret: ct.is_some(),
            secret_hint: row.try_get("secret_hint")?,
            updated_by: row.try_get("updated_by")?,
            updated_at_unix_secs: row.try_get("updated_at_unix_secs")?,
        };

        Ok(ResolvedPaymentProviderConfig {
            metadata,
            endpoint: ProviderEndpoint {
                base_url: clean_url,
                secret,
            },
        })
    }
}