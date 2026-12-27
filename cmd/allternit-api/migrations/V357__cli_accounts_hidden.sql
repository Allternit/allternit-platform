-- Sign-in folders the person already had (~/.allternit/<bin>-profiles/<name>)
-- become cli_accounts rows in place: home_dir is that exact path. Removing one
-- keeps its folder, so the row stays with hidden = 1 and is not adopted again.
-- The index is not unique: rows that already share a folder must not fail here.
ALTER TABLE cli_accounts ADD COLUMN hidden INTEGER NOT NULL DEFAULT 0;
CREATE INDEX IF NOT EXISTS idx_cli_accounts_home ON cli_accounts(user_id, tool_id, home_dir);
-- A bot can still name an account that was removed, or one from the computer it
-- was copied from. gizzi ran those on the default login and now refuses an
-- account it doesn't know, so clear the id: the bot keeps running as before.
UPDATE agents SET config = json_remove(config, '$.cli_account_id')
WHERE CASE WHEN json_valid(config) THEN
    json_extract(config, '$.cli_account_id') LIKE 'ca\_%' ESCAPE '\'
    AND json_extract(config, '$.cli_account_id') NOT IN (SELECT id FROM cli_accounts)
  ELSE 0 END;
