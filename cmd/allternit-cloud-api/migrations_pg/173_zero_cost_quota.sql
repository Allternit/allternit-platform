-- 173_zero_cost_quota.sql
--
-- Zero company cost quota (`services/zero_cost/quota.rs`;
-- docs/architecture/ADR-0045-ZERO-COST-INFERENCE-FABRIC.md).
--
--   * zero_cost_quota_windows: one row per user per UTC day. *_reserved holds
--     requests in flight; *_used holds finished ones. A reservation succeeds
--     only when used + reserved + the new request fits the daily limit; that
--     check is one conditional UPDATE, so it holds under concurrency.
--   * zero_cost_reservations: one row per opted-in request, keyed by
--     (user_id, idempotency_key) so a retry cannot reserve twice. State moves
--     RESERVED -> DISPATCHED -> RECONCILED, or to RELEASED (units returned),
--     or to UNKNOWN (a dispatched stream dropped with no usage: the hold stays
--     until the UTC day rolls). Token counts only: never prompt or response
--     text.
--
-- Integer units only (BIGINT tokens, micro-USD). Both tables are erased with
-- the account (account_erase.rs, USER).
--
-- Prod runs cloud-api with ALLTERNIT_SKIP_MIGRATIONS=1, so the server never
-- applies this; deploy-contabo.sh applies it with psql before the binary swap
-- (ops_applied_migrations). Additive only, every statement is re-runnable.

CREATE TABLE IF NOT EXISTS zero_cost_quota_windows (
    user_id           TEXT NOT NULL,
    window_day        DATE NOT NULL,
    requests_used     BIGINT NOT NULL DEFAULT 0 CHECK (requests_used >= 0),
    requests_reserved BIGINT NOT NULL DEFAULT 0 CHECK (requests_reserved >= 0),
    tokens_used       BIGINT NOT NULL DEFAULT 0 CHECK (tokens_used >= 0),
    tokens_reserved   BIGINT NOT NULL DEFAULT 0 CHECK (tokens_reserved >= 0),
    updated_at        TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, window_day)
);

CREATE TABLE IF NOT EXISTS zero_cost_reservations (
    id                     TEXT PRIMARY KEY,
    user_id                TEXT NOT NULL,
    idempotency_key        TEXT NOT NULL,
    route_id               TEXT NOT NULL,
    billing_class          TEXT NOT NULL,
    model                  TEXT NOT NULL,
    window_day             DATE NOT NULL,
    est_tokens             BIGINT NOT NULL CHECK (est_tokens >= 0),
    actual_input_tokens    BIGINT,
    actual_output_tokens   BIGINT,
    company_cost_micro_usd BIGINT NOT NULL DEFAULT 0,
    state                  TEXT NOT NULL CHECK (state IN ('RESERVED', 'DISPATCHED', 'RECONCILED', 'RELEASED', 'UNKNOWN')),
    created_at             TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at             TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (user_id, idempotency_key)
);

CREATE INDEX IF NOT EXISTS idx_zero_cost_reservations_user_day
    ON zero_cost_reservations (user_id, window_day);
