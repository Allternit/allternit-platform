-- V331: per-user notification mode per event key (MCP Events step 3.5,
-- src/event_notify_prefs.rs, CONTRACT C9). key is `<connectorId>:<event>` or a
-- registry name; mode is push | digest | mute. A key with no row uses the
-- built-in default (decision D). Additive only.
CREATE TABLE IF NOT EXISTS event_notify_prefs (
    user_id    TEXT NOT NULL,
    key        TEXT NOT NULL,
    mode       TEXT NOT NULL CHECK (mode IN ('push', 'digest', 'mute')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    PRIMARY KEY (user_id, key)
);

-- One digest window per user (decision C: 60 minutes unless changed).
CREATE TABLE IF NOT EXISTS event_notify_settings (
    user_id                TEXT PRIMARY KEY,
    digest_window_seconds  INTEGER NOT NULL DEFAULT 3600,
    updated_at             TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);
