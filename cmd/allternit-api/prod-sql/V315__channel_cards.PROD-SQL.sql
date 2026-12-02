-- PROD-SQL for V315 (channel_cards). For Eoj to apply by hand, only where needed.
--
-- allternit-api applies `migrations/V315__channel_cards.sql` itself when it
-- starts (refinery, embedded at build time) on Desktop, paid computers and the
-- Contabo data-plane. Apply this file only on a host whose allternit-api runs
-- with migrations skipped, or to create the table before the new binary starts:
--
--   sqlite3 <path-to-allternit.db> < V315__channel_cards.PROD-SQL.sql
--
-- It is the same statements as V315 and safe to run again, so the startup
-- migration that follows is a no-op. Additive only: no existing table changes.
-- Check afterwards:  SELECT name FROM sqlite_master WHERE name IN ('channel_cards', 'idx_channel_cards_message');
CREATE TABLE IF NOT EXISTS channel_cards (
    card_id         TEXT PRIMARY KEY,
    binding_id      TEXT NOT NULL,
    provider        TEXT NOT NULL,
    conversation_id TEXT NOT NULL,
    message_id      TEXT,
    envelope        TEXT NOT NULL,
    state           TEXT NOT NULL DEFAULT '{}',
    lang_source     TEXT NOT NULL,
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_channel_cards_message
    ON channel_cards (binding_id, conversation_id, message_id);
