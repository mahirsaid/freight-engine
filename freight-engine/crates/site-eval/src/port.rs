use std::future::Future;

use freight_domain::site::RoadHazard;
use serde::{Deserialize, Serialize};

use crate::error::SiteError;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DestinationAddress {
    pub street: String,
    pub city: String,
    pub state: String,
    pub postal_code: String,
    pub country_code: String,
}

impl DestinationAddress {
    pub fn validate(&self) -> Result<(), SiteError> {
        if self.street.trim().is_empty() {
            return Err(SiteError::InvalidAddress { field: "street" });
        }
        if self.postal_code.trim().is_empty() {
            return Err(SiteError::InvalidAddress {
                field: "postal_code",
            });
        }
        if self.country_code.trim().is_empty() {
            return Err(SiteError::InvalidAddress {
                field: "country_code",
            });
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RdiKind {
    Commercial,
    Residential,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawGeoSignals {
    pub rdi: RdiKind,
    pub parcel_is_hoa_or_private_road: bool,
    pub parcel_is_under_construction: bool,
    pub hazards: Vec<RoadHazard>,
    pub source_degraded: bool,
    pub fetched_at_unix_secs: u64,
}

pub trait GeoHazardPort: Send + Sync {
    fn lookup_signals(
        &self,
        address: &DestinationAddress,
        trailer_ft: u8,
    ) -> impl Future<Output = Result<RawGeoSignals, SiteError>> + Send;
}
