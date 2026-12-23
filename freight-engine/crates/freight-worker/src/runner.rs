use freight_domain::checkout::OrderCommand;
use freight_orchestrator::ports::PaymentClientPort;

use crate::error::WorkerError;
use crate::jobs::{AuditSinkPort, GateAccessPort, OutboxJobPayload, OutboxStorePort};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BatchStats {
    pub claimed: usize,
    pub completed: usize,
    pub rescheduled: usize,
    pub dead_lettered: usize,
}

/// Exponential backoff starting at 5s (`5s, 10s, 20s, 40s...`), capped at 300s.
#[must_use]
pub fn next_backoff_secs(attempt_number: u32) -> u64 {
    let shift = attempt_number.saturating_sub(1).min(6);
    let secs = 5_u64.saturating_mul(1_u64 << shift);
    secs.min(300)
}

pub async fn process_due_jobs<O, P, G, A>(
    outbox: &O,
    payments: &P,
    gate_access: &G,
    audit: &A,
    batch_limit: u16,
    now_unix_secs: u64,
) -> Result<BatchStats, WorkerError>
where
    O: OutboxStorePort,
    P: PaymentClientPort,
    G: GateAccessPort,
    A: AuditSinkPort,
{
    let due = outbox.claim_due_batch(now_unix_secs, batch_limit).await?;
    let mut stats = BatchStats {
        claimed: due.len(),
        ..BatchStats::default()
    };

    for job in due {
        let outcome = execute_job(&job.payload, payments, gate_access, audit).await;

        match outcome {
            Ok(()) => {
                outbox.mark_completed(job.job_id).await?;
                stats.completed += 1;
            }
            Err(err) => {
                let next_attempt_count = job.attempts.saturating_add(1);
                let is_dead = next_attempt_count >= job.max_attempts;
                let backoff = next_backoff_secs(next_attempt_count);
                let retry_at = now_unix_secs.saturating_add(backoff);
                let msg = err.to_string();

                if is_dead {
                    tracing::error!(
                        job_id = %job.job_id,
                        kind = job.payload.kind_name(),
                        attempts = next_attempt_count,
                        error = %msg,
                        "outbox job exhausted retries and moved to dead-letter"
                    );
                    stats.dead_lettered += 1;
                } else {
                    tracing::warn!(
                        job_id = %job.job_id,
                        kind = job.payload.kind_name(),
                        attempts = next_attempt_count,
                        retry_in_secs = backoff,
                        error = %msg,
                        "outbox job failed; rescheduling with backoff"
                    );
                    stats.rescheduled += 1;
                }

                outbox
                    .reschedule_or_dead_letter(job.job_id, retry_at, is_dead, &msg)
                    .await?;
            }
        }
    }

    Ok(stats)
}

async fn execute_job<P, G, A>(
    payload: &OutboxJobPayload,
    payments: &P,
    gate_access: &G,
    audit: &A,
) -> Result<(), WorkerError>
where
    P: PaymentClientPort,
    G: GateAccessPort,
    A: AuditSinkPort,
{
    match payload {
        OutboxJobPayload::RetryPaymentCapture {
            payment_id,
            order_id,
            idempotency_key,
        } => {
            payments
                .capture(*payment_id, *order_id, idempotency_key)
                .await?;
            Ok(())
        }
        OutboxJobPayload::ApplyOrderCommand { command } => match command {
            OrderCommand::RecordTrackingMilestone { .. } => {
                audit.record_command_audit(command).await
            }
            OrderCommand::MarkDeliveryCompletedAndScrubGateCodes {
                shipment_id,
                completed_at_unix_secs,
            } => {
                gate_access
                    .scrub_gate_codes(*shipment_id, *completed_at_unix_secs)
                    .await?;
                audit.record_command_audit(command).await
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use freight_domain::checkout::OrderCommand;
    use freight_domain::ids::{OrderId, PaymentId, ShipmentId};
    use freight_orchestrator::error::PaymentClientError;
    use freight_orchestrator::ports::{PaymentAuthRequest, PaymentAuthResult, PaymentClientPort};
    use uuid::Uuid;

    use super::{next_backoff_secs, process_due_jobs};
    use crate::error::WorkerError;
    use crate::jobs::{
        AuditSinkPort, ClaimedOutboxJob, GateAccessPort, OutboxJobPayload, OutboxStorePort,
    };

    struct MockOutbox {
        jobs: Mutex<Vec<ClaimedOutboxJob>>,
        completed: Arc<Mutex<Vec<Uuid>>>,
        dead_lettered: Arc<Mutex<Vec<Uuid>>>,
        rescheduled: Arc<Mutex<Vec<(Uuid, u64)>>>,
    }

    impl OutboxStorePort for MockOutbox {
        async fn enqueue(
            &self,
            _payload: &OutboxJobPayload,
            _run_at_unix_secs: u64,
        ) -> Result<Uuid, WorkerError> {
            Ok(Uuid::new_v4())
        }

        async fn claim_due_batch(
            &self,
            _now_unix_secs: u64,
            _limit: u16,
        ) -> Result<Vec<ClaimedOutboxJob>, WorkerError> {
            let mut guard = self.jobs.lock().map_err(|_| WorkerError::StoreFailure {
                detail: String::from("lock"),
            })?;
            Ok(std::mem::take(&mut *guard))
        }

        async fn mark_completed(&self, job_id: Uuid) -> Result<(), WorkerError> {
            if let Ok(mut guard) = self.completed.lock() {
                guard.push(job_id);
            }
            Ok(())
        }

        async fn reschedule_or_dead_letter(
            &self,
            job_id: Uuid,
            next_attempt_unix_secs: u64,
            dead_letter: bool,
            _error_msg: &str,
        ) -> Result<(), WorkerError> {
            if dead_letter {
                if let Ok(mut guard) = self.dead_lettered.lock() {
                    guard.push(job_id);
                }
            } else if let Ok(mut guard) = self.rescheduled.lock() {
                guard.push((job_id, next_attempt_unix_secs));
            }
            Ok(())
        }
    }

    struct MockPayments {
        fail_capture: bool,
    }

    impl PaymentClientPort for MockPayments {
        async fn authorize_hold(
            &self,
            req: &PaymentAuthRequest,
        ) -> Result<PaymentAuthResult, PaymentClientError> {
            Ok(PaymentAuthResult {
                payment_id: PaymentId::new_v4(),
                authorized_cents: req.amount_cents,
            })
        }

        async fn capture(
            &self,
            _payment_id: PaymentId,
            _order_id: OrderId,
            _idempotency_key: &str,
        ) -> Result<(), PaymentClientError> {
            if self.fail_capture {
                return Err(PaymentClientError::Unavailable {
                    detail: String::from("gateway timeout"),
                });
            }
            Ok(())
        }

        async fn void(
            &self,
            _payment_id: PaymentId,
            _order_id: OrderId,
            _reason: &str,
            _idempotency_key: &str,
        ) -> Result<(), PaymentClientError> {
            Ok(())
        }
    }

    struct MockGate {
        scrubbed: Arc<Mutex<Vec<ShipmentId>>>,
    }

    impl GateAccessPort for MockGate {
        async fn scrub_gate_codes(
            &self,
            shipment_id: ShipmentId,
            _completed_at_unix_secs: u64,
        ) -> Result<(), WorkerError> {
            if let Ok(mut guard) = self.scrubbed.lock() {
                guard.push(shipment_id);
            }
            Ok(())
        }
    }

    struct MockAudit {
        recorded: Arc<Mutex<usize>>,
    }

    impl AuditSinkPort for MockAudit {
        async fn record_command_audit(&self, _command: &OrderCommand) -> Result<(), WorkerError> {
            if let Ok(mut count) = self.recorded.lock() {
                *count += 1;
            }
            Ok(())
        }
    }

    #[test]
    fn exponential_backoff_caps_at_five_minutes() {
        assert_eq!(next_backoff_secs(1), 5);
        assert_eq!(next_backoff_secs(2), 10);
        assert_eq!(next_backoff_secs(3), 20);
        assert_eq!(next_backoff_secs(10), 300);
    }

    #[tokio::test]
    async fn capture_retry_and_delivered_gate_scrub_complete_cleanly() {
        let j1 = Uuid::new_v4();
        let j2 = Uuid::new_v4();
        let sid = ShipmentId::new_v4();

        let completed = Arc::new(Mutex::new(Vec::new()));
        let dead_lettered = Arc::new(Mutex::new(Vec::new()));
        let rescheduled = Arc::new(Mutex::new(Vec::new()));
        let scrubbed = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::new(Mutex::new(0));

        let outbox = MockOutbox {
            jobs: Mutex::new(vec![
                ClaimedOutboxJob {
                    job_id: j1,
                    payload: OutboxJobPayload::RetryPaymentCapture {
                        payment_id: PaymentId::new_v4(),
                        order_id: OrderId::new_v4(),
                        idempotency_key: String::from("cap:ord-1"),
                    },
                    attempts: 0,
                    max_attempts: 5,
                },
                ClaimedOutboxJob {
                    job_id: j2,
                    payload: OutboxJobPayload::ApplyOrderCommand {
                        command: OrderCommand::MarkDeliveryCompletedAndScrubGateCodes {
                            shipment_id: sid,
                            completed_at_unix_secs: 1_700_005_000,
                        },
                    },
                    attempts: 0,
                    max_attempts: 5,
                },
            ]),
            completed: Arc::clone(&completed),
            dead_lettered: Arc::clone(&dead_lettered),
            rescheduled: Arc::clone(&rescheduled),
        };

        let stats = match process_due_jobs(
            &outbox,
            &MockPayments {
                fail_capture: false,
            },
            &MockGate {
                scrubbed: Arc::clone(&scrubbed),
            },
            &MockAudit {
                recorded: Arc::clone(&recorded),
            },
            10,
            1_700_005_010,
        )
        .await
        {
            Ok(s) => s,
            Err(err) => panic!("worker batch failed: {err}"),
        };

        assert_eq!(stats.completed, 2);
        assert_eq!(stats.dead_lettered, 0);
        assert!(scrubbed.lock().is_ok_and(|g| g.contains(&sid)));
        assert!(recorded.lock().is_ok_and(|c| *c == 1));
    }

    #[tokio::test]
    async fn exhausted_capture_retries_move_to_dead_letter() {
        let j1 = Uuid::new_v4();
        let completed = Arc::new(Mutex::new(Vec::new()));
        let dead_lettered = Arc::new(Mutex::new(Vec::new()));
        let rescheduled = Arc::new(Mutex::new(Vec::new()));

        let outbox = MockOutbox {
            jobs: Mutex::new(vec![ClaimedOutboxJob {
                job_id: j1,
                payload: OutboxJobPayload::RetryPaymentCapture {
                    payment_id: PaymentId::new_v4(),
                    order_id: OrderId::new_v4(),
                    idempotency_key: String::from("cap:ord-9"),
                },
                attempts: 4,
                max_attempts: 5,
            }]),
            completed: Arc::clone(&completed),
            dead_lettered: Arc::clone(&dead_lettered),
            rescheduled: Arc::clone(&rescheduled),
        };

        let stats = match process_due_jobs(
            &outbox,
            &MockPayments { fail_capture: true },
            &MockGate {
                scrubbed: Arc::new(Mutex::new(Vec::new())),
            },
            &MockAudit {
                recorded: Arc::new(Mutex::new(0)),
            },
            10,
            1_700_005_010,
        )
        .await
        {
            Ok(s) => s,
            Err(err) => panic!("worker batch failed: {err}"),
        };

        assert_eq!(stats.dead_lettered, 1);
        assert!(dead_lettered.lock().is_ok_and(|g| g.contains(&j1)));
    }
}
