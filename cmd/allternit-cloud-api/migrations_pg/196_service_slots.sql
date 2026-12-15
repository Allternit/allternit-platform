-- A request owns at most one temporary hold. Confirmed capacity lives in
-- delivery itself, so cancellation, dispatch edits and retention stay authoritative.
CREATE TABLE IF NOT EXISTS svc_slot_holds (
    request_id text PRIMARY KEY REFERENCES svc_requests(id) ON DELETE CASCADE,
    workspace_id text NOT NULL REFERENCES dl_workspaces(id) ON DELETE CASCADE,
    truck_id text NOT NULL REFERENCES dl_trucks(id) ON DELETE CASCADE,
    starts_at timestamptz NOT NULL,
    ends_at timestamptz NOT NULL,
    expires_at timestamptz NOT NULL,
    CHECK (starts_at < ends_at AND expires_at <= starts_at)
);
CREATE INDEX IF NOT EXISTS svc_slot_holds_live ON svc_slot_holds(workspace_id, expires_at);

-- Half-open ranges. A dispatch order without a truck conservatively blocks
-- every truck. Include actual route assignments even if orders lag a move.
CREATE OR REPLACE VIEW svc_slot_busy AS
SELECT h.workspace_id,h.truck_id,h.starts_at,h.ends_at,q.order_id,h.request_id
FROM svc_slot_holds h JOIN svc_requests q ON q.id=h.request_id
WHERE h.expires_at > clock_timestamp()
UNION ALL
SELECT o.workspace_id,o.truck_id,
       COALESCE(o.window_start,o.booked_date::timestamp AT TIME ZONE w.tz),
       COALESCE(o.window_end,(o.booked_date+1)::timestamp AT TIME ZONE w.tz),
       o.id,q.id
FROM dl_orders o JOIN dl_workspaces w ON w.id=o.workspace_id
LEFT JOIN svc_requests q ON q.order_id=o.id
WHERE o.status IN ('received','booked','picked_up','en_route')
UNION ALL
SELECT r.workspace_id,r.truck_id,b.lo,b.hi,s.order_id,q.id
FROM dl_routes r JOIN dl_stops s ON s.route_id=r.id
JOIN dl_orders o ON o.id=s.order_id
JOIN dl_workspaces w ON w.id=r.workspace_id
LEFT JOIN svc_requests q ON q.order_id=o.id
CROSS JOIN LATERAL (VALUES
    (s.window_start,s.window_end),
    (s.eta,s.eta+make_interval(secs=>s.planned_duration_s)),
    (o.window_start,o.window_end),
    -- No usable wall time on this route day (e.g. a move to a different
    -- date). Do not offer the day until dispatch supplies one.
    (CASE WHEN (s.window_start AT TIME ZONE w.tz)::date IS DISTINCT FROM r.date
           AND (o.window_start AT TIME ZONE w.tz)::date IS DISTINCT FROM r.date
           AND (s.eta AT TIME ZONE w.tz)::date IS DISTINCT FROM r.date
          THEN r.date::timestamp AT TIME ZONE w.tz END,
     (r.date+1)::timestamp AT TIME ZONE w.tz)
) b(lo,hi)
WHERE r.status NOT IN ('done','cancelled') AND s.status NOT IN ('done','skipped')
  AND o.status NOT IN ('cancelled','delivered') AND b.lo < b.hi;

-- Use the same workspace lock as delivery::orders::lock_order. A VOLATILE
-- trigger reads a fresh READ COMMITTED snapshot after waiting for the lock.
CREATE OR REPLACE FUNCTION svc_guard_hold() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM 1 FROM dl_workspaces WHERE id=NEW.workspace_id AND deleted_at IS NULL FOR UPDATE;
    IF NOT FOUND OR NEW.expires_at <= clock_timestamp() OR NOT EXISTS (
        SELECT 1 FROM svc_requests q JOIN svc_config c ON c.artifact_id=q.artifact_id
        JOIN dl_trucks t ON t.workspace_id=c.workspace_id
        LEFT JOIN dl_orders o ON o.id=q.order_id
        WHERE q.id=NEW.request_id AND c.enabled AND c.workspace_id=NEW.workspace_id
          AND t.id=NEW.truck_id AND t.active
          AND (q.order_id IS NULL OR (o.workspace_id=c.workspace_id AND o.status IN ('draft','received')))
    ) OR EXISTS (
        SELECT 1 FROM svc_slot_busy b WHERE b.workspace_id=NEW.workspace_id
          AND b.request_id IS DISTINCT FROM NEW.request_id
          AND (b.truck_id IS NULL OR b.truck_id=NEW.truck_id)
          AND b.starts_at < NEW.ends_at AND b.ends_at > NEW.starts_at
    ) THEN
        RAISE EXCEPTION 'slot unavailable' USING ERRCODE='23P01';
    END IF;
    RETURN NEW;
END $$;
DROP TRIGGER IF EXISTS svc_guard_hold ON svc_slot_holds;
CREATE TRIGGER svc_guard_hold BEFORE INSERT OR UPDATE ON svc_slot_holds
FOR EACH ROW EXECUTE FUNCTION svc_guard_hold();

-- The existing dispatch book action must enforce the same quote and signing
-- contract as book_slot. A normal draft confirmation increments the delivery
-- revision once before booking. Carry that change forward only on an exact match.
CREATE OR REPLACE FUNCTION svc_guard_confirmation() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    req svc_requests%ROWTYPE;
    agreement jsonb;
BEGIN
    SELECT * INTO req FROM svc_requests WHERE order_id=OLD.id FOR UPDATE NOWAIT;
    IF NOT FOUND THEN
        RETURN NEW;
    END IF;
    IF NEW.status='received' THEN
        IF req.order_revision=OLD.revision AND NEW.revision=OLD.revision+1 THEN
            UPDATE svc_requests SET order_revision=NEW.revision WHERE id=req.id;
        END IF;
        RETURN NEW;
    END IF;
    IF req.order_revision IS DISTINCT FROM OLD.revision OR req.pending IS NOT NULL
       OR req.expires_at <= clock_timestamp()
       OR jsonb_typeof(req.estimate->'approved_cents') IS DISTINCT FROM 'number'
       OR COALESCE(req.estimate->>'approved_cents','') !~ '^[1-9][0-9]{0,8}$' THEN
        RAISE EXCEPTION 'current approved quote required' USING ERRCODE='23514';
    END IF;
    NEW.price_cents := (req.estimate->>'approved_cents')::integer;
    IF NEW.price_cents > 100000000 THEN
        RAISE EXCEPTION 'invalid approved amount' USING ERRCODE='23514';
    END IF;
    SELECT config->'agreement' INTO agreement FROM svc_config
        WHERE artifact_id=req.artifact_id AND workspace_id=NEW.workspace_id AND enabled FOR SHARE;
    IF NOT FOUND THEN
        RAISE EXCEPTION 'service unavailable' USING ERRCODE='23514';
    END IF;
    IF agreement->'approved'='true'::jsonb THEN
        PERFORM 1 FROM svc_signatures WHERE request_id=req.id
            AND revision=req.revision AND document=agreement FOR SHARE;
        IF NOT FOUND THEN
            RAISE EXCEPTION 'current agreement signature required' USING ERRCODE='23514';
        END IF;
    END IF;
    RETURN NEW;
END $$;
DROP TRIGGER IF EXISTS svc_guard_confirmation ON dl_orders;
CREATE TRIGGER svc_guard_confirmation BEFORE UPDATE OF status ON dl_orders
FOR EACH ROW WHEN ((OLD.status='draft' AND NEW.status='received') OR
    (OLD.status IN ('draft','received') AND NEW.status='booked'))
EXECUTE FUNCTION svc_guard_confirmation();

-- Legacy routes may share a window. Reject a collision only when at least
-- one side belongs to a service request. Check both directions on every move.
CREATE OR REPLACE FUNCTION svc_guard_schedule() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    ws text;
    affected text;
    route text;
    req svc_requests%ROWTYPE;
BEGIN
    IF TG_TABLE_NAME='dl_stops' THEN
        affected := NEW.order_id;
        SELECT workspace_id INTO ws FROM dl_routes WHERE id=NEW.route_id FOR SHARE;
    ELSIF TG_TABLE_NAME='dl_routes' THEN
        ws := NEW.workspace_id;
        route := NEW.id;
    ELSE
        ws := NEW.workspace_id;
        affected := NEW.id;
        IF NEW.status IN ('draft','received') AND NEW.booked_date IS NULL
           AND NEW.window_start IS NULL AND NEW.window_end IS NULL THEN
            RETURN NEW;
        END IF;
    END IF;
    -- Ordinary workspaces have no service capacity to protect. Coordinate
    -- with first-time provisioning through the workspace row as well.
    PERFORM 1 FROM dl_workspaces WHERE id=ws FOR NO KEY UPDATE;
    IF NOT EXISTS (SELECT 1 FROM svc_config WHERE workspace_id=ws) THEN
        RETURN NEW;
    END IF;
    IF TG_TABLE_NAME='dl_orders' THEN
        -- A concurrent edit can own the request before taking the workspace
        -- lock. Fail a racing manual change instead of inverting lock order.
        SELECT * INTO req FROM svc_requests WHERE order_id=affected FOR UPDATE NOWAIT;
        IF FOUND THEN
            IF NEW.status IN ('cancelled','delivered','booked') THEN
                DELETE FROM svc_slot_holds WHERE request_id=req.id;
            END IF;
            IF NEW.status='booked' THEN
                IF NEW.truck_id IS NULL OR NEW.window_start IS NULL
                   OR NEW.window_end IS NULL OR NEW.window_end <= NEW.window_start THEN
                    RAISE EXCEPTION 'assigned window required' USING ERRCODE='23514';
                END IF;
                IF TG_OP='INSERT' OR OLD.status IS DISTINCT FROM NEW.status
                   OR (OLD.truck_id,OLD.window_start,OLD.window_end)
                      IS DISTINCT FROM (NEW.truck_id,NEW.window_start,NEW.window_end) THEN
                    UPDATE svc_requests SET revision=revision+1,order_revision=NEW.revision,updated_at=now(),
                        slot=jsonb_build_object(
                            'start',to_char(NEW.window_start AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.US"Z"'),
                            'end',to_char(NEW.window_end AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.US"Z"'),
                            'truck_id',NEW.truck_id,'booked',true)
                    WHERE id=req.id;
                END IF;
            END IF;
        END IF;
    END IF;
    IF EXISTS (
        SELECT 1 FROM svc_slot_busy a JOIN svc_slot_busy b
          ON b.workspace_id=a.workspace_id AND b.order_id IS DISTINCT FROM a.order_id
         AND (a.truck_id IS NULL OR b.truck_id IS NULL OR a.truck_id=b.truck_id)
         AND b.starts_at < a.ends_at AND b.ends_at > a.starts_at
        WHERE a.workspace_id=ws AND (a.request_id IS NOT NULL OR b.request_id IS NOT NULL)
          AND (a.order_id=affected OR (route IS NOT NULL AND a.order_id IN
              (SELECT order_id FROM dl_stops WHERE route_id=route)))
    ) THEN
        RAISE EXCEPTION 'slot unavailable' USING ERRCODE='23P01';
    END IF;
    RETURN NEW;
END $$;
DROP TRIGGER IF EXISTS svc_guard_order ON dl_orders;
CREATE TRIGGER svc_guard_order AFTER INSERT OR UPDATE OF status,truck_id,window_start,window_end,booked_date
ON dl_orders FOR EACH ROW EXECUTE FUNCTION svc_guard_schedule();
DROP TRIGGER IF EXISTS svc_guard_stop ON dl_stops;
CREATE TRIGGER svc_guard_stop AFTER INSERT OR UPDATE OF route_id,order_id,window_start,window_end,eta,planned_duration_s,status
ON dl_stops FOR EACH ROW EXECUTE FUNCTION svc_guard_schedule();
DROP TRIGGER IF EXISTS svc_guard_route ON dl_routes;
CREATE TRIGGER svc_guard_route AFTER UPDATE OF truck_id,date,status
ON dl_routes FOR EACH ROW EXECUTE FUNCTION svc_guard_schedule();
