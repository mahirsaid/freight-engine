use std::future::Future;

use freight_domain::cargo::FreightRequirements;
use freight_domain::checkout::LockedQuote;
use freight_domain::ids::{OrderId, PaymentId, QuoteId};
use freight_domain::site::AccessorialFlags;
use serde::{Deserialize, Serialize};

use crate::error::{PaymentClientError, QuoteStoreError};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaymentAuthRequest {
    pub order_id: OrderId,
    pub quote_id: QuoteId,
    pub amount_cents: i64,
    pub payment_token: String,
    pub idempotency_key: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaymentAuthResult {
    pub payment_id: PaymentId,
    pub authorized_cents: i64,
}

pub trait PaymentClientPort: Send + Sync {
    fn authorize_hold(
        &self,
        request: &PaymentAuthRequest,
    ) -> impl Future<Output = Result<PaymentAuthResult, PaymentClientError>> + Send;

    fn capture(
        &self,
        payment_id: PaymentId,
        order_id: OrderId,
        idempotency_key: &str,
    ) -> impl Future<Output = Result<(), PaymentClientError>> + Send;

    fn void(
        &self,
        payment_id: PaymentId,
        order_id: OrderId,
        reason: &str,
        idempotency_key: &str,
    ) -> impl Future<Output = Result<(), PaymentClientError>> + Send;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockedQuoteSnapshot {
    pub quote: LockedQuote,
    pub origin_postal_code: String,
    pub origin_country_code: String,
    pub destination_postal_code: String,
    pub destination_country_code: String,
    pub requirements: FreightRequirements,
    pub accessorials: AccessorialFlags,
}

pub trait QuoteStorePort: Send + Sync {
    fn save_snapshot(
        &self,
        snapshot: &LockedQuoteSnapshot,
    ) -> impl Future<Output = Result<(), QuoteStoreError>> + Send;

    fn load_snapshot(
        &self,
        quote_id: QuoteId,
    ) -> impl Future<Output = Result<LockedQuoteSnapshot, QuoteStoreError>> + Send;
}
