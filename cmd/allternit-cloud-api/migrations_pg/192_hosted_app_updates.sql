-- Explicit opt-in. Existing shares, drafts, pins and unrelated saves stay unchanged.
ALTER TABLE artifacts ADD COLUMN IF NOT EXISTS app_auto_publish BOOLEAN NOT NULL DEFAULT false;
CREATE TABLE IF NOT EXISTS hosted_app_history (
    event_id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    artifact_id TEXT NOT NULL REFERENCES artifacts(id) ON DELETE CASCADE,
    version INTEGER NOT NULL,
    auto_publish BOOLEAN NOT NULL,
    owner_id TEXT NOT NULL,
    published_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS hosted_app_history_app ON hosted_app_history(artifact_id,event_id);
CREATE OR REPLACE FUNCTION hosted_app_update() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF NEW.app_slug IS NULL OR NEW.app_pinned_version IS NULL THEN RETURN NEW; END IF;
 IF OLD.app_auto_publish AND NEW.current_version <> OLD.current_version THEN
    -- A collaborator, generated edit, new format, capability change or skipped
    -- draft breaks the chain. Resume only with another explicit owner release.
    IF OLD.app_pinned_version = OLD.current_version AND NEW.current_version = OLD.current_version + 1
       AND (OLD.app_capability_snapshot - 'export_mcp') = NEW.capabilities
       AND EXISTS (SELECT FROM artifact_versions v JOIN artifact_versions prev USING(artifact_id)
         WHERE v.artifact_id=NEW.id AND v.version=NEW.current_version AND v.author_id=NEW.owner_id
         AND prev.version=OLD.current_version AND v.body_format=prev.body_format AND length(trim(v.body))>0)
    THEN NEW.app_pinned_version := NEW.current_version;
    ELSE NEW.app_auto_publish := false;
    END IF;
 ELSIF OLD.app_auto_publish AND NEW.capabilities IS DISTINCT FROM OLD.capabilities THEN
    NEW.app_auto_publish := false;
 END IF;
 IF NEW.app_pinned_version IS DISTINCT FROM OLD.app_pinned_version
    OR NEW.app_auto_publish IS DISTINCT FROM OLD.app_auto_publish THEN
    INSERT INTO hosted_app_history(artifact_id,version,auto_publish,owner_id)
    VALUES(NEW.id,NEW.app_pinned_version,NEW.app_auto_publish,NEW.owner_id);
 END IF;
 RETURN NEW;
END $$;
DROP TRIGGER IF EXISTS hosted_app_update_before_write ON artifacts;
CREATE TRIGGER hosted_app_update_before_write BEFORE UPDATE OF current_version,capabilities,app_pinned_version,app_auto_publish
 ON artifacts FOR EACH ROW EXECUTE FUNCTION hosted_app_update();
