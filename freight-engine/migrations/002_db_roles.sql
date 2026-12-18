-- NOTE: Rotate passwords before any non-local environment.
DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'freight_app') THEN
        CREATE ROLE freight_app LOGIN PASSWORD 'local_dev_app_change_me';
    END IF;
    IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'freight_readonly') THEN
        CREATE ROLE freight_readonly LOGIN PASSWORD 'local_dev_readonly_change_me';
    END IF;
END
$$;

GRANT USAGE ON SCHEMA public TO freight_app, freight_readonly;

GRANT SELECT, INSERT, UPDATE, DELETE ON
    geo_hazard_cache,
    quote_snapshots,
    postal_centroids,
    unloading_partners,
    webhook_event_ledger
TO freight_app;

-- Tamper-resistant append-only audit log: NO UPDATE, NO DELETE for runtime app.
GRANT INSERT ON shipment_audit_log TO freight_app;
GRANT USAGE, SELECT ON SEQUENCE shipment_audit_log_audit_id_seq TO freight_app;

GRANT SELECT ON ALL TABLES IN SCHEMA public TO freight_readonly;