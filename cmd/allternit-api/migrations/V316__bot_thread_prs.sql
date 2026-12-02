-- Additive only. Pull requests a bot thread opened (Projects gap G2).
-- Rows come from the receipt line `Opened PR: <url>` in a thread turn's reply
-- (`pr_ledger::parse_receipts`) and are kept current by `CiService::snapshot`.
CREATE TABLE IF NOT EXISTS bot_thread_prs (
    thread_id TEXT NOT NULL,
    project_id TEXT NOT NULL,
    user_id TEXT NOT NULL,
    repo TEXT NOT NULL,
    number INTEGER NOT NULL,
    url TEXT NOT NULL,
    state TEXT NOT NULL DEFAULT 'open',
    checks TEXT NOT NULL DEFAULT 'none',
    head_sha TEXT,
    branch TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (thread_id, repo, number)
);
CREATE INDEX IF NOT EXISTS idx_bot_thread_prs_project ON bot_thread_prs (project_id, user_id);

-- `merged` dependency condition. `bot_thread_deps.condition` has a CHECK of
-- ('result', 'approval') that SQLite cannot widen in place, so a merged edge
-- is stored as a `result` edge plus a row here. The dependent starts once the
-- dependency has a result AND one of its PRs is merged.
CREATE TABLE IF NOT EXISTS bot_thread_dep_merged (
    thread_id TEXT NOT NULL REFERENCES bot_threads(id) ON DELETE CASCADE,
    depends_on TEXT NOT NULL,
    PRIMARY KEY (thread_id, depends_on)
);
