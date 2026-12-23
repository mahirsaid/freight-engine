use std::future::Future;
use async_trait::async_trait;
use payment_domain::ids::{OrderId, PaymentId};
use payment_domain::model::{
    AuthorizeCommand, PaymentRecord, ProcessorKind
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::PaymentCoreError;
use crate::error::TaxError;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TaxJurisdiction {
    pub country_code: String,
    pub region_code: String,
    pub postal_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ExemptionHook {
    pub resale_cert_ref: Option<String>,
    pub entity_use_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TaxQuoteRequest {
    pub idempotency_key: String,
    pub subtotal_cents: i64,
    pub currency: String,
    pub jurisdiction: TaxJurisdiction,
    pub exemption: Option<ExemptionHook>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TaxLineBreakdown {
    pub label: String,
    pub amount_cents: i64,
    pub jurisdiction_code: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TaxQuoteResult {
    pub tax_total_cents: i64,
    pub fee_total_cents: i64,
    pub exemption_applied: bool,
    pub provider_ref: String,
    pub breakdown: Vec<TaxLineBreakdown>,
}

#[async_trait]
pub trait TaxAndFeePort: Send + Sync {
    async fn calculate_tax_and_fees(
        &self,
        req: &TaxQuoteRequest,
    ) -> Result<TaxQuoteResult, TaxError>;
}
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