-- A hosted launch address grants no workspace access.
CREATE TABLE IF NOT EXISTS dl_app_links (
    workspace_id TEXT PRIMARY KEY REFERENCES dl_workspaces(id) ON DELETE CASCADE,
    slug TEXT NOT NULL UNIQUE CHECK (slug ~ '^crew-[0-9a-f]{32}$'),
    created_by TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS dl_invites_pending ON dl_invites(workspace_id, lower(email), created_at DESC) WHERE accepted_at IS NULL;
