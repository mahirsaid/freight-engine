
use std::env;
use std::error::Error;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use payment_adapters::postgres::PgPaymentLedger;
use payment_adapters::provider_crypto::ProviderCipher;
use payment_adapters::stripe::StripeConnectAdapter;
use payment_adapters::tax::AvalaraTaxAdapter;
use payment_api::routes::build_router;
use payment_api::state::{PaymentAppState, PaymentPorts};
use payment_domain::secret::RedactedSecret;
use reqwest::Client;
use sqlx::postgres::PgPoolOptions;
use tokio::net::TcpListener;
use tracing_subscriber::EnvFilter;

mod provider_admin;

use crate::provider_admin::LivePaymentProviderAdmin;

struct LivePaymentPorts;

impl PaymentPorts for LivePaymentPorts {
    type Processor = StripeConnectAdapter;
    type Ledger = PgPaymentLedger;
    type ProviderAdmin = LivePaymentProviderAdmin;
}

struct PaymentServerConfig {
    bind_addr: SocketAddr,
    database_url: RedactedSecret,
    stripe_base_url: String,
    stripe_secret_key: RedactedSecret,
    tax_endpoint_url: String,
    tax_api_token: RedactedSecret,
    service_token: RedactedSecret,
    admin_token: RedactedSecret,
    dev_settings_password_hash: Option<RedactedSecret>,
    unlock_signing_secret: RedactedSecret,
}

impl PaymentServerConfig {
    fn from_env() -> Result<Self, Box<dyn Error>> {
        let bind_raw =
            env::var("PAYMENT_BIND_ADDR").unwrap_or_else(|_| String::from("127.0.0.1:4000"));
        let bind_addr: SocketAddr = bind_raw.parse()?;
        let stripe_base_url = env::var("STRIPE_BASE_URL")
            .unwrap_or_else(|_| String::from("https://api.stripe.com"));
        let tax_endpoint_url = env::var("TAX_ENDPOINT_URL")
            .unwrap_or_else(|_| String::from("http://127.0.0.1:9999/tax"));
        let tax_api_token = RedactedSecret::new(env::var("TAX_API_TOKEN").unwrap_or_default());
        let service_token = RedactedSecret::new(require_env("PAYMENT_SERVICE_TOKEN")?);
        let admin_token =
            RedactedSecret::new(env::var("PAYMENT_ADMIN_TOKEN").unwrap_or_default());
        let dev_settings_password_hash = env::var("DEV_SETTINGS_PASSWORD_HASH")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(RedactedSecret::new);
        let unlock_signing_secret = env::var("DEV_UNLOCK_SIGNING_SECRET")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(RedactedSecret::new)
            .unwrap_or_else(|| service_token.clone());

        Ok(Self {
            bind_addr,
            database_url: RedactedSecret::new(require_env("DATABASE_URL")?),
            stripe_base_url,
            stripe_secret_key: RedactedSecret::new(require_env("STRIPE_SECRET_KEY")?),
            tax_endpoint_url,
            tax_api_token,
            service_token,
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

    let cfg = PaymentServerConfig::from_env()?;

    let pool = PgPoolOptions::new()
        .max_connections(20)
        .acquire_timeout(Duration::from_secs(5))
        .connect(cfg.database_url.expose())
        .await?;

    let http_client = Client::builder().timeout(Duration::from_secs(10)).build()?;

    let processor = StripeConnectAdapter::new(
        http_client.clone(),
        cfg.stripe_base_url,
        cfg.stripe_secret_key,
    );
    let tax_adapter =
        AvalaraTaxAdapter::new(http_client, cfg.tax_endpoint_url, cfg.tax_api_token);

    let cipher = match ProviderCipher::from_env() {
        Ok(c) => Some(c),
        Err(err) => {
            tracing::warn!(error = %err, "payment provider secret encryption inactive until CONFIG_ENCRYPTION_KEY is set");
            None
        }
    };

    let provider_admin = LivePaymentProviderAdmin::new(
        pool.clone(),
        cipher,
        processor.endpoint_handle(),
        tax_adapter.endpoint_handle(),
    );

    match provider_admin.apply_startup_overrides().await {
        Ok(count) => tracing::info!(applied = count, "loaded DB payment provider overrides"),
        Err(err) => tracing::warn!(error = %err, "failed to load DB payment provider overrides; using env defaults"),
    }

    let state = Arc::new(PaymentAppState::<LivePaymentPorts> {
        processor,
        ledger: PgPaymentLedger { pool },
        provider_admin,
        service_token: cfg.service_token,
        admin_token: cfg.admin_token,
        dev_settings_password_hash: cfg.dev_settings_password_hash,
        unlock_signing_secret: cfg.unlock_signing_secret,
        max_in_flight_requests: 256,
        request_timeout_secs: 15,
    });

    let router = build_router(state);
    let listener = TcpListener::bind(cfg.bind_addr).await?;
    tracing::info!(addr = %cfg.bind_addr, "payment & escrow service listening");

    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    tracing::info!("payment & escrow service shut down cleanly");
    Ok(())
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
    tracing::info!("payment shutdown signal received; draining in-flight requests");
}