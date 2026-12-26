use std::sync::Arc;
use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    routing::{get, put},
    Json, Router,
};
use serde::Serialize;
use subtle::ConstantTimeEq;
use freight_domain::catalog::{CatalogItem, CatalogPort, CatalogSearchQuery};

#[derive(Clone)]
pub struct CatalogApiState {
    pub catalog: Arc<dyn CatalogPort>,
    pub admin_token: String,
}

#[derive(Serialize)]
pub struct CatalogSearchResponse {
    pub items: Vec<CatalogItem>,
}

pub fn catalog_router(state: CatalogApiState) -> Router {
    Router::new()
        .route("/catalog/search", get(search_catalog))
        .route("/catalog/items", put(upsert_catalog_item))
        .with_state(state)
}

async fn search_catalog(
    State(state): State<CatalogApiState>,
    Query(query): Query<CatalogSearchQuery>,
) -> Result<Json<CatalogSearchResponse>, (StatusCode, String)> {
    let items = state
        .catalog
        .search(&query)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(CatalogSearchResponse { items }))
}

async fn upsert_catalog_item(
    State(state): State<CatalogApiState>,
    headers: HeaderMap,
    Json(item): Json<CatalogItem>,
) -> Result<Json<CatalogItem>, (StatusCode, String)> {
    let provided = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .unwrap_or("");

    let valid = !state.admin_token.is_empty()
        && provided.as_bytes().ct_eq(state.admin_token.as_bytes()).into();

    if !valid {
        return Err((StatusCode::UNAUTHORIZED, "unauthorized".to_string()));
    }

    let saved = state
        .catalog
        .upsert_item(&item)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(saved))
}