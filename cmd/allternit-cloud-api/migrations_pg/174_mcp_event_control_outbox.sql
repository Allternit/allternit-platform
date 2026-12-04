-- MCP Events control outbox (MCP Events program step 2.3, cloud 174;
-- handoffs/mcp-events-2026-12-04/CONTRACT.md C1).
--
-- 1. The error-code dialect a subscription was made in. `official` = the
--    client declared io.modelcontextprotocol/events (codes -32023..-32027);
--    `legacy` = the pre-spec codes (-32011..-32015). NULL = made before 174,
--    read as legacy. Its `terminated` envelope uses this set.
-- 2. `terminated` notices (owner end, revoke, expiry) wait here and are
--    retried with the delivery worker's backoff, instead of one POST from a
--    spawned task that a restart or a slow receiver lost. One notice per
--    subscription lifetime: `dedupe_key` = `<subscription id>:<refresh_before
--    of that lifetime>`, so expiry followed by an owner end sends one, and a
--    renewed subscription can get a new one. `id` is the `webhook-id` of every
--    attempt (`msg_terminated_<hex>`), so receivers can deduplicate retries.
--    The callback URL and secret are read from platform_webhooks at send time
--    (no second copy of the secret).
--
-- Prod runs cloud-api with ALLTERNIT_SKIP_MIGRATIONS=1, so the server never
-- applies this; deploy-contabo.sh applies it with psql before the binary swap
-- (ops_applied_migrations). Additive only, every statement is re-runnable.
ALTER TABLE platform_webhooks ADD COLUMN IF NOT EXISTS events_dialect TEXT CHECK (events_dialect IN ('official', 'legacy'));

CREATE TABLE IF NOT EXISTS mcp_event_control_outbox (
    id                          TEXT PRIMARY KEY,
    subscription_id             TEXT NOT NULL,
    dedupe_key                  TEXT NOT NULL UNIQUE,
    type                        TEXT NOT NULL DEFAULT 'terminated' CHECK (type IN ('terminated')),
    -- Which code of the subscription's dialect: forbidden (ended, revoked) or not_found (expired).
    error_kind                  TEXT NOT NULL CHECK (error_kind IN ('forbidden', 'not_found')),
    reason                      TEXT NOT NULL,
    -- refresh_before of the lifetime this notice ends; a later lifetime drops it.
    subscription_refresh_before TIMESTAMPTZ,
    state                       TEXT NOT NULL DEFAULT 'pending' CHECK (state IN ('pending', 'delivered', 'failed')),
    attempts                    INT NOT NULL DEFAULT 0,
    next_attempt_at             TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_status                 INT,
    last_error                  TEXT,
    created_at                  TIMESTAMPTZ NOT NULL DEFAULT now(),
    delivered_at                TIMESTAMPTZ
);

CREATE INDEX IF NOT EXISTS idx_mcp_event_control_outbox_due ON mcp_event_control_outbox (next_attempt_at) WHERE state = 'pending';
CREATE INDEX IF NOT EXISTS idx_mcp_event_control_outbox_subscription ON mcp_event_control_outbox (subscription_id);

-- The expiry check reads live subscriptions by refresh_before.
CREATE INDEX IF NOT EXISTS idx_platform_webhooks_mcp_expiry ON platform_webhooks (refresh_before) WHERE kind = 'mcp_subscription' AND deleted_at IS NULL;
