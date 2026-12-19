ALTER TABLE computer_control_grants ADD COLUMN expiry_logged INTEGER NOT NULL DEFAULT 0;

-- Health samples for Control's Overview (step A3): every 5 minutes the
-- runtime adds how many counted computers were up to the half-hour slot of
-- their place ('place:<group id>') or, for computers in no place, of their
-- owner ('unplaced:<owner_type>:<owner_id>'). A slot's health is
-- online_sum / total_sum; a slot with no row is unknown. Kept for 2 days.
CREATE TABLE IF NOT EXISTS control_health_samples (
    scope_key  TEXT NOT NULL,
    -- Unix seconds, a multiple of 1800.
    slot_start INTEGER NOT NULL,
    online_sum INTEGER NOT NULL DEFAULT 0,
    total_sum  INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (scope_key, slot_start)
);
