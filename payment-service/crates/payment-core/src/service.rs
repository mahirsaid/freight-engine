use payment_domain::error::PaymentDomainError;
use payment_domain::ids::{OrderId, PaymentId};
use payment_domain::model::{AuthorizeCommand, PaymentRecord, PaymentStatus};
use serde::{Deserialize, Serialize};

use crate::error::PaymentCoreError;
use crate::ports::{IdempotencyRecord, PaymentLedgerPort, PaymentProcessorPort};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthorizeResponse {
    pub payment_id: PaymentId,
    pub authorized_cents: i64,
}

pub async fn authorize_payment<P, L>(
    processor: &P,
    ledger: &L,
    cmd: &AuthorizeCommand,
    idempotency_key: &str,
    now_unix_secs: u64,
) -> Result<AuthorizeResponse, PaymentCoreError>
where
    P: PaymentProcessorPort,
    L: PaymentLedgerPort,
{
    if cmd.amount_cents <= 0 {
        return Err(PaymentDomainError::InvalidAmount {
            amount_cents: cmd.amount_cents,
        }
        .into());
    }
    if cmd.payment_token.trim().is_empty() {
        return Err(PaymentDomainError::EmptyPaymentToken.into());
    }

    let fingerprint = format!("auth:{}:{}:{}", cmd.order_id, cmd.quote_id, cmd.amount_cents);
    if let Some(existing) = ledger.get_idempotency(idempotency_key).await? {
        if existing.request_fingerprint != fingerprint {
            return Err(PaymentCoreError::IdempotencyConflict {
                key: String::from(idempotency_key),
            });
        }
        let cached: AuthorizeResponse =
            serde_json::from_value(existing.response_json).map_err(|err| {
                PaymentCoreError::LedgerFailure {
                    detail: err.to_string(),
                }
            })?;
        return Ok(cached);
    }

    let receipt = processor.authorize_hold(cmd, idempotency_key).await?;
    let payment_id = PaymentId::new_v4();

    let record = PaymentRecord {
        payment_id,
        order_id: cmd.order_id,
        quote_id: cmd.quote_id,
        processor: receipt.processor,
        external_auth_ref: receipt.external_auth_ref,
        amount_cents: receipt.authorized_cents,
        status: PaymentStatus::Authorized,
        created_at_unix_secs: now_unix_secs,
    };

    let response = AuthorizeResponse {
        payment_id,
        authorized_cents: receipt.authorized_cents,
    };
    let response_json = serde_json::to_value(&response).map_err(|err| {
        PaymentCoreError::LedgerFailure {
            detail: err.to_string(),
        }
    })?;

    let idem = IdempotencyRecord {
        idempotency_key: String::from(idempotency_key),
        request_fingerprint: fingerprint,
        response_json,
    };

    ledger
        .insert_authorized_with_idempotency(&record, &idem)
        .await?;

    Ok(response)
}

pub async fn capture_payment<P, L>(
    processor: &P,
    ledger: &L,
    payment_id: PaymentId,
    order_id: OrderId,
    idempotency_key: &str,
) -> Result<(), PaymentCoreError>
where
    P: PaymentProcessorPort,
    L: PaymentLedgerPort,
{
    let fingerprint = format!("cap:{payment_id}:{order_id}");
    if let Some(existing) = ledger.get_idempotency(idempotency_key).await? {
        if existing.request_fingerprint != fingerprint {
            return Err(PaymentCoreError::IdempotencyConflict {
                key: String::from(idempotency_key),
            });
        }
        return Ok(());
    }

    let record = ledger.load_payment(payment_id).await?;
    match record.status {
        PaymentStatus::Authorized => {}
        PaymentStatus::Captured => return Ok(()),
        other => {
            return Err(PaymentDomainError::InvalidStateTransition {
                payment_id,
                current: other,
                target: PaymentStatus::Captured,
            }
            .into());
        }
    }

    processor
        .capture(&record.external_auth_ref, record.amount_cents, idempotency_key)
        .await?;

    let idem = IdempotencyRecord {
        idempotency_key: String::from(idempotency_key),
        request_fingerprint: fingerprint,
        response_json: serde_json::json!({ "status": "CAPTURED" }),
    };

    ledger
        .mark_captured_with_idempotency(payment_id, order_id, &idem)
        .await
}

pub async fn void_payment<P, L>(
    processor: &P,
    ledger: &L,
    payment_id: PaymentId,
    order_id: OrderId,
    reason: &str,
    idempotency_key: &str,
) -> Result<(), PaymentCoreError>
where
    P: PaymentProcessorPort,
    L: PaymentLedgerPort,
{
    let fingerprint = format!("void:{payment_id}:{order_id}");
    if let Some(existing) = ledger.get_idempotency(idempotency_key).await? {
        if existing.request_fingerprint != fingerprint {
            return Err(PaymentCoreError::IdempotencyConflict {
                key: String::from(idempotency_key),
            });
        }
        return Ok(());
    }

    let record = ledger.load_payment(payment_id).await?;
    match record.status {
        PaymentStatus::Authorized => {}
        PaymentStatus::Voided => return Ok(()),
        other => {
            return Err(PaymentDomainError::InvalidStateTransition {
                payment_id,
                current: other,
                target: PaymentStatus::Voided,
            }
            .into());
        }
    }

    processor
        .void(&record.external_auth_ref, reason, idempotency_key)
        .await?;

    let idem = IdempotencyRecord {
        idempotency_key: String::from(idempotency_key),
        request_fingerprint: fingerprint,
        response_json: serde_json::json!({ "status": "VOIDED" }),
    };

    ledger
        .mark_voided_with_idempotency(payment_id, order_id, reason, &idem)
        .await
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Mutex;

    use payment_domain::error::PaymentDomainError;
    use payment_domain::ids::{OrderId, PaymentId, QuoteId};
    use payment_domain::model::{AuthorizeCommand, PaymentRecord, PaymentStatus, ProcessorKind};

    use super::{authorize_payment, capture_payment, void_payment};
    use crate::error::PaymentCoreError;
    use crate::ports::{
        IdempotencyRecord, PaymentLedgerPort, PaymentProcessorPort, ProcessorAuthReceipt,
    };

    struct MockProcessor {
        auth_calls: Mutex<usize>,
        capture_calls: Mutex<usize>,
    }

    impl MockProcessor {
        fn new() -> Self {
            Self {
                auth_calls: Mutex::new(0),
                capture_calls: Mutex::new(0),
            }
        }
    }

    impl PaymentProcessorPort for MockProcessor {
        fn processor_kind(&self) -> ProcessorKind {
            ProcessorKind::StripeConnect
        }

        async fn authorize_hold(
            &self,
            cmd: &AuthorizeCommand,
            _idempotency_key: &str,
        ) -> Result<ProcessorAuthReceipt, PaymentCoreError> {
            if let Ok(mut c) = self.auth_calls.lock() {
                *c += 1;
            }
            Ok(ProcessorAuthReceipt {
                processor: ProcessorKind::StripeConnect,
                external_auth_ref: String::from("pi_mock_123"),
                authorized_cents: cmd.amount_cents,
            })
        }

        async fn capture(
            &self,
            _external_auth_ref: &str,
            _amount_cents: i64,
            _idempotency_key: &str,
        ) -> Result<(), PaymentCoreError> {
            if let Ok(mut c) = self.capture_calls.lock() {
                *c += 1;
            }
            Ok(())
        }

        async fn void(
            &self,
            _external_auth_ref: &str,
            _reason: &str,
            _idempotency_key: &str,
        ) -> Result<(), PaymentCoreError> {
            Ok(())
        }
    }

    struct MemoryLedger {
        payments: Mutex<HashMap<PaymentId, PaymentRecord>>,
        idem: Mutex<HashMap<String, IdempotencyRecord>>,
    }

    impl MemoryLedger {
        fn new() -> Self {
            Self {
                payments: Mutex::new(HashMap::new()),
                idem: Mutex::new(HashMap::new()),
            }
        }
    }

    impl PaymentLedgerPort for MemoryLedger {
        async fn get_idempotency(
            &self,
            idempotency_key: &str,
        ) -> Result<Option<IdempotencyRecord>, PaymentCoreError> {
            let guard = self.idem.lock().map_err(|_| PaymentCoreError::LedgerFailure {
                detail: String::from("lock"),
            })?;
            Ok(guard.get(idempotency_key).cloned())
        }

        async fn load_payment(
            &self,
            payment_id: PaymentId,
        ) -> Result<PaymentRecord, PaymentCoreError> {
            let guard = self.payments.lock().map_err(|_| PaymentCoreError::LedgerFailure {
                detail: String::from("lock"),
            })?;
            guard
                .get(&payment_id)
                .cloned()
                .ok_or(PaymentCoreError::NotFound { payment_id })
        }

        async fn insert_authorized_with_idempotency(
            &self,
            record: &PaymentRecord,
            idem: &IdempotencyRecord,
        ) -> Result<(), PaymentCoreError> {
            if let Ok(mut p) = self.payments.lock() {
                p.insert(record.payment_id, record.clone());
            }
            if let Ok(mut i) = self.idem.lock() {
                i.insert(idem.idempotency_key.clone(), idem.clone());
            }
            Ok(())
        }

        async fn mark_captured_with_idempotency(
            &self,
            payment_id: PaymentId,
            _order_id: OrderId,
            idem: &IdempotencyRecord,
        ) -> Result<(), PaymentCoreError> {
            if let Ok(mut p) = self.payments.lock() {
                if let Some(rec) = p.get_mut(&payment_id) {
                    rec.status = PaymentStatus::Captured;
                }
            }
            if let Ok(mut i) = self.idem.lock() {
                i.insert(idem.idempotency_key.clone(), idem.clone());
            }
            Ok(())
        }

        async fn mark_voided_with_idempotency(
            &self,
            payment_id: PaymentId,
            _order_id: OrderId,
            _reason: &str,
            idem: &IdempotencyRecord,
        ) -> Result<(), PaymentCoreError> {
            if let Ok(mut p) = self.payments.lock() {
                if let Some(rec) = p.get_mut(&payment_id) {
                    rec.status = PaymentStatus::Voided;
                }
            }
            if let Ok(mut i) = self.idem.lock() {
                i.insert(idem.idempotency_key.clone(), idem.clone());
            }
            Ok(())
        }
    }

    #[tokio::test]
    async fn idempotent_authorize_and_capture_prevents_double_charge() {
        let processor = MockProcessor::new();
        let ledger = MemoryLedger::new();
        let cmd = AuthorizeCommand {
            order_id: OrderId::new_v4(),
            quote_id: QuoteId::new_v4(),
            amount_cents: 340_000,
            payment_token: String::from("pm_card_visa"),
        };

        let first = match authorize_payment(&processor, &ledger, &cmd, "auth:ord-1", 1_000).await {
            Ok(r) => r,
            Err(err) => panic!("authorize failed: {err}"),
        };
        let replay = match authorize_payment(&processor, &ledger, &cmd, "auth:ord-1", 1_001).await
        {
            Ok(r) => r,
            Err(err) => panic!("idempotent replay failed: {err}"),
        };

        assert_eq!(first.payment_id, replay.payment_id);
        assert!(processor.auth_calls.lock().is_ok_and(|c| *c == 1));

        if let Err(err) =
            capture_payment(&processor, &ledger, first.payment_id, cmd.order_id, "cap:ord-1").await
        {
            panic!("capture failed: {err}");
        }
        assert!(processor.capture_calls.lock().is_ok_and(|c| *c == 1));

        // Cannot void after capture
        let bad_void = void_payment(
            &processor,
            &ledger,
            first.payment_id,
            cmd.order_id,
            "late cancel",
            "void:ord-1",
        )
        .await;
        assert!(matches!(
            bad_void,
            Err(PaymentCoreError::Domain(
                PaymentDomainError::InvalidStateTransition { .. }
            ))
        ));
    }
}