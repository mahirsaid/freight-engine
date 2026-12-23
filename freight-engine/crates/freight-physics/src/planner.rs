use freight_domain::cargo::{
    CargoForm, CartLine, DimensionsInches, EquipmentKind, FreightRequirements, HandlingClass,
    PackagingKind, RuleProfile,
};
use freight_domain::error::DomainError;
use serde::{Deserialize, Serialize};

use crate::error::PhysicsError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShipmentPlan {
    pub plan_index: u16,
    pub lines: Vec<CartLine>,
    pub derived_handling: HandlingClass,
    pub total_net_lbs: u32,
    pub total_tare_lbs: u32,
    pub total_gross_lbs: u32,
    pub max_piece: DimensionsInches,
    pub requirements: FreightRequirements,
    pub ltl_eligible: bool,
    pub overweight_permit_required: bool,
}

#[derive(Debug, Clone, Copy)]
struct EvaluatedLine {
    line: CartLine,
    handling: HandlingClass,
    resolved_tare_lbs: u32,
    gross_lbs: u32,
}

pub fn plan_shipments(
    cart: &[CartLine],
    rules: &RuleProfile,
) -> Result<Vec<ShipmentPlan>, PhysicsError> {
    if cart.is_empty() {
        return Err(PhysicsError::EmptyCart);
    }

    let mut bulk_lines = Vec::new();
    let mut fragile_lines = Vec::new();

    for &line in cart {
        validate_line(&line)?;
        let handling = classify_line(&line, rules)?;
        let resolved_tare_lbs = resolve_tare_lbs(&line, rules)?;
        let gross_lbs = line.net_weight_lbs.checked_add(resolved_tare_lbs).ok_or(
            PhysicsError::WeightOverflow {
                line_id: line.line_id,
            },
        )?;

        let evaluated = EvaluatedLine {
            line,
            handling,
            resolved_tare_lbs,
            gross_lbs,
        };

        match handling {
            HandlingClass::BulkRigid => bulk_lines.push(evaluated),
            HandlingClass::SlabVertical | HandlingClass::CratedFragile => {
                fragile_lines.push(evaluated);
            }
        }
    }

    let mut plans = Vec::new();
    pack_group(&bulk_lines, true, rules, &mut plans)?;
    pack_group(&fragile_lines, false, rules, &mut plans)?;

    Ok(plans)
}

fn validate_line(line: &CartLine) -> Result<(), DomainError> {
    if line.quantity == 0 {
        return Err(DomainError::ZeroQuantity {
            line_id: line.line_id,
        });
    }
    if line.net_weight_lbs == 0 {
        return Err(DomainError::InvalidWeight {
            line_id: line.line_id,
            net_weight_lbs: line.net_weight_lbs,
        });
    }
    if line.max_piece.length_in == 0
        || line.max_piece.width_or_thickness_in == 0
        || line.max_piece.height_in == 0
    {
        return Err(DomainError::InvalidDimension {
            line_id: line.line_id,
        });
    }
    Ok(())
}

/// Deterministically classifies industry cargo forms + packaging into
/// shipping handling classes, rejecting unsafe packaging mismatches upfront.
fn classify_line(line: &CartLine, rules: &RuleProfile) -> Result<HandlingClass, PhysicsError> {
    match (line.form, line.packaging) {
        (
            CargoForm::RawBlockOrBoulder,
            PackagingKind::TimberDunnage | PackagingKind::Unpackaged,
        )
        | (
            CargoForm::PalletizedBulkStone,
            PackagingKind::BandedRigidPallet
            | PackagingKind::TimberDunnage
            | PackagingKind::Ispm15HorizontalCrate,
        ) => Ok(HandlingClass::BulkRigid),

        (CargoForm::FullSlab, PackagingKind::SteelAFrame | PackagingKind::HardwoodAFrame) => {
            Ok(HandlingClass::SlabVertical)
        }

        (
            CargoForm::ArchitecturalCladdingOrCutToSize,
            PackagingKind::SteelAFrame | PackagingKind::HardwoodAFrame,
        ) => Ok(HandlingClass::SlabVertical),

        (
            CargoForm::ArchitecturalCladdingOrCutToSize,
            PackagingKind::PaddedVerticalCrate | PackagingKind::Ispm15HorizontalCrate,
        ) => {
            let exceeds_ltl_dim = line.max_piece.length_in > rules.max_ltl_piece_length_in
                || line.max_piece.height_in > rules.max_ltl_piece_height_in;
            if exceeds_ltl_dim {
                Ok(HandlingClass::SlabVertical)
            } else {
                Ok(HandlingClass::CratedFragile)
            }
        }

        (
            CargoForm::CratedTileOrMosaic,
            PackagingKind::Ispm15HorizontalCrate | PackagingKind::BandedRigidPallet,
        ) => Ok(HandlingClass::CratedFragile),

        _ => Err(PhysicsError::IncompatiblePackaging {
            line_id: line.line_id,
            form: line.form,
            packaging: line.packaging,
        }),
    }
}

fn resolve_tare_lbs(line: &CartLine, rules: &RuleProfile) -> Result<u32, PhysicsError> {
    if line.tare_weight_lbs > 0 {
        return Ok(line.tare_weight_lbs);
    }

    let qty = u32::from(line.quantity);
    let default_tare = match line.packaging {
        PackagingKind::SteelAFrame => rules.default_steel_a_frame_tare_lbs,
        PackagingKind::HardwoodAFrame => rules.default_hardwood_a_frame_tare_lbs,
        PackagingKind::TimberDunnage => rules.default_timber_dunnage_tare_lbs,
        PackagingKind::PaddedVerticalCrate => rules
            .default_padded_vertical_crate_tare_lbs
            .checked_mul(qty)
            .ok_or(PhysicsError::WeightOverflow {
                line_id: line.line_id,
            })?,
        PackagingKind::Ispm15HorizontalCrate => rules
            .default_ispm15_crate_tare_lbs
            .checked_mul(qty)
            .ok_or(PhysicsError::WeightOverflow {
                line_id: line.line_id,
            })?,
        PackagingKind::BandedRigidPallet => rules
            .default_banded_pallet_tare_lbs
            .checked_mul(qty)
            .ok_or(PhysicsError::WeightOverflow {
            line_id: line.line_id,
        })?,
        PackagingKind::Unpackaged => 0,
    };

    Ok(default_tare)
}

fn pack_group(
    group: &[EvaluatedLine],
    is_bulk_group: bool,
    rules: &RuleProfile,
    out_plans: &mut Vec<ShipmentPlan>,
) -> Result<(), PhysicsError> {
    if group.is_empty() {
        return Ok(());
    }

    let mut current_items: Vec<EvaluatedLine> = Vec::new();
    let mut current_net: u32 = 0;
    let mut current_tare: u32 = 0;
    let mut current_gross: u32 = 0;
    let mut current_max = DimensionsInches {
        length_in: 0,
        width_or_thickness_in: 0,
        height_in: 0,
    };

    for &item in group {
        if item.gross_lbs > rules.max_highway_cargo_lbs {
            if !is_bulk_group {
                return Err(PhysicsError::SingleFragileLineExceedsLimit {
                    line_id: item.line.line_id,
                    gross_lbs: item.gross_lbs,
                    max_lbs: rules.max_highway_cargo_lbs,
                });
            }

            if !current_items.is_empty() {
                flush_plan(
                    &mut current_items,
                    current_net,
                    current_tare,
                    current_gross,
                    current_max,
                    rules,
                    out_plans,
                );
                current_net = 0;
                current_tare = 0;
                current_gross = 0;
                current_max = DimensionsInches {
                    length_in: 0,
                    width_or_thickness_in: 0,
                    height_in: 0,
                };
            }

            let mut single = vec![item];
            flush_plan(
                &mut single,
                item.line.net_weight_lbs,
                item.resolved_tare_lbs,
                item.gross_lbs,
                item.line.max_piece,
                rules,
                out_plans,
            );
            continue;
        }

        let next_gross =
            current_gross
                .checked_add(item.gross_lbs)
                .ok_or(PhysicsError::WeightOverflow {
                    line_id: item.line.line_id,
                })?;

        if !current_items.is_empty() && next_gross > rules.max_highway_cargo_lbs {
            flush_plan(
                &mut current_items,
                current_net,
                current_tare,
                current_gross,
                current_max,
                rules,
                out_plans,
            );
            current_net = 0;
            current_tare = 0;
            current_gross = 0;
            current_max = DimensionsInches {
                length_in: 0,
                width_or_thickness_in: 0,
                height_in: 0,
            };
        }

        current_net = current_net.checked_add(item.line.net_weight_lbs).ok_or(
            PhysicsError::WeightOverflow {
                line_id: item.line.line_id,
            },
        )?;
        current_tare = current_tare.checked_add(item.resolved_tare_lbs).ok_or(
            PhysicsError::WeightOverflow {
                line_id: item.line.line_id,
            },
        )?;
        current_gross =
            current_gross
                .checked_add(item.gross_lbs)
                .ok_or(PhysicsError::WeightOverflow {
                    line_id: item.line.line_id,
                })?;
        current_max = DimensionsInches {
            length_in: current_max.length_in.max(item.line.max_piece.length_in),
            width_or_thickness_in: current_max
                .width_or_thickness_in
                .max(item.line.max_piece.width_or_thickness_in),
            height_in: current_max.height_in.max(item.line.max_piece.height_in),
        };
        current_items.push(item);
    }

    if !current_items.is_empty() {
        flush_plan(
            &mut current_items,
            current_net,
            current_tare,
            current_gross,
            current_max,
            rules,
            out_plans,
        );
    }

    Ok(())
}

fn flush_plan(
    items: &mut Vec<EvaluatedLine>,
    total_net_lbs: u32,
    total_tare_lbs: u32,
    total_gross_lbs: u32,
    max_piece: DimensionsInches,
    rules: &RuleProfile,
    out_plans: &mut Vec<ShipmentPlan>,
) {
    let (derived_handling, requirements, ltl_eligible) =
        derive_requirements(items, total_gross_lbs, max_piece, rules);
    let plan_index = u16::try_from(out_plans.len()).unwrap_or(u16::MAX);
    let overweight_permit_required = total_gross_lbs > rules.max_highway_cargo_lbs;

    let mut lines = Vec::with_capacity(items.len());
    for item in items.iter() {
        lines.push(item.line);
    }
    items.clear();

    out_plans.push(ShipmentPlan {
        plan_index,
        lines,
        derived_handling,
        total_net_lbs,
        total_tare_lbs,
        total_gross_lbs,
        max_piece,
        requirements,
        ltl_eligible,
        overweight_permit_required,
    });
}

fn derive_requirements(
    items: &[EvaluatedLine],
    total_gross_lbs: u32,
    max_piece: DimensionsInches,
    rules: &RuleProfile,
) -> (HandlingClass, FreightRequirements, bool) {
    let mut has_slab = false;
    let mut has_crated = false;

    for item in items {
        match item.handling {
            HandlingClass::BulkRigid => {}
            HandlingClass::SlabVertical => has_slab = true,
            HandlingClass::CratedFragile => has_crated = true,
        }
    }

    if has_slab {
        return (
            HandlingClass::SlabVertical,
            FreightRequirements {
                air_ride: true,
                a_frame_required: true,
                no_cross_dock: true,
                tarp_or_enclosed: true,
                equipment: EquipmentKind::AirRideConestogaOrFlatbed,
            },
            false,
        );
    }

    if has_crated {
        let within_ltl_cutoff = total_gross_lbs <= rules.max_ltl_crated_lbs
            && max_piece.length_in <= rules.max_ltl_piece_length_in
            && max_piece.height_in <= rules.max_ltl_piece_height_in;

        let equipment = if within_ltl_cutoff {
            EquipmentKind::AirRideDryVan
        } else {
            EquipmentKind::AirRideConestogaOrFlatbed
        };

        return (
            HandlingClass::CratedFragile,
            FreightRequirements {
                air_ride: true,
                a_frame_required: false,
                no_cross_dock: !within_ltl_cutoff,
                tarp_or_enclosed: true,
                equipment,
            },
            within_ltl_cutoff,
        );
    }

    (
        HandlingClass::BulkRigid,
        FreightRequirements {
            air_ride: false,
            a_frame_required: false,
            no_cross_dock: false,
            tarp_or_enclosed: false,
            equipment: EquipmentKind::HeavyFlatbedOrLowboy,
        },
        false,
    )
}

#[cfg(test)]
mod tests {
    use freight_domain::cargo::{
        CargoForm, CartLine, DimensionsInches, EquipmentKind, HandlingClass, PackagingKind,
        RuleProfile,
    };

    use super::plan_shipments;
    use crate::error::PhysicsError;

    #[test]
    fn rugged_palletized_veneer_and_pavers_route_as_bulk_rigid() {
        let rules = RuleProfile::default();
        let cart = [CartLine {
            line_id: 1,
            form: CargoForm::PalletizedBulkStone,
            packaging: PackagingKind::BandedRigidPallet,
            quantity: 4,
            net_weight_lbs: 12_000,
            tare_weight_lbs: 0,
            max_piece: DimensionsInches {
                length_in: 48,
                width_or_thickness_in: 40,
                height_in: 36,
            },
        }];

        let plans = match plan_shipments(&cart, &rules) {
            Ok(p) => p,
            Err(err) => panic!("expected valid bulk palletized plan: {err}"),
        };

        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].derived_handling, HandlingClass::BulkRigid);
        assert_eq!(plans[0].total_gross_lbs, 12_300);
        assert_eq!(
            plans[0].requirements.equipment,
            EquipmentKind::HeavyFlatbedOrLowboy
        );
    }

    #[test]
    fn architectural_cladding_in_padded_vertical_crate_gets_air_ride_and_enclosure() {
        let rules = RuleProfile::default();
        let cart = [CartLine {
            line_id: 2,
            form: CargoForm::ArchitecturalCladdingOrCutToSize,
            packaging: PackagingKind::PaddedVerticalCrate,
            quantity: 2,
            net_weight_lbs: 3_200,
            tare_weight_lbs: 0,
            max_piece: DimensionsInches {
                length_in: 60,
                width_or_thickness_in: 2,
                height_in: 36,
            },
        }];

        let plans = match plan_shipments(&cart, &rules) {
            Ok(p) => p,
            Err(err) => panic!("expected valid cladding plan: {err}"),
        };

        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].derived_handling, HandlingClass::CratedFragile);
        assert!(plans[0].requirements.air_ride);
        assert!(plans[0].requirements.tarp_or_enclosed);
        assert!(plans[0].ltl_eligible);
    }

    #[test]
    fn rejects_unpackaged_architectural_cladding_before_quoting() {
        let rules = RuleProfile::default();
        let cart = [CartLine {
            line_id: 3,
            form: CargoForm::ArchitecturalCladdingOrCutToSize,
            packaging: PackagingKind::Unpackaged,
            quantity: 10,
            net_weight_lbs: 4_000,
            tare_weight_lbs: 0,
            max_piece: DimensionsInches {
                length_in: 48,
                width_or_thickness_in: 2,
                height_in: 24,
            },
        }];

        assert!(matches!(
            plan_shipments(&cart, &rules),
            Err(PhysicsError::IncompatiblePackaging { .. })
        ));
    }
}
