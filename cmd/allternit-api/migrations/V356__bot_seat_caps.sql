-- Seat caps: the limit a bot's company seat puts on it (src/seat_caps.rs). Kept apart from
-- `agents.config` so re-sending a bot's config can never loosen it, and with no foreign key so
-- deleting and restoring a bot keeps its cap.
CREATE TABLE IF NOT EXISTS bot_seat_caps (
    bot_id         TEXT PRIMARY KEY,
    owner          TEXT NOT NULL,
    mode           TEXT NOT NULL,      -- ask | limit | none ('none' = lifted; the row keeps `version` growing)
    per_item_cents INTEGER,            -- limit: most one spend may be. 0 (or NULL) = nothing passes on its own
    per_day_cents  INTEGER,            -- limit: most a UTC day may add up to. NULL = no daily amount
    seat_id        TEXT,
    org            TEXT,               -- organization id, or 'personal'
    version        INTEGER NOT NULL,
    created_at     TEXT NOT NULL,
    updated_at     TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_bot_seat_caps_owner ON bot_seat_caps(owner);

-- Money a capped bot spent on its own under a `limit` cap (src/seat_money.rs).
CREATE TABLE IF NOT EXISTS bot_seat_spends (
    id           TEXT PRIMARY KEY,
    owner        TEXT NOT NULL,
    bot_id       TEXT NOT NULL,
    app          TEXT NOT NULL,
    tool         TEXT NOT NULL,
    amount_cents INTEGER NOT NULL,
    day          TEXT NOT NULL,        -- UTC, YYYY-MM-DD
    state        TEXT NOT NULL,        -- held (reserved, or outcome unknown) | spent | released (known failure)
    created_at   TEXT NOT NULL,
    settled_at   TEXT
);
CREATE INDEX IF NOT EXISTS idx_bot_seat_spends_day ON bot_seat_spends(bot_id, day);

-- Runtime sessions whose tools a cap holds, and for which bot: a chat's runtime session can have
-- another id than the chat, so its metadata alone does not name the bot.
CREATE TABLE IF NOT EXISTS bot_seat_cap_sessions (
    session_id TEXT NOT NULL,
    bot_id     TEXT NOT NULL,
    held_at    TEXT NOT NULL,
    PRIMARY KEY (session_id, bot_id)
);
CREATE INDEX IF NOT EXISTS idx_bot_seat_cap_sessions_bot ON bot_seat_cap_sessions(bot_id);

-- The seat rule last taken from each synced company row, so a row that has not changed never
-- undoes what a person lifted.
CREATE TABLE IF NOT EXISTS bot_seat_cap_rows (
    owner      TEXT NOT NULL,
    org        TEXT NOT NULL,
    bot_id     TEXT NOT NULL,
    rule       TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (owner, org, bot_id)
);
