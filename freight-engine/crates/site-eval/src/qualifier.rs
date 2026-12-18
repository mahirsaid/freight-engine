use freight_domain::site::{
    AccessorialFlags, AddressClass, ConstructionOverride, FallbackOption, GateOverride,
    GroundSurface, RoadHazard, SiteVerdict, TurnaroundKind,
};
use serde::{Deserialize, Serialize};

use crate::port::{RawGeoSignals, RdiKind};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SiteOverrideInput {
    NoneProvided,
    ActiveConstruction(ConstructionOverride),
    ConfirmedFinishedResidential,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QualificationRequest {
    pub required_trailer_ft: u8,
    pub ltl_eligible: bool,
    pub liftgate_requested: bool,
    pub appointment_required: bool,
    pub site_override: SiteOverrideInput,
    pub gate_override: Option<GateOverride>,
}

#[must_use]
pub fn evaluate_site(req: &QualificationRequest, signals: &RawGeoSignals) -> SiteVerdict {
    let has_physical_blocker = signals.hazards.iter().any(|h| {
        matches!(
            h,
            RoadHazard::LowClearance | RoadHazard::WeightRestrictedBridge
        )
    });

    if has_physical_blocker {
        return SiteVerdict::FallbackOnly {
            reason: String::from("route has low overhead clearance or posted bridge weight limit"),
            allowed_fallbacks: build_fallbacks(req.ltl_eligible),
        };
    }

    if signals.source_degraded && signals.rdi == RdiKind::Unknown {
        return SiteVerdict::ManualVerificationRequired {
            reason: String::from("geo hazard providers degraded; manual site check required"),
        };
    }

    let is_gated = signals.parcel_is_hoa_or_private_road
        || signals
            .hazards
            .contains(&RoadHazard::PrivateOrGatedRoad);

    if is_gated {
        return evaluate_gated_site(req, signals);
    }

    let has_access_hazard = signals.hazards.iter().any(|h| {
        matches!(
            h,
            RoadHazard::DeadEnd
                | RoadHazard::CulDeSac
                | RoadHazard::UnpavedSurface
                | RoadHazard::SeasonalFrostLaw
        )
    });

    if signals.parcel_is_under_construction || has_access_hazard {
        return evaluate_construction_or_restricted(req, signals);
    }

    match signals.rdi {
        RdiKind::Commercial => SiteVerdict::Approved {
            address_class: AddressClass::OpenCommercial,
            max_trailer_ft: req.required_trailer_ft,
            accessorials: AccessorialFlags {
                residential_delivery: false,
                liftgate_requested: req.liftgate_requested && req.ltl_eligible,
                limited_access_jobsite: false,
                delivery_appointment_required: req.appointment_required,
            },
        },
        RdiKind::Residential => SiteVerdict::Approved {
            address_class: AddressClass::RestrictedResidential,
            max_trailer_ft: req.required_trailer_ft,
            accessorials: AccessorialFlags {
                residential_delivery: true,
                liftgate_requested: req.liftgate_requested && req.ltl_eligible,
                limited_access_jobsite: false,
                delivery_appointment_required: true,
            },
        },
        RdiKind::Unknown => SiteVerdict::ManualVerificationRequired {
            reason: String::from("address RDI could not be confirmed as commercial or residential"),
        },
    }
}

fn evaluate_gated_site(req: &QualificationRequest, signals: &RawGeoSignals) -> SiteVerdict {
    let Some(gate) = &req.gate_override else {
        return SiteVerdict::NeedsGateOverride {
            hazards: copy_hazards(&signals.hazards),
        };
    };

    if !gate.has_unobstructed_service_gate || !gate.allows_53ft_semi {
        return SiteVerdict::FallbackOnly {
            reason: String::from("gated community restricts 53ft equipment or lacks clearance"),
            allowed_fallbacks: build_fallbacks(req.ltl_eligible),
        };
    }

    if gate.guard_or_gate_contact.trim().is_empty() || gate.vendor_hours.trim().is_empty() {
        return SiteVerdict::NeedsGateOverride {
            hazards: copy_hazards(&signals.hazards),
        };
    }

    SiteVerdict::Approved {
        address_class: AddressClass::GatedPrivate,
        max_trailer_ft: req.required_trailer_ft,
        accessorials: AccessorialFlags {
            residential_delivery: signals.rdi == RdiKind::Residential,
            liftgate_requested: req.liftgate_requested && req.ltl_eligible,
            limited_access_jobsite: true,
            delivery_appointment_required: true,
        },
    }
}

fn evaluate_construction_or_restricted(
    req: &QualificationRequest,
    signals: &RawGeoSignals,
) -> SiteVerdict {
    match &req.site_override {
        SiteOverrideInput::NoneProvided => SiteVerdict::NeedsConstructionOverride {
            hazards: copy_hazards(&signals.hazards),
        },
        SiteOverrideInput::ConfirmedFinishedResidential => SiteVerdict::FallbackOnly {
            reason: String::from(
                "finished residential dead-end, cul-de-sac, or restricted street without construction staging",
            ),
            allowed_fallbacks: build_fallbacks(req.ltl_eligible),
        },
        SiteOverrideInput::ActiveConstruction(override_info) => {
            if override_info.surface == GroundSurface::SoftDirtOrMud
                && override_info.turnaround != TurnaroundKind::ArterialCurbStaging
            {
                return SiteVerdict::FallbackOnly {
                    reason: String::from(
                        "soft dirt or mud ground surface cannot support heavy flatbed or boom equipment",
                    ),
                    allowed_fallbacks: build_fallbacks(req.ltl_eligible),
                };
            }

            if override_info.site_contact_phone.trim().is_empty()
                || override_info.gate_window.trim().is_empty()
            {
                return SiteVerdict::NeedsConstructionOverride {
                    hazards: copy_hazards(&signals.hazards),
                };
            }

            SiteVerdict::Approved {
                address_class: AddressClass::ActiveConstruction,
                max_trailer_ft: req.required_trailer_ft,
                accessorials: AccessorialFlags {
                    residential_delivery: signals.rdi == RdiKind::Residential,
                    liftgate_requested: false,
                    limited_access_jobsite: true,
                    delivery_appointment_required: true,
                },
            }
        }
    }
}

fn build_fallbacks(ltl_eligible: bool) -> Vec<FallbackOption> {
    let mut options = Vec::with_capacity(4);
    if ltl_eligible {
        options.push(FallbackOption::StraightBoxTruck26Only);
    }
    options.push(FallbackOption::LocalShuttlePartner);
    options.push(FallbackOption::ArterialStaging);
    options.push(FallbackOption::HoldAtTerminal);
    options
}

fn copy_hazards(hazards: &[RoadHazard]) -> Vec<RoadHazard> {
    let mut out = Vec::with_capacity(hazards.len());
    for &hazard in hazards {
        out.push(hazard);
    }
    out
}

#[cfg(test)]
mod tests {
    use freight_domain::site::{
        AddressClass, ConstructionOverride, FallbackOption, GateOverride, GroundSurface,
        RoadHazard, SiteVerdict, TurnaroundKind,
    };

    use super::{evaluate_site, QualificationRequest, SiteOverrideInput};
    use crate::port::{RawGeoSignals, RdiKind};

    fn base_request() -> QualificationRequest {
        QualificationRequest {
            required_trailer_ft: 53,
            ltl_eligible: false,
            liftgate_requested: false,
            appointment_required: true,
            site_override: SiteOverrideInput::NoneProvided,
            gate_override: None,
        }
    }

    #[test]
    fn florida_gated_community_requires_override_then_blocks_when_53ft_banned() {
        let signals = RawGeoSignals {
            rdi: RdiKind::Residential,
            parcel_is_hoa_or_private_road: true,
            parcel_is_under_construction: false,
            hazards: vec![RoadHazard::PrivateOrGatedRoad],
            source_degraded: false,
            fetched_at_unix_secs: 1_700_000_000,
        };

        let mut req = base_request();
        assert!(matches!(
            evaluate_site(&req, &signals),
            SiteVerdict::NeedsGateOverride { .. }
        ));

        req.gate_override = Some(GateOverride {
            has_unobstructed_service_gate: false,
            allows_53ft_semi: false,
            guard_or_gate_contact: String::from("561-555-0199"),
            vendor_hours: String::from("08:00-16:00"),
        });

        let verdict = evaluate_site(&req, &signals);
        assert!(matches!(verdict, SiteVerdict::FallbackOnly { .. }));
    }

    #[test]
    fn active_construction_blocks_soft_mud_without_arterial_staging() {
        let signals = RawGeoSignals {
            rdi: RdiKind::Residential,
            parcel_is_hoa_or_private_road: false,
            parcel_is_under_construction: true,
            hazards: vec![RoadHazard::DeadEnd, RoadHazard::UnpavedSurface],
            source_degraded: false,
            fetched_at_unix_secs: 1_700_000_000,
        };

        let mut req = base_request();
        req.site_override = SiteOverrideInput::ActiveConstruction(ConstructionOverride {
            turnaround: TurnaroundKind::CompactedPad,
            surface: GroundSurface::SoftDirtOrMud,
            site_contact_phone: String::from("248-555-0144"),
            gate_window: String::from("07:00-15:00"),
        });

        assert!(matches!(
            evaluate_site(&req, &signals),
            SiteVerdict::FallbackOnly { .. }
        ));
    }

    #[test]
    fn finished_residential_cul_de_sac_offers_no_box_truck_for_raw_slabs() {
        let signals = RawGeoSignals {
            rdi: RdiKind::Residential,
            parcel_is_hoa_or_private_road: false,
            parcel_is_under_construction: false,
            hazards: vec![RoadHazard::CulDeSac],
            source_degraded: false,
            fetched_at_unix_secs: 1_700_000_000,
        };

        let mut req = base_request();
        req.site_override = SiteOverrideInput::ConfirmedFinishedResidential;

        match evaluate_site(&req, &signals) {
            SiteVerdict::FallbackOnly {
                allowed_fallbacks, ..
            } => {
                assert!(!allowed_fallbacks.contains(&FallbackOption::StraightBoxTruck26Only));
                assert!(allowed_fallbacks.contains(&FallbackOption::HoldAtTerminal));
            }
            other => panic!("expected FallbackOnly, got {other:?}"),
        }
    }

    #[test]
    fn open_commercial_approves_cleanly_with_no_residential_accessorial() {
        let signals = RawGeoSignals {
            rdi: RdiKind::Commercial,
            parcel_is_hoa_or_private_road: false,
            parcel_is_under_construction: false,
            hazards: Vec::new(),
            source_degraded: false,
            fetched_at_unix_secs: 1_700_000_000,
        };

        let req = base_request();
        match evaluate_site(&req, &signals) {
            SiteVerdict::Approved {
                address_class,
                accessorials,
                ..
            } => {
                assert_eq!(address_class, AddressClass::OpenCommercial);
                assert!(!accessorials.residential_delivery);
            }
            other => panic!("expected Approved, got {other:?}"),
        }
    }

    #[test]
    fn degraded_upstream_falls_back_gracefully_instead_of_crashing() {
        let signals = RawGeoSignals {
            rdi: RdiKind::Unknown,
            parcel_is_hoa_or_private_road: false,
            parcel_is_under_construction: false,
            hazards: Vec::new(),
            source_degraded: true,
            fetched_at_unix_secs: 1_700_000_000,
        };

        let req = base_request();
        assert!(matches!(
            evaluate_site(&req, &signals),
            SiteVerdict::ManualVerificationRequired { .. }
        ));
    }
}