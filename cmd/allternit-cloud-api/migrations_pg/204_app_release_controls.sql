-- Keep V203's UNIQUE(artifact_id,version), which existing leases reference.
-- Older folders have no implicit access. Reinstall after a permission review.
ALTER TABLE private_app_releases
    ADD COLUMN IF NOT EXISTS grants JSONB NOT NULL DEFAULT '[]'::jsonb
    CHECK(jsonb_typeof(grants)='array');
ALTER TABLE private_app_releases DROP CONSTRAINT IF EXISTS private_app_releases_pkey;
ALTER TABLE private_app_releases ADD PRIMARY KEY(artifact_id,version);

-- app_sessions already holds app-origin login tokens (migration 162).
-- Do not overload its identity, timeouts, or key space for agent controls.
CREATE TABLE IF NOT EXISTS app_agent_sessions (
    id TEXT PRIMARY KEY,
    artifact_id TEXT NOT NULL REFERENCES artifacts(id) ON DELETE CASCADE,
    viewer TEXT NOT NULL,
    version INTEGER NOT NULL,
    mode TEXT NOT NULL DEFAULT 'watch' CHECK (mode IN ('watch','ask','auto')),
    stopped BOOLEAN NOT NULL DEFAULT false,
    daily_limit INTEGER NOT NULL DEFAULT 0 CHECK (daily_limit BETWEEN 0 AND 100),
    UNIQUE(artifact_id,viewer,version)
);
CREATE TABLE IF NOT EXISTS app_agent_receipts (
    seq BIGSERIAL PRIMARY KEY,
    session_id TEXT NOT NULL REFERENCES app_agent_sessions(id) ON DELETE CASCADE,
    request_key TEXT NOT NULL,
    operation TEXT NOT NULL,
    target TEXT NOT NULL,
    state TEXT NOT NULL DEFAULT 'reserved',
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE(session_id,request_key)
);
CREATE INDEX IF NOT EXISTS app_agent_activity ON app_agent_receipts(session_id, created_at DESC);
