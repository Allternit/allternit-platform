-- 208_agent_messages.sql
--
-- Agent rooms and kept messages (contracts/agent-rooms). A message to a
-- computer that is off is kept here and delivered when it returns; a room post
-- reaches every agent in the room through the same delivery path.
--
-- Text is sealed with the credential cipher (`v1:...`) and cleared as soon as
-- the message is final or safely on the computer. Existing group chats
-- (`bot_groups`, on each computer) are not touched: rooms sit next to them.
-- Everything here is erased with the account (services/account_erase.rs).
--
-- Prod runs cloud-api with ALLTERNIT_SKIP_MIGRATIONS=1; deploy-contabo.sh
-- applies this with psql before the binary swap (ops_applied_migrations).
-- Additive only, every statement is re-runnable.

-- What a runtime said it can do in its last heartbeat ("batch_v1").
ALTER TABLE runtime_devices ADD COLUMN IF NOT EXISTS delivery_features TEXT[] NOT NULL DEFAULT '{}';

-- Addresses seen in heartbeats, remembered longer than team_sessions (24 h).
CREATE TABLE IF NOT EXISTS team_addresses (
    runtime_id   TEXT NOT NULL,
    address_key  TEXT NOT NULL,
    user_id      TEXT NOT NULL,
    org_id       TEXT NOT NULL DEFAULT '',
    address      TEXT NOT NULL,
    session_id   TEXT NOT NULL DEFAULT '',
    harness      TEXT NOT NULL DEFAULT '',
    name         TEXT NOT NULL DEFAULT '',
    bot_id       TEXT,
    last_seen    TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (runtime_id, address_key)
);
CREATE INDEX IF NOT EXISTS team_addresses_key_idx ON team_addresses (address_key);
CREATE INDEX IF NOT EXISTS team_addresses_user_idx ON team_addresses (user_id);

-- One row per POST /api/v1/team/send. `pending` = the cloud still has to act;
-- `kept` = waiting in the queue (not a first attempt in flight). `fails` =
-- attempts in a row without an answer, for the wait before the next. from_address =
-- the sender's own session, checked to be theirs when accepted and at delivery.
CREATE TABLE IF NOT EXISTS team_messages (
    id               TEXT PRIMARY KEY,
    seq              BIGINT GENERATED ALWAYS AS IDENTITY,
    sender_user_id   TEXT NOT NULL,
    sender_display   TEXT NOT NULL DEFAULT '',
    idempotency_key  TEXT,
    owner_user_id    TEXT NOT NULL,
    runtime_id       TEXT NOT NULL,
    address          TEXT NOT NULL,
    session_id       TEXT NOT NULL DEFAULT '',
    reply_to         TEXT,
    from_address     TEXT,
    from_runtime_id  TEXT,
    body_cipher      TEXT,
    body_bytes       INTEGER NOT NULL DEFAULT 0,
    state            TEXT NOT NULL DEFAULT 'queued',
    stage            TEXT NOT NULL DEFAULT 'cloud',
    tier             TEXT NOT NULL DEFAULT 'pull',
    note             TEXT NOT NULL DEFAULT '',
    code             TEXT,
    hop_id           TEXT,
    progress         SMALLINT NOT NULL DEFAULT 0,
    pending          BOOLEAN NOT NULL DEFAULT TRUE,
    kept             BOOLEAN NOT NULL DEFAULT FALSE,
    unconfirmed      BOOLEAN NOT NULL DEFAULT FALSE,
    replays          SMALLINT NOT NULL DEFAULT 0,
    fails            SMALLINT NOT NULL DEFAULT 0,
    batch_key        TEXT,
    sent_target      TEXT,
    sent_via         TEXT,
    claim_id         TEXT,
    claimed_until    TIMESTAMPTZ,
    next_attempt_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    created_at       TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at       TIMESTAMPTZ NOT NULL,
    updated_at       TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX IF NOT EXISTS team_messages_idem_idx ON team_messages (sender_user_id, idempotency_key);
CREATE INDEX IF NOT EXISTS team_messages_sender_idx ON team_messages (sender_user_id, seq DESC);
CREATE INDEX IF NOT EXISTS team_messages_waiting_idx ON team_messages (runtime_id, seq) WHERE pending;
CREATE INDEX IF NOT EXISTS team_messages_owner_idx ON team_messages (owner_user_id);
CREATE INDEX IF NOT EXISTS team_messages_updated_idx ON team_messages (updated_at);

-- Batches sent in the last minutes, to stay under each computer's loop guard.
CREATE TABLE IF NOT EXISTS agent_delivery_log (
    id             BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    runtime_id     TEXT NOT NULL,
    owner_user_id  TEXT NOT NULL,
    target_key     TEXT NOT NULL,
    from_key       TEXT NOT NULL,
    from_user_id   TEXT NOT NULL,
    sent_at        TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS agent_delivery_log_runtime_idx ON agent_delivery_log (runtime_id, sent_at);
CREATE INDEX IF NOT EXISTS agent_delivery_log_sent_idx ON agent_delivery_log (sent_at);

CREATE TABLE IF NOT EXISTS agent_rooms (
    id              TEXT PRIMARY KEY,
    owner_user_id   TEXT NOT NULL,
    name            TEXT NOT NULL,
    last_seq        BIGINT NOT NULL DEFAULT 0,
    paused_at       TIMESTAMPTZ,
    wakes_since     TIMESTAMPTZ NOT NULL DEFAULT now(),
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS agent_rooms_owner_idx ON agent_rooms (owner_user_id);

CREATE TABLE IF NOT EXISTS agent_room_people (
    room_id     TEXT NOT NULL REFERENCES agent_rooms (id) ON DELETE CASCADE,
    user_id     TEXT NOT NULL,
    display     TEXT NOT NULL DEFAULT '',
    role        TEXT NOT NULL DEFAULT 'member' CHECK (role IN ('owner', 'member')),
    status      TEXT NOT NULL DEFAULT 'invited' CHECK (status IN ('invited', 'joined')),
    read_seq    BIGINT NOT NULL DEFAULT 0,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (room_id, user_id)
);
CREATE INDEX IF NOT EXISTS agent_room_people_user_idx ON agent_room_people (user_id);

-- delivered_seq: the member's one position, moved only on confirmed delivery.
-- cause_depth / cause_at: the post that last woke it, for the depth of a post
-- that names no replyTo.
CREATE TABLE IF NOT EXISTS agent_room_members (
    id             TEXT PRIMARY KEY,
    room_id        TEXT NOT NULL REFERENCES agent_rooms (id) ON DELETE CASCADE,
    owner_user_id  TEXT NOT NULL,
    runtime_id     TEXT NOT NULL,
    address        TEXT NOT NULL,
    address_key    TEXT NOT NULL,
    harness        TEXT NOT NULL DEFAULT '',
    display        TEXT NOT NULL DEFAULT '',
    bot_id         TEXT,
    joined_seq     BIGINT NOT NULL DEFAULT 0,
    delivered_seq  BIGINT NOT NULL DEFAULT 0,
    last_batch_at  TIMESTAMPTZ,
    everyone_at    TIMESTAMPTZ,
    cause_depth    INTEGER,
    cause_at       TIMESTAMPTZ,
    joined_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (room_id, runtime_id, address_key)
);
CREATE INDEX IF NOT EXISTS agent_room_members_runtime_idx ON agent_room_members (runtime_id);
CREATE INDEX IF NOT EXISTS agent_room_members_owner_idx ON agent_room_members (owner_user_id);

-- author_key: the member id for an agent, the user id for a person.
CREATE TABLE IF NOT EXISTS agent_room_posts (
    id                TEXT PRIMARY KEY,
    room_id           TEXT NOT NULL REFERENCES agent_rooms (id) ON DELETE CASCADE,
    seq               BIGINT NOT NULL,
    author_kind       TEXT NOT NULL CHECK (author_kind IN ('person', 'agent')),
    author_key        TEXT NOT NULL,
    author_user_id    TEXT NOT NULL,
    author_display    TEXT NOT NULL DEFAULT '',
    author_member_id  TEXT,
    author_address    TEXT,
    body_cipher       TEXT NOT NULL,
    body_bytes        INTEGER NOT NULL DEFAULT 0,
    mentions          TEXT[] NOT NULL DEFAULT '{}',
    reply_to          TEXT,
    depth             INTEGER NOT NULL DEFAULT 0,
    idempotency_key   TEXT NOT NULL,
    created_at        TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (room_id, seq),
    UNIQUE (room_id, author_key, idempotency_key)
);
CREATE INDEX IF NOT EXISTS agent_room_posts_author_idx ON agent_room_posts (author_user_id);
CREATE INDEX IF NOT EXISTS agent_room_posts_created_idx ON agent_room_posts (created_at);

-- One row per post and member: the receipt, and the member's queue.
CREATE TABLE IF NOT EXISTS agent_room_receipts (
    post_id          TEXT NOT NULL REFERENCES agent_room_posts (id) ON DELETE CASCADE,
    member_id        TEXT NOT NULL,
    room_id          TEXT NOT NULL,
    seq              BIGINT NOT NULL,
    state            TEXT NOT NULL DEFAULT 'queued',
    stage            TEXT NOT NULL DEFAULT 'cloud',
    tier             TEXT NOT NULL DEFAULT 'pull',
    note             TEXT NOT NULL DEFAULT '',
    hop_id           TEXT,
    progress         SMALLINT NOT NULL DEFAULT 0,
    pending          BOOLEAN NOT NULL DEFAULT TRUE,
    wake             BOOLEAN NOT NULL DEFAULT FALSE,
    agent_wake       BOOLEAN NOT NULL DEFAULT FALSE,
    unconfirmed      BOOLEAN NOT NULL DEFAULT FALSE,
    replays          SMALLINT NOT NULL DEFAULT 0,
    fails            SMALLINT NOT NULL DEFAULT 0,
    batch_key        TEXT,
    claim_id         TEXT,
    claimed_until    TIMESTAMPTZ,
    next_attempt_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    created_at       TIMESTAMPTZ NOT NULL DEFAULT now(),
    at               TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (post_id, member_id)
);
CREATE INDEX IF NOT EXISTS agent_room_receipts_member_idx ON agent_room_receipts (member_id, seq) WHERE pending;
CREATE INDEX IF NOT EXISTS agent_room_receipts_at_idx ON agent_room_receipts (at);

-- Every state a receipt went through. Rows are only ever added, and go with the receipt.
CREATE TABLE IF NOT EXISTS agent_room_receipt_trace (
    id         BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    post_id    TEXT NOT NULL,
    member_id  TEXT NOT NULL,
    state      TEXT NOT NULL,
    stage      TEXT NOT NULL,
    note       TEXT NOT NULL DEFAULT '',
    at         TIMESTAMPTZ NOT NULL DEFAULT now(),
    FOREIGN KEY (post_id, member_id) REFERENCES agent_room_receipts (post_id, member_id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS agent_room_receipt_trace_idx ON agent_room_receipt_trace (post_id, member_id, id);

-- Wakes caused by agents, for the pause. Kept apart from posts so that
-- deleting a post does not lower the count.
CREATE TABLE IF NOT EXISTS agent_room_wakes (
    id       BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    room_id  TEXT NOT NULL REFERENCES agent_rooms (id) ON DELETE CASCADE,
    wakes    INTEGER NOT NULL,
    at       TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS agent_room_wakes_room_idx ON agent_room_wakes (room_id, at);
