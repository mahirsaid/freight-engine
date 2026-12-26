use std::env;
use std::error::Error;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use freight_adapters::provider_admin::LiveProviderAdmin;
use freight_adapters::provider_crypto::ProviderCipher;
use freight_adapters::http::{FreightviewAdapter, HttpGeoHazardAdapter, HttpPaymentClient};
use freight_adapters::postgres::{
    PgAuditLog, PgGateAccessStore, PgGeoCacheStore, PgOpsSettingsStore, PgOutboxStore,
    PgPartnerIndex, PgQuoteStore, PgWebhookLedger,
};

use freight_api::routes::build_router;
use freight_api::security::RedactedSecret;
use freight_api::state::{AppState, FreightPorts};
use freight_domain::cargo::RuleProfile;
use freight_worker::runner::process_due_jobs;
use reqwest::Client;
use site_eval::cache::{CachedGeoHazardAdapter, GeoCachePolicy};
use sqlx::postgres::PgPoolOptions;
use tokio::net::TcpListener;
use tokio::sync::watch;
use tracing_subscriber::EnvFilter;
struct LivePorts;

impl FreightPorts for LivePorts {
    type Geo = CachedGeoHazardAdapter<PgGeoCacheStore, HttpGeoHazardAdapter>;
    type Quotes = FreightviewAdapter;
    type Partners = PgPartnerIndex;
    type Dispatch = FreightviewAdapter;
    type QuoteStore = PgQuoteStore;
    type ProviderAdmin = LiveProviderAdmin;
    type Payments = HttpPaymentClient;
    type WebhookLedger = PgWebhookLedger;
    type Outbox = PgOutboxStore;
}
struct ServerConfig {
    bind_addr: SocketAddr,
    database_url: RedactedSecret,
    freightview_base_url: String,
    freightview_api_key: RedactedSecret,
    rdi_endpoint: String,
    truck_routing_endpoint: String,
    geo_api_key: RedactedSecret,
    payment_service_url: String,
    admin_token: RedactedSecret,
    dev_settings_password_hash: Option<RedactedSecret>,
    unlock_signing_secret: RedactedSecret,
    payment_service_token: RedactedSecret,
    webhook_secret: RedactedSecret,
}

impl ServerConfig {
    fn from_env() -> Result<Self, Box<dyn Error>> {
        let webhook_secret = RedactedSecret::new(require_env("WEBHOOK_SIGNING_SECRET")?);
    let admin_token = RedactedSecret::new(
        env::var("FREIGHT_ADMIN_TOKEN").unwrap_or_default(),
    );
    let dev_settings_password_hash = env::var("DEV_SETTINGS_PASSWORD_HASH")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(RedactedSecret::new);
    let unlock_signing_secret = env::var("DEV_UNLOCK_SIGNING_SECRET")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(RedactedSecret::new)
        .unwrap_or_else(|| webhook_secret.clone()); 
        let bind_raw =
            env::var("FREIGHT_BIND_ADDR").unwrap_or_else(|_| String::from("127.0.0.1:3000"));
        let bind_addr: SocketAddr = bind_raw.parse()?;

      Ok(Self {
            bind_addr,
            database_url: RedactedSecret::new(require_env("DATABASE_URL")?),
            freightview_base_url: require_env("FREIGHTVIEW_BASE_URL")?,
            freightview_api_key: RedactedSecret::new(require_env("FREIGHTVIEW_API_KEY")?),
            rdi_endpoint: require_env("GEO_RDI_ENDPOINT")?,
            truck_routing_endpoint: require_env("GEO_TRUCK_ROUTING_ENDPOINT")?,
            geo_api_key: RedactedSecret::new(require_env("GEO_API_KEY")?),
            payment_service_url: require_env("PAYMENT_SERVICE_URL")?,
            payment_service_token: RedactedSecret::new(require_env("PAYMENT_SERVICE_TOKEN")?),
            webhook_secret,
            admin_token,
            dev_settings_password_hash,
            unlock_signing_secret,
        })
    }
}

fn require_env(name: &str) -> Result<String, Box<dyn Error>> {
    match env::var(name) {
        Ok(val) if !val.trim().is_empty() => Ok(val),
        _ => Err(format!("missing required environment variable: {name}").into()),
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    let cfg = ServerConfig::from_env()?;

    let pool = PgPoolOptions::new()
        .max_connections(20)
        .acquire_timeout(Duration::from_secs(5))
        .connect(cfg.database_url.expose())
        .await?;

    let http_client = Client::builder().timeout(Duration::from_secs(10)).build()?;

    let geo = CachedGeoHazardAdapter {
        cache: PgGeoCacheStore { pool: pool.clone() },
        upstream: HttpGeoHazardAdapter::new(
            http_client.clone(),
            cfg.rdi_endpoint,
            cfg.truck_routing_endpoint,
            cfg.geo_api_key,
        ),
        policy: GeoCachePolicy::default(),
    };

    let freightview = FreightviewAdapter::new(
        http_client.clone(),
        cfg.freightview_base_url,
        cfg.freightview_api_key,
    );

    let payments = HttpPaymentClient::new(
        http_client,
        cfg.payment_service_url,
        cfg.payment_service_token,
    );
    let cipher = match ProviderCipher::from_env() {
        Ok(c) => Some(c),
        Err(err) => {
            tracing::warn!(error = %err, "provider secret encryption inactive until CONFIG_ENCRYPTION_KEY is set");
            None
        }
    };

    let provider_admin = LiveProviderAdmin::new(
        pool.clone(),
        cipher,
        freightview.endpoint_handle(),
        geo.upstream.endpoints_handle(),
        payments.endpoint_handle(),
    );

    match provider_admin.apply_startup_overrides().await {
        Ok(count) => tracing::info!(applied = count, "loaded DB provider overrides"),
        Err(err) => tracing::warn!(error = %err, "failed to load DB provider overrides; using env defaults"),
    }
    let outbox = PgOutboxStore { pool: pool.clone() };
    let gate_access = PgGateAccessStore { pool: pool.clone() };
    let audit_log = PgAuditLog { pool: pool.clone() };
    let ops_settings_store = Arc::new(PgOpsSettingsStore::new(pool.clone()));
    let state = Arc::new(AppState::<LivePorts> {
        geo,
        provider_admin,
        admin_token: cfg.admin_token,
        dev_settings_password_hash: cfg.dev_settings_password_hash,
        unlock_signing_secret: cfg.unlock_signing_secret,
        quotes: freightview.clone(),
        partners: PgPartnerIndex { pool: pool.clone() },
        dispatch: freightview,
        quote_store: PgQuoteStore { pool: pool.clone() },
        payments: payments.clone(),
        webhook_ledger: PgWebhookLedger { pool },
        outbox: outbox.clone(),
        webhook_secret: cfg.webhook_secret,
        rules: RuleProfile::default(),
        max_in_flight_requests: 256,
        ops_settings_store,
        request_timeout_secs: 15,
    });

    let (shutdown_tx, mut shutdown_rx) = watch::channel(false);

    let worker_handle = tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(3));
        loop {
            tokio::select! {
                _ = interval.tick() => {
                    let now = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map_or(0, |d| d.as_secs());

                    if let Err(err) = process_due_jobs(
                        &outbox,
                        &payments,
                        &gate_access,
                        &audit_log,
                        25,
                        now,
                    ).await {
                        tracing::error!(error = %err, "outbox worker tick failed");
                    }
                }
                _ = shutdown_rx.changed() => {
                    tracing::info!("outbox worker shutting down cleanly");
                    break;
                }
            }
        }
    });
    // Read-only pool (catalog_readonly) + Write pool (catalog_writer) + Valkey
let catalog_read_url = std::env::var("CATALOG_READ_DATABASE_URL")
    .expect("CATALOG_READ_DATABASE_URL must be set");
let catalog_write_url = std::env::var("CATALOG_WRITE_DATABASE_URL")
    .expect("CATALOG_WRITE_DATABASE_URL must be set");
let valkey_url = std::env::var("VALKEY_URL")
    .expect("VALKEY_URL must be set");

tracing::info!("connecting to catalog read/write pools and valkey...");
let catalog_read_pool = sqlx::postgres::PgPoolOptions::new()
    .acquire_timeout(Duration::from_secs(5))
    .connect(&catalog_read_url)
    .await?;
tracing::info!("catalog_read_pool connected");

let catalog_write_pool = sqlx::postgres::PgPoolOptions::new()
    .acquire_timeout(Duration::from_secs(5))
    .connect(&catalog_write_url)
    .await?;
tracing::info!("catalog_write_pool connected");

let valkey_client = redis::Client::open(valkey_url)?;
let valkey_conn = tokio::time::timeout(
    Duration::from_secs(5),
    redis::aio::ConnectionManager::new(valkey_client),
)
.await
.map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "Valkey connection timed out (check VALKEY_URL / 127.0.0.1:6379)"))??;
tracing::info!("valkey connected");
let catalog_store = std::sync::Arc::new(
    freight_adapters::catalog_store::ParadeDbValkeyCatalog::new(
        catalog_read_pool,
        catalog_write_pool,
        valkey_conn,
    ),
);

let catalog_state = freight_api::catalog::CatalogApiState {
    catalog: catalog_store,
    admin_token: std::env::var("FREIGHT_ADMIN_TOKEN").unwrap_or_default(),
};

// Merge into your existing Axum Router:
// .merge(freight_api::catalog::catalog_router(catalog_state))

    let router = build_router(state)
        .merge(freight_api::catalog::catalog_router(catalog_state));
    let listener = TcpListener::bind(cfg.bind_addr).await?;
    tracing::info!(addr = %cfg.bind_addr, "freight delivery engine listening");

    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    let _ = shutdown_tx.send(true);
    let _ = worker_handle.await;

    tracing::info!("freight delivery engine shut down cleanly");
    Ok(())
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
    tracing::info!("shutdown signal received; draining in-flight requests");
}
