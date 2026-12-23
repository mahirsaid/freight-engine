use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AddressClass {
    OpenCommercial,
    ActiveConstruction,
    RestrictedResidential,
    GatedPrivate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GroundSurface {
    Paved,
    CompactedGravel,
    SoftDirtOrMud,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TurnaroundKind {
    PassThroughRoad,
    CompactedPad,
    ArterialCurbStaging,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RoadHazard {
    DeadEnd,
    CulDeSac,
    PrivateOrGatedRoad,
    LowClearance,
    WeightRestrictedBridge,
    SeasonalFrostLaw,
    UnpavedSurface,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FallbackOption {
    StraightBoxTruck26Only,
    LocalShuttlePartner,
    ArterialStaging,
    HoldAtTerminal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AccessorialFlags {
    pub residential_delivery: bool,
    pub liftgate_requested: bool,
    pub limited_access_jobsite: bool,
    pub delivery_appointment_required: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConstructionOverride {
    pub turnaround: TurnaroundKind,
    pub surface: GroundSurface,
    pub site_contact_phone: String,
    pub gate_window: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GateOverride {
    pub has_unobstructed_service_gate: bool,
    pub allows_53ft_semi: bool,
    pub guard_or_gate_contact: String,
    pub vendor_hours: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SiteVerdict {
    Approved {
        address_class: AddressClass,
        max_trailer_ft: u8,
        accessorials: AccessorialFlags,
    },
    NeedsConstructionOverride {
        hazards: Vec<RoadHazard>,
    },
    NeedsGateOverride {
        hazards: Vec<RoadHazard>,
    },
    FallbackOnly {
        reason: String,
        allowed_fallbacks: Vec<FallbackOption>,
    },
    ManualVerificationRequired {
        reason: String,
    },
}
