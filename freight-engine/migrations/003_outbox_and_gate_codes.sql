CREATE TABLE IF NOT EXISTS outbox_jobs (
    job_id UUID PRIMARY KEY,
    job_kind TEXT NOT NULL,
    payload_json JSONB NOT NULL,
    status TEXT NOT NULL DEFAULT 'PENDING',
    attempts INTEGER NOT NULL DEFAULT 0,
    max_attempts INTEGER NOT NULL DEFAULT 8,
    next_attempt_at_unix_secs BIGINT NOT NULL,
    last_error TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_outbox_jobs_due
    ON outbox_jobs (status, next_attempt_at_unix_secs)
    WHERE status = 'PENDING';

-- Sensitive HOA gate codes / site contacts isolated so they can be scrubbed
-- automatically once a shipment reaches Delivered.
CREATE TABLE IF NOT EXISTS shipment_gate_access (
    shipment_id UUID PRIMARY KEY,
    order_id UUID NOT NULL,
    site_or_gate_contact TEXT NOT NULL,
    gate_window TEXT NOT NULL,
    scrubbed_at TIMESTAMPTZ
);

GRANT SELECT, INSERT, UPDATE ON outbox_jobs TO freight_app;
GRANT SELECT, INSERT, UPDATE ON shipment_gate_access TO freight_app;
GRANT SELECT ON outbox_jobs, shipment_gate_access TO freight_readonly;