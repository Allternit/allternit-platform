-- Allternit Apps bundles (contract allternit-apps-contract/1, §2.1, step B1). Additive only.
-- Content-addressed blobs. Bytes live in R2 at bucket allternit-user-files (user_files.rs BUCKET),
-- key bundles/sha256/<hash>. Rows are shared across owners; ownership for quota is in app_blob_owners.
CREATE TABLE IF NOT EXISTS app_blobs (
  sha256       TEXT PRIMARY KEY CHECK (sha256 ~ '^[0-9a-f]{64}$'),
  size_bytes   BIGINT NOT NULL CHECK (size_bytes >= 0),
  r2_key       TEXT NOT NULL,
  verified_at  TIMESTAMPTZ,                       -- set when commit confirmed the object exists with this size
  orphaned_at  TIMESTAMPTZ,                       -- set when no bundle file references it; swept after 7 days
  created_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Quota rows: a blob counts only against owners who uploaded it. Installs add no rows.
CREATE TABLE IF NOT EXISTS app_blob_owners (
  sha256      TEXT NOT NULL REFERENCES app_blobs(sha256),
  owner_id    TEXT NOT NULL,
  size_bytes  BIGINT NOT NULL,
  created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
  PRIMARY KEY (sha256, owner_id)
);
CREATE INDEX IF NOT EXISTS app_blob_owners_owner_idx ON app_blob_owners(owner_id);

CREATE TABLE IF NOT EXISTS app_bundles (
  id               TEXT PRIMARY KEY,               -- 'bnd_' + 16 hex; also the /r/<release> path segment
  owner_id         TEXT NOT NULL,
  state            TEXT NOT NULL DEFAULT 'open' CHECK (state IN ('open', 'committed', 'deleted')),
  entry            TEXT NOT NULL,                  -- path of the entry HTML, e.g. 'index.html'
  total_bytes      BIGINT NOT NULL DEFAULT 0,
  file_count       INTEGER NOT NULL DEFAULT 0,
  manifest_sha256  TEXT,                           -- sha256 of the canonical manifest JSON (§4.1)
  source_bundle_id TEXT,                           -- set on an install copy: the bundle it was copied from
  staff            BOOLEAN NOT NULL DEFAULT false, -- catalog upload: per-file cap and quota exempt
  upload_fingerprint TEXT,                         -- sorted file declarations, entry and staff flag
  expires_at       TIMESTAMPTZ,                    -- open bundles: now() + 24 h, then swept
  created_at       TIMESTAMPTZ NOT NULL DEFAULT now(),
  committed_at     TIMESTAMPTZ
);
CREATE INDEX IF NOT EXISTS app_bundles_owner_idx ON app_bundles(owner_id, created_at DESC);
CREATE INDEX IF NOT EXISTS app_bundles_open_expiry_idx ON app_bundles(expires_at) WHERE state = 'open';

CREATE TABLE IF NOT EXISTS app_bundle_files (
  bundle_id   TEXT NOT NULL REFERENCES app_bundles(id) ON DELETE CASCADE,
  path        TEXT NOT NULL,                       -- relative, '/' separators, no '..', no leading '/', max 512 bytes
  sha256      TEXT NOT NULL REFERENCES app_blobs(sha256),
  size_bytes  BIGINT NOT NULL,
  mime        TEXT NOT NULL,
  PRIMARY KEY (bundle_id, path)
);
CREATE INDEX IF NOT EXISTS app_bundle_files_sha_idx ON app_bundle_files(sha256);

-- One stable origin per app copy. host_id is the 32-hex label under *.allternitusercontent.com.
CREATE TABLE IF NOT EXISTS app_bundle_hosts (
  host_id            TEXT PRIMARY KEY CHECK (host_id ~ '^[0-9a-f]{32}$'),   -- 128 random bits, never derived from an id
  artifact_id        TEXT NOT NULL UNIQUE REFERENCES artifacts(id) ON DELETE CASCADE,
  owner_id           TEXT NOT NULL,
  current_bundle_id  TEXT NOT NULL REFERENCES app_bundles(id),
  current_version    INTEGER NOT NULL,             -- artifact_versions.version the bundle belongs to
  created_at         TIMESTAMPTZ NOT NULL DEFAULT now(),
  revoked_at         TIMESTAMPTZ                  -- host stops serving (404); a new host_id is minted on re-enable
);
CREATE INDEX IF NOT EXISTS app_bundles_retry_idx ON app_bundles(owner_id, upload_fingerprint) WHERE state = 'open';

-- Keep earlier pinned releases accessible only under their original host.
CREATE TABLE IF NOT EXISTS app_bundle_releases (
  host_id TEXT NOT NULL REFERENCES app_bundle_hosts(host_id) ON DELETE CASCADE,
  bundle_id TEXT NOT NULL REFERENCES app_bundles(id),
  PRIMARY KEY(host_id, bundle_id)
);
