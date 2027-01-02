-- App update mode: 'ask' (every update waits), 'mine' (the owner's own saves go
-- live) or 'bots' (bot saves go live too). Additive and idempotent: an older
-- server keeps working through app_auto_publish, which the trigger below holds
-- equal to (app_update_mode <> 'ask'). Apply before the release that reads it.
ALTER TABLE artifacts ADD COLUMN IF NOT EXISTS app_update_mode TEXT NOT NULL DEFAULT 'ask'
    CHECK (app_update_mode IN ('ask','mine','bots'));
-- Who saved the version, decided by the server. NULL (older rows and every other
-- writer) is treated as a bot.
ALTER TABLE artifact_versions ADD COLUMN IF NOT EXISTS author_kind TEXT
    CHECK (author_kind IN ('owner','member','bot'));
-- prev_version: the version that was live before the event. Rows from before this
-- migration have neither value, so they never offer an undo.
ALTER TABLE hosted_app_history ADD COLUMN IF NOT EXISTS prev_version INTEGER;
ALTER TABLE hosted_app_history ADD COLUMN IF NOT EXISTS cause TEXT
    CHECK (cause IN ('owner','auto_owner','auto_bot'));
ALTER TABLE IF EXISTS hosted_site_domains ADD COLUMN IF NOT EXISTS check_requested_at TIMESTAMPTZ;

-- Before the trigger is replaced: the old one does not watch this column.
UPDATE artifacts SET app_update_mode='mine' WHERE app_auto_publish AND app_update_mode='ask';

CREATE OR REPLACE FUNCTION hosted_app_update() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
 advance TEXT;
BEGIN
 -- Older servers write only the flag. True keeps a mode that already publishes.
 IF NEW.app_update_mode = OLD.app_update_mode AND NEW.app_auto_publish <> OLD.app_auto_publish THEN
    NEW.app_update_mode := CASE WHEN NOT NEW.app_auto_publish THEN 'ask'
                                WHEN OLD.app_update_mode = 'ask' THEN 'mine'
                                ELSE OLD.app_update_mode END;
 END IF;
 NEW.app_auto_publish := NEW.app_update_mode <> 'ask';
 IF NEW.app_slug IS NULL OR NEW.app_pinned_version IS NULL THEN RETURN NEW; END IF;
 -- A pin set in this same update is an explicit release; leave it alone.
 -- Otherwise the release follows one save at a time, and only while the live
 -- version was the latest. Any failed condition leaves the draft waiting.
 IF NEW.app_pinned_version IS NOT DISTINCT FROM OLD.app_pinned_version
    AND NEW.app_update_mode <> 'ask'
    AND OLD.app_pinned_version = OLD.current_version
    AND NEW.current_version = OLD.current_version + 1
    AND (OLD.app_capability_snapshot - 'export_mcp') = NEW.capabilities THEN
    SELECT CASE WHEN v.author_kind = 'owner' THEN 'auto_owner'
                WHEN COALESCE(v.author_kind,'bot') = 'bot' AND NEW.app_update_mode = 'bots' THEN 'auto_bot' END
      INTO advance
      FROM artifact_versions v JOIN artifact_versions prev USING(artifact_id)
     WHERE v.artifact_id = NEW.id AND v.version = NEW.current_version
       AND prev.version = OLD.current_version
       AND v.body_format = prev.body_format AND length(trim(v.body)) > 0;
    IF advance IS NOT NULL THEN NEW.app_pinned_version := NEW.current_version; END IF;
 END IF;
 IF NEW.app_pinned_version IS DISTINCT FROM OLD.app_pinned_version
    OR NEW.app_update_mode <> OLD.app_update_mode THEN
    INSERT INTO hosted_app_history(artifact_id,version,auto_publish,owner_id,prev_version,cause)
    VALUES(NEW.id,NEW.app_pinned_version,NEW.app_auto_publish,NEW.owner_id,
           OLD.app_pinned_version,COALESCE(advance,'owner'));
 END IF;
 RETURN NEW;
END $$;
DROP TRIGGER IF EXISTS hosted_app_update_before_write ON artifacts;
CREATE TRIGGER hosted_app_update_before_write
 BEFORE UPDATE OF current_version,capabilities,app_pinned_version,app_auto_publish,app_update_mode
 ON artifacts FOR EACH ROW EXECUTE FUNCTION hosted_app_update();
