-- Operator-reviewed bindings for first-party tool access. No customer app
-- metadata, slug or name can nominate itself for a privileged connector.
CREATE TABLE IF NOT EXISTS dl_app_releases (
    workspace_id TEXT NOT NULL REFERENCES dl_workspaces(id) ON DELETE CASCADE,
    revision BIGINT GENERATED ALWAYS AS IDENTITY,
    artifact_id TEXT NOT NULL,
    version INTEGER NOT NULL,
    digest TEXT NOT NULL CHECK(digest ~ '^[0-9a-f]{64}$'),
    published_by TEXT NOT NULL,
    published_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY(workspace_id, revision),
    FOREIGN KEY(artifact_id,version) REFERENCES artifact_versions(artifact_id,version) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS dl_app_channels (
    workspace_id TEXT PRIMARY KEY REFERENCES dl_workspaces(id) ON DELETE CASCADE,
    revision BIGINT NOT NULL,
    guest_grant_sha256 TEXT UNIQUE CHECK(guest_grant_sha256 ~ '^[0-9a-f]{64}$'),
    FOREIGN KEY(workspace_id,revision) REFERENCES dl_app_releases(workspace_id,revision) ON DELETE CASCADE
);
CREATE OR REPLACE VIEW dl_active_apps AS
 SELECT c.workspace_id,c.revision,c.guest_grant_sha256,r.digest,v.body
 FROM dl_app_channels c
 JOIN dl_app_releases r USING (workspace_id,revision)
 JOIN dl_workspaces w ON w.id=c.workspace_id AND w.deleted_at IS NULL
 JOIN artifact_versions v ON (v.artifact_id,v.version)=(r.artifact_id,r.version)
 JOIN artifacts a ON a.id=v.artifact_id
 WHERE a.visibility='private' AND a.owner_id='system:hosted-delivery'
 AND v.body_format='text/html' AND v.sha256=r.digest
 AND octet_length(v.body) BETWEEN 1 AND 2097152;
