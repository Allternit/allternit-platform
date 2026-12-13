-- Owned by the request. Sign and billing integrations may attach per-request
-- URLs here. No URL, proof, feedback text or recipient goes into svc_events.
CREATE TABLE IF NOT EXISTS svc_journeys (
    request_id text PRIMARY KEY REFERENCES svc_requests(id) ON DELETE CASCADE,
    -- Preserve the original binding even if routing deletes a stop.
    stop_id text,
    started_at timestamptz,
    completed_at timestamptz,
    proof_ids text[] NOT NULL DEFAULT '{}',
    proof_by text,
    proof_at timestamptz,
    invoice_url text,
    signature_url text,
    CHECK (completed_at IS NULL OR (started_at IS NOT NULL AND completed_at >= started_at
        AND cardinality(proof_ids) > 0 AND proof_at IS NOT NULL AND proof_by IS NOT NULL))
);

CREATE TABLE IF NOT EXISTS svc_issues (
    id text PRIMARY KEY,
    request_id text NOT NULL REFERENCES svc_requests(id) ON DELETE CASCADE,
    role text NOT NULL CHECK (role IN ('customer','rep')),
    kind text NOT NULL CHECK (kind IN ('issue','return','damage','missing','other')),
    comment text NOT NULL CHECK (char_length(comment) BETWEEN 1 AND 2000),
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS svc_issues_request ON svc_issues(request_id,created_at);

CREATE TABLE IF NOT EXISTS svc_reviews (
    id text PRIMARY KEY,
    request_id text NOT NULL REFERENCES svc_requests(id) ON DELETE CASCADE,
    role text NOT NULL CHECK (role IN ('customer','rep')),
    rep_id text REFERENCES dl_reps(id) ON DELETE SET NULL,
    rating smallint NOT NULL CHECK (rating BETWEEN 1 AND 5),
    comment text NOT NULL CHECK (char_length(comment) <= 2000),
    recommend boolean NOT NULL,
    consent boolean NOT NULL,
    approved boolean NOT NULL DEFAULT false,
    decided_by text,
    decided_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE(request_id,role),
    CHECK (NOT approved OR (consent AND decided_by IS NOT NULL AND decided_at IS NOT NULL))
);
CREATE INDEX IF NOT EXISTS svc_reviews_rep ON svc_reviews(rep_id,role);
CREATE INDEX IF NOT EXISTS svc_events_journey ON svc_events(request_id,at);
