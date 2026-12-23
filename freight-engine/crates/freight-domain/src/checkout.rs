use serde::{Deserialize, Serialize};

use crate::ids::{OrderId, PaymentId, QuoteId, ShipmentId};
use crate::site::{AccessorialFlags, GroundSurface};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriverFairnessNotes {
    pub turnaround_notes: String,
    pub ground_surface: Option<GroundSurface>,
    pub unloading_equipment: String,
    pub site_or_gate_contact: String,
    pub delivery_window: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockedQuote {
    pub quote_id: QuoteId,
    pub total_cents: i64,
    pub total_gross_lbs: u32,
    pub expires_at_unix_secs: u64,
    pub carrier_code: String,
    pub accessorials: AccessorialFlags,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthorizedOrder {
    pub quote_id: QuoteId,
    pub order_id: OrderId,
    pub payment_id: PaymentId,
    pub authorized_cents: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DispatchedShipment {
    pub quote_id: QuoteId,
    pub order_id: OrderId,
    pub payment_id: PaymentId,
    pub shipment_id: ShipmentId,
    pub pro_number: String,
    pub pickup_window: String,
    pub bol_sha256_hex: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapturedShipment {
    pub order_id: OrderId,
    pub payment_id: PaymentId,
    pub shipment_id: ShipmentId,
    pub captured_cents: i64,
    pub pro_number: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoidedOrder {
    pub order_id: OrderId,
    pub payment_id: PaymentId,
    pub reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TrackingEventKind {
    PickupScheduled,
    PickedUp,
    TerminalTransfer,
    OutForDelivery,
    Delivered,
    ExceptionDelay,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum OrderCommand {
    RecordTrackingMilestone {
        shipment_id: ShipmentId,
        kind: TrackingEventKind,
        occurred_at_unix_secs: u64,
    },
    MarkDeliveryCompletedAndScrubGateCodes {
        shipment_id: ShipmentId,
        completed_at_unix_secs: u64,
    },
}
