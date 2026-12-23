use std::future::Future;

use freight_domain::cargo::{DimensionsInches, FreightRequirements};
use freight_domain::checkout::LockedQuote;
use freight_domain::ids::QuoteId;
use freight_domain::site::AccessorialFlags;
use serde::{Deserialize, Serialize};

use crate::error::CarrierError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuoteLane {
    pub origin_postal_code: String,
    pub origin_country_code: String,
    pub destination_postal_code: String,
    pub destination_country_code: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuoteRequest {
    pub lane: QuoteLane,
    pub total_gross_lbs: u32,
    pub max_piece: DimensionsInches,
    pub requirements: FreightRequirements,
    pub ltl_eligible: bool,
    pub overweight_permit_required: bool,
    pub accessorials: AccessorialFlags,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuoteOffer {
    pub carrier_code: String,
    pub service_level: String,
    pub total_cents: i64,
    pub transit_days: u16,
    pub uses_ltl_cross_dock: bool,
}

pub trait QuotePort: Send + Sync {
    fn fetch_quotes(
        &self,
        request: &QuoteRequest,
    ) -> impl Future<Output = Result<Vec<QuoteOffer>, CarrierError>> + Send;
}

/// Filters out any carrier offer that violates `no_cross_dock` safety rules
/// before locking the quote snapshot with a hard TTL.
pub fn filter_safe_offers(
    offers: Vec<QuoteOffer>,
    requirements: &FreightRequirements,
) -> Result<Vec<QuoteOffer>, CarrierError> {
    let safe: Vec<QuoteOffer> = offers
        .into_iter()
        .filter(|offer| !(requirements.no_cross_dock && offer.uses_ltl_cross_dock))
        .collect();

    if safe.is_empty() {
        return Err(CarrierError::NoEligibleQuotes);
    }

    Ok(safe)
}

#[must_use]
pub fn lock_quote(
    offer: QuoteOffer,
    total_gross_lbs: u32,
    accessorials: AccessorialFlags,
    now_unix_secs: u64,
    ttl_secs: u64,
) -> LockedQuote {
    LockedQuote {
        quote_id: QuoteId::new_v4(),
        total_cents: offer.total_cents,
        total_gross_lbs,
        expires_at_unix_secs: now_unix_secs.saturating_add(ttl_secs),
        carrier_code: offer.carrier_code,
        accessorials,
    }
}

pub fn ensure_quote_fresh(quote: &LockedQuote, now_unix_secs: u64) -> Result<(), CarrierError> {
    if now_unix_secs >= quote.expires_at_unix_secs {
        return Err(CarrierError::QuoteExpired {
            quote_id: quote.quote_id,
            expired_at_unix_secs: quote.expires_at_unix_secs,
        });
    }
    Ok(())
}
