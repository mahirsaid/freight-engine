use serde::{Deserialize, Serialize};

use crate::ids::{OrderId, PaymentId, QuoteId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ProcessorKind {
    StripeConnect,
    Adyen,
    AchWireEscrow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PaymentStatus {
    Authorized,
    Captured,
    Voided,
    Declined,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaymentRecord {
    pub payment_id: PaymentId,
    pub order_id: OrderId,
    pub quote_id: QuoteId,
    pub processor: ProcessorKind,
    pub external_auth_ref: String,
    pub amount_cents: i64,
    pub status: PaymentStatus,
    pub created_at_unix_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthorizeCommand {
    pub order_id: OrderId,
    pub quote_id: QuoteId,
    pub amount_cents: i64,
    pub payment_token: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaxQuoteInput {
    pub destination_street: String,
    pub destination_city: String,
    pub destination_state: String,
    pub destination_postal_code: String,
    pub freight_amount_cents: i64,
    pub buyer_has_resale_exemption: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TaxBreakdown {
    pub state_and_local_tax_cents: i64,
    pub retail_delivery_fee_cents: i64,
}