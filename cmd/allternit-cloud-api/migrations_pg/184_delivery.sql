-- Delivery crew (Allternit Apps), contract docs/contracts/CONTRACT-delivery-2026-12-11.md
-- sections 4, 14 and 15. Every dl_* table in one file (one lane owns the migration).
--
-- Tenancy is dl_workspaces + dl_members (owner / dispatcher / driver), not Spaces.
-- Customer details (name, phone, address) live only in dl_orders and are
-- scrubbed by the retention pass in routes/delivery/mod.rs
-- (`run_retention`, hourly from `start_retention_task`). dl_events payloads
-- carry ids, statuses and last-4 digits only, and the table is append-only:
-- the trigger below refuses UPDATE and DELETE unless the transaction set
-- `delivery.retention = 'on'`.
--
-- Prod runs cloud-api with ALLTERNIT_SKIP_MIGRATIONS=1; deploy-contabo.sh
-- applies this with psql before the binary swap (ops_applied_migrations).
-- Additive only, every statement is re-runnable.

-- 4.1 Workspace and people ---------------------------------------------------

CREATE TABLE IF NOT EXISTS dl_workspaces (
    id                      TEXT PRIMARY KEY,
    name                    TEXT NOT NULL,
    brand_name              TEXT NOT NULL,
    logo_url                TEXT,
    color_primary           TEXT NOT NULL DEFAULT '#1f2937',
    color_accent            TEXT NOT NULL DEFAULT '#2563eb',
    reply_phone             TEXT,
    tz                      TEXT NOT NULL DEFAULT 'America/Chicago',
    day_start_min           INT NOT NULL DEFAULT 480 CHECK (day_start_min BETWEEN 0 AND 1440),
    day_end_min             INT NOT NULL DEFAULT 1020 CHECK (day_end_min BETWEEN 0 AND 1440),
    slot_minutes            INT NOT NULL DEFAULT 120 CHECK (slot_minutes BETWEEN 30 AND 240),
    warehouse_name          TEXT NOT NULL DEFAULT '',
    warehouse_address       TEXT NOT NULL DEFAULT '',
    warehouse_lat           DOUBLE PRECISION,
    warehouse_lng           DOUBLE PRECISION,
    dump_address            TEXT,
    dump_lat                DOUBLE PRECISION,
    dump_lng                DOUBLE PRECISION,
    quiet_start_min         INT NOT NULL DEFAULT 1200 CHECK (quiet_start_min BETWEEN 0 AND 1440),
    quiet_end_min           INT NOT NULL DEFAULT 480 CHECK (quiet_end_min BETWEEN 0 AND 1440),
    sms_enabled             BOOLEAN NOT NULL DEFAULT false,
    max_texts_per_day       INT NOT NULL DEFAULT 60 CHECK (max_texts_per_day BETWEEN 1 AND 500),
    token_ttl_days          INT NOT NULL DEFAULT 14 CHECK (token_ttl_days BETWEEN 1 AND 90),
    retention_months        INT NOT NULL DEFAULT 24 CHECK (retention_months BETWEEN 6 AND 84),
    custom_domain           TEXT UNIQUE,
    clerk_org_id            TEXT,
    square_connection_alias TEXT,
    square_merchant_id      TEXT,
    square_location_id      TEXT,
    created_by              TEXT NOT NULL,
    created_at              TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at              TIMESTAMPTZ NOT NULL DEFAULT now(),
    deleted_at              TIMESTAMPTZ
);

CREATE TABLE IF NOT EXISTS dl_members (
    workspace_id TEXT NOT NULL REFERENCES dl_workspaces(id) ON DELETE CASCADE,
    user_id      TEXT NOT NULL,
    role         TEXT NOT NULL CHECK (role IN ('owner', 'dispatcher', 'driver')),
    display_name TEXT NOT NULL DEFAULT '',
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (workspace_id, user_id)
);
CREATE INDEX IF NOT EXISTS dl_members_user_idx ON dl_members (user_id);

CREATE TABLE IF NOT EXISTS dl_invites (
    id           TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL REFERENCES dl_workspaces(id) ON DELETE CASCADE,
    email        TEXT NOT NULL,
    role         TEXT NOT NULL CHECK (role IN ('owner', 'dispatcher', 'driver')),
    code_hash    BYTEA NOT NULL UNIQUE,
    expires_at   TIMESTAMPTZ NOT NULL,
    accepted_by  TEXT,
    accepted_at  TIMESTAMPTZ,
    created_by   TEXT NOT NULL,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS dl_sender_phones (
    id                  TEXT PRIMARY KEY,
    workspace_id        TEXT NOT NULL REFERENCES dl_workspaces(id) ON DELETE CASCADE,
    user_id             TEXT NOT NULL,
    device_id           TEXT NOT NULL,
    label               TEXT NOT NULL DEFAULT '',
    platform            TEXT NOT NULL DEFAULT 'android' CHECK (platform = 'android'),
    sim_subscription_id INT,
    active              BOOLEAN NOT NULL DEFAULT true,
    last_seen_at        TIMESTAMPTZ,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX IF NOT EXISTS dl_sender_phones_active_idx ON dl_sender_phones (workspace_id) WHERE active;

-- 4.2 Master data ------------------------------------------------------------

-- S8: one-time Android sender credential; never store its plaintext.
ALTER TABLE dl_sender_phones ADD COLUMN IF NOT EXISTS credential_hash TEXT;
ALTER TABLE dl_sender_phones ADD COLUMN IF NOT EXISTS credential_created_at TIMESTAMPTZ;
ALTER TABLE dl_sender_phones ADD COLUMN IF NOT EXISTS credential_revoked_at TIMESTAMPTZ;
CREATE UNIQUE INDEX IF NOT EXISTS dl_sender_credential_hash_idx ON dl_sender_phones(credential_hash)
    WHERE credential_hash IS NOT NULL;

CREATE TABLE IF NOT EXISTS dl_trucks (
    id             TEXT PRIMARY KEY,
    workspace_id   TEXT NOT NULL REFERENCES dl_workspaces(id) ON DELETE CASCADE,
    name           TEXT NOT NULL,
    capacity_units NUMERIC(8,2) NOT NULL DEFAULT 0,
    skills         TEXT[] NOT NULL DEFAULT '{}',
    active         BOOLEAN NOT NULL DEFAULT true,
    created_at     TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS dl_trucks_ws_idx ON dl_trucks (workspace_id);

CREATE TABLE IF NOT EXISTS dl_stores (
    id           TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL REFERENCES dl_workspaces(id) ON DELETE CASCADE,
    name         TEXT NOT NULL,
    address      TEXT NOT NULL DEFAULT '',
    lat          DOUBLE PRECISION,
    lng          DOUBLE PRECISION,
    notes        TEXT,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS dl_stores_ws_idx ON dl_stores (workspace_id);

CREATE TABLE IF NOT EXISTS dl_reps (
    id           TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL REFERENCES dl_workspaces(id) ON DELETE CASCADE,
    store_id     TEXT REFERENCES dl_stores(id) ON DELETE SET NULL,
    name         TEXT NOT NULL,
    phone        TEXT,
    opted_out_at TIMESTAMPTZ,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS dl_reps_ws_idx ON dl_reps (workspace_id);

CREATE TABLE IF NOT EXISTS dl_photos (
    id           TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL REFERENCES dl_workspaces(id) ON DELETE CASCADE,
    kind         TEXT NOT NULL CHECK (kind IN ('intake', 'proof', 'signature')),
    mime         TEXT NOT NULL CHECK (mime IN ('image/jpeg', 'image/png')),
    bytes        BYTEA NOT NULL CHECK (octet_length(bytes) <= 8388608),
    sha256       TEXT NOT NULL,
    created_by   TEXT NOT NULL,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at   TIMESTAMPTZ
);
CREATE INDEX IF NOT EXISTS dl_photos_expires_idx ON dl_photos (expires_at) WHERE expires_at IS NOT NULL;

CREATE TABLE IF NOT EXISTS dl_order_types (
    id           TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL REFERENCES dl_workspaces(id) ON DELETE CASCADE,
    key          TEXT NOT NULL CHECK (key ~ '^[a-z_]{2,30}$'),
    label        TEXT NOT NULL,
    flow         JSONB NOT NULL,
    triggers     JSONB NOT NULL DEFAULT '[]',
    stops        JSONB NOT NULL DEFAULT '{}',
    required     JSONB NOT NULL DEFAULT '{}',
    steps        JSONB NOT NULL DEFAULT '[]',
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (workspace_id, key)
);

-- 4.3 Orders -----------------------------------------------------------------

CREATE TABLE IF NOT EXISTS dl_orders (
    id              TEXT PRIMARY KEY,
    workspace_id    TEXT NOT NULL REFERENCES dl_workspaces(id) ON DELETE CASCADE,
    type_id         TEXT NOT NULL REFERENCES dl_order_types(id),
    order_no        TEXT NOT NULL DEFAULT '',
    store_id        TEXT REFERENCES dl_stores(id) ON DELETE SET NULL,
    rep_id          TEXT REFERENCES dl_reps(id) ON DELETE SET NULL,
    status          TEXT NOT NULL DEFAULT 'draft'
                    CHECK (status IN ('draft', 'received', 'booked', 'picked_up', 'en_route', 'delivered', 'cancelled')),
    revision        INT NOT NULL DEFAULT 1,
    photo_id        TEXT,
    extraction      JSONB,
    confidence      JSONB,
    customer_name   TEXT,
    customer_phone  TEXT,
    opted_out_at    TIMESTAMPTZ,
    address_text    TEXT,
    lat             DOUBLE PRECISION,
    lng             DOUBLE PRECISION,
    geocode_status  TEXT NOT NULL DEFAULT 'none' CHECK (geocode_status IN ('none', 'pending', 'ok', 'failed', 'manual')),
    ready_at        TIMESTAMPTZ,
    pickup_location TEXT,
    transfer        BOOLEAN NOT NULL DEFAULT false,
    window_start    TIMESTAMPTZ,
    window_end      TIMESTAMPTZ,
    booked_date     DATE,
    truck_id        TEXT REFERENCES dl_trucks(id) ON DELETE SET NULL,
    price_cents     INT CHECK (price_cents IS NULL OR price_cents >= 0),
    tax_note        TEXT,
    payment_status  TEXT NOT NULL DEFAULT 'none' CHECK (payment_status IN ('none', 'link_sent', 'paid', 'refunded')),
    square_link_id  TEXT,
    notes           TEXT,
    created_by      TEXT NOT NULL,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    delivered_at    TIMESTAMPTZ,
    cancelled_at    TIMESTAMPTZ,
    anonymized_at   TIMESTAMPTZ
);
CREATE INDEX IF NOT EXISTS dl_orders_status_idx ON dl_orders (workspace_id, status, booked_date);
CREATE INDEX IF NOT EXISTS dl_orders_phone_idx ON dl_orders (workspace_id, customer_phone);
CREATE INDEX IF NOT EXISTS dl_orders_truck_idx ON dl_orders (workspace_id, truck_id, booked_date);
CREATE UNIQUE INDEX IF NOT EXISTS dl_orders_order_no_idx
    ON dl_orders (workspace_id, COALESCE(store_id, ''), order_no)
    WHERE status <> 'cancelled' AND order_no <> '';

-- Search index (trigram). pg_trgm may be missing or not creatable by the
-- app role; then search falls back to a sequential ILIKE, nothing fails.
DO $$
BEGIN
    BEGIN
        CREATE EXTENSION IF NOT EXISTS pg_trgm;
    EXCEPTION WHEN OTHERS THEN
        RAISE NOTICE 'pg_trgm not available: dl_orders search runs without the trigram index';
    END;
    IF EXISTS (SELECT 1 FROM pg_extension WHERE extname = 'pg_trgm') THEN
        EXECUTE 'CREATE INDEX IF NOT EXISTS dl_orders_search_idx ON dl_orders '
             || 'USING GIN (lower(order_no || '' '' || coalesce(customer_name, '''')) gin_trgm_ops)';
    END IF;
END $$;

CREATE TABLE IF NOT EXISTS dl_items (
    id           TEXT PRIMARY KEY,
    order_id     TEXT NOT NULL REFERENCES dl_orders(id) ON DELETE CASCADE,
    sku          TEXT NOT NULL DEFAULT '',
    description  TEXT NOT NULL DEFAULT '',
    qty          INT NOT NULL DEFAULT 1 CHECK (qty > 0),
    size_units   NUMERIC(8,2),
    is_removal   BOOLEAN NOT NULL DEFAULT false,
    removal_text TEXT,
    dump_run     BOOLEAN NOT NULL DEFAULT false,
    position     INT NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS dl_items_order_idx ON dl_items (order_id, position);

-- 4.4 Routes and stops -------------------------------------------------------

CREATE TABLE IF NOT EXISTS dl_routes (
    id             TEXT PRIMARY KEY,
    workspace_id   TEXT NOT NULL REFERENCES dl_workspaces(id) ON DELETE CASCADE,
    date           DATE NOT NULL,
    truck_id       TEXT NOT NULL REFERENCES dl_trucks(id),
    driver_ids     TEXT[] NOT NULL DEFAULT '{}',
    status         TEXT NOT NULL DEFAULT 'draft' CHECK (status IN ('draft', 'published', 'started', 'done', 'cancelled')),
    revision       INT NOT NULL DEFAULT 1,
    vroom_request  JSONB,
    vroom_solution JSONB,
    optimized_at   TIMESTAMPTZ,
    started_at     TIMESTAMPTZ,
    finished_at    TIMESTAMPTZ,
    created_by     TEXT NOT NULL,
    created_at     TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (workspace_id, date, truck_id)
);
CREATE INDEX IF NOT EXISTS dl_routes_drivers_idx ON dl_routes USING GIN (driver_ids);

CREATE TABLE IF NOT EXISTS dl_route_revisions (
    route_id       TEXT NOT NULL REFERENCES dl_routes(id) ON DELETE CASCADE,
    revision       INT NOT NULL,
    vroom_solution JSONB,
    created_by     TEXT NOT NULL,
    created_at     TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (route_id, revision)
);

CREATE TABLE IF NOT EXISTS dl_stops (
    id                 TEXT PRIMARY KEY,
    route_id           TEXT NOT NULL REFERENCES dl_routes(id) ON DELETE CASCADE,
    order_id           TEXT NOT NULL REFERENCES dl_orders(id) ON DELETE CASCADE,
    kind               TEXT NOT NULL CHECK (kind IN ('pickup', 'delivery', 'removal', 'dump')),
    seq                INT NOT NULL DEFAULT 0,
    locked             BOOLEAN NOT NULL DEFAULT false,
    revision           INT NOT NULL DEFAULT 1,
    window_start       TIMESTAMPTZ,
    window_end         TIMESTAMPTZ,
    eta                TIMESTAMPTZ,
    planned_duration_s INT NOT NULL DEFAULT 600,
    status             TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'en_route', 'arrived', 'done', 'skipped')),
    started_at         TIMESTAMPTZ,
    arrived_at         TIMESTAMPTZ,
    done_at            TIMESTAMPTZ,
    photo_ids          TEXT[] NOT NULL DEFAULT '{}',
    signature_photo_id TEXT,
    UNIQUE (route_id, order_id, kind)
);
CREATE INDEX IF NOT EXISTS dl_stops_order_idx ON dl_stops (order_id);
-- Only one stop per route is en_route at a time (contract 5.5).
CREATE UNIQUE INDEX IF NOT EXISTS dl_stops_one_en_route_idx ON dl_stops (route_id) WHERE status = 'en_route';

CREATE TABLE IF NOT EXISTS dl_attempts (
    id                     TEXT PRIMARY KEY,
    order_id               TEXT NOT NULL REFERENCES dl_orders(id) ON DELETE CASCADE,
    stop_id                TEXT REFERENCES dl_stops(id) ON DELETE SET NULL,
    at                     TIMESTAMPTZ NOT NULL DEFAULT now(),
    reason                 TEXT NOT NULL CHECK (reason IN ('no_answer', 'not_home', 'refused', 'damaged', 'access', 'wrong_address', 'reschedule_requested', 'other')),
    outcome                TEXT NOT NULL CHECK (outcome IN ('rescheduled', 'returned', 'cancelled', 'left_safe')),
    rescheduled_for_start  TIMESTAMPTZ,
    rescheduled_for_end    TIMESTAMPTZ,
    safe_place             TEXT,
    calls_made             INT NOT NULL DEFAULT 0,
    notes                  TEXT,
    decided_by             TEXT NOT NULL,
    photo_id               TEXT
);
CREATE INDEX IF NOT EXISTS dl_attempts_order_idx ON dl_attempts (order_id);

CREATE TABLE IF NOT EXISTS dl_pings (
    route_id   TEXT NOT NULL REFERENCES dl_routes(id) ON DELETE CASCADE,
    stop_id    TEXT NOT NULL,
    user_id    TEXT NOT NULL,
    lat        DOUBLE PRECISION NOT NULL,
    lng        DOUBLE PRECISION NOT NULL,
    accuracy_m INT NOT NULL DEFAULT 0,
    at         TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (route_id, at)
);
CREATE INDEX IF NOT EXISTS dl_pings_at_idx ON dl_pings (at);

-- 4.5 Events, texts, tokens, money -------------------------------------------

CREATE TABLE IF NOT EXISTS dl_events (
    id           BIGSERIAL PRIMARY KEY,
    workspace_id TEXT NOT NULL,
    order_id     TEXT,
    route_id     TEXT,
    actor        TEXT NOT NULL,
    kind         TEXT NOT NULL,
    payload      JSONB NOT NULL DEFAULT '{}',
    public       BOOLEAN NOT NULL DEFAULT false,
    at           TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS dl_events_order_idx ON dl_events (order_id, at);
CREATE INDEX IF NOT EXISTS dl_events_ws_idx ON dl_events (workspace_id, at);

CREATE OR REPLACE FUNCTION dl_events_append_only() RETURNS trigger AS $$
BEGIN
    IF current_setting('delivery.retention', true) = 'on' THEN
        IF TG_OP = 'DELETE' THEN
            RETURN OLD;
        END IF;
        RETURN NEW;
    END IF;
    RAISE EXCEPTION 'dl_events is append-only';
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS dl_events_no_update ON dl_events;
CREATE TRIGGER dl_events_no_update BEFORE UPDATE ON dl_events
    FOR EACH ROW EXECUTE FUNCTION dl_events_append_only();
DROP TRIGGER IF EXISTS dl_events_no_delete ON dl_events;
CREATE TRIGGER dl_events_no_delete BEFORE DELETE ON dl_events
    FOR EACH ROW EXECUTE FUNCTION dl_events_append_only();

CREATE TABLE IF NOT EXISTS dl_templates (
    id          TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL REFERENCES dl_workspaces(id) ON DELETE CASCADE,
    kind        TEXT NOT NULL CHECK (kind IN ('received', 'booked', 'picked_up', 'on_the_way', 'delivered', 'rep_confirm', 'update')),
    version     INT NOT NULL,
    body        TEXT NOT NULL,
    enabled     BOOLEAN NOT NULL DEFAULT true,
    approved_by TEXT NOT NULL,
    approved_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (workspace_id, kind, version)
);

CREATE TABLE IF NOT EXISTS dl_messages (
    id               TEXT PRIMARY KEY,
    workspace_id     TEXT NOT NULL REFERENCES dl_workspaces(id) ON DELETE CASCADE,
    order_id         TEXT NOT NULL REFERENCES dl_orders(id) ON DELETE CASCADE,
    kind             TEXT NOT NULL CHECK (kind IN ('received', 'booked', 'picked_up', 'on_the_way', 'delivered', 'rep_confirm', 'update')),
    to_role          TEXT NOT NULL CHECK (to_role IN ('customer', 'rep')),
    to_e164          TEXT,
    to_last4         TEXT NOT NULL,
    template_version INT NOT NULL,
    body             TEXT,
    body_hash        TEXT NOT NULL,
    status           TEXT NOT NULL DEFAULT 'held'
                     CHECK (status IN ('held', 'queued', 'sending', 'submitted', 'failed', 'expired', 'denied', 'cancelled', 'unknown')),
    surface          TEXT,
    approved_by      TEXT,
    approved_at      TIMESTAMPTZ,
    expires_at       TIMESTAMPTZ NOT NULL,
    sender_phone_id  TEXT,
    claimed_at       TIMESTAMPTZ,
    outcome          JSONB,
    created_by       TEXT NOT NULL,
    created_at       TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at       TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS dl_messages_status_idx ON dl_messages (workspace_id, status, expires_at);
CREATE UNIQUE INDEX IF NOT EXISTS dl_messages_live_idx ON dl_messages (order_id, kind)
    WHERE kind <> 'update' AND status IN ('held', 'queued', 'sending', 'submitted', 'unknown');

CREATE TABLE IF NOT EXISTS dl_optouts (
    workspace_id TEXT NOT NULL REFERENCES dl_workspaces(id) ON DELETE CASCADE,
    phone_e164   TEXT NOT NULL,
    at           TIMESTAMPTZ NOT NULL DEFAULT now(),
    source       TEXT NOT NULL CHECK (source IN ('inbound_stop', 'manual')),
    cleared_at   TIMESTAMPTZ,
    PRIMARY KEY (workspace_id, phone_e164)
);

CREATE TABLE IF NOT EXISTS dl_tokens (
    id           TEXT PRIMARY KEY,
    order_id     TEXT NOT NULL REFERENCES dl_orders(id) ON DELETE CASCADE,
    token_hash   BYTEA NOT NULL UNIQUE,
    expires_at   TIMESTAMPTZ NOT NULL,
    revoked_at   TIMESTAMPTZ,
    last_seen_at TIMESTAMPTZ,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);
-- S4 amendment to the still-unmerged migration: encrypted bearer recovery
-- for approved text templates. NULL preserves legacy hash-only tokens.
ALTER TABLE dl_tokens ADD COLUMN IF NOT EXISTS token_encrypted TEXT;
CREATE UNIQUE INDEX IF NOT EXISTS dl_tokens_live_idx ON dl_tokens (order_id) WHERE revoked_at IS NULL;

CREATE TABLE IF NOT EXISTS dl_requests (
    id              TEXT PRIMARY KEY,
    order_id        TEXT NOT NULL REFERENCES dl_orders(id) ON DELETE CASCADE,
    kind            TEXT NOT NULL CHECK (kind IN ('reschedule', 'call')),
    note            TEXT CHECK (note IS NULL OR char_length(note) <= 300),
    preferred_start TIMESTAMPTZ,
    preferred_end   TIMESTAMPTZ,
    status          TEXT NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'handled')),
    handled_by      TEXT,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS dl_requests_order_idx ON dl_requests (order_id, status);

CREATE TABLE IF NOT EXISTS dl_customer_push (
    id         TEXT PRIMARY KEY,
    order_id   TEXT NOT NULL REFERENCES dl_orders(id) ON DELETE CASCADE,
    endpoint   TEXT NOT NULL,
    p256dh     TEXT NOT NULL,
    auth       TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    deleted_at TIMESTAMPTZ
);
CREATE INDEX IF NOT EXISTS dl_customer_push_order_idx ON dl_customer_push (order_id);

CREATE TABLE IF NOT EXISTS dl_payment_links (
    id              TEXT PRIMARY KEY,
    order_id        TEXT NOT NULL REFERENCES dl_orders(id) ON DELETE CASCADE,
    square_link_id  TEXT NOT NULL,
    square_order_id TEXT,
    url             TEXT NOT NULL,
    amount_cents    INT NOT NULL CHECK (amount_cents > 0),
    status          TEXT NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'paid', 'expired', 'canceled')),
    created_by      TEXT NOT NULL,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    paid_at         TIMESTAMPTZ
);
CREATE INDEX IF NOT EXISTS dl_payment_links_order_idx ON dl_payment_links (order_id);
CREATE INDEX IF NOT EXISTS dl_payment_links_square_order_idx ON dl_payment_links (square_order_id);

CREATE TABLE IF NOT EXISTS dl_webhook_events (
    event_id    TEXT PRIMARY KEY,
    received_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
