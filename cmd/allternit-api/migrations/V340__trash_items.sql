-- Trash: hold → Undo → Recently deleted (30 days) → purge
-- (Projects redesign CONTRACT §1).
--
-- One ledger row per deleted item. Tables that already carry a soft-delete
-- column (bb_projects, bb_threads, content_artifacts) keep using it and the
-- ledger points at the rows (`undo` ops of type "soft"). Every other kind
-- moves its rows here as JSON (`undo` ops of type "row"/"set"), so no reader
-- of those tables can leak a deleted item and none of them had to change.
-- Restore replays `undo`; the hourly purge task deletes the ledger row, the
-- soft rows, the files in `blobs` and runs `hooks` (e.g. delete the engine
-- session) once `purge_at` passes.
CREATE TABLE IF NOT EXISTS trash_items (
    kind        TEXT NOT NULL,
    item_id     TEXT NOT NULL,
    owner_id    TEXT NOT NULL,
    name        TEXT NOT NULL DEFAULT '',
    parent_kind TEXT,
    parent_id   TEXT,
    parent_name TEXT,
    deleted_at  TEXT NOT NULL,          -- RFC 3339 UTC, millisecond precision
    deleted_by  TEXT NOT NULL,
    purge_at    TEXT NOT NULL,          -- deleted_at + 30 days, same format
    undo        TEXT NOT NULL DEFAULT '[]',
    blobs       TEXT NOT NULL DEFAULT '[]',
    hooks       TEXT NOT NULL DEFAULT '[]',
    PRIMARY KEY (kind, item_id)
);

CREATE INDEX IF NOT EXISTS idx_trash_items_owner
    ON trash_items(owner_id, deleted_at DESC);
CREATE INDEX IF NOT EXISTS idx_trash_items_purge
    ON trash_items(purge_at);

-- Purge side effects must survive network/filesystem failures and restarts.
CREATE TABLE IF NOT EXISTS trash_cleanup (
    id TEXT PRIMARY KEY,
    blobs TEXT NOT NULL DEFAULT '[]',
    hooks TEXT NOT NULL DEFAULT '[]'
);

-- These stores already carry deleted_at; record the deleting principal too.
ALTER TABLE bb_projects ADD COLUMN deleted_by TEXT;
ALTER TABLE bb_threads ADD COLUMN deleted_by TEXT;
ALTER TABLE content_artifacts ADD COLUMN deleted_by TEXT;
