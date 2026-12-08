-- Spaces (beta), Projects redesign 12-08
-- (handoffs/projects-redesign-2026-12-07/CONTRACT.md section 2).
--
-- A team space is a shelf a group shares: everyone on it sees the projects and
-- artifacts placed there. Each person also has one implicit private space,
-- id "private", which has no row: a NULL space_id below means "the owner's
-- private space".
--
-- Lives in cloud-api beside G6's org sharing (migration 172): accounts, the
-- signed org claim and the read-only project summary all live here. A project
-- placed in a team space shows to its members as the same read-only summary G6
-- shares with an org (title, description, instructions, cover, owner name),
-- never threads or files. Computer projects push that summary the way they
-- push project_listings.
--
-- Space delete is a soft delete (trash kind "space", deleted_at); the hourly
-- purge in routes/spaces.rs hard-deletes rows 30 days later and sends the
-- items placed there back to their owners' private spaces. Erased with the
-- account (account_erase.rs).
--
-- Prod runs cloud-api with ALLTERNIT_SKIP_MIGRATIONS=1; deploy-contabo.sh
-- applies this with psql before the binary swap (ops_applied_migrations).
-- Additive only, every statement is re-runnable.
CREATE TABLE IF NOT EXISTS spaces (
    id             UUID PRIMARY KEY,
    owner_user_id  TEXT NOT NULL,
    name           TEXT NOT NULL,
    color          TEXT NOT NULL DEFAULT '#3b82f6',
    created_at     TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at     TIMESTAMPTZ NOT NULL DEFAULT now(),
    deleted_at     TIMESTAMPTZ,
    deleted_by     TEXT
);

CREATE INDEX IF NOT EXISTS idx_spaces_owner ON spaces (owner_user_id);
CREATE INDEX IF NOT EXISTS idx_spaces_deleted ON spaces (deleted_at) WHERE deleted_at IS NOT NULL;

CREATE TABLE IF NOT EXISTS space_members (
    space_id    UUID NOT NULL REFERENCES spaces (id) ON DELETE CASCADE,
    user_id     TEXT NOT NULL,
    role        TEXT NOT NULL DEFAULT 'member' CHECK (role IN ('owner', 'member')),
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (space_id, user_id)
);

CREATE INDEX IF NOT EXISTS idx_space_members_user ON space_members (user_id);

-- A folder groups artifacts inside one space. space_id NULL = the owner's
-- private space.
CREATE TABLE IF NOT EXISTS space_folders (
    id             UUID PRIMARY KEY,
    space_id       UUID REFERENCES spaces (id) ON DELETE CASCADE,
    owner_user_id  TEXT NOT NULL,
    name           TEXT NOT NULL,
    created_at     TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at     TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS idx_space_folders_space ON space_folders (space_id);
CREATE INDEX IF NOT EXISTS idx_space_folders_owner ON space_folders (owner_user_id) WHERE space_id IS NULL;

-- Where an item sits: one row per (owner, type, item), so an item is in one
-- space at a time. space_id NULL = back in the owner's private space (kept
-- only while it sits in a private folder). The summary columns are what
-- members see; never threads or files.
CREATE TABLE IF NOT EXISTS space_items (
    owner_user_id  TEXT NOT NULL,
    item_type      TEXT NOT NULL CHECK (item_type IN ('project', 'artifact')),
    item_id        TEXT NOT NULL,
    space_id       UUID REFERENCES spaces (id) ON DELETE CASCADE,
    folder_id      UUID REFERENCES space_folders (id) ON DELETE SET NULL,
    source         TEXT NOT NULL DEFAULT 'cloud' CHECK (source IN ('cloud', 'computer')),
    title          TEXT NOT NULL,
    description    TEXT,
    instructions   TEXT,
    cover          TEXT,
    color          TEXT,
    mode           TEXT,
    waiting_count  INTEGER,
    owner_name     TEXT,
    placed_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at     TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (owner_user_id, item_type, item_id)
);

CREATE INDEX IF NOT EXISTS idx_space_items_space ON space_items (space_id, item_type);
CREATE INDEX IF NOT EXISTS idx_space_items_item ON space_items (item_type, item_id);
