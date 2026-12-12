-- Interpret v1: personal managed sessions, independent tracks and durable paid jobs.
-- No existing route/table semantics change. Money receipts survive content erasure.
CREATE TABLE interpret_sessions (
 id uuid PRIMARY KEY, owner_user_id text NOT NULL, data jsonb NOT NULL,
 revision bigint NOT NULL DEFAULT 1, seq bigint NOT NULL DEFAULT 0,
 created_at timestamptz NOT NULL DEFAULT now(), expires_at timestamptz NOT NULL DEFAULT now()+interval '30 days',
 deleted_at timestamptz
);
CREATE INDEX interpret_sessions_owner ON interpret_sessions(owner_user_id,created_at,id);
CREATE TABLE interpret_participants (
 id uuid PRIMARY KEY, session_id uuid NOT NULL REFERENCES interpret_sessions ON DELETE CASCADE,
 user_id text NOT NULL, track text NOT NULL CHECK(track IN ('a','b')), epoch bigint NOT NULL DEFAULT 0,
 active boolean NOT NULL DEFAULT true, UNIQUE(session_id,track)
);
CREATE INDEX interpret_participants_user ON interpret_participants(user_id,session_id);
CREATE TABLE interpret_contexts (
 id uuid PRIMARY KEY, session_id uuid NOT NULL REFERENCES interpret_sessions ON DELETE CASCADE,
 data jsonb NOT NULL, extracted jsonb NOT NULL DEFAULT '{}', created_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE interpret_turns (
 id uuid PRIMARY KEY, session_id uuid NOT NULL REFERENCES interpret_sessions ON DELETE CASCADE,
 actor_id text NOT NULL, track text NOT NULL, epoch bigint NOT NULL,
 request jsonb NOT NULL, data jsonb NOT NULL, interrupted boolean NOT NULL DEFAULT false,
 lease_until timestamptz, created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX interpret_turns_work ON interpret_turns(created_at) WHERE lease_until IS NOT NULL;
CREATE TABLE interpret_events (
 session_id uuid NOT NULL REFERENCES interpret_sessions ON DELETE CASCADE,
 seq bigint NOT NULL, data jsonb NOT NULL, created_at timestamptz NOT NULL DEFAULT now(), PRIMARY KEY(session_id,seq)
);
CREATE TABLE interpret_connections (
 id uuid PRIMARY KEY, session_id uuid NOT NULL REFERENCES interpret_sessions ON DELETE CASCADE,
 participant_id uuid NOT NULL REFERENCES interpret_participants ON DELETE CASCADE,
 user_id text NOT NULL, track text NOT NULL, epoch bigint NOT NULL, ticket_hash text NOT NULL UNIQUE,
 after_seq bigint NOT NULL, expires_at timestamptz NOT NULL, consumed boolean NOT NULL DEFAULT false,
 active_until timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE interpret_invites (
 id uuid PRIMARY KEY, session_id uuid NOT NULL REFERENCES interpret_sessions ON DELETE CASCADE,
 secret_hash text NOT NULL, expires_at timestamptz NOT NULL, used_by text
);
CREATE TABLE interpret_idempotency (
 owner_user_id text NOT NULL, scope text NOT NULL, idem_key uuid NOT NULL,
 request_hash text NOT NULL, response jsonb, status integer NOT NULL DEFAULT 0,
 created_at timestamptz NOT NULL DEFAULT now(), PRIMARY KEY(owner_user_id,scope,idem_key)
);
CREATE TABLE interpret_usage (
 owner_user_id text NOT NULL, period text NOT NULL, input_ms bigint NOT NULL DEFAULT 0,
 output_ms bigint NOT NULL DEFAULT 0, turns bigint NOT NULL DEFAULT 0, spend_micro bigint NOT NULL DEFAULT 0,
 PRIMARY KEY(owner_user_id,period)
);
CREATE TABLE interpret_reservations (
 id uuid PRIMARY KEY, owner_user_id text NOT NULL, session_id uuid,
 period text NOT NULL, input_ms bigint NOT NULL, output_ms bigint NOT NULL, turns bigint NOT NULL,
 spend_micro bigint NOT NULL CHECK(spend_micro>=0), actual_micro bigint,
 state text NOT NULL DEFAULT 'reserved' CHECK(state IN ('reserved','settled','released')),
 created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX interpret_reservations_owner ON interpret_reservations(owner_user_id,state);
CREATE TABLE interpret_provider_jobs (
 id uuid PRIMARY KEY, session_id uuid NOT NULL,
 turn_id uuid, owner_user_id text NOT NULL,
 track text NOT NULL, epoch bigint NOT NULL, kind text NOT NULL, provider text NOT NULL,
 request jsonb NOT NULL, result jsonb, state text NOT NULL DEFAULT 'prepared',
 content_expires_at timestamptz NOT NULL DEFAULT now()+interval '24 hours',
 reservation_id uuid NOT NULL REFERENCES interpret_reservations, dispatched_at timestamptz,
 created_at timestamptz NOT NULL DEFAULT now(), updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX interpret_jobs_recovery ON interpret_provider_jobs(state,updated_at);
CREATE TABLE interpret_objects (
 id uuid PRIMARY KEY, session_id uuid NOT NULL REFERENCES interpret_sessions ON DELETE CASCADE,
 owner_user_id text NOT NULL, key text NOT NULL UNIQUE, mime text NOT NULL, bytes bigint NOT NULL,
 expires_at timestamptz NOT NULL DEFAULT now()+interval '24 hours', provider_clip_id text,
 created_at timestamptz NOT NULL DEFAULT now()
);

-- Private reply references for deletion; financial idempotency row itself remains.
ALTER TABLE interpret_idempotency ADD COLUMN session_id uuid;
CREATE UNIQUE INDEX interpret_turn_step ON interpret_provider_jobs(turn_id,kind,(request->>'step')) WHERE turn_id IS NOT NULL;

ALTER TABLE interpret_contexts ADD COLUMN lease_until timestamptz;
CREATE TABLE interpret_uploads (
 file_id uuid PRIMARY KEY, session_id uuid NOT NULL,
 owner_user_id text NOT NULL, role text NOT NULL CHECK(role IN ('capture','derivative')), object_key text NOT NULL,
 expires_at timestamptz NOT NULL DEFAULT now()+interval '24 hours',
 created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX interpret_uploads_expiry ON interpret_uploads(expires_at);

CREATE UNIQUE INDEX interpret_context_step ON interpret_provider_jobs(session_id,kind,(request->>'step')) WHERE turn_id IS NULL;
-- Ownerless, short-lived tombstones prevent a still-valid signed PUT/late
-- completion from reviving a deliberately erased Interpret capture.
CREATE TABLE interpret_upload_tombstones (
 file_id uuid PRIMARY KEY, object_key text NOT NULL DEFAULT '',
 redelete_until timestamptz NOT NULL DEFAULT now()+interval '1 hour',
 next_delete_at timestamptz NOT NULL DEFAULT now(),
 expires_at timestamptz NOT NULL DEFAULT now()+interval '7 days'
);

ALTER TABLE interpret_turns ADD COLUMN speech_seq bigint NOT NULL DEFAULT 0;

ALTER TABLE interpret_provider_jobs ADD COLUMN receipt jsonb NOT NULL DEFAULT '{}';

-- Additive agency extension; no deployed migration was edited in this task.
ALTER TABLE interpret_contexts ADD COLUMN source_owner_id text NOT NULL DEFAULT '';
ALTER TABLE interpret_sessions ADD COLUMN assistance_state text NOT NULL DEFAULT 'ai';
CREATE TABLE interpret_agencies (
 org_id text PRIMARY KEY, sponsor_user_id text NOT NULL, policy jsonb NOT NULL,
 revision bigint NOT NULL DEFAULT 1, created_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE interpret_agency_staff (
 org_id text NOT NULL REFERENCES interpret_agencies ON DELETE CASCADE,
 user_id text NOT NULL, role text NOT NULL CHECK(role IN ('manager','reviewer','interpreter')),
 active boolean NOT NULL DEFAULT true, display_name text NOT NULL DEFAULT '',
 online_until timestamptz, language_pairs jsonb NOT NULL DEFAULT '[]', PRIMARY KEY(org_id,user_id)
);
-- Minimal funding link survives source erasure for aggregate cap/settlement checks.
CREATE TABLE interpret_agency_sessions (
 session_id uuid PRIMARY KEY, org_id text NOT NULL, controller_user_id text NOT NULL,
 sponsor_user_id text NOT NULL, review_consent boolean NOT NULL,
 created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX interpret_agency_sessions_org ON interpret_agency_sessions(org_id,created_at);
CREATE TABLE interpret_reviews (
 id uuid PRIMARY KEY, session_id uuid NOT NULL REFERENCES interpret_sessions ON DELETE CASCADE,
 org_id text NOT NULL, requester_id text NOT NULL, assigned_user_id text,
 state text NOT NULL DEFAULT 'queued' CHECK(state IN ('queued','assigned','human','completed','cancelled')),
 share_sources boolean NOT NULL DEFAULT false, reason text NOT NULL DEFAULT '',
 revision bigint NOT NULL DEFAULT 1, room text NOT NULL UNIQUE,
 room_cleanup_pending boolean NOT NULL DEFAULT false,
 created_at timestamptz NOT NULL DEFAULT now(), expires_at timestamptz NOT NULL DEFAULT now()+interval '30 minutes'
);
CREATE UNIQUE INDEX interpret_review_active ON interpret_reviews(session_id) WHERE state IN ('queued','assigned','human');
CREATE TABLE interpret_corrections (
 id uuid PRIMARY KEY, review_id uuid NOT NULL REFERENCES interpret_reviews ON DELETE CASCADE,
 session_id uuid NOT NULL REFERENCES interpret_sessions ON DELETE CASCADE,
 turn_id uuid NOT NULL REFERENCES interpret_turns ON DELETE CASCADE,
 reviewer_id text NOT NULL, language text NOT NULL, text text NOT NULL, note text NOT NULL DEFAULT '',
 created_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE interpret_guest_invites (
 id uuid PRIMARY KEY, session_id uuid NOT NULL REFERENCES interpret_sessions ON DELETE CASCADE,
 secret_hash text NOT NULL, expires_at timestamptz NOT NULL DEFAULT now()+interval '5 minutes',
 used_by uuid
);
CREATE TABLE interpret_guests (
 id uuid PRIMARY KEY, session_id uuid NOT NULL REFERENCES interpret_sessions ON DELETE CASCADE,
 participant_id uuid NOT NULL, principal_id text NOT NULL UNIQUE, token_hash text NOT NULL UNIQUE,
 nonce uuid NOT NULL, invite_id uuid NOT NULL UNIQUE REFERENCES interpret_guest_invites,
 created_at timestamptz NOT NULL DEFAULT now(), expires_at timestamptz NOT NULL DEFAULT now()+interval '30 minutes',
 revoked_at timestamptz, UNIQUE(invite_id,nonce)
);
