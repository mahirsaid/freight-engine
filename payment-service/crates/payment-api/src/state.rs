use payment_core::ports::{PaymentLedgerPort, PaymentProcessorPort};
use payment_domain::secret::RedactedSecret;

pub trait PaymentPorts: Send + Sync + 'static {
    type Processor: PaymentProcessorPort;
    type Ledger: PaymentLedgerPort;
}

pub struct PaymentAppState<P: PaymentPorts> {
    pub processor: P::Processor,
    pub ledger: P::Ledger,
    pub service_token: RedactedSecret,
    pub max_in_flight_requests: usize,
    pub request_timeout_secs: u64,
}