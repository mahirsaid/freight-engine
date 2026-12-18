use std::env;
use std::error::Error;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use payment_adapters::postgres::PgPaymentLedger;
use payment_adapters::stripe::StripeConnectAdapter;
use payment_api::routes::build_router;
use payment_api::state::{PaymentAppState, PaymentPorts};
use payment_domain::secret::RedactedSecret;
use reqwest::Client;
use sqlx::postgres::PgPoolOptions;
use tokio::net::TcpListener;
use tracing_subscriber::EnvFilter;

struct LivePaymentPorts;

impl PaymentPorts for LivePaymentPorts {
    type Processor = StripeConnectAdapter;
    type Ledger = PgPaymentLedger;
}

struct PaymentServerConfig {
    bind_addr: SocketAddr,
    database_url: RedactedSecret,
    stripe_base_url: String,
    stripe_secret_key: RedactedSecret,
    service_token: RedactedSecret,
}

impl PaymentServerConfig {
    fn from_env() -> Result<Self, Box<dyn Error>> {
        let bind_raw =
            env::var("PAYMENT_BIND_ADDR").unwrap_or_else(|_| String::from("127.0.0.1:4000"));
        let bind_addr: SocketAddr = bind_raw.parse()?;
        let stripe_base_url = env::var("STRIPE_BASE_URL")
            .unwrap_or_else(|_| String::from("https://api.stripe.com"));

        Ok(Self {
            bind_addr,
            database_url: RedactedSecret::new(require_env("DATABASE_URL")?),
            stripe_base_url,
            stripe_secret_key: RedactedSecret::new(require_env("STRIPE_SECRET_KEY")?),
            service_token: RedactedSecret::new(require_env("PAYMENT_SERVICE_TOKEN")?),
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

    let state = Arc::new(PaymentAppState::<LivePaymentPorts> {
        processor: StripeConnectAdapter {
            client: http_client,
            base_url: cfg.stripe_base_url,
            secret_key: cfg.stripe_secret_key,
        },
        ledger: PgPaymentLedger { pool },
        service_token: cfg.service_token,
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