use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use carrier_gateway::error::CarrierError;
use freight_orchestrator::error::{OrchestratorError, PaymentClientError, QuoteStoreError};
use freight_physics::error::PhysicsError;
use serde::Serialize;
use site_eval::error::SiteError;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ApiError {
    #[error(transparent)]
    Orchestrator(#[from] OrchestratorError),

    #[error(transparent)]
    Carrier(#[from] CarrierError),
    #[error("ops settings store error: {detail}")]
    SettingsStoreFailure { detail: String },
    #[error("webhook verification failed: {reason}")]
    UnauthorizedWebhook { reason: &'static str },

    #[error("duplicate webhook event '{event_id}' already processed")]
    DuplicateWebhook { event_id: String },

    #[error("invalid JSON payload: {detail}")]
    BadPayload { detail: String },

    #[error("security ledger backend error: {detail}")]
    LedgerFailure { detail: String },
}

#[derive(Debug, Serialize)]
struct ErrorBody {
    code: &'static str,
    message: String,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code, message) = match &self {
            Self::Orchestrator(orch) => match orch {
                OrchestratorError::Physics(err) => {
                    let c = match err {
                        PhysicsError::EmptyCart => "EMPTY_CART",
                        PhysicsError::IncompatiblePackaging { .. } => "INCOMPATIBLE_PACKAGING",
                        PhysicsError::SingleFragileLineExceedsLimit { .. } => {
                            "FRAGILE_LINE_EXCEEDS_TRUCK_LIMIT"
                        }
                        PhysicsError::WeightOverflow { .. } => "WEIGHT_OVERFLOW",
                        PhysicsError::Domain(_) => "INVALID_CART_LINE",
                    };
                    (StatusCode::UNPROCESSABLE_ENTITY, c, err.to_string())
                }
                OrchestratorError::Site(err) => match err {
                    SiteError::InvalidAddress { .. } => (
                        StatusCode::UNPROCESSABLE_ENTITY,
                        "INVALID_ADDRESS",
                        err.to_string(),
                    ),
                    SiteError::UpstreamUnavailable { .. } | SiteError::CacheFailure { .. } => (
                        StatusCode::SERVICE_UNAVAILABLE,
                        "SITE_EVAL_UNAVAILABLE",
                        String::from("destination verification service temporarily unavailable"),
                    ),
                },
                OrchestratorError::Carrier(err) => map_carrier_error(err),
                OrchestratorError::Payment(err) => match err {
                    PaymentClientError::Declined { .. } => (
                        StatusCode::PAYMENT_REQUIRED,
                        "PAYMENT_DECLINED",
                        err.to_string(),
                    ),
                    PaymentClientError::Unavailable { .. } => (
                        StatusCode::SERVICE_UNAVAILABLE,
                        "PAYMENT_SERVICE_UNAVAILABLE",
                        String::from("payment service temporarily unavailable"),
                    ),
                },
                OrchestratorError::QuoteStore(err) => match err {
                    QuoteStoreError::NotFound { .. } => {
                        (StatusCode::NOT_FOUND, "QUOTE_NOT_FOUND", err.to_string())
                    }
                    QuoteStoreError::Backend { .. } => (
                        StatusCode::SERVICE_UNAVAILABLE,
                        "QUOTE_STORE_UNAVAILABLE",
                        String::from("quote store temporarily unavailable"),
                    ),
                },
            },
            Self::SettingsStoreFailure { .. } => (
                StatusCode::SERVICE_UNAVAILABLE,
                "SETTINGS_STORE_UNAVAILABLE",
                String::from("operational settings store temporarily unavailable"),
            ),
            Self::Carrier(err) => map_carrier_error(err),
            Self::UnauthorizedWebhook { reason } => (
                StatusCode::UNAUTHORIZED,
                "WEBHOOK_UNAUTHORIZED",
                String::from(*reason),
            ),
            Self::DuplicateWebhook { event_id } => (
                StatusCode::ACCEPTED,
                "WEBHOOK_ALREADY_PROCESSED",
                format!("event {event_id} already acknowledged"),
            ),
            Self::BadPayload { detail } => (
                StatusCode::BAD_REQUEST,
                "INVALID_JSON_PAYLOAD",
                detail.clone(),
            ),
            Self::LedgerFailure { .. } => (
                StatusCode::SERVICE_UNAVAILABLE,
                "LEDGER_UNAVAILABLE",
                String::from("webhook ledger temporarily unavailable"),
            ),
        };

        (status, Json(ErrorBody { code, message })).into_response()
    }
}

fn map_carrier_error(err: &CarrierError) -> (StatusCode, &'static str, String) {
    match err {
        CarrierError::QuoteExpired { .. } => {
            (StatusCode::CONFLICT, "QUOTE_EXPIRED", err.to_string())
        }
        CarrierError::NoEligibleQuotes => (
            StatusCode::UNPROCESSABLE_ENTITY,
            "NO_ELIGIBLE_CARRIER",
            err.to_string(),
        ),
        CarrierError::DispatchRejected { .. } => (
            StatusCode::UNPROCESSABLE_ENTITY,
            "CARRIER_DISPATCH_REJECTED",
            err.to_string(),
        ),
        CarrierError::UnknownTrackingStatus { .. } => (
            StatusCode::BAD_REQUEST,
            "UNKNOWN_TRACKING_STATUS",
            err.to_string(),
        ),
        CarrierError::UpstreamUnavailable { .. } => (
            StatusCode::SERVICE_UNAVAILABLE,
            "CARRIER_UPSTREAM_UNAVAILABLE",
            String::from("carrier API temporarily unavailable"),
        ),
    }
}
