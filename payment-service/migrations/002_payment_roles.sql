DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'payment_app') THEN
        CREATE ROLE payment_app LOGIN PASSWORD 'local_dev_pay_app_change_me';
    END IF;
    IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'payment_readonly') THEN
        CREATE ROLE payment_readonly LOGIN PASSWORD 'local_dev_pay_ro_change_me';
    END IF;
END
$$;

GRANT USAGE ON SCHEMA public TO payment_app, payment_readonly;

-- Runtime app has NO DELETE permissions on payment records.
GRANT SELECT, INSERT, UPDATE ON payments, idempotency_records TO payment_app;
GRANT INSERT ON payment_audit_log TO payment_app;
GRANT USAGE, SELECT ON SEQUENCE payment_audit_log_audit_id_seq TO payment_app;

GRANT SELECT ON ALL TABLES IN SCHEMA public TO payment_readonly;