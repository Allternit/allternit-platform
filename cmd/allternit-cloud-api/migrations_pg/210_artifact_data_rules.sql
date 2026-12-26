-- Who may read and write an app's shared storage (artifact_storage, scope
-- 'shared'). No row = 'invited', which is how it worked before this table:
-- everyone the app is shared with. 'owner' keeps it to the app's owner.
-- There is no public audience on purpose; the check refuses one.
--
-- Additive and idempotent. Apply before the release that reads it.
CREATE TABLE IF NOT EXISTS artifact_data_rules (
  artifact_id  TEXT NOT NULL REFERENCES artifacts(id) ON DELETE CASCADE,
  resource     TEXT NOT NULL CHECK (resource = 'shared_data'),
  action       TEXT NOT NULL CHECK (action IN ('read', 'write')),
  audience     TEXT NOT NULL CHECK (audience IN ('invited', 'owner')),
  updated_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
  PRIMARY KEY (artifact_id, resource, action)
);
