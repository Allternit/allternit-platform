-- Additive upgrade from the P1 observation/journal schema. No provider data copied.
BEGIN IMMEDIATE;
CREATE TABLE IF NOT EXISTS freight_state (
    kind TEXT NOT NULL,
    id TEXT NOT NULL,
    version INTEGER NOT NULL,
    body TEXT NOT NULL,
    expires_at TEXT,
    PRIMARY KEY(kind, id)
);
PRAGMA user_version=2;
COMMIT;
