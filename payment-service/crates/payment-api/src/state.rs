use payment_core::ports::{PaymentLedgerPort, PaymentProcessorPort};
use payment_domain::secret::RedactedSecret;

use crate::provider_admin::PaymentProviderAdminPort;

pub trait PaymentPorts: Send + Sync + 'static {
    type Processor: PaymentProcessorPort;
    type Ledger: PaymentLedgerPort;
    type ProviderAdmin: PaymentProviderAdminPort;
}

pub struct PaymentAppState<P: PaymentPorts> {
    pub processor: P::Processor,
    pub ledger: P::Ledger,
    pub provider_admin: P::ProviderAdmin,
    pub service_token: RedactedSecret,
    pub admin_token: RedactedSecret,
    pub dev_settings_password_hash: Option<RedactedSecret>,
    pub unlock_signing_secret: RedactedSecret,
    pub max_in_flight_requests: usize,
    pub request_timeout_secs: u64,
}