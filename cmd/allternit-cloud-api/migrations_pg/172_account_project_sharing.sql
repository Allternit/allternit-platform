-- Project sharing in an organization (Projects gaps G6, plan decision 10;
-- handoffs/projects-vs-claude-2026-12-01/CONTRACT.md sections 6 and 7.2).
-- A person can show a project to their Clerk organization as a read-only
-- summary (title, description, instructions, cover, owner name) that
-- members can copy. Never threads or files.
--
-- Cloud-made projects keep the share on account_projects. Computer-made
-- projects have no account_projects row; their computer pushes a
-- project_listings row instead. org_id is always the owner's signed Clerk org
-- claim, never a request body. Erased with the account (account_erase.rs).
--
-- Prod runs cloud-api with ALLTERNIT_SKIP_MIGRATIONS=1, so the server never
-- applies this; deploy-contabo.sh applies it with psql before the binary swap
-- (ops_applied_migrations). Additive only, every statement is re-runnable.
ALTER TABLE account_projects ADD COLUMN IF NOT EXISTS visibility TEXT NOT NULL DEFAULT 'private' CHECK (visibility IN ('private', 'org'));
ALTER TABLE account_projects ADD COLUMN IF NOT EXISTS org_id TEXT;
ALTER TABLE account_projects ADD COLUMN IF NOT EXISTS owner_name TEXT;

CREATE INDEX IF NOT EXISTS idx_account_projects_org ON account_projects (org_id) WHERE visibility = 'org';

CREATE TABLE IF NOT EXISTS project_listings (
    user_id      TEXT NOT NULL,
    project_id   TEXT NOT NULL,
    org_id       TEXT,
    visibility   TEXT NOT NULL DEFAULT 'private' CHECK (visibility IN ('private', 'org')),
    title        TEXT NOT NULL,
    description  TEXT,
    instructions TEXT,
    cover        TEXT,
    owner_name   TEXT,
    updated_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (user_id, project_id)
);

CREATE INDEX IF NOT EXISTS idx_project_listings_org ON project_listings (org_id, visibility);
