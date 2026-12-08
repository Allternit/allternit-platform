-- V345: Google Drive sources and mounts (Projects redesign lane P3,
-- handoffs/projects-redesign-2026-12-07/CONTRACT.md section 3).
--
-- A source is a place Drive files come from: `gdrive_local` is Google Drive
-- for desktop's folder on this computer (found by `drive_mounts::discover`),
-- `gdrive_picked` is files picked in Google's picker (filled by cloud-api).
-- A mount is one folder (or set of picked files) of a source, shown in one or
-- more targets: a project, a bot, a session, a computer, the Library or a space. The
-- extracted text and its search index live in `<data dir>/drive-mounts/
-- index.sqlite`, not here, so this database stays small.
--
-- V-number: 345 sits above origin/main (V317) and every open PR (V339) with
-- room for lanes P1 and P2. Refinery runs with abort_missing off (db.rs), so
-- a lower number merged later still applies. Additive only.
CREATE TABLE IF NOT EXISTS drive_sources (
    id            TEXT PRIMARY KEY,
    user_id       TEXT NOT NULL,
    kind          TEXT NOT NULL CHECK (kind IN ('gdrive_local', 'gdrive_picked')),
    label         TEXT NOT NULL,
    computer_id   TEXT,
    path          TEXT,
    account_email TEXT,
    status        TEXT NOT NULL DEFAULT 'syncing',
    error         TEXT,
    last_sync_at  TEXT,
    created_at    TEXT NOT NULL,
    updated_at    TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_drive_sources_user ON drive_sources (user_id);

CREATE TABLE IF NOT EXISTS drive_mounts (
    id           TEXT PRIMARY KEY,
    user_id      TEXT NOT NULL,
    source_id    TEXT NOT NULL REFERENCES drive_sources(id) ON DELETE CASCADE,
    label        TEXT NOT NULL,
    -- Folder inside the source, relative to its root ('' = the whole source).
    path         TEXT NOT NULL DEFAULT '',
    -- gdrive_picked: JSON array of Drive file ids; NULL for a folder mount.
    file_ids     TEXT,
    access       TEXT NOT NULL DEFAULT 'read' CHECK (access IN ('read', 'ask_write')),
    status       TEXT NOT NULL DEFAULT 'syncing',
    error        TEXT,
    files        INTEGER NOT NULL DEFAULT 0,
    indexed      INTEGER NOT NULL DEFAULT 0,
    last_sync_at TEXT,
    created_at   TEXT NOT NULL,
    updated_at   TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_drive_mounts_user ON drive_mounts (user_id);
CREATE INDEX IF NOT EXISTS idx_drive_mounts_source ON drive_mounts (source_id);

CREATE TABLE IF NOT EXISTS drive_mount_targets (
    mount_id    TEXT NOT NULL REFERENCES drive_mounts(id) ON DELETE CASCADE,
    target_kind TEXT NOT NULL CHECK (target_kind IN ('project', 'bot', 'computer', 'library', 'space', 'session')),
    target_id   TEXT NOT NULL,
    PRIMARY KEY (mount_id, target_kind, target_id)
);
CREATE INDEX IF NOT EXISTS idx_drive_mount_targets_target ON drive_mount_targets (target_kind, target_id);
