use std::future::Future;

use freight_domain::cargo::FreightRequirements;
use freight_domain::ids::PartnerId;
use serde::{Deserialize, Serialize};

use crate::error::PartnerError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum UnloadCapability {
    SlabScissorClamp,
    VacuumLifter,
    KnuckleBoom,
    Forklift8000Lb,
    StagingTransfer,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartnerSearchQuery {
    pub postal_code: String,
    pub country_code: String,
    pub max_radius_miles: u16,
    pub required_capabilities: Vec<UnloadCapability>,
    pub min_weight_capacity_lbs: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartnerCandidate {
    pub partner_id: PartnerId,
    pub business_name: String,
    pub distance_miles: u16,
    pub capabilities: Vec<UnloadCapability>,
    pub max_weight_lbs: u32,
    pub estimated_base_fee_cents: i64,
    pub verified_insurance: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PartnerResolution {
    MatchedPartners {
        ranked: Vec<PartnerCandidate>,
    },
    ConciergeOrTerminalFallback {
        reason: String,
    },
}

pub trait PartnerQueryPort: Send + Sync {
    fn find_partners(
        &self,
        query: &PartnerSearchQuery,
    ) -> impl Future<Output = Result<Vec<PartnerCandidate>, PartnerError>> + Send;
}

#[must_use]
pub fn required_capabilities_for(
    requirements: &FreightRequirements,
    needs_gate_or_street_shuttle: bool,
) -> Vec<UnloadCapability> {
    let mut caps = Vec::with_capacity(3);
    if requirements.a_frame_required {
        caps.push(UnloadCapability::SlabScissorClamp);
    } else {
        caps.push(UnloadCapability::Forklift8000Lb);
    }
    if needs_gate_or_street_shuttle {
        caps.push(UnloadCapability::StagingTransfer);
    }
    caps
}

/// Filters verified partners capable of handling the gross cargo weight and
/// required stone gear, ranking by distance then estimated fee. Degrades
/// gracefully when no verified partner exists in that zip.
#[must_use]
pub fn rank_partners(
    candidates: Vec<PartnerCandidate>,
    query: &PartnerSearchQuery,
) -> PartnerResolution {
    let mut eligible: Vec<PartnerCandidate> = candidates
        .into_iter()
        .filter(|p| {
            p.verified_insurance
                && p.max_weight_lbs >= query.min_weight_capacity_lbs
                && query
                    .required_capabilities
                    .iter()
                    .all(|req| p.capabilities.contains(req))
        })
        .collect();

    if eligible.is_empty() {
        return PartnerResolution::ConciergeOrTerminalFallback {
            reason: String::from(
                "no verified stone-rigging or transfer partner matched in destination radius; use ops concierge or hold-at-terminal",
            ),
        };
    }

    eligible.sort_by_key(|p| (p.distance_miles, p.estimated_base_fee_cents));
    PartnerResolution::MatchedPartners { ranked: eligible }
}