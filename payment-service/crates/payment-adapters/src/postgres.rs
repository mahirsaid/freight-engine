use payment_core::error::PaymentCoreError;
use payment_core::ports::{IdempotencyRecord, PaymentLedgerPort};
use payment_domain::ids::{OrderId, PaymentId, QuoteId};
use payment_domain::model::{PaymentRecord, PaymentStatus, ProcessorKind};
use serde_json::Value;
use sqlx::types::Json;
use sqlx::{PgPool, Row};
use uuid::Uuid;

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