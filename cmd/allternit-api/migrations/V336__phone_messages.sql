-- Native Bridge C1 (docs/contracts/CONTRACT-native-bridge-2026-12-04.md).
-- Additive only: three new tables and one nullable column.
--
-- Message text never lands in these tables except `phone_message_send_jobs.body`,
-- which holds the text an agent asked to send until the job ends (it is set to
-- NULL at every terminal state). The phone is the only copy of the person's
-- messages (contract D2).

-- What each principal may do with the person's Messages. The phone is the
-- source of truth (D4): rows are widened only from what the phone reports;
-- every other surface can only narrow or revoke. `send_without_asking` is
-- held at 0 by CHECK until a physical-device check proves silent sends and
-- Eoj says yes (decision 1). `conversation_ids_json` holds opaque phone ids.
CREATE TABLE IF NOT EXISTS phone_message_grants (
    id TEXT PRIMARY KEY,
    owner TEXT NOT NULL,
    phone_id TEXT NOT NULL,
    principal TEXT NOT NULL,
    can_read INTEGER NOT NULL DEFAULT 0,
    can_send INTEGER NOT NULL DEFAULT 0,
    can_attachments INTEGER NOT NULL DEFAULT 0,
    send_without_asking INTEGER NOT NULL DEFAULT 0 CHECK (send_without_asking = 0),
    conversation_ids_json TEXT NOT NULL DEFAULT '[]',
    -- Which phone reported the grant: an iPhone (iMessage) or an Android phone (SMS).
    source TEXT NOT NULL DEFAULT 'iphone' CHECK (source IN ('iphone', 'android')),
    -- When the phone last changed this grant (the phone's clock).
    phone_updated_at TEXT NOT NULL,
    -- When this row last changed here (a local narrowing sets it).
    updated_at TEXT NOT NULL,
    revoked_at TEXT,
    revoked_by TEXT
);
CREATE UNIQUE INDEX IF NOT EXISTS phone_message_grants_one
    ON phone_message_grants (owner, phone_id, principal);

-- One row per text an agent asked to send. State machine in the contract:
-- drafted → awaiting_approval → approved → queued → executing →
-- submitted_to_os → confirmed_sent | failed | expired | cancelled | unknown.
-- The approval binds to `payload_hash`. `unknown` is never retried by the
-- runtime; the owner marks it sent or not sent.
CREATE TABLE IF NOT EXISTS phone_message_send_jobs (
    id TEXT PRIMARY KEY,
    owner TEXT NOT NULL,
    phone_id TEXT NOT NULL,
    principal TEXT NOT NULL,
    approval_id TEXT,
    conversation_id TEXT NOT NULL,
    is_group INTEGER NOT NULL DEFAULT 0,
    body TEXT,
    payload_hash TEXT NOT NULL,
    -- NULL only while the row is a draft; a send always has one.
    idempotency_key TEXT,
    state TEXT NOT NULL CHECK (state IN (
        'drafted', 'awaiting_approval', 'approved', 'queued', 'executing',
        'submitted_to_os', 'confirmed_sent', 'failed', 'expired', 'cancelled', 'unknown')),
    expires_at TEXT NOT NULL,
    evidence_json TEXT NOT NULL DEFAULT '{}',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS phone_message_send_jobs_idem
    ON phone_message_send_jobs (owner, idempotency_key) WHERE idempotency_key IS NOT NULL;
CREATE INDEX IF NOT EXISTS phone_message_send_jobs_owner_state
    ON phone_message_send_jobs (owner, state, created_at);
CREATE INDEX IF NOT EXISTS phone_message_send_jobs_approval
    ON phone_message_send_jobs (approval_id);
CREATE INDEX IF NOT EXISTS phone_message_send_jobs_expiry
    ON phone_message_send_jobs (state, expires_at);

-- What happened, metadata only: kinds, counts, codes, opaque ids. Never
-- message text, numbers, names or contact details.
CREATE TABLE IF NOT EXISTS phone_message_activity (
    id TEXT PRIMARY KEY,
    owner TEXT NOT NULL,
    phone_id TEXT,
    principal TEXT,
    kind TEXT NOT NULL,
    job_id TEXT,
    meta_json TEXT NOT NULL DEFAULT '{}',
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS phone_message_activity_owner
    ON phone_message_activity (owner, created_at);

-- Approval expiry. NULL = no expiry (every existing row and every non-text
-- approval). Text approvals get created_at + 30 minutes; past it the hold
-- can no longer be approved (state becomes 'expired').
ALTER TABLE gateway_approvals ADD COLUMN expires_at TEXT;
CREATE INDEX IF NOT EXISTS idx_gateway_approvals_expires
    ON gateway_approvals (expires_at) WHERE expires_at IS NOT NULL;
