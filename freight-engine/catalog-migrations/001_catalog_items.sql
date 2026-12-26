CREATE EXTENSION IF NOT EXISTS pg_search;

CREATE TABLE IF NOT EXISTS public.catalog_items (
    id               BIGSERIAL PRIMARY KEY,
    sku              TEXT NOT NULL UNIQUE,
    name             TEXT NOT NULL,
    commodity_preset TEXT NOT NULL DEFAULT 'NaturalStone', -- 'NaturalStone', etc.
    handling_class   TEXT NOT NULL,                        -- 'SLAB_VERTICAL' | 'CRATED_FRAGILE' | 'BULK_RIGID'
    material_type    TEXT NOT NULL,                        -- 'Marble', 'Granite', 'Quartzite', 'Travertine'
    origin_region    TEXT NOT NULL,
    weight_lbs_unit  NUMERIC(8,2) NOT NULL,                -- lbs per sqft or unit
    description      TEXT NOT NULL,
    specs            JSONB NOT NULL DEFAULT '{}'::jsonb,   -- finish, thickness_cm, dimensions, etc.
    in_stock         BOOLEAN NOT NULL DEFAULT TRUE,
    updated_at       TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- ParadeDB v2 BM25 + filter index (updates transactionally on INSERT/UPDATE)
CREATE INDEX catalog_items_search_idx
ON public.catalog_items
USING paradedb (
    id,
    sku,
    name,
    commodity_preset,
    handling_class,
    material_type,
    origin_region,
    description,
    in_stock
);

-- Seed sample NaturalStone launch items
INSERT INTO public.catalog_items
    (sku, name, commodity_preset, handling_class, material_type, origin_region, weight_lbs_unit, description, specs)
VALUES
    ('NS-CAL-3CM', 'Calacatta Gold Slab', 'NaturalStone', 'SLAB_VERTICAL', 'Marble', 'Carrara, Italy', 18.50,
     'White marble slab with warm gold and grey veining; requires A-frame vertical air-ride transport.',
     '{"finish":"Polished","thickness_cm":3.0}'::jsonb),
    ('NS-TAJ-3CM', 'Taj Mahal Quartzite Slab', 'NaturalStone', 'SLAB_VERTICAL', 'Quartzite', 'Ceará, Brazil', 19.20,
     'Creamy beige natural quartzite slab with subtle gold veining; high density, air-ride recommended.',
     '{"finish":"Honed","thickness_cm":3.0}'::jsonb),
    ('NS-ABS-2CM', 'Absolute Black Granite Tile Crate', 'NaturalStone', 'CRATED_FRAGILE', 'Granite', 'Telangana, India', 12.80,
     'Precision-cut 24x24 honed black granite tiles packed in ISPM-15 fumigated wood crates.',
     '{"finish":"Honed","thickness_cm":2.0}'::jsonb),
    ('NS-TRA-5CM', 'Silver Travertine Paver Pallet', 'NaturalStone', 'BULK_RIGID', 'Travertine', 'Denizli, Turkey', 24.00,
     'Heavy exterior driveway pavers strapped on reinforced hardwood pallets for flatbed or bulk rigid delivery.',
     '{"finish":"Tumbled","thickness_cm":5.0}'::jsonb)
ON CONFLICT (sku) DO NOTHING;

-- Least-privilege roles (replace passwords via init-dev-secrets.ps1 / env)
DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'catalog_readonly') THEN
        CREATE ROLE catalog_readonly LOGIN PASSWORD 'dev_catalog_ro_change_me';
    END IF;
    IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'catalog_writer') THEN
        CREATE ROLE catalog_writer LOGIN PASSWORD 'dev_catalog_rw_change_me';
    END IF;
END $$;

REVOKE ALL ON SCHEMA public FROM PUBLIC;
GRANT USAGE ON SCHEMA public TO catalog_readonly, catalog_writer;

-- Search path: SELECT only
GRANT SELECT ON TABLE public.catalog_items TO catalog_readonly;

-- Write path: SELECT, INSERT, UPDATE only (NO DELETE)
GRANT SELECT, INSERT, UPDATE ON TABLE public.catalog_items TO catalog_writer;
GRANT USAGE, SELECT ON SEQUENCE public.catalog_items_id_seq TO catalog_writer;