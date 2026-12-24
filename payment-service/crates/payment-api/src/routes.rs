use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::extract::{Path, Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::{from_fn_with_state, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use payment_core::service::{authorize_payment, capture_payment, void_payment, AuthorizeResponse};
use payment_domain::ids::{OrderId, PaymentId, QuoteId};
use payment_domain::model::AuthorizeCommand;
use serde::{Deserialize, Serialize};
use tokio::sync::Semaphore;
use uuid::Uuid;
use crate::provider_admin::{
    constant_time_secret_eq, mint_unlock_token, verify_dev_password, verify_unlock_token,
    PaymentProviderAdminError, PaymentProviderAdminPort, PaymentProviderMetadataDto,
    SecretAction, UnlockError, UpdatePaymentProviderCommand,
};
use crate::error::PaymentApiError;
use crate::security::{extract_idempotency_key, verify_service_bearer};
use crate::state::{PaymentAppState, PaymentPorts};

#[derive(Debug, Deserialize)]
pub struct AuthorizeHttpRequest {
    pub order_id: OrderId,
    pub quote_id: QuoteId,
    pub amount_cents: i64,
    pub payment_token: String,
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CaptureHttpRequest {
    pub order_id: OrderId,
}

#[derive(Debug, Deserialize)]
pub struct VoidHttpRequest {
    pub order_id: OrderId,
    pub reason: String,
}

#[derive(Debug, Clone)]
struct TrafficLimitConfig {
    semaphore: Arc<Semaphore>,
    timeout: Duration,
}

pub fn build_router<P: PaymentPorts>(state: Arc<PaymentAppState<P>>) -> Router {
    let limit_cfg = Arc::new(TrafficLimitConfig {
        semaphore: Arc::new(Semaphore::new(state.max_in_flight_requests.max(1))),
        timeout: Duration::from_secs(state.request_timeout_secs.max(1)),
    });

    Router::new()
    .route("/ops/providers/unlock", post(unlock_dev_providers::<P>))
     .route("/ops/providers", get(list_dev_providers::<P>))
     .route("/ops/providers/{key}", put(update_dev_provider::<P>))
        .route("/health", get(health_check))
        .route("/v1/payments/authorize", post(handle_authorize::<P>))
        .route(
            "/v1/payments/{payment_id}/capture",
            post(handle_capture::<P>),
        )
        .route("/v1/payments/{payment_id}/void", post(handle_void::<P>))
        .layer(from_fn_with_state(limit_cfg, protect_traffic))
        .with_state(state)
}

async fn health_check() -> StatusCode {
    StatusCode::OK
}

async fn protect_traffic(
    State(cfg): State<Arc<TrafficLimitConfig>>,
    request: Request,
    next: Next,
) -> Response {
    let Ok(permit) = Arc::clone(&cfg.semaphore).try_acquire_owned() else {
        tracing::warn!("payment service load shedding triggered");
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            [(header::RETRY_AFTER, "2")],
            "payment service busy; retry shortly",
        )
            .into_response();
    };

    let res = match tokio::time::timeout(cfg.timeout, next.run(request)).await {
        Ok(response) => response,
        Err(_) => {
            tracing::warn!("payment request exceeded configured timeout");
            (StatusCode::GATEWAY_TIMEOUT, "payment request timed out").into_response()
        }
    };

    drop(permit);
    res
}

async fn handle_authorize<P: PaymentPorts>(
    State(state): State<Arc<PaymentAppState<P>>>,
    headers: HeaderMap,
    Json(body): Json<AuthorizeHttpRequest>,
) -> Result<Json<AuthorizeResponse>, PaymentApiError> {
    verify_service_bearer(&headers, &state.service_token)?;
    let idem_key = extract_idempotency_key(&headers, body.idempotency_key.as_deref())?;
    let now = current_unix_secs();

    let cmd = AuthorizeCommand {
        order_id: body.order_id,
        quote_id: body.quote_id,
        amount_cents: body.amount_cents,
        payment_token: body.payment_token,
    };

    let res = authorize_payment(&state.processor, &state.ledger, &cmd, idem_key, now).await?;
    Ok(Json(res))
}

async fn handle_capture<P: PaymentPorts>(
    State(state): State<Arc<PaymentAppState<P>>>,
    Path(payment_id): Path<Uuid>,
    headers: HeaderMap,
    Json(body): Json<CaptureHttpRequest>,
) -> Result<StatusCode, PaymentApiError> {
    verify_service_bearer(&headers, &state.service_token)?;
    let idem_key = extract_idempotency_key(&headers, None)?;

    capture_payment(
        &state.processor,
        &state.ledger,
        PaymentId::from(payment_id),
        body.order_id,
        idem_key,
    )
    .await?;

    Ok(StatusCode::OK)
}

async fn handle_void<P: PaymentPorts>(
    State(state): State<Arc<PaymentAppState<P>>>,
    Path(payment_id): Path<Uuid>,
    headers: HeaderMap,
    Json(body): Json<VoidHttpRequest>,
) -> Result<StatusCode, PaymentApiError> {
    verify_service_bearer(&headers, &state.service_token)?;
    let idem_key = extract_idempotency_key(&headers, None)?;

    void_payment(
        &state.processor,
        &state.ledger,
        PaymentId::from(payment_id),
        body.order_id,
        &body.reason,
        idem_key,
    )
    .await?;

    Ok(StatusCode::OK)
}

fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}
#[derive(Deserialize)]
struct UnlockProvidersRequest {
    password: String,
}

#[derive(Serialize)]
struct UnlockProvidersResponse {
    unlock_token: String,
    expires_at_unix_secs: u64,
}

#[derive(Serialize)]
struct ListPaymentProvidersResponse {
    providers: Vec<PaymentProviderMetadataDto>,
}

#[derive(Deserialize)]
struct UpdatePaymentProviderRequest {
    display_name: Option<String>,
    base_url: String,
    api_key: Option<String>,
    #[serde(default)]
    clear_secret: bool,
    updated_by: Option<String>,
}

fn verify_admin_bearer<P: PaymentPorts>(
    state: &PaymentAppState<P>,
    headers: &HeaderMap,
) -> Result<(), (StatusCode, Json<serde_json::Value>)> {
    let raw = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .ok_or_else(|| {
            (
                StatusCode::UNAUTHORIZED,
                Json(serde_json::json!({ "error": "missing bearer token" })),
            )
        })?;

    if constant_time_secret_eq(&state.admin_token, raw) {
        Ok(())
    } else {
        Err((
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "error": "invalid admin bearer token" })),
        ))
    }
}

async fn unlock_dev_providers<P: PaymentPorts>(
    State(state): State<Arc<PaymentAppState<P>>>,
    headers: HeaderMap,
    Json(body): Json<UnlockProvidersRequest>,
) -> Result<Json<UnlockProvidersResponse>, (StatusCode, Json<serde_json::Value>)> {
    verify_admin_bearer(&state, &headers)?;

    verify_dev_password(state.dev_settings_password_hash.as_ref(), &body.password).map_err(
        |err| match err {
            UnlockError::PasswordNotConfigured => (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(serde_json::json!({ "error": err.to_string() })),
            ),
            UnlockError::Unauthorized => (
                StatusCode::UNAUTHORIZED,
                Json(serde_json::json!({ "error": "invalid dev settings password" })),
            ),
        },
    )?;

    let (unlock_token, expires_at_unix_secs) =
        mint_unlock_token(&state.unlock_signing_secret).map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "failed to issue unlock token" })),
            )
        })?;

    Ok(Json(UnlockProvidersResponse {
        unlock_token,
        expires_at_unix_secs,
    }))
}

async fn list_dev_providers<P: PaymentPorts>(
    State(state): State<Arc<PaymentAppState<P>>>,
    headers: HeaderMap,
) -> Result<Json<ListPaymentProvidersResponse>, (StatusCode, Json<serde_json::Value>)> {
    verify_admin_bearer(&state, &headers)?;

    let providers = state
        .provider_admin
        .list_providers()
        .await
        .map_err(map_provider_admin_error)?;

    Ok(Json(ListPaymentProvidersResponse { providers }))
}

async fn update_dev_provider<P: PaymentPorts>(
    State(state): State<Arc<PaymentAppState<P>>>,
    headers: HeaderMap,
    Path(key): Path<String>,
    Json(body): Json<UpdatePaymentProviderRequest>,
) -> Result<Json<PaymentProviderMetadataDto>, (StatusCode, Json<serde_json::Value>)> {
    verify_admin_bearer(&state, &headers)?;

    let unlock_tok = headers
        .get("X-Dev-Unlock-Token")
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| {
            (
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({ "error": "missing X-Dev-Unlock-Token" })),
            )
        })?;

    verify_unlock_token(&state.unlock_signing_secret, unlock_tok).map_err(|_| {
        (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "error": "invalid or expired unlock token" })),
        )
    })?;

    let secret_action = if body.clear_secret {
        SecretAction::Clear
    } else if let Some(secret) = body.api_key.filter(|s| !s.trim().is_empty()) {
        SecretAction::Replace(secret)
    } else {
        SecretAction::KeepExisting
    };

    let updated = state
        .provider_admin
        .update_provider(
            &key,
            UpdatePaymentProviderCommand {
                display_name: body.display_name,
                base_url: body.base_url,
                secret_action,
                updated_by: body.updated_by.unwrap_or_else(|| String::from("admin")),
            },
        )
        .await
        .map_err(map_provider_admin_error)?;

    Ok(Json(updated))
}

fn map_provider_admin_error(
    err: PaymentProviderAdminError,
) -> (StatusCode, Json<serde_json::Value>) {
    let status = match &err {
        PaymentProviderAdminError::UnknownProvider(_) => StatusCode::NOT_FOUND,
        PaymentProviderAdminError::InvalidInput(_) => StatusCode::BAD_REQUEST,
        PaymentProviderAdminError::CryptoUnavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
        PaymentProviderAdminError::Storage(_) => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (status, Json(serde_json::json!({ "error": err.to_string() })))
}