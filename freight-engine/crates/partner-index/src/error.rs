use thiserror::Error;

#[derive(Debug, Error)]
pub enum PartnerError {
    #[error("partner index query failed: {detail}")]
    LookupFailed { detail: String },
}
