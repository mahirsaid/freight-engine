use freight_domain::checkout::{OrderCommand, TrackingEventKind};
use freight_domain::ids::ShipmentId;
use serde::{Deserialize, Serialize};

use crate::error::CarrierError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawTrackingWebhook {
    pub shipment_id: ShipmentId,
    pub external_tracking_ref: String,
    pub status_code: String,
    pub occurred_at_unix_secs: u64,
    pub predicted_eta_unix_secs: Option<u64>,
    pub terminal_location: Option<String>,
}

/// Converts inbound tracking webhook events into deferred `OrderCommand`s
/// so webhook handlers emit auditable state changes without mutating shared
/// state mid-stream.
pub fn normalize_tracking_webhook(
    event: &RawTrackingWebhook,
) -> Result<Vec<OrderCommand>, CarrierError> {
    let kind = match event.status_code.as_str() {
        "PICKUP_SCHEDULED" => TrackingEventKind::PickupScheduled,
        "PICKED_UP" | "IN_TRANSIT" => TrackingEventKind::PickedUp,
        "TERMINAL_TRANSFER" | "AT_TERMINAL" => TrackingEventKind::TerminalTransfer,
        "OUT_FOR_DELIVERY" => TrackingEventKind::OutForDelivery,
        "DELIVERED" => TrackingEventKind::Delivered,
        "EXCEPTION" | "DELAY" => TrackingEventKind::ExceptionDelay,
        other => {
            return Err(CarrierError::UnknownTrackingStatus {
                status_code: String::from(other),
            });
        }
    };

    let mut commands = vec![OrderCommand::RecordTrackingMilestone {
        shipment_id: event.shipment_id,
        kind,
        occurred_at_unix_secs: event.occurred_at_unix_secs,
    }];

    if kind == TrackingEventKind::Delivered {
        commands.push(OrderCommand::MarkDeliveryCompletedAndScrubGateCodes {
            shipment_id: event.shipment_id,
            completed_at_unix_secs: event.occurred_at_unix_secs,
        });
    }

    Ok(commands)
}

#[cfg(test)]
mod tests {
    use freight_domain::checkout::{OrderCommand, TrackingEventKind};
    use freight_domain::ids::ShipmentId;

    use super::{normalize_tracking_webhook, RawTrackingWebhook};

    #[test]
    fn delivered_event_emits_milestone_and_gate_code_scrub_command() {
        let sid = ShipmentId::new_v4();
        let webhook = RawTrackingWebhook {
            shipment_id: sid,
            external_tracking_ref: String::from("P44-99182"),
            status_code: String::from("DELIVERED"),
            occurred_at_unix_secs: 1_700_005_000,
            predicted_eta_unix_secs: None,
            terminal_location: Some(String::from("Detroit, MI")),
        };

        let cmds = match normalize_tracking_webhook(&webhook) {
            Ok(c) => c,
            Err(err) => panic!("expected normalized commands: {err}"),
        };

        assert_eq!(cmds.len(), 2);
        assert!(matches!(
            cmds[0],
            OrderCommand::RecordTrackingMilestone {
                kind: TrackingEventKind::Delivered,
                ..
            }
        ));
        assert!(matches!(
            cmds[1],
            OrderCommand::MarkDeliveryCompletedAndScrubGateCodes { .. }
        ));
    }
}
