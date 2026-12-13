-- A binding follows the app pin (192), including restore. Never store content.
CREATE TABLE IF NOT EXISTS hosted_sites (
    artifact_id text PRIMARY KEY REFERENCES artifacts(id) ON DELETE CASCADE,
    owner_id text NOT NULL,
    revision bigint NOT NULL DEFAULT 1 CHECK (revision > 0),
    enabled boolean NOT NULL DEFAULT false,
    host text NOT NULL CHECK (host ~ '^[a-z0-9][a-z0-9-]{1,61}[a-z0-9]$'),
    form_handle text,
    form_artifact_id text,
    workspace_id text,
    capabilities text[] NOT NULL DEFAULT '{}',
    CHECK ((form_handle IS NULL) = (form_artifact_id IS NULL)),
    CHECK ((workspace_id IS NULL AND host ~ '^site-[a-z0-9]{16}$')
        OR (workspace_id IS NOT NULL AND form_handle IS NOT NULL AND host = form_handle
            AND host NOT LIKE 'site-%' AND form_artifact_id <> artifact_id))
);
CREATE UNIQUE INDEX IF NOT EXISTS hosted_sites_active_host ON hosted_sites(host) WHERE enabled;

CREATE INDEX IF NOT EXISTS hosted_sites_managed_source ON hosted_sites(form_artifact_id) WHERE workspace_id IS NOT NULL;

-- Once bound, a managed destination must never fall back to legacy access,
-- even after deletion of the website or a move to a different binding.
ALTER TABLE hosted_forms ADD COLUMN IF NOT EXISTS site_required boolean NOT NULL DEFAULT false;
CREATE OR REPLACE FUNCTION hosted_site_mark_form() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.enabled AND NEW.workspace_id IS NOT NULL THEN
        UPDATE hosted_forms SET site_required=true
        WHERE artifact_id=NEW.form_artifact_id AND handle=NEW.form_handle AND managed;
        IF NOT FOUND THEN RAISE EXCEPTION 'Missing managed form'; END IF;
    END IF;
    RETURN NEW;
END $$;
DROP TRIGGER IF EXISTS hosted_site_bound ON hosted_sites;
CREATE TRIGGER hosted_site_bound AFTER INSERT OR UPDATE ON hosted_sites
    FOR EACH ROW EXECUTE FUNCTION hosted_site_mark_form();

-- Reserve provisioned aliases too, including aliases added after deployment.
CREATE OR REPLACE FUNCTION hosted_site_reserve_alias() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.subdomain LIKE 'site-%' OR EXISTS (
        SELECT FROM hosted_forms WHERE managed AND handle=NEW.subdomain
    ) THEN
        RAISE unique_violation USING MESSAGE='Reserved site name';
    END IF;
    RETURN NEW;
END $$;
DROP TRIGGER IF EXISTS hosted_site_alias ON share_links;
CREATE TRIGGER hosted_site_alias BEFORE INSERT OR UPDATE OF subdomain ON share_links
    FOR EACH ROW EXECUTE FUNCTION hosted_site_reserve_alias();
