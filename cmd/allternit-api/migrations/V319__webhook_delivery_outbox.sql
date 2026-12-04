-- V319: durable outbox for /beta/webhooks deliveries (MCP Events step 2.2,
-- src/webhook_subscription_routes.rs).
--
-- Retries used to live in spawned tokio tasks, so a restart left rows
-- `pending` forever. Now one worker per process posts rows whose
-- `next_attempt_at` (unix milliseconds) has passed and reschedules transient
-- failures with backoff; `attempts` (V61) keeps counting attempts made. NULL
-- means "not queued": rows written before this migration keep NULL and are
-- never picked up, so old events are not sent late. Settled rows (delivered,
-- failed) are cleared back to NULL. Additive only.
ALTER TABLE webhook_deliveries ADD COLUMN next_attempt_at INTEGER;

CREATE INDEX IF NOT EXISTS idx_webhook_deliveries_due
    ON webhook_deliveries(status, next_attempt_at);
