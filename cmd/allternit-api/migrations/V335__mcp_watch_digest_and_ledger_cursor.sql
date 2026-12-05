-- V335: MCP Events step 4.2 follow-up (contract C8, C13).
--
-- `mcp_watches.digest_window_seconds`: a watch's C8 digest window (0 = off,
-- else 300 to 86400); its events collect into one wake per window.
-- `mcp_event_subscriptions.ledger_cursor`: where the Allternit-source pump
-- (src/mcp_events_overview.rs) has read the owner ledger up to, so a restart
-- resumes instead of starting from now. NULL until the first read.
-- Additive only.
ALTER TABLE mcp_watches ADD COLUMN digest_window_seconds INTEGER NOT NULL DEFAULT 0;
ALTER TABLE mcp_event_subscriptions ADD COLUMN ledger_cursor TEXT;
