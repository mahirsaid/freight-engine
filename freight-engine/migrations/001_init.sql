CREATE EXTENSION IF NOT EXISTS postgis;

CREATE TABLE IF NOT EXISTS geo_hazard_cache (
    cache_key TEXT PRIMARY KEY,
    signals_json JSONB NOT NULL,
    expires_at_unix_secs BIGINT NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_geo_hazard_cache_expiry
    ON geo_hazard_cache (expires_at_unix_secs);

CREATE TABLE IF NOT EXISTS quote_snapshots (
    quote_id UUID PRIMARY KEY,
    snapshot_json JSONB NOT NULL,
    expires_at_unix_secs BIGINT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS postal_centroids (
    country_code TEXT NOT NULL,
    postal_code TEXT NOT NULL,
    centroid GEOGRAPHY(Point, 4326) NOT NULL,
    PRIMARY KEY (country_code, postal_code)
);

CREATE TABLE IF NOT EXISTS unloading_partners (
    partner_id UUID PRIMARY KEY,
    business_name TEXT NOT NULL,
    postal_code TEXT NOT NULL,
    country_code TEXT NOT NULL,
    capabilities JSONB NOT NULL,
    max_weight_lbs INTEGER NOT NULL,
    estimated_base_fee_cents BIGINT NOT NULL,
    verified_insurance BOOLEAN NOT NULL DEFAULT FALSE,
    location GEOGRAPHY(Point, 4326) NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_unloading_partners_geo
    ON unloading_partners USING GIST (location);

CREATE TABLE IF NOT EXISTS webhook_event_ledger (
    event_id TEXT PRIMARY KEY,
    claimed_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- Production DB role should have INSERT-only privileges on this table.
CREATE TABLE IF NOT EXISTS shipment_audit_log (
    audit_id BIGSERIAL PRIMARY KEY,
    order_id UUID,
    shipment_id UUID,
    event_kind TEXT NOT NULL,
    bol_sha256_hex TEXT,
    payload_json JSONB NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);