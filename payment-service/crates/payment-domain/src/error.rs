use thiserror::Error;

use crate::ids::PaymentId;
use crate::model::PaymentStatus;

#[derive(Debug, Error)]
pub enum PaymentDomainError {
    #[error("payment amount must be positive, got {amount_cents} cents")]
    InvalidAmount { amount_cents: i64 },

    #[error("payment token cannot be empty")]
    EmptyPaymentToken,

    #[error("payment {payment_id} cannot transition from {current:?} to {target:?}")]
    InvalidStateTransition {
        payment_id: PaymentId,
        current: PaymentStatus,
        target: PaymentStatus,
    },
}