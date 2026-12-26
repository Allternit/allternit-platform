-- Which bot may use which Vault item without asking (`src/vault_items.rs`, docs security/vault).
-- `item_id` is `saved:<name>` (a saved login, kept in the sealed credentials file) or
-- `bot:<agent_secrets.id>` (a bot's key). `site` and `item_created_at` are the item's at the time
-- the rule was set: when either differs from the item, the rule counts as Ask. No value is ever
-- stored here. Additive only: an older version ignores both tables.
-- No foreign key to `agents` on purpose: `trash::cascade_delete` follows CASCADE keys by the first
-- primary key column, which is `user_id` here, so purging one bot would drop every rule its owner
-- has. A deleted bot's rules do nothing, and restoring the bot brings them back into use.
CREATE TABLE IF NOT EXISTS bot_access_rules (
    user_id         TEXT NOT NULL,
    item_id         TEXT NOT NULL,
    bot_id          TEXT NOT NULL,
    item_kind       TEXT NOT NULL CHECK (item_kind IN ('login', 'key')),
    rule            TEXT NOT NULL CHECK (rule IN ('ask', 'day', 'always')),
    site            TEXT,
    item_created_at TEXT NOT NULL,
    -- `day` rules only (RFC 3339).
    expires_at      TEXT,
    updated_at      TEXT NOT NULL,
    PRIMARY KEY (user_id, item_id, bot_id)
);

-- When a bot last used an item (`last_used_at` in the Vault list).
CREATE TABLE IF NOT EXISTS vault_item_uses (
    user_id      TEXT NOT NULL,
    item_id      TEXT NOT NULL,
    last_used_at TEXT NOT NULL,
    PRIMARY KEY (user_id, item_id)
);
