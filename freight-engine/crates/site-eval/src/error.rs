use thiserror::Error;

#[derive(Debug, Error)]
pub enum SiteError {
    #[error("destination address is incomplete: {field}")]
    InvalidAddress { field: &'static str },

    #[error("upstream geo provider '{provider}' unavailable: {detail}")]
    UpstreamUnavailable {
        provider: &'static str,
        detail: String,
    },

    #[error("geo cache backend error: {detail}")]
    CacheFailure { detail: String },
}
