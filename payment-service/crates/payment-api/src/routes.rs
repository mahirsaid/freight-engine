use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::extract::{Path, Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::{from_fn_with_state, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use payment_core::service::{authorize_payment, capture_payment, void_payment, AuthorizeResponse};
use payment_domain::ids::{OrderId, PaymentId, QuoteId};
use payment_domain::model::AuthorizeCommand;
use serde::Deserialize;
use tokio::sync::Semaphore;
use uuid::Uuid;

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