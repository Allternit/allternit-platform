-- V318: durable MCP watches (MCP Events contract C4, src/mcp_watch_store.rs).
--
-- The in-memory watch map in src/mcp_events_client.rs stays the live view;
-- this table is the copy that survives a restart. `state` is active, paused,
-- lapsed or ended. `cursor` stays NULL until the first poll batch returns one
-- and is never set back to NULL. `delivery` is poll or webhook.
-- `subscription_id` is the events subscription a webhook watch created (NULL
-- when it reused one the user already had), so Stop after a restart
-- unsubscribes it. `lease_until`,
-- `cursor_at`, `created_at` and `updated_at` are RFC 3339 UTC. `when_json` is
-- reserved for the C8 event filters. Additive only and safe to run again.
CREATE TABLE IF NOT EXISTS mcp_watches (
    id             TEXT PRIMARY KEY,
    user_id        TEXT NOT NULL,
    connector_id   TEXT NOT NULL,
    event          TEXT NOT NULL,
    arguments_json TEXT NOT NULL DEFAULT '{}',
    session_id     TEXT NOT NULL,
    bot_id         TEXT,
    delivery       TEXT NOT NULL DEFAULT 'poll',
    subscription_id TEXT,
    cursor         TEXT,
    cursor_at      TEXT,
    lease_until    TEXT NOT NULL,
    state          TEXT NOT NULL DEFAULT 'active',
    state_reason   TEXT,
    instruction    TEXT,
    when_json      TEXT,
    created_at     TEXT NOT NULL,
    updated_at     TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_mcp_watches_state ON mcp_watches (state);
CREATE INDEX IF NOT EXISTS idx_mcp_watches_user ON mcp_watches (user_id, state);
