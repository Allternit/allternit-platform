-- V330: MCP event wake pipeline (MCP Events contract C5, src/mcp_wake.rs).
--
-- mcp_wake_queue: one open batch per watch. The first event opens it and sets
-- `due_ms` (60 s later, decision C; an "act" triage moves it to now). Extra
-- events are collected, never dropped: `total` counts them, `lines_json`
-- keeps the first 10 lines a wake carries ("and N more" covers the rest).
-- The row is removed when its batch is woken or stopped by the budget.
--
-- mcp_wake_turns: one row per woken turn (watch wakes) and per automation run
-- counted against the owner's budget. `id` is the wake origin a turn carries,
-- so an event the turn caused is recognised as the runtime's own (loop guard).
-- `spent_microusd` is the recorded model spend of the turn.
--
-- mcp_wake_budget: daily counters per scope (`watch:<id>` or `user:<id>`),
-- `day` = UTC YYYY-MM-DD. Defaults (decision B): 20 wakes a day per watch, 60
-- a day per user, spending stops at $1.00 a day per user.
--
-- mcp_wake_limits: an owner's edits of those defaults, per scope; NULL keeps
-- the default. A `user:<id>` row holds the user's wakes per day, spend per
-- day and `watch_wakes_per_day` (the default for each of their watches); a
-- `watch:<id>` row holds that watch's own wakes per day. Edited through
-- GET/PUT /api/v1/mcp/wake-limits and PUT /api/v1/mcp/watches/:id/wake-limit.
--
-- Times are epoch milliseconds (`*_ms`) or SQLite datetime text (`*_at`).
-- Additive only and safe to run again.
CREATE TABLE IF NOT EXISTS mcp_wake_queue (
    watch_id     TEXT PRIMARY KEY,
    user_id      TEXT NOT NULL,
    session_id   TEXT NOT NULL,
    bot_id       TEXT NOT NULL,
    event        TEXT NOT NULL,
    server_name  TEXT NOT NULL,
    instruction  TEXT,
    lines_json   TEXT NOT NULL DEFAULT '[]',
    total        INTEGER NOT NULL DEFAULT 0,
    opened_ms    INTEGER NOT NULL,
    due_ms       INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_mcp_wake_queue_due ON mcp_wake_queue (due_ms);

CREATE TABLE IF NOT EXISTS mcp_wake_turns (
    id             TEXT PRIMARY KEY,
    user_id        TEXT NOT NULL,
    watch_id       TEXT,
    session_id     TEXT,
    origin         TEXT NOT NULL DEFAULT 'watch',
    lines          INTEGER NOT NULL DEFAULT 0,
    started_ms     INTEGER NOT NULL,
    started_at     TEXT NOT NULL,
    finished_at    TEXT,
    spent_microusd INTEGER NOT NULL DEFAULT 0,
    error          TEXT
);
CREATE INDEX IF NOT EXISTS idx_mcp_wake_turns_watch ON mcp_wake_turns (watch_id, started_ms);
CREATE INDEX IF NOT EXISTS idx_mcp_wake_turns_user ON mcp_wake_turns (user_id, started_ms);
CREATE INDEX IF NOT EXISTS idx_mcp_wake_turns_session ON mcp_wake_turns (session_id, started_ms);

CREATE TABLE IF NOT EXISTS mcp_wake_budget (
    scope           TEXT NOT NULL,
    day             TEXT NOT NULL,
    wakes           INTEGER NOT NULL DEFAULT 0,
    spent_microusd  INTEGER NOT NULL DEFAULT 0,
    reached         TEXT,
    PRIMARY KEY (scope, day)
);

CREATE TABLE IF NOT EXISTS mcp_wake_limits (
    scope                   TEXT PRIMARY KEY,
    wakes_per_day           INTEGER,
    spend_per_day_microusd  INTEGER,
    watch_wakes_per_day     INTEGER,
    updated_at              TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
