-- V348: batches from the cloud (`src/room_delivery.rs`, contracts/agent-rooms).
--
-- `POST /bot-routing/deliver-batch` brings up to 20 kept messages or room posts
-- for one session as one `agent_hops` row. `message_items` remembers each item on
-- (owner, target, item_id), so a retry in another batch never lands twice; its
-- state is its hop's. `reported_rank` is the furthest state the cloud confirmed
-- hearing in a heartbeat. No text is stored: the cloud sends it again on a retry.
CREATE TABLE IF NOT EXISTS message_items (
    owner TEXT NOT NULL,
    -- The live session address, lowercase.
    target TEXT NOT NULL,
    -- Message id or post id.
    item_id TEXT NOT NULL,
    hop_id TEXT NOT NULL,
    reported_rank INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    PRIMARY KEY (owner, target, item_id)
);
CREATE INDEX IF NOT EXISTS idx_message_items_hop ON message_items(hop_id);

-- An app bot's turn on a room batch. When its hop reaches `answered` the reply is
-- posted to the room as that member, once (the hop id is the idempotency key).
CREATE TABLE IF NOT EXISTS room_answers (
    hop_id TEXT PRIMARY KEY,
    owner TEXT NOT NULL,
    room_id TEXT NOT NULL,
    member_id TEXT NOT NULL,
    -- The post it answers.
    reply_to TEXT,
    -- waiting | posted | passed | failed
    state TEXT NOT NULL DEFAULT 'waiting',
    attempts INTEGER NOT NULL DEFAULT 0,
    -- Unix seconds.
    next_at INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_room_answers_waiting ON room_answers(state, next_at);

-- When a hop that never got past `stored` was last taken up again.
ALTER TABLE agent_hops ADD COLUMN attempted_at TEXT;
