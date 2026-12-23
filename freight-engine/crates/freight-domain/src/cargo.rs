use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CargoForm {
    /// Heavy quarry blocks, boulders, or massive rough-cut pieces.
    RawBlockOrBoulder,
    /// Broken-down, rugged stone stacked on rigid pallets (pavers, cobbles,
    /// flagstone, split-face walling stone, thick rugged veneer).
    PalletizedBulkStone,
    /// Large-format vertical stone slabs requiring A-frames and air-ride.
    FullSlab,
    /// Architectural cladding panels, facade stone, stair treads, cut countertops.
    ArchitecturalCladdingOrCutToSize,
    /// Boxed or crated stone tile, mosaics, and thin decorative stone.
    CratedTileOrMosaic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum HandlingClass {
    BulkRigid,
    SlabVertical,
    CratedFragile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PackagingKind {
    SteelAFrame,
    HardwoodAFrame,
    /// Vertical / edge-packed protective crate for cladding or cut-to-size panels.
    PaddedVerticalCrate,
    /// Horizontal flat-packed ISPM-15 wood crate.
    Ispm15HorizontalCrate,
    /// Strapped/banded rigid pallet, wire crate, or bulk bag for rugged stone.
    BandedRigidPallet,
    TimberDunnage,
    Unpackaged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DimensionsInches {
    pub length_in: u16,
    pub width_or_thickness_in: u16,
    pub height_in: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CartLine {
    pub line_id: u32,
    pub form: CargoForm,
    pub packaging: PackagingKind,
    pub quantity: u16,
    pub net_weight_lbs: u32,
    pub tare_weight_lbs: u32,
    pub max_piece: DimensionsInches,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EquipmentKind {
    HeavyFlatbedOrLowboy,
    AirRideConestogaOrFlatbed,
    AirRideDryVan,
    StraightBoxTruck26,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FreightRequirements {
    pub air_ride: bool,
    pub a_frame_required: bool,
    pub no_cross_dock: bool,
    pub tarp_or_enclosed: bool,
    pub equipment: EquipmentKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleProfile {
    pub max_highway_cargo_lbs: u32,
    pub max_box_truck_cargo_lbs: u32,
    pub max_ltl_crated_lbs: u32,
    pub max_ltl_piece_length_in: u16,
    pub max_ltl_piece_height_in: u16,
    pub default_steel_a_frame_tare_lbs: u32,
    pub default_hardwood_a_frame_tare_lbs: u32,
    pub default_padded_vertical_crate_tare_lbs: u32,
    pub default_ispm15_crate_tare_lbs: u32,
    pub default_timber_dunnage_tare_lbs: u32,
    pub default_banded_pallet_tare_lbs: u32,
    pub quote_ttl_secs: u64,
}

impl RuleProfile {
    pub const HEAVY_NATURAL_STONE: Self = Self {
        max_highway_cargo_lbs: 44_000,
        max_box_truck_cargo_lbs: 10_000,
        max_ltl_crated_lbs: 4_500,
        max_ltl_piece_length_in: 96,
        max_ltl_piece_height_in: 72,
        default_steel_a_frame_tare_lbs: 1_600,
        default_hardwood_a_frame_tare_lbs: 900,
        default_padded_vertical_crate_tare_lbs: 450,
        default_ispm15_crate_tare_lbs: 350,
        default_timber_dunnage_tare_lbs: 500,
        default_banded_pallet_tare_lbs: 75,
        quote_ttl_secs: 900,
    };
}

impl Default for RuleProfile {
    fn default() -> Self {
        Self::HEAVY_NATURAL_STONE
    }
}
