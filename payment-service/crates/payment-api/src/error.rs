use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use payment_core::error::PaymentCoreError;
use payment_domain::error::PaymentDomainError;
use serde::Serialize;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum PaymentApiError {
    #[error(transparent)]
    Core(#[from] PaymentCoreError),

    #[error("unauthorized service caller: {reason}")]
    Unauthorized { reason: &'static str },

    #[error("missing required Idempotency-Key header")]
    MissingIdempotencyKey,
}

#[derive(Debug, Serialize)]
struct ErrorBody {
    code: &'static str,
    message: String,
}

impl IntoResponse for PaymentApiError {
    fn into_response(self) -> Response {
        let (status, code, message) = match &self {
            Self::Unauthorized { reason } => {
                (StatusCode::UNAUTHORIZED, "UNAUTHORIZED", String::from(*reason))
            }
            Self::MissingIdempotencyKey => (
                StatusCode::BAD_REQUEST,
                "MISSING_IDEMPOTENCY_KEY",
                self.to_string(),
            ),
            Self::Core(err) => match err {
                
                PaymentCoreError::Domain(domain_err) => {
                    let c = match domain_err {
                        PaymentDomainError::InvalidAmount { .. } => "INVALID_AMOUNT",
                        PaymentDomainError::EmptyPaymentToken => "EMPTY_PAYMENT_TOKEN",
                        PaymentDomainError::InvalidStateTransition { .. } => {
                            "INVALID_STATE_TRANSITION"
                        }
                    };
                    (StatusCode::UNPROCESSABLE_ENTITY, c, domain_err.to_string())
                }
                
                PaymentCoreError::NotFound { .. } => {
                    (StatusCode::NOT_FOUND, "PAYMENT_NOT_FOUND", err.to_string())
                }
                PaymentCoreError::IdempotencyConflict { .. } => {
                    (StatusCode::CONFLICT, "IDEMPOTENCY_CONFLICT", err.to_string())
                }
                PaymentCoreError::ProcessorDeclined { .. } => (
                    StatusCode::PAYMENT_REQUIRED,
                    "PROCESSOR_DECLINED",
                    err.to_string(),
                ),
                PaymentCoreError::ProcessorUnavailable { .. }
                | PaymentCoreError::LedgerFailure { .. }
                | PaymentCoreError::TaxUnavailable { .. } => (
                    StatusCode::SERVICE_UNAVAILABLE,
                    "PAYMENT_SERVICE_UNAVAILABLE",
                    String::from("payment backend temporarily unavailable"),
                ),
                PaymentCoreError::ProcessorUnavailable { .. }
                | PaymentCoreError::LedgerFailure { .. }
                | PaymentCoreError::TaxUnavailable { .. } => (
                    StatusCode::SERVICE_UNAVAILABLE,
                    "PAYMENT_SERVICE_UNAVAILABLE",
                    String::from("payment backend temporarily unavailable"),
                ),
                PaymentCoreError::Tax(tax_err) => match tax_err {
                    payment_core::error::TaxError::InvalidInput { detail } => {
                        (StatusCode::BAD_REQUEST, "TAX_INVALID_INPUT", detail.clone())
                    }
                    payment_core::error::TaxError::Rejected { code, message } => (
                        StatusCode::UNPROCESSABLE_ENTITY,
                        "TAX_REJECTED",
                        format!("{code}: {message}"),
                    ),
                    payment_core::error::TaxError::Unavailable { detail } => (
                        StatusCode::SERVICE_UNAVAILABLE,
                        "TAX_UNAVAILABLE",
                        detail.clone(),
                    ),
                },
            },
        };

        (status, Json(ErrorBody { code, message })).into_response()
    }
}