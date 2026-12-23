use payment_domain::error::PaymentDomainError;
use payment_domain::ids::PaymentId;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum PaymentCoreError {
    #[error(transparent)]
    Domain(#[from] PaymentDomainError),

    #[error("payment {payment_id} not found")]
    NotFound { payment_id: PaymentId },

    #[error("tax calculation error: {0}")]
    Tax(#[from] TaxError),
    
    #[error("idempotency key '{key}' reused with mismatched request fingerprint")]
    IdempotencyConflict { key: String },

    #[error("processor declined payment: {reason}")]
    ProcessorDeclined { reason: String },

    #[error("processor '{processor}' unavailable: {detail}")]
    ProcessorUnavailable {
        processor: &'static str,
        detail: String,
    },

    #[error("ledger backend failure: {detail}")]
    LedgerFailure { detail: String },

    #[error("tax calculation unavailable: {detail}")]
    TaxUnavailable { detail: String },
}
#[derive(Debug, Error)]
pub enum TaxError {
    #[error("invalid tax request: {detail}")]
    InvalidInput { detail: String },

    #[error("tax provider rejected request: {code} - {message}")]
    Rejected { code: String, message: String },

    #[error("tax provider unavailable: {detail}")]
    Unavailable { detail: String },
}