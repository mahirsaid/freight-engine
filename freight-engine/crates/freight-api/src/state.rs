use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use carrier_gateway::dispatch::DispatchPort;
use carrier_gateway::quote::QuotePort;

use crate::provider_admin::ProviderAdminPort;
use crate::security::{RedactedSecret, WebhookLedgerPort};
use freight_domain::cargo::RuleProfile;
use freight_orchestrator::ports::{PaymentClientPort, QuoteStorePort};
use freight_worker::jobs::OutboxStorePort;
use partner_index::lookup::PartnerQueryPort;
use site_eval::port::GeoHazardPort;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FeatureToggles {
    pub enable_parade_db_search: bool,
    pub enable_puck_builder: bool,
    pub enable_flagsmith_sync: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OperationalSettings {
    pub quote_ttl_minutes: i32,
    pub strictest_item_inheritance: bool,
    pub ltl_to_flatbed_cutoff_lbs: i32,
    pub feature_toggles: FeatureToggles,
}

pub trait OpsSettingsStore: Send + Sync {
    fn get<'a>(
        &'a self,
    ) -> Pin<Box<dyn Future<Output = Result<OperationalSettings, String>> + Send + 'a>>;

    fn update<'a>(
        &'a self,
        settings: &'a OperationalSettings,
    ) -> Pin<Box<dyn Future<Output = Result<OperationalSettings, String>> + Send + 'a>>;
}
pub trait FreightPorts: Send + Sync + 'static {
    type Geo: GeoHazardPort;
    type Quotes: QuotePort;
    type Partners: PartnerQueryPort;
    type Dispatch: DispatchPort;
    type QuoteStore: QuoteStorePort;
    type Payments: PaymentClientPort;
    type WebhookLedger: WebhookLedgerPort;
    type ProviderAdmin: ProviderAdminPort + Send + Sync;
    type Outbox: OutboxStorePort;
}

pub struct AppState<P: FreightPorts> {
    pub geo: P::Geo,
    pub quotes: P::Quotes,
    pub partners: P::Partners,
    pub dispatch: P::Dispatch,
    pub quote_store: P::QuoteStore,
    pub payments: P::Payments,
    pub webhook_ledger: P::WebhookLedger,
    pub outbox: P::Outbox,
    pub webhook_secret: RedactedSecret,
    pub rules: RuleProfile,
    pub max_in_flight_requests: usize,
    pub request_timeout_secs: u64,
    pub ops_settings_store: Arc<dyn OpsSettingsStore>,
    pub provider_admin: P::ProviderAdmin,
    pub admin_token: RedactedSecret,
    pub dev_settings_password_hash: Option<RedactedSecret>,
    pub unlock_signing_secret: RedactedSecret,
}
