use redis::AsyncCommands;
use sqlx::{postgres::PgRow, FromRow, PgPool, Row};
use freight_domain::catalog::{CatalogItem, CatalogPort, CatalogSearchQuery};

struct CatalogRow {
    sku: String,
    name: String,
    commodity_preset: String,
    handling_class: String,
    material_type: String,
    origin_region: String,
    weight_lbs_unit: f64,
    description: String,
    specs: serde_json::Value,
    in_stock: bool,
    score: Option<f64>,
}

impl<'r> FromRow<'r, PgRow> for CatalogRow {
    fn from_row(row: &'r PgRow) -> Result<Self, sqlx::Error> {
        Ok(Self {
            sku: row.try_get("sku")?,
            name: row.try_get("name")?,
            commodity_preset: row.try_get("commodity_preset")?,
            handling_class: row.try_get("handling_class")?,
            material_type: row.try_get("material_type")?,
            origin_region: row.try_get("origin_region")?,
            weight_lbs_unit: row.try_get("weight_lbs_unit")?,
            description: row.try_get("description")?,
            specs: row.try_get("specs")?,
            in_stock: row.try_get("in_stock")?,
            score: row.try_get("score")?,
        })
    }
}

impl From<CatalogRow> for CatalogItem {
    fn from(r: CatalogRow) -> Self {
        Self {
            sku: r.sku,
            name: r.name,
            commodity_preset: r.commodity_preset,
            handling_class: r.handling_class,
            material_type: r.material_type,
            origin_region: r.origin_region,
            weight_lbs_unit: r.weight_lbs_unit,
            description: r.description,
            specs: r.specs,
            in_stock: r.in_stock,
            score: r.score,
        }
    }
}

pub struct ParadeDbValkeyCatalog {
    read_pool: PgPool,   // catalog_readonly
    write_pool: PgPool,  // catalog_writer
    valkey: redis::aio::ConnectionManager,
}

impl ParadeDbValkeyCatalog {
    pub fn new(
        read_pool: PgPool,
        write_pool: PgPool,
        valkey: redis::aio::ConnectionManager,
    ) -> Self {
        Self { read_pool, write_pool, valkey }
    }

    async fn current_version(&self) -> u64 {
        let mut conn = self.valkey.clone();
        conn.get::<_, u64>("catalog:version").await.unwrap_or(1)
    }

    async fn bump_version(&self) {
        let mut conn = self.valkey.clone();
        let _: Result<u64, _> = conn.incr("catalog:version", 1).await;
    }
}

#[async_trait::async_trait]
impl CatalogPort for ParadeDbValkeyCatalog {
    async fn search(&self, query: &CatalogSearchQuery) -> Result<Vec<CatalogItem>, String> {
        let q = query.q.trim();
        if q.is_empty() {
            return Ok(vec![]);
        }
        let limit = query.limit.unwrap_or(20).clamp(1, 50);
        let hc = query.handling_class.as_deref().unwrap_or("*");
        let ver = self.current_version().await;
        let cache_key = format!("catalog:v{ver}:{}:{hc}:{limit}", q.to_lowercase());

        // 1. Single shared Valkey cache
        let mut conn = self.valkey.clone();
        if let Ok(Some(cached)) = conn.get::<_, Option<String>>(&cache_key).await {
            if let Ok(items) = serde_json::from_str(&cached) {
                return Ok(items);
            }
        }

        // 2. Cache miss -> ParadeDB (catalog_readonly)
        let rows = sqlx::query_as::<_, CatalogRow>(
            r#"
            SELECT
                sku, name, commodity_preset, handling_class, material_type,
                origin_region, weight_lbs_unit::float8 AS weight_lbs_unit,
                description, specs, in_stock,
                pdb.score(id)::float8 AS score
            FROM public.catalog_items
            WHERE in_stock = TRUE
              AND (name ||| $1 OR description ||| $1 OR material_type ||| $1 OR sku ||| $1)
              AND ($2::text IS NULL OR handling_class = $2)
            ORDER BY pdb.score(id) DESC
            LIMIT $3
            "#,
        )
        .bind(q)
        .bind(query.handling_class.as_deref())
        .bind(limit)
        .fetch_all(&self.read_pool)
        .await
        .map_err(|e| format!("catalog search failed: {e}"))?;

        let items: Vec<CatalogItem> = rows.into_iter().map(Into::into).collect();

        if let Ok(payload) = serde_json::to_string(&items) {
            let _: Result<(), _> = conn.set_ex(&cache_key, payload, 300).await;
        }

        Ok(items)
    }

    async fn upsert_item(&self, item: &CatalogItem) -> Result<CatalogItem, String> {
        sqlx::query(
            r#"
            INSERT INTO public.catalog_items
                (sku, name, commodity_preset, handling_class, material_type,
                 origin_region, weight_lbs_unit, description, specs, in_stock)
            VALUES ($1, $2, $3, $4, $5, $6, $7::float8::numeric, $8, $9, $10)
            ON CONFLICT (sku) DO UPDATE SET
                name = EXCLUDED.name,
                commodity_preset = EXCLUDED.commodity_preset,
                handling_class = EXCLUDED.handling_class,
                material_type = EXCLUDED.material_type,
                origin_region = EXCLUDED.origin_region,
                weight_lbs_unit = EXCLUDED.weight_lbs_unit,
                description = EXCLUDED.description,
                specs = EXCLUDED.specs,
                in_stock = EXCLUDED.in_stock,
                updated_at = now()
            "#,
        )
        .bind(&item.sku)
        .bind(&item.name)
        .bind(&item.commodity_preset)
        .bind(&item.handling_class)
        .bind(&item.material_type)
        .bind(&item.origin_region)
        .bind(item.weight_lbs_unit)
        .bind(&item.description)
        .bind(&item.specs)
        .bind(item.in_stock)
        .execute(&self.write_pool)
        .await
        .map_err(|e| format!("catalog upsert failed: {e}"))?;

        // Atomically invalidates all listeners via the single shared cache version
        self.bump_version().await;
        Ok(item.clone())
    }
}