
use crate::state::OperationalSettings;
use axum::body::Bytes;
use axum::extract::{Request,Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::{from_fn_with_state, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get,put,post};
use axum::{Json, Router};
use carrier_gateway::tracking::{normalize_tracking_webhook, RawTrackingWebhook};
use freight_domain::site::SiteVerdict;
use freight_orchestrator::pipeline::{
    execute_checkout, generate_locked_quotes,qualify_destination, CheckoutOutcome,
    CheckoutRequest, QuoteFlowRequest, QuoteOutcome,
};
use freight_worker::jobs::{OutboxJobPayload, OutboxStorePort};
use serde::{Deserialize, Serialize};
use site_eval::port::DestinationAddress;
use site_eval::qualifier::QualificationRequest;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::Semaphore;
use crate::provider_admin::{
    mint_unlock_token, verify_dev_password, verify_unlock_token, ProviderAdminError,
    ProviderAdminPort, ProviderMetadataDto, SecretAction, UnlockError, UpdateProviderCommand,
};
use crate::error::ApiError;
use crate::security::{verify_webhook_signature, WebhookLedgerPort};
use crate::state::{AppState, FreightPorts};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QualifyHttpRequest {
    pub address: DestinationAddress,
    pub qualification: QualificationRequest,
}
#[derive(Debug, Clone, Serialize)]
pub struct WebhookAck {
    pub accepted_commands: usize,
}
#[derive(Debug, Clone)]

struct TrafficLimitConfig {
    semaphore: Arc<Semaphore>,
    timeout: Duration,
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
struct ListProvidersResponse {
    providers: Vec<ProviderMetadataDto>,
}

#[derive(Deserialize)]
struct UpdateProviderRequest {
    display_name: Option<String>,
    base_url: String,
    api_key: Option<String>,
    #[serde(default)]
    clear_secret: bool,
    updated_by: Option<String>,
}

fn verify_admin_bearer<P: FreightPorts>(
    state: &AppState<P>,
    headers: &HeaderMap,
) -> Result<(), (StatusCode, Json<serde_json::Value>)> {
    let raw = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .ok_or_else(|| {
            (
                StatusCode::UNAUTHORIZED,
                Json(serde_json::json!({ "error": "missing bearer token" })),
            )
        })?;

    if crate::provider_admin::constant_time_secret_eq(&state.admin_token, raw) {
        Ok(())
    } else {
        Err((
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "error": "invalid bearer token" })),
        ))
    }
}

async fn unlock_dev_providers<P: FreightPorts>(
    State(state): State<Arc<AppState<P>>>,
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

async fn list_dev_providers<P: FreightPorts>(
    State(state): State<Arc<AppState<P>>>,
    headers: HeaderMap,
) -> Result<Json<ListProvidersResponse>, (StatusCode, Json<serde_json::Value>)> {
    verify_admin_bearer(&state, &headers)?;

    let providers = state
        .provider_admin
        .list_providers()
        .await
        .map_err(map_provider_admin_error)?;

    Ok(Json(ListProvidersResponse { providers }))
}

async fn update_dev_provider<P: FreightPorts>(
    State(state): State<Arc<AppState<P>>>,
    headers: HeaderMap,
    Path(key): Path<String>,
    Json(body): Json<UpdateProviderRequest>,
) -> Result<Json<ProviderMetadataDto>, (StatusCode, Json<serde_json::Value>)> {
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
            UpdateProviderCommand {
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

fn map_provider_admin_error(err: ProviderAdminError) -> (StatusCode, Json<serde_json::Value>) {
    let status = match &err {
        ProviderAdminError::UnknownProvider(_) => StatusCode::NOT_FOUND,
        ProviderAdminError::InvalidInput(_) => StatusCode::BAD_REQUEST,
        ProviderAdminError::CryptoUnavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
        ProviderAdminError::Storage(_) => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (status, Json(serde_json::json!({ "error": err.to_string() })))
}
pub fn build_router<P: FreightPorts>(state: Arc<AppState<P>>) -> Router {
    let limit_cfg = Arc::new(TrafficLimitConfig {
        semaphore: Arc::new(Semaphore::new(state.max_in_flight_requests.max(1))),
        timeout: Duration::from_secs(state.request_timeout_secs.max(1)),
    });

    Router::new()
        .route("/health", get(health_check))
        .route("/site/qualify", post(handle_qualify::<P>))
        .route("/quotes", post(handle_quotes::<P>))
        .route("/shipments/checkout", post(handle_checkout::<P>))
        .route("/webhooks/tracking", post(handle_tracking_webhook::<P>))
        .route("/ops/providers/unlock", post(unlock_dev_providers::<P>))
        .route("/ops/providers", get(list_dev_providers::<P>))
        .route("/ops/providers/{key}", put(update_dev_provider::<P>))
        .route(
            "/ops/settings",
            get(get_ops_settings::<P>).put(update_ops_settings::<P>),
        )
        .layer(from_fn_with_state(limit_cfg, protect_traffic))
        .with_state(state)
}
async fn health_check() -> StatusCode {
    StatusCode::OK
}
async fn get_ops_settings<P: FreightPorts>(
    State(state): State<Arc<AppState<P>>>,
) -> Result<Json<OperationalSettings>, ApiError> {
    let settings = state
        .ops_settings_store
        .get()
        .await
        .map_err(|detail| ApiError::SettingsStoreFailure { detail })?;
    Ok(Json(settings))
}
async fn update_ops_settings<P: FreightPorts>(
    State(state): State<Arc<AppState<P>>>,
    Json(payload): Json<OperationalSettings>,
) -> Result<Json<OperationalSettings>, ApiError> {
    if !(5..=120).contains(&payload.quote_ttl_minutes) {
        return Err(ApiError::BadPayload {
            detail: String::from("quoteTtlMinutes must be between 5 and 120"),
        });
    }
    if !(500..=15000).contains(&payload.ltl_to_flatbed_cutoff_lbs) {
        return Err(ApiError::BadPayload {
            detail: String::from("ltlToFlatbedCutoffLbs must be between 500 and 15000"),
        });
    }

    let saved = state
        .ops_settings_store
        .update(&payload)
        .await
        .map_err(|detail| ApiError::SettingsStoreFailure { detail })?;
    Ok(Json(saved))
}

async fn protect_traffic(
    State(cfg): State<Arc<TrafficLimitConfig>>,
    request: Request,
    next: Next,
) -> Response {
    let Ok(permit) = Arc::clone(&cfg.semaphore).try_acquire_owned() else {
        tracing::warn!("load shedding triggered: max in-flight requests reached");
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            [(header::RETRY_AFTER, "2")],
            "service busy; retry shortly",
        )
            .into_response();
    };

    let res = match tokio::time::timeout(cfg.timeout, next.run(request)).await {
        Ok(response) => response,
        Err(_) => {
            tracing::warn!("request exceeded configured timeout");
            (StatusCode::GATEWAY_TIMEOUT, "request timed out").into_response()
        }
    };

    drop(permit);
    res
}

async fn handle_qualify<P: FreightPorts>(
    State(state): State<Arc<AppState<P>>>,
    Json(body): Json<QualifyHttpRequest>,
) -> Result<Json<SiteVerdict>, ApiError> {
    let verdict = qualify_destination(&state.geo, &body.address, &body.qualification).await?;
    Ok(Json(verdict))
}

async fn handle_quotes<P: FreightPorts>(
    State(state): State<Arc<AppState<P>>>,
    Json(body): Json<QuoteFlowRequest>,
) -> Result<Json<QuoteOutcome>, ApiError> {
    let now = current_unix_secs();
    let outcome = generate_locked_quotes(
        &state.geo,
        &state.quotes,
        &state.partners,
        &state.quote_store,
        &body,
        &state.rules,
        now,
    )
    .await?;
    Ok(Json(outcome))
}

async fn handle_checkout<P: FreightPorts>(
    State(state): State<Arc<AppState<P>>>,
    Json(body): Json<CheckoutRequest>,
) -> Result<Json<CheckoutOutcome>, ApiError> {
    let now = current_unix_secs();
    let outcome = execute_checkout(
        &state.quote_store,
        &state.payments,
        &state.dispatch,
        &body,
        now,
    )
    .await?;
    if let CheckoutOutcome::DispatchedCapturePending { ref shipment, .. } = outcome {
        let job = OutboxJobPayload::RetryPaymentCapture {
            payment_id: shipment.payment_id,
            order_id: shipment.order_id,
            idempotency_key: format!("cap:{}", body.idempotency_key),
        };
        if let Err(err) = state.outbox.enqueue(&job, now).await {
            tracing::error!(
                order_id = %shipment.order_id,
                payment_id = %shipment.payment_id,
                error = %err,
                "failed to enqueue capture retry job"
            );
        }
    }

    Ok(Json(outcome))
}
async fn handle_tracking_webhook<P: FreightPorts>(
    State(state): State<Arc<AppState<P>>>,
    headers: HeaderMap,
    raw_body: Bytes,
) -> Result<(StatusCode, Json<WebhookAck>), ApiError> {
    let ts_header = headers
        .get("x-webhook-timestamp")
        .and_then(|v| v.to_str().ok());
    let sig_header = headers
        .get("x-webhook-signature")
        .and_then(|v| v.to_str().ok());
    let event_id = headers
        .get("x-webhook-event-id")
        .and_then(|v| v.to_str().ok())
        .ok_or(ApiError::UnauthorizedWebhook {
            reason: "missing X-Webhook-Event-Id header",
        })?;

    let now = current_unix_secs();
    verify_webhook_signature(
        &state.webhook_secret,
        ts_header,
        sig_header,
        &raw_body,
        now,
        300,
    )?;

    let claimed = state.webhook_ledger.claim_event(event_id).await?;
    if !claimed {
        return Err(ApiError::DuplicateWebhook {
            event_id: String::from(event_id),
        });
    }

    let webhook: RawTrackingWebhook =
        serde_json::from_slice(&raw_body).map_err(|err| ApiError::BadPayload {
            detail: err.to_string(),
        })?;

    let commands = normalize_tracking_webhook(&webhook)?;
    let accepted_commands = commands.len();

    for command in commands {
        let job = OutboxJobPayload::ApplyOrderCommand { command };
        state
            .outbox
            .enqueue(&job, now)
            .await
            .map_err(|err| ApiError::LedgerFailure {
                detail: err.to_string(),
            })?;
    }

    tracing::info!(
        shipment_id = %webhook.shipment_id,
        accepted_commands,
        "enqueued inbound tracking webhook commands"
    );

    Ok((StatusCode::ACCEPTED, Json(WebhookAck { accepted_commands })))
}

fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}
