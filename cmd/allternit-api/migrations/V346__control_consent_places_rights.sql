-- V346: Control (handoffs/remote-access-ref-2026-12-15/PLAN.md section 3,
-- contract in openapi/app-v1.yaml, PR #3912). Consent grants with a hard end,
-- standing permissions (the menu-bar switches), places for every item kind,
-- per-place and per-device rights, role schedules, LAN facts for Wake-on-LAN,
-- wake targets and saved views.
--
-- One file for all Control lanes (A1-A4) so the number can't race. V-number:
-- origin/main tops at V345; no open PR carries an allternit-api migration
-- (checked 2026-12-16). Additive only: new tables, nullable columns, indexes.
-- See src/computer_control_lease.rs for grants and the input gate.

-- Control asks carry why, for how long, and what (scopes is a JSON list from
-- input | terminal | files | shared). `to_role` is set when the ask goes to a
-- role (org computers: 'place_admin') instead of one person.
ALTER TABLE computer_control_handoffs ADD COLUMN reason TEXT;
ALTER TABLE computer_control_handoffs ADD COLUMN duration_secs INTEGER;
ALTER TABLE computer_control_handoffs ADD COLUMN scopes TEXT;
ALTER TABLE computer_control_handoffs ADD COLUMN to_role TEXT;

-- One row per Allow. The lease (V189) stays the 120 s renewable lock; a grant
-- is the consent behind it, and lease renewal is capped at `ends_at`.
CREATE TABLE IF NOT EXISTS computer_control_grants (
    id            TEXT PRIMARY KEY,
    computer_id   TEXT NOT NULL,
    -- user | agent
    grantee_kind  TEXT NOT NULL,
    grantee_id    TEXT NOT NULL,
    grantee_label TEXT,
    granted_by    TEXT NOT NULL,
    handoff_id    TEXT,
    reason        TEXT NOT NULL DEFAULT '',
    -- JSON list from input | terminal | files.
    scopes        TEXT NOT NULL DEFAULT '[]',
    shared        INTEGER NOT NULL DEFAULT 0,
    starts_at     TEXT NOT NULL,
    ends_at       TEXT NOT NULL,
    revoked_at    TEXT,
    revoked_by    TEXT,
    -- Set once the grant's end is written to computer history ('expired',
    -- step A3 `control_routes::sweep_expired_grants`).
    expiry_logged INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_computer_control_grants_grantee
    ON computer_control_grants (computer_id, grantee_kind, grantee_id, ends_at);
CREATE INDEX IF NOT EXISTS idx_computer_control_grants_live
    ON computer_control_grants (computer_id, ends_at) WHERE revoked_at IS NULL;

-- The menu-bar switches. No row means the default: agents_may_use on,
-- remote_control_open off. subject_kind 'owner' (subject_id '') is the
-- owner's own switch; role/user rows are for A2.
CREATE TABLE IF NOT EXISTS computer_standing_permissions (
    computer_id  TEXT NOT NULL,
    subject_kind TEXT NOT NULL DEFAULT 'owner',
    subject_id   TEXT NOT NULL DEFAULT '',
    kind         TEXT NOT NULL CHECK (kind IN ('remote_control_open', 'agents_may_use')),
    enabled      INTEGER NOT NULL DEFAULT 1,
    updated_by   TEXT,
    updated_at   TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    PRIMARY KEY (computer_id, subject_kind, subject_id, kind)
);

-- Places are computer_groups (V136). Computers keep computers.group_id; bots,
-- phones, subs and tools join a place here.
CREATE TABLE IF NOT EXISTS control_place_items (
    place_id  TEXT NOT NULL REFERENCES computer_groups(id) ON DELETE CASCADE,
    item_kind TEXT NOT NULL,
    item_id   TEXT NOT NULL,
    added_by  TEXT,
    added_at  TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    PRIMARY KEY (place_id, item_kind, item_id)
);
CREATE INDEX IF NOT EXISTS idx_control_place_items_item ON control_place_items (item_kind, item_id);

-- Per-place rights of an rbac role. place_id NULL = all places.
CREATE TABLE IF NOT EXISTS control_role_rights (
    id          TEXT PRIMARY KEY,
    role_id     TEXT NOT NULL REFERENCES rbac_roles(id) ON DELETE CASCADE,
    place_id    TEXT REFERENCES computer_groups(id) ON DELETE CASCADE,
    kind        TEXT NOT NULL,
    level       TEXT NOT NULL CHECK (level IN ('view', 'full', 'custom')),
    custom_json TEXT,
    updated_at  TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_control_role_rights_unique
    ON control_role_rights (role_id, IFNULL(place_id, ''), kind);

-- Per-device rights; they override place rights.
CREATE TABLE IF NOT EXISTS control_device_rights (
    subject_kind TEXT NOT NULL CHECK (subject_kind IN ('role', 'user')),
    subject_id   TEXT NOT NULL,
    computer_id  TEXT NOT NULL,
    level        TEXT NOT NULL CHECK (level IN ('view', 'full', 'custom')),
    updated_at   TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    PRIMARY KEY (subject_kind, subject_id, computer_id)
);
CREATE INDEX IF NOT EXISTS idx_control_device_rights_computer ON control_device_rights (computer_id);

-- When a role's rights apply. Outside the window they drop to view.
-- days: JSON list of 0-6 (0 = Sunday); minutes from local midnight in tz.
CREATE TABLE IF NOT EXISTS control_role_schedules (
    role_id   TEXT PRIMARY KEY REFERENCES rbac_roles(id) ON DELETE CASCADE,
    days      TEXT NOT NULL DEFAULT '[0,1,2,3,4,5,6]',
    start_min INTEGER NOT NULL DEFAULT 0,
    end_min   INTEGER NOT NULL DEFAULT 1440,
    tz        TEXT NOT NULL DEFAULT 'UTC'
);

-- One person's own rights (PUT /control/people/{user_id}/rights, step A2).
-- They override the person's role rights at the same level (device, place,
-- all places). place_id NULL = all places of the org. Device rights for a
-- person live in control_device_rights (subject_kind 'user').
CREATE TABLE IF NOT EXISTS control_person_rights (
    id          TEXT PRIMARY KEY,
    org_id      TEXT NOT NULL,
    user_id     TEXT NOT NULL,
    place_id    TEXT REFERENCES computer_groups(id) ON DELETE CASCADE,
    kind        TEXT NOT NULL,
    level       TEXT NOT NULL CHECK (level IN ('view', 'full', 'custom')),
    custom_json TEXT,
    updated_at  TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_control_person_rights_unique
    ON control_person_rights (org_id, user_id, IFNULL(place_id, ''), kind);

-- When one person's own rights apply (same shape as control_role_schedules).
CREATE TABLE IF NOT EXISTS control_person_schedules (
    org_id    TEXT NOT NULL,
    user_id   TEXT NOT NULL,
    days      TEXT NOT NULL DEFAULT '[0,1,2,3,4,5,6]',
    start_min INTEGER NOT NULL DEFAULT 0,
    end_min   INTEGER NOT NULL DEFAULT 1440,
    tz        TEXT NOT NULL DEFAULT 'UTC',
    PRIMARY KEY (org_id, user_id)
);

-- LAN facts reported by heartbeat while a computer is online (Wake-on-LAN
-- picks a host with the same subnet and public IP).
ALTER TABLE computers ADD COLUMN lan_mac TEXT;
ALTER TABLE computers ADD COLUMN lan_subnet TEXT;
ALTER TABLE computers ADD COLUMN lan_public_ip TEXT;

-- Devices with no agent that can still be woken.
CREATE TABLE IF NOT EXISTS computer_wake_targets (
    id         TEXT PRIMARY KEY,
    place_id   TEXT NOT NULL REFERENCES computer_groups(id) ON DELETE CASCADE,
    name       TEXT NOT NULL,
    mac        TEXT NOT NULL,
    added_by   TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_computer_wake_targets_place ON computer_wake_targets (place_id);

CREATE TABLE IF NOT EXISTS control_saved_views (
    id            TEXT PRIMARY KEY,
    owner_user_id TEXT NOT NULL,
    org_id        TEXT,
    name          TEXT NOT NULL,
    filter_json   TEXT NOT NULL DEFAULT '{}',
    created_at    TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_control_saved_views_owner ON control_saved_views (owner_user_id);

-- Health samples for Control's Overview (step A3): every 5 minutes the
-- runtime adds how many counted computers were up to the half-hour slot of
-- their place ('place:<group id>') or, for computers in no place, of their
-- owner ('unplaced:<owner_type>:<owner_id>'). A slot's health is
-- online_sum / total_sum; a slot with no row is unknown. Kept for 2 days.
CREATE TABLE IF NOT EXISTS control_health_samples (
    scope_key  TEXT NOT NULL,
    -- Unix seconds, a multiple of 1800.
    slot_start INTEGER NOT NULL,
    online_sum INTEGER NOT NULL DEFAULT 0,
    total_sum  INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (scope_key, slot_start)
);
