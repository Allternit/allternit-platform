-- Memory summary: "Auto-manage memory" setting. Off by default; additive.
ALTER TABLE memory_drives ADD COLUMN auto_manage INTEGER NOT NULL DEFAULT 0;
