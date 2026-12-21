-- A version from pairing alone has no heartbeat confirmation.
ALTER TABLE runtime_devices ADD COLUMN IF NOT EXISTS version_reported_at TIMESTAMPTZ;
