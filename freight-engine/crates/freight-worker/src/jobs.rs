use std::future::Future;

use freight_domain::checkout::OrderCommand;
use freight_domain::ids::{OrderId, PaymentId, ShipmentId};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::WorkerError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum OutboxJobPayload {
    RetryPaymentCapture {
        payment_id: PaymentId,
        order_id: OrderId,
        idempotency_key: String,
    },
    ApplyOrderCommand {
        command: OrderCommand,
    },
}

impl OutboxJobPayload {
    #[must_use]
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::RetryPaymentCapture { .. } => "RETRY_PAYMENT_CAPTURE",
            Self::ApplyOrderCommand { .. } => "APPLY_ORDER_COMMAND",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimedOutboxJob {
    pub job_id: Uuid,
    pub payload: OutboxJobPayload,
    pub attempts: u32,
    pub max_attempts: u32,
}

pub trait OutboxStorePort: Send + Sync {
    fn enqueue(
        &self,
        payload: &OutboxJobPayload,
        run_at_unix_secs: u64,
    ) -> impl Future<Output = Result<Uuid, WorkerError>> + Send;

    fn claim_due_batch(
        &self,
        now_unix_secs: u64,
        limit: u16,
    ) -> impl Future<Output = Result<Vec<ClaimedOutboxJob>, WorkerError>> + Send;

    fn mark_completed(
        &self,
        job_id: Uuid,
    ) -> impl Future<Output = Result<(), WorkerError>> + Send;

    fn reschedule_or_dead_letter(
        &self,
        job_id: Uuid,
        next_attempt_unix_secs: u64,
        dead_letter: bool,
        error_msg: &str,
    ) -> impl Future<Output = Result<(), WorkerError>> + Send;
}

pub trait GateAccessPort: Send + Sync {
    fn scrub_gate_codes(
        &self,
        shipment_id: ShipmentId,
        completed_at_unix_secs: u64,
    ) -> impl Future<Output = Result<(), WorkerError>> + Send;
}

pub trait AuditSinkPort: Send + Sync {
    fn record_command_audit(
        &self,
        command: &OrderCommand,
    ) -> impl Future<Output = Result<(), WorkerError>> + Send;
}