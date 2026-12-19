CREATE TABLE IF NOT EXISTS catalog_apps (
  id               TEXT PRIMARY KEY,               -- 'cat_' + 12 hex
  slug             TEXT NOT NULL UNIQUE CHECK (slug ~ '^[a-z][a-z0-9-]{1,40}$'),
  name             TEXT NOT NULL,
  icon_set         TEXT NOT NULL,                  -- key into the 7-icon set: autosocial, inbox, interpret, rpg, brawl, alphatrader, guard
  category         TEXT NOT NULL,                  -- social | mail | speech | game | finance | security
  blurb            TEXT NOT NULL,                  -- one plain sentence
  availability     TEXT NOT NULL DEFAULT 'all'
                   CHECK (availability IN ('all', 'staff') OR availability LIKE 'flag:%'),
  current_release  TEXT,                           -- catalog_app_releases.version, NULL until the first release
  sort_order       INTEGER NOT NULL DEFAULT 100,
  retired_at       TIMESTAMPTZ,
  created_at       TIMESTAMPTZ NOT NULL DEFAULT now(),
  updated_at       TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS catalog_app_releases (
  app_id        TEXT NOT NULL REFERENCES catalog_apps(id),
  version       TEXT NOT NULL CHECK (version ~ '^[0-9]+\.[0-9]+\.[0-9]+$'),
  bundle_id     TEXT REFERENCES app_bundles(id),
  tier          TEXT NOT NULL CHECK (tier IN ('browser', 'app', 'full')),
  capabilities  JSONB NOT NULL DEFAULT '{}',       -- AppCapabilitySnapshot (+ computer, speech, session; §5.4)
  jobs          JSONB NOT NULL DEFAULT '[]',       -- manifest jobs[] (§4.1)
  session       JSONB,                             -- manifest session (§6)
  widget        JSONB,                             -- default widget document (§7), or NULL
  host_view     TEXT CHECK (host_view IS NULL OR host_view IN ('interpret')),   -- catalog releases only
  saves         JSONB,                             -- manifest saves
  manifest      JSONB NOT NULL,                    -- the whole committed manifest
  notes         TEXT NOT NULL DEFAULT '',          -- shown in "Update available"
  published_by  TEXT NOT NULL,
  published_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
  CHECK (bundle_id IS NOT NULL OR coalesce(manifest->'served_from'->>'kind' = 'site',false)),
  PRIMARY KEY (app_id, version)
);
-- Rows never change after they are written.
CREATE OR REPLACE FUNCTION catalog_app_releases_immutable() RETURNS trigger AS $$
BEGIN RAISE EXCEPTION 'catalog_app_releases rows are immutable'; END; $$ LANGUAGE plpgsql;
DROP TRIGGER IF EXISTS catalog_app_releases_no_change ON catalog_app_releases;
CREATE TRIGGER catalog_app_releases_no_change BEFORE UPDATE OR DELETE ON catalog_app_releases
  FOR EACH ROW EXECUTE FUNCTION catalog_app_releases_immutable();

ALTER TABLE artifacts ADD COLUMN IF NOT EXISTS catalog_app_id   TEXT;
ALTER TABLE artifacts ADD COLUMN IF NOT EXISTS catalog_release  TEXT;
ALTER TABLE artifacts ADD COLUMN IF NOT EXISTS catalog_follow   BOOLEAN NOT NULL DEFAULT true;
ALTER TABLE artifacts ADD COLUMN IF NOT EXISTS catalog_diverged BOOLEAN NOT NULL DEFAULT false;
-- One copy of each catalog app per account.
CREATE UNIQUE INDEX IF NOT EXISTS artifacts_catalog_copy_key
  ON artifacts(owner_id, catalog_app_id) WHERE catalog_app_id IS NOT NULL;

CREATE TABLE IF NOT EXISTS app_install_jobs (
  id             TEXT PRIMARY KEY,                 -- 'ins_' + hex
  user_id        TEXT NOT NULL,
  catalog_app_id TEXT NOT NULL REFERENCES catalog_apps(id),
  release        TEXT NOT NULL,
  artifact_id    TEXT,                             -- the new copy, set when the row is created
  state          TEXT NOT NULL DEFAULT 'queued' CHECK (state IN ('queued', 'copying', 'ready', 'failed', 'canceled')),
  bytes_done     BIGINT NOT NULL DEFAULT 0,
  bytes_total    BIGINT NOT NULL DEFAULT 0,
  error          TEXT,                             -- a code from §9
  consent        JSONB NOT NULL DEFAULT '{}',      -- what the user agreed to, with the consent text version
  created_at     TIMESTAMPTZ NOT NULL DEFAULT now(),
  updated_at     TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS app_install_jobs_user_idx ON app_install_jobs(user_id, created_at DESC);

-- Only staff-verified, self-contained entries can run in the private page host.
-- Do not use the public static release endpoint for account copies.
ALTER TABLE catalog_app_releases ADD COLUMN IF NOT EXISTS entry_html TEXT;
ALTER TABLE app_install_jobs ADD COLUMN IF NOT EXISTS org_id TEXT;
CREATE UNIQUE INDEX IF NOT EXISTS app_install_one_active ON app_install_jobs(user_id,catalog_app_id)
 WHERE state IN ('queued','copying');
CREATE INDEX IF NOT EXISTS app_install_work ON app_install_jobs(updated_at) WHERE state IN ('queued','copying');
CREATE TABLE IF NOT EXISTS catalog_requests (
 user_id text NOT NULL, route text NOT NULL, request_key text NOT NULL,
 digest text NOT NULL, reply jsonb NOT NULL, expires_at timestamptz NOT NULL DEFAULT now()+interval '24 hours',
 PRIMARY KEY(user_id,route,request_key)
);
CREATE INDEX IF NOT EXISTS catalog_requests_expiry ON catalog_requests(expires_at);
CREATE TABLE IF NOT EXISTS catalog_versions (
 artifact_id text NOT NULL, version integer NOT NULL, app_id text NOT NULL, release text NOT NULL,
 bundle_id text REFERENCES app_bundles(id),
 PRIMARY KEY (artifact_id,version),
 FOREIGN KEY (artifact_id,version) REFERENCES artifact_versions(artifact_id,version) ON DELETE CASCADE,
 FOREIGN KEY (app_id,release) REFERENCES catalog_app_releases(app_id,version)
);

CREATE OR REPLACE FUNCTION catalog_mark_edit() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF NEW.catalog_app_id IS NOT NULL AND NEW.current_version IS DISTINCT FROM OLD.current_version THEN
   NEW.catalog_diverged := NOT EXISTS (
     SELECT 1 FROM catalog_versions cv WHERE cv.artifact_id=NEW.id AND cv.version=NEW.current_version
       AND cv.app_id=NEW.catalog_app_id AND cv.release=NEW.catalog_release);
 END IF;
 RETURN NEW;
END $$;
DROP TRIGGER IF EXISTS catalog_mark_edit ON artifacts;
CREATE TRIGGER catalog_mark_edit BEFORE UPDATE OF current_version ON artifacts
 FOR EACH ROW WHEN (OLD.catalog_app_id IS NOT NULL) EXECUTE FUNCTION catalog_mark_edit();

CREATE OR REPLACE VIEW catalog_job_status AS
 SELECT j.id,j.user_id,j.catalog_app_id,j.artifact_id,j.state,
 jsonb_build_object('id',j.id,'catalog_slug',c.slug,'release',j.release,'artifact_id',j.artifact_id,
 'state',j.state,'bytes_done',j.bytes_done,'bytes_total',j.bytes_total,'error',j.error,'updated_at',j.updated_at) AS job
 FROM app_install_jobs j JOIN catalog_apps c ON c.id=j.catalog_app_id;

-- Shelf metadata is matched by both owner and copy. An allocation is never an
-- executable artifact until the version, grant and copy commit together.
CREATE OR REPLACE VIEW catalog_shelf AS
 SELECT a.owner_id,a.id, jsonb_build_object('slug',c.slug,'release',a.catalog_release,
 'latest',c.current_release,'update_available',c.current_release IS DISTINCT FROM a.catalog_release,
 'follow',a.catalog_follow,'diverged',a.catalog_diverged,'install_job',NULL) AS info
 FROM artifacts a JOIN catalog_apps c ON c.id=a.catalog_app_id WHERE c.retired_at IS NULL;
