-- Release history is separate from user-supplied artifact metadata. Revoking
-- an installation drops its leases without deleting private upload history.
CREATE TABLE IF NOT EXISTS private_app_releases (
    artifact_id TEXT NOT NULL REFERENCES artifacts(id) ON DELETE CASCADE,
    owner_id TEXT NOT NULL,
    version INTEGER NOT NULL,
    bundle_id TEXT NOT NULL REFERENCES app_bundles(id),
    PRIMARY KEY (artifact_id,version)
);
CREATE TABLE IF NOT EXISTS private_app_leases (
    host_id TEXT PRIMARY KEY CHECK(host_id ~ '^[a-f0-9]{32}$'),
    path_digest TEXT NOT NULL,
    artifact_id TEXT NOT NULL,
    version INTEGER NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL,
    FOREIGN KEY (artifact_id,version) REFERENCES private_app_releases(artifact_id,version) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS private_app_leases_expiry ON private_app_leases(expires_at);
CREATE INDEX IF NOT EXISTS personal_app_bytes ON artifact_storage(user_id) WHERE scope='personal';
