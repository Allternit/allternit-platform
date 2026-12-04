-- Standing allows for vendor bot approvals (vendor bot cards step 10, gap 5).
-- "Always allow" on a card approval creates one row scoped to
-- (owner, vendor bot, tool, target). A later approval with the same scope is
-- answered by the rule, with a trace entry. Money and send-as-you actions never
-- get a row (the code refuses them). Revoking sets revoked_at; rows are kept.
CREATE TABLE IF NOT EXISTS gateway_standing_allows (
    id TEXT PRIMARY KEY,
    owner TEXT NOT NULL,
    bot_id TEXT NOT NULL,
    runtime_session_id TEXT,
    tool TEXT NOT NULL,
    target TEXT NOT NULL DEFAULT '',
    from_approval_id TEXT,
    uses INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    revoked_at TEXT
);
CREATE UNIQUE INDEX IF NOT EXISTS gateway_standing_allows_active
    ON gateway_standing_allows (owner, bot_id, tool, target) WHERE revoked_at IS NULL;
