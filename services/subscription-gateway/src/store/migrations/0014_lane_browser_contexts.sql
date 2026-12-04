-- Safari lane (vendor bot cards step 8f).
-- accounts.browser: which browser holds the account's session. Existing rows are 'chrome' (the lane's own Chrome
-- profile); 'safari' = one dedicated Safari window driven through Apple Events (macOS only).
ALTER TABLE accounts ADD COLUMN browser TEXT NOT NULL DEFAULT 'chrome';
-- lane_contexts: the conversation the lanes MCP `send` opened on each lane, so a gateway restart keeps it (GAP 17).
CREATE TABLE lane_contexts (
  lane_id TEXT PRIMARY KEY,
  adapter_id TEXT NOT NULL,
  context_id TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
