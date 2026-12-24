CREATE TABLE IF NOT EXISTS payment_provider_configs (
    provider_key     TEXT PRIMARY KEY,
    display_name     TEXT NOT NULL,
    base_url         TEXT NOT NULL,
    encrypted_secret BYTEA,
    nonce            BYTEA,
    secret_hint      TEXT,
    updated_by       TEXT NOT NULL DEFAULT 'admin',
    updated_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT chk_payment_secret_nonce_pair CHECK (
        (encrypted_secret IS NULL AND nonce IS NULL)
        OR (encrypted_secret IS NOT NULL AND nonce IS NOT NULL AND octet_length(nonce) = 12)
    )
);

GRANT SELECT, INSERT, UPDATE ON payment_provider_configs TO payment_app;
GRANT SELECT (provider_key, display_name, base_url, secret_hint, updated_by, updated_at)
    ON payment_provider_configs TO payment_readonly;