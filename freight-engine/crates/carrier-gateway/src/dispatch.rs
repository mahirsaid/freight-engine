use std::fmt::Write;
use std::future::Future;

use freight_domain::cargo::FreightRequirements;
use freight_domain::checkout::{AuthorizedOrder, DispatchedShipment, DriverFairnessNotes};
use freight_domain::ids::{OrderId, QuoteId, ShipmentId};
use freight_domain::site::{AccessorialFlags, GroundSurface};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::CarrierError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DispatchRequest {
    pub quote_id: QuoteId,
    pub order_id: OrderId,
    pub carrier_code: String,
    pub origin_postal_code: String,
    pub destination_postal_code: String,
    pub total_gross_lbs: u32,
    pub requirements: FreightRequirements,
    pub accessorials: AccessorialFlags,
    pub formatted_driver_notes: String,
    pub bol_sha256_hex: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DispatchConfirmation {
    pub shipment_id: ShipmentId,
    pub pro_number: String,
    pub pickup_window: String,
}

pub trait DispatchPort: Send + Sync {
    fn book_shipment(
        &self,
        request: &DispatchRequest,
    ) -> impl Future<Output = Result<DispatchConfirmation, CarrierError>> + Send;
}

#[must_use]
pub fn format_driver_fairness_notes(
    notes: &DriverFairnessNotes,
    requirements: &FreightRequirements,
    accessorials: &AccessorialFlags,
) -> String {
    let surface_label = match notes.ground_surface {
        Some(GroundSurface::Paved) => "PAVED",
        Some(GroundSurface::CompactedGravel) => "COMPACTED_GRAVEL",
        Some(GroundSurface::SoftDirtOrMud) => "SOFT_DIRT_OR_MUD_WARNING",
        None => "UNSPECIFIED",
    };

    let mut out = String::with_capacity(256);
    let _ = write!(
        out,
        "EQUIPMENT={:?}; AIR_RIDE={}; A_FRAME={}; NO_CROSS_DOCK={}; TARP_ENCLOSED={}; \
         RESIDENTIAL={}; LIMITED_ACCESS={}; APPT_REQUIRED={}; LIFTGATE={}; \
         SURFACE={}; TURNAROUND={}; UNLOAD_GEAR={}; SITE_CONTACT={}; WINDOW={}",
        requirements.equipment,
        requirements.air_ride,
        requirements.a_frame_required,
        requirements.no_cross_dock,
        requirements.tarp_or_enclosed,
        accessorials.residential_delivery,
        accessorials.limited_access_jobsite,
        accessorials.delivery_appointment_required,
        accessorials.liftgate_requested,
        surface_label,
        notes.turnaround_notes.trim(),
        notes.unloading_equipment.trim(),
        notes.site_or_gate_contact.trim(),
        notes.delivery_window.trim(),
    );
    out
}

#[must_use]
pub fn compute_bol_sha256_hex(
    quote_id: QuoteId,
    order_id: OrderId,
    carrier_code: &str,
    origin_postal_code: &str,
    destination_postal_code: &str,
    total_gross_lbs: u32,
    formatted_driver_notes: &str,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(quote_id.0.as_bytes());
    hasher.update(order_id.0.as_bytes());
    hasher.update(carrier_code.as_bytes());
    hasher.update(origin_postal_code.as_bytes());
    hasher.update(destination_postal_code.as_bytes());
    hasher.update(total_gross_lbs.to_be_bytes());
    hasher.update(formatted_driver_notes.as_bytes());

    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for byte in digest {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

/// Typestate transition: consumes `AuthorizedOrder` and produces `DispatchedShipment`
/// only after carrier booking returns a PRO number and pickup window.
#[must_use]
pub fn finalize_dispatched_shipment(
    authorized: AuthorizedOrder,
    confirmation: DispatchConfirmation,
    bol_sha256_hex: String,
) -> DispatchedShipment {
    DispatchedShipment {
        quote_id: authorized.quote_id,
        order_id: authorized.order_id,
        payment_id: authorized.payment_id,
        shipment_id: confirmation.shipment_id,
        pro_number: confirmation.pro_number,
        pickup_window: confirmation.pickup_window,
        bol_sha256_hex,
    }
}

#[cfg(test)]
mod tests {
    use freight_domain::cargo::{EquipmentKind, FreightRequirements};
    use freight_domain::checkout::DriverFairnessNotes;
    use freight_domain::ids::{OrderId, QuoteId};
    use freight_domain::site::{AccessorialFlags, GroundSurface};

    use super::{compute_bol_sha256_hex, format_driver_fairness_notes};

    #[test]
    fn driver_notes_include_surface_and_unload_gear() {
        let notes = DriverFairnessNotes {
            turnaround_notes: String::from("Wide subdivision loop pad"),
            ground_surface: Some(GroundSurface::CompactedGravel),
            unloading_equipment: String::from("Slab boom forklift w/ scissor clamp"),
            site_or_gate_contact: String::from("248-555-0188"),
            delivery_window: String::from("08:00-11:00"),
        };
        let reqs = FreightRequirements {
            air_ride: true,
            a_frame_required: true,
            no_cross_dock: true,
            tarp_or_enclosed: true,
            equipment: EquipmentKind::AirRideConestogaOrFlatbed,
        };
        let acc = AccessorialFlags {
            residential_delivery: true,
            liftgate_requested: false,
            limited_access_jobsite: true,
            delivery_appointment_required: true,
        };

        let formatted = format_driver_fairness_notes(&notes, &reqs, &acc);
        assert!(formatted.contains("SURFACE=COMPACTED_GRAVEL"));
        assert!(formatted.contains("scissor clamp"));
        assert!(formatted.contains("NO_CROSS_DOCK=true"));
    }

    #[test]
    fn bol_sha256_is_deterministic_64_hex_chars() {
        let q = QuoteId::new_v4();
        let o = OrderId::new_v4();
        let hash_a = compute_bol_sha256_hex(q, o, "FXFE", "07102", "48009", 7_600, "NOTES");
        let hash_b = compute_bol_sha256_hex(q, o, "FXFE", "07102", "48009", 7_600, "NOTES");

        assert_eq!(hash_a.len(), 64);
        assert_eq!(hash_a, hash_b);
    }
}
