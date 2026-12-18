use carrier_gateway::dispatch::DispatchPort;
use carrier_gateway::quote::QuotePort;
use freight_domain::cargo::RuleProfile;
use freight_orchestrator::ports::{PaymentClientPort, QuoteStorePort};
use freight_worker::jobs::OutboxStorePort;
use partner_index::lookup::PartnerQueryPort;
use site_eval::port::GeoHazardPort;

use crate::security::{RedactedSecret, WebhookLedgerPort};

pub trait FreightPorts: Send + Sync + 'static {
    type Geo: GeoHazardPort;
    type Quotes: QuotePort;
    type Partners: PartnerQueryPort;
    type Dispatch: DispatchPort;
    type QuoteStore: QuoteStorePort;
    type Payments: PaymentClientPort;
    type WebhookLedger: WebhookLedgerPort;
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
}