-- V333: MCP Events step 3.4 follow-up. event_digest_queue holds events whose notify mode is
-- Digest until the user's window (counted from the first queued item) ends; then one
-- summary push is sent and the rows are deleted. approval_push_marker records an approval
-- push already sent, so a restart never repeats it. Additive only.
CREATE TABLE IF NOT EXISTS event_digest_queue (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id    TEXT NOT NULL,
    key        TEXT NOT NULL,
    connector  TEXT NOT NULL,
    event      TEXT NOT NULL,
    line       TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS event_digest_queue_user ON event_digest_queue(user_id, created_at);
CREATE TABLE IF NOT EXISTS approval_push_marker (
    job_id    TEXT PRIMARY KEY,
    pushed_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);
