-- Additive workspace identity. Old binaries ignore these fields.
ALTER TABLE spaces ADD COLUMN IF NOT EXISTS logo TEXT;
CREATE TABLE IF NOT EXISTS space_private_profiles (
    user_id TEXT PRIMARY KEY,
    name TEXT NOT NULL DEFAULT 'Private',
    color TEXT NOT NULL DEFAULT '#5c5c5a',
    logo TEXT
);
