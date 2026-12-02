-- PROD-SQL for V314 (inbox_ready_seen). For Eoj to apply by hand, only where needed.
--
-- allternit-api applies `migrations/V314__inbox_ready_seen.sql` itself when it
-- starts (refinery, embedded at build time) on Desktop, paid computers and the
-- Contabo data-plane. Apply this file only on a host whose allternit-api runs
-- with migrations skipped, or to create the table before the new binary starts:
--
--   sqlite3 <path-to-allternit.db> < V314__inbox_ready_seen.PROD-SQL.sql
--
-- It is the same statement as V314 and safe to run again, so the startup
-- migration that follows is a no-op. Additive only: no existing table changes.
-- Check afterwards:  SELECT name FROM sqlite_master WHERE name = 'inbox_ready_seen';
CREATE TABLE IF NOT EXISTS inbox_ready_seen (
    owner      TEXT PRIMARY KEY,
    seen_seq   INTEGER NOT NULL DEFAULT 0,
    updated_at TEXT NOT NULL
);
