-- PROD-SQL for V317 (inbox_ready_seq). For Eoj to apply by hand, only where needed.
--
-- allternit-api applies `migrations/V317__inbox_ready_seq.sql` itself when it
-- starts (refinery, embedded at build time) on Desktop, paid computers and the
-- Contabo data-plane. Apply this file only on a host whose allternit-api runs
-- with migrations skipped, or to create the table before the new binary starts:
--
--   sqlite3 <path-to-allternit.db> < V317__inbox_ready_seq.PROD-SQL.sql
--
-- It is the same statement as V317 and safe to run again, so the startup
-- migration that follows is a no-op. Additive only: no existing table changes.
-- Check afterwards:  SELECT name FROM sqlite_master WHERE name = 'inbox_ready_seq';
CREATE TABLE IF NOT EXISTS inbox_ready_seq (
    owner      TEXT NOT NULL,
    item_id    TEXT NOT NULL,
    seq        INTEGER NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY (owner, item_id)
);
