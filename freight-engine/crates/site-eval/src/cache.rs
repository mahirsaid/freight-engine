use std::future::Future;
use std::time::{SystemTime, UNIX_EPOCH};

use freight_domain::site::RoadHazard;
use serde::{Deserialize, Serialize};

use crate::error::SiteError;
use crate::port::{DestinationAddress, GeoHazardPort, RawGeoSignals, RdiKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GeoCachePolicy {
    pub structural_ttl_secs: u64,
    pub seasonal_ttl_secs: u64,
}

impl GeoCachePolicy {
    pub const STANDARD: Self = Self {
        structural_ttl_secs: 14 * 24 * 60 * 60, // 14 days for RDI / OSM / HOA
        seasonal_ttl_secs: 12 * 60 * 60,        // 12 hours when frost-law restrictions apply
    };

    #[must_use]
    pub fn ttl_for(&self, signals: &RawGeoSignals) -> u64 {
        if signals.hazards.contains(&RoadHazard::SeasonalFrostLaw) {
            self.seasonal_ttl_secs
        } else {
            self.structural_ttl_secs
        }
    }
}

impl Default for GeoCachePolicy {
    fn default() -> Self {
        Self::STANDARD
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachedGeoEntry {
    pub signals: RawGeoSignals,
    pub expires_at_unix_secs: u64,
}

pub trait GeoCacheStore: Send + Sync {
    fn get_cached(
        &self,
        address: &DestinationAddress,
        trailer_ft: u8,
    ) -> impl Future<Output = Result<Option<CachedGeoEntry>, SiteError>> + Send;

    fn put_cached(
        &self,
        address: &DestinationAddress,
        trailer_ft: u8,
        entry: &CachedGeoEntry,
    ) -> impl Future<Output = Result<(), SiteError>> + Send;
}

pub struct CachedGeoHazardAdapter<C, U> {
    pub cache: C,
    pub upstream: U,
    pub policy: GeoCachePolicy,
}

impl<C, U> GeoHazardPort for CachedGeoHazardAdapter<C, U>
where
    C: GeoCacheStore,
    U: GeoHazardPort,
{
    async fn lookup_signals(
        &self,
        address: &DestinationAddress,
        trailer_ft: u8,
    ) -> Result<RawGeoSignals, SiteError> {
        address.validate()?;
        let now = current_unix_secs();

        let cached = self
            .cache
            .get_cached(address, trailer_ft)
            .await
            .unwrap_or_default();

        if let Some(entry) = &cached {
            if entry.expires_at_unix_secs > now {
                return Ok(RawGeoSignals {
                    rdi: entry.signals.rdi,
                    parcel_is_hoa_or_private_road: entry.signals.parcel_is_hoa_or_private_road,
                    parcel_is_under_construction: entry.signals.parcel_is_under_construction,
                    hazards: entry.signals.hazards.clone(),
                    source_degraded: entry.signals.source_degraded,
                    fetched_at_unix_secs: entry.signals.fetched_at_unix_secs,
                });
            }
        }

        match self.upstream.lookup_signals(address, trailer_ft).await {
            Ok(fresh) => {
                let ttl = self.policy.ttl_for(&fresh);
                let new_entry = CachedGeoEntry {
                    expires_at_unix_secs: now.saturating_add(ttl),
                    signals: fresh,
                };
                let _ = self.cache.put_cached(address, trailer_ft, &new_entry).await;
                Ok(new_entry.signals)
            }
            Err(_) => {
                if let Some(mut stale) = cached {
                    stale.signals.source_degraded = true;
                    return Ok(stale.signals);
                }

                Ok(RawGeoSignals {
                    rdi: RdiKind::Unknown,
                    parcel_is_hoa_or_private_road: false,
                    parcel_is_under_construction: false,
                    hazards: Vec::new(),
                    source_degraded: true,
                    fetched_at_unix_secs: now,
                })
            }
        }
    }
}

fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}
