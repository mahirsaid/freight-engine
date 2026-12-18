use std::future::Future;

use payment_domain::ids::{OrderId, PaymentId};
use payment_domain::model::{
    AuthorizeCommand, PaymentRecord, ProcessorKind, TaxBreakdown, TaxQuoteInput,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::PaymentCoreError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessorAuthReceipt {
    pub processor: ProcessorKind,
    pub external_auth_ref: String,
    pub authorized_cents: i64,
}

pub trait PaymentProcessorPort: Send + Sync {
    fn processor_kind(&self) -> ProcessorKind;

    fn authorize_hold(
        &self,
        cmd: &AuthorizeCommand,
        idempotency_key: &str,
    ) -> impl Future<Output = Result<ProcessorAuthReceipt, PaymentCoreError>> + Send;

    fn capture(
        &self,
        external_auth_ref: &str,
        amount_cents: i64,
        idempotency_key: &str,
    ) -> impl Future<Output = Result<(), PaymentCoreError>> + Send;

    fn void(
        &self,
        external_auth_ref: &str,
        reason: &str,
        idempotency_key: &str,
    ) -> impl Future<Output = Result<(), PaymentCoreError>> + Send;
}

pub trait TaxAndFeePort: Send + Sync {
    fn calculate_tax_and_fees(
        &self,
        input: &TaxQuoteInput,
    ) -> impl Future<Output = Result<TaxBreakdown, PaymentCoreError>> + Send;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdempotencyRecord {
    pub idempotency_key: String,
    pub request_fingerprint: String,
    pub response_json: Value,
}

pub trait PaymentLedgerPort: Send + Sync {
    fn get_idempotency(
        &self,
        idempotency_key: &str,
    ) -> impl Future<Output = Result<Option<IdempotencyRecord>, PaymentCoreError>> + Send;

    fn load_payment(
        &self,
        payment_id: PaymentId,
    ) -> impl Future<Output = Result<PaymentRecord, PaymentCoreError>> + Send;

    fn insert_authorized_with_idempotency(
        &self,
        record: &PaymentRecord,
        idem: &IdempotencyRecord,
    ) -> impl Future<Output = Result<(), PaymentCoreError>> + Send;

    fn mark_captured_with_idempotency(
        &self,
        payment_id: PaymentId,
        order_id: OrderId,
        idem: &IdempotencyRecord,
    ) -> impl Future<Output = Result<(), PaymentCoreError>> + Send;

    fn mark_voided_with_idempotency(
        &self,
        payment_id: PaymentId,
        order_id: OrderId,
        reason: &str,
        idem: &IdempotencyRecord,
    ) -> impl Future<Output = Result<(), PaymentCoreError>> + Send;
}