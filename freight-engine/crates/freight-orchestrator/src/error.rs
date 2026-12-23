use carrier_gateway::error::CarrierError;
use freight_domain::ids::QuoteId;
use freight_physics::error::PhysicsError;
use site_eval::error::SiteError;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum PaymentClientError {
    #[error("payment authorization declined: {reason}")]
    Declined { reason: String },

    #[error("payment service unavailable: {detail}")]
    Unavailable { detail: String },
}

#[derive(Debug, Error)]
pub enum QuoteStoreError {
    #[error("quote snapshot {quote_id} not found")]
    NotFound { quote_id: QuoteId },

    #[error("quote store backend failure: {detail}")]
    Backend { detail: String },
}

#[derive(Debug, Error)]
pub enum OrchestratorError {
    #[error(transparent)]
    Physics(#[from] PhysicsError),

    #[error(transparent)]
    Site(#[from] SiteError),

    #[error(transparent)]
    Carrier(#[from] CarrierError),

    #[error(transparent)]
    Payment(#[from] PaymentClientError),

    #[error(transparent)]
    QuoteStore(#[from] QuoteStoreError),
}
