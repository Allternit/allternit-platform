-- What the computer is ("Mac16,11", "LENOVO ThinkPad X1 laptop"), sent with its heartbeat.
ALTER TABLE runtime_devices ADD COLUMN IF NOT EXISTS hardware_model TEXT;
