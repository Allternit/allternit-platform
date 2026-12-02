-- V314: Ready for you seen marker (OpenUI channels CONTRACT §7/§9, src/inbox_needs.rs).
--
-- `ready_action` drafts live in `inbox_items` (type = 'ready_action'); their
-- `readySeq` and answer card sit in `metadata`, so no column is added there.
-- This table only remembers the newest seq the owner has seen (skip or
-- all-answered). The runtime only ever moves it forward. Keyed on the same
-- owner scope as `inbox_state.owner` (V232). Safe to run again.
CREATE TABLE IF NOT EXISTS inbox_ready_seen (
    owner      TEXT PRIMARY KEY,
    seen_seq   INTEGER NOT NULL DEFAULT 0,
    updated_at TEXT NOT NULL
);
