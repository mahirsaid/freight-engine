use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogItem {
    pub sku: String,
    pub name: String,
    pub commodity_preset: String,
    pub handling_class: String,
    pub material_type: String,
    pub origin_region: String,
    pub weight_lbs_unit: f64,
    pub description: String,
    pub specs: serde_json::Value,
    pub in_stock: bool,
    pub score: Option<f64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CatalogSearchQuery {
    pub q: String,
    pub handling_class: Option<String>,
    pub limit: Option<i64>,
}

#[async_trait::async_trait]
pub trait CatalogPort: Send + Sync {
    async fn search(&self, query: &CatalogSearchQuery) -> Result<Vec<CatalogItem>, String>;
    async fn upsert_item(&self, item: &CatalogItem) -> Result<CatalogItem, String>;
}