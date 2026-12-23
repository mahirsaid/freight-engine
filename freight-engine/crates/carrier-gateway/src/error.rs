use freight_domain::ids::QuoteId;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum CarrierError {
    #[error("quote {quote_id} expired at unix timestamp {expired_at_unix_secs}")]
    QuoteExpired {
        quote_id: QuoteId,
        expired_at_unix_secs: u64,
    },

    #[error("no carrier quotes matched equipment and safety constraints")]
    NoEligibleQuotes,

    #[error("carrier '{provider}' rejected dispatch: {reason}")]
    DispatchRejected {
        provider: &'static str,
        reason: String,
    },

    #[error("carrier '{provider}' unavailable: {detail}")]
    UpstreamUnavailable {
        provider: &'static str,
        detail: String,
    },

    #[error("invalid tracking webhook status '{status_code}'")]
    UnknownTrackingStatus { status_code: String },
}
