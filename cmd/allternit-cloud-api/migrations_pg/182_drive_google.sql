-- Still-unapplied selected-file Drive. Private owner + signed tenant only.
CREATE TABLE drive_google_connections (
 user_id TEXT NOT NULL, tenant TEXT NOT NULL DEFAULT '', source_id UUID NOT NULL UNIQUE,
 generation UUID NOT NULL, sealed_tokens TEXT, account_id TEXT, account_label JSONB,
 next_refresh_at TIMESTAMPTZ NOT NULL DEFAULT now(), retry_at TIMESTAMPTZ,
 PRIMARY KEY(user_id,tenant)
);
CREATE TABLE drive_google_states (
 state_hash TEXT PRIMARY KEY, user_id TEXT NOT NULL, tenant TEXT NOT NULL,
 generation UUID NOT NULL, sealed_verifier TEXT NOT NULL, return_to TEXT NOT NULL,
 redirect_uri TEXT NOT NULL, expires_at TIMESTAMPTZ NOT NULL
);
CREATE INDEX drive_google_states_expiry ON drive_google_states(expires_at);
CREATE TABLE drive_google_files (
 id UUID PRIMARY KEY, user_id TEXT NOT NULL, tenant TEXT NOT NULL, generation UUID NOT NULL,
 google_id TEXT NOT NULL, name TEXT NOT NULL DEFAULT '', mime TEXT NOT NULL DEFAULT '',
 modified_at TEXT NOT NULL DEFAULT '', revision TEXT NOT NULL DEFAULT '', status TEXT NOT NULL DEFAULT 'pending', notice TEXT,
 text_body TEXT, text_hash TEXT, copy_id UUID, checked_at TIMESTAMPTZ,
 UNIQUE(user_id,tenant,google_id),
 CHECK(octet_length(text_body) <= 1048576)
);
CREATE INDEX drive_google_files_owner ON drive_google_files(user_id,tenant);
-- Write-ahead cleanup receipts survive disconnect/crash/R2 outage.
CREATE TABLE drive_google_cleanup (
 id UUID PRIMARY KEY, user_id TEXT NOT NULL, tenant TEXT NOT NULL, object_key TEXT,
 copy_id UUID, sealed_revoke TEXT, not_before TIMESTAMPTZ NOT NULL DEFAULT now(),
 attempts INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX drive_google_cleanup_due ON drive_google_cleanup(not_before);
