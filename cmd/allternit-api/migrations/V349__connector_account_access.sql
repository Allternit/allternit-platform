-- What agents may do with one connected mail or calendar account
-- (mail_connector_bridge.rs). No row means 'ask': agents read, organise and
-- draft, and every send waits for the person's approval.
-- connection_id is connector_connections.id. '' is the connector-wide default:
-- it covers accounts with no row of their own, and a sign-in from before
-- connector_connections had account rows.
CREATE TABLE IF NOT EXISTS connector_account_access (
    user_id       TEXT NOT NULL,
    connector_id  TEXT NOT NULL,
    connection_id TEXT NOT NULL DEFAULT '',
    level         TEXT NOT NULL CHECK (level IN ('off', 'read', 'draft', 'ask')),
    updated_at    DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    PRIMARY KEY (user_id, connector_id, connection_id)
);
