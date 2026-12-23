CREATE TABLE IF NOT EXISTS public.ops_settings (
    id                          SMALLINT PRIMARY KEY DEFAULT 1 CHECK (id = 1),
    quote_ttl_minutes           INTEGER NOT NULL DEFAULT 15 CHECK (quote_ttl_minutes BETWEEN 5 AND 120),
    strictest_item_inheritance  BOOLEAN NOT NULL DEFAULT TRUE,
    ltl_to_flatbed_cutoff_lbs   INTEGER NOT NULL DEFAULT 4000 CHECK (ltl_to_flatbed_cutoff_lbs BETWEEN 500 AND 15000),
    enable_parade_db_search     BOOLEAN NOT NULL DEFAULT FALSE,
    enable_puck_builder         BOOLEAN NOT NULL DEFAULT FALSE,
    enable_flagsmith_sync       BOOLEAN NOT NULL DEFAULT FALSE,
    updated_at                  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

INSERT INTO public.ops_settings (id) VALUES (1)
ON CONFLICT (id) DO NOTHING;

GRANT SELECT, INSERT, UPDATE ON TABLE public.ops_settings TO freight_app;