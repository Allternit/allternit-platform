-- A grant belongs to the owner who enabled it. NULL workspace denotes
-- an artifact owner grant, usable independently of delivery membership.
CREATE TABLE IF NOT EXISTS svc_brains (
    artifact_id text PRIMARY KEY REFERENCES artifacts(id) ON DELETE CASCADE,
    granted_by text NOT NULL,
    workspace_id text REFERENCES dl_workspaces(id) ON DELETE CASCADE,
    revision bigint NOT NULL DEFAULT 0 CHECK (revision >= 0),
    enabled boolean NOT NULL DEFAULT false,
    allow_public boolean NOT NULL DEFAULT false,
    allow_batch boolean NOT NULL DEFAULT false,
    daily_limit integer NOT NULL DEFAULT 10 CHECK (daily_limit BETWEEN 1 AND 100),
    request_limit integer NOT NULL DEFAULT 2 CHECK (request_limit BETWEEN 1 AND 5),
    usage_day date NOT NULL DEFAULT (now() AT TIME ZONE 'UTC')::date,
    used integer NOT NULL DEFAULT 0 CHECK (used BETWEEN 0 AND 100)
);

-- Never store source bytes, session tokens or raw model responses here.
CREATE TABLE IF NOT EXISTS svc_analysis (
    id text PRIMARY KEY,
    artifact_id text NOT NULL REFERENCES svc_brains ON DELETE CASCADE,
    request_id text REFERENCES svc_requests ON DELETE CASCADE,
    order_id text REFERENCES dl_orders ON DELETE CASCADE,
    actor text NOT NULL,
    role text NOT NULL CHECK (role IN ('customer','rep','dispatcher','owner')),
    purpose text NOT NULL CHECK (purpose IN ('ticket','quote','batch')),
    media_ids text[] NOT NULL CHECK (cardinality(media_ids) BETWEEN 1 AND 6),
    created_at timestamptz NOT NULL DEFAULT now(),
    state text NOT NULL DEFAULT 'running' CHECK (state IN ('running','ready','failed')),
    sealed_result text,
    CHECK ((state = 'ready') = (sealed_result IS NOT NULL)),
    CHECK ((role IN ('owner','dispatcher') AND actor <> '') OR
           (role IN ('customer','rep') AND actor = '' AND request_id IS NOT NULL AND purpose <> 'batch'))
);
CREATE INDEX IF NOT EXISTS svc_analysis_app_time ON svc_analysis(artifact_id,created_at);
CREATE INDEX IF NOT EXISTS svc_analysis_request ON svc_analysis(request_id);

-- Removing an upload revokes the derived draft immediately, without
-- refunding the app's daily budget or the request's attempts.
CREATE OR REPLACE FUNCTION svc_revoke_analysis() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    UPDATE svc_analysis SET sealed_result=NULL, state='failed'
    WHERE artifact_id=OLD.artifact_id AND OLD.id=ANY(media_ids) AND state <> 'failed';
    RETURN OLD;
END;
$$;
DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_trigger WHERE tgrelid='svc_media'::regclass
                   AND tgname='svc_analysis_media_deleted') THEN
        CREATE TRIGGER svc_analysis_media_deleted AFTER DELETE ON svc_media
        FOR EACH ROW EXECUTE FUNCTION svc_revoke_analysis();
    END IF;
END;
$$;
