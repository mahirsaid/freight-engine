use freight_orchestrator::error::PaymentClientError;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum WorkerError {
    #[error(transparent)]
    Payment(#[from] PaymentClientError),

    #[error("outbox store failure: {detail}")]
    StoreFailure { detail: String },

    #[error("gate code scrub failure: {detail}")]
    GateScrubFailure { detail: String },

    #[error("audit log sink failure: {detail}")]
    AuditFailure { detail: String },
}
