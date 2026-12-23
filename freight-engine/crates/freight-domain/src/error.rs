use thiserror::Error;

#[derive(Debug, Error)]
pub enum DomainError {
    #[error("cart line {line_id} has zero quantity")]
    ZeroQuantity { line_id: u32 },

    #[error("cart line {line_id} has invalid net weight ({net_weight_lbs} lbs)")]
    InvalidWeight { line_id: u32, net_weight_lbs: u32 },

    #[error("cart line {line_id} has zero dimension")]
    InvalidDimension { line_id: u32 },

    #[error("quote expired at unix timestamp {expired_at_unix_secs}")]
    QuoteExpired { expired_at_unix_secs: u64 },
}
