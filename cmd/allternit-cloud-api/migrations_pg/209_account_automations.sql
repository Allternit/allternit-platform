-- Automation tasks on the account (docs/contracts/CONTRACT-automation-tasks.md section 12).
--
-- The account copy of each task or workflow, short run summaries and approvals
-- reported by the person's own computer, and signed 24-hour decisions waiting
-- for a computer that is off.
--
-- Prod runs cloud-api with ALLTERNIT_SKIP_MIGRATIONS=1, so the server never
-- applies this; deploy-contabo.sh applies it with psql before the binary swap
-- (ops_applied_migrations). Additive only, every statement is re-runnable.
CREATE TABLE IF NOT EXISTS account_automations (
    id          TEXT PRIMARY KEY,
    user_id     TEXT NOT NULL,
    version     BIGINT NOT NULL CHECK (version > 0),
    definition  JSONB NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    deleted_at  TIMESTAMPTZ
);
CREATE INDEX IF NOT EXISTS account_automations_user ON account_automations (user_id, updated_at DESC);

-- The last 50 saved versions. Rows go with their automation.
CREATE TABLE IF NOT EXISTS account_automation_versions (
    automation_id TEXT NOT NULL REFERENCES account_automations (id) ON DELETE CASCADE,
    version       BIGINT NOT NULL,
    definition    JSONB NOT NULL,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (automation_id, version)
);

-- The last 50 runs of each automation. Never message texts.
CREATE TABLE IF NOT EXISTS account_automation_runs (
    run_id        TEXT PRIMARY KEY,
    automation_id TEXT NOT NULL,
    user_id       TEXT NOT NULL,
    runtime_id    TEXT NOT NULL,
    summary       JSONB NOT NULL,
    created_at    TIMESTAMPTZ NOT NULL
);
CREATE INDEX IF NOT EXISTS account_automation_runs_recent
    ON account_automation_runs (user_id, automation_id, created_at DESC);

-- Full approvals as the computer reported them (they hold message texts, so
-- answered ones are removed after 30 days). `detail.runtimeId` is always the
-- reporting runtime. `counts` is the list row's {text?, call?, app?}.
CREATE TABLE IF NOT EXISTS automation_approval_snapshots (
    approval_id   TEXT PRIMARY KEY,
    user_id       TEXT NOT NULL,
    runtime_id    TEXT NOT NULL,
    automation_id TEXT NOT NULL,
    detail        JSONB NOT NULL,
    counts        JSONB NOT NULL,
    state         TEXT NOT NULL,
    updated_at    TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS automation_approval_snapshots_user
    ON automation_approval_snapshots (user_id, updated_at DESC);

-- One signed decision per approval. Served to its own runtime only, until it
-- has a result or `exp` passes.
CREATE TABLE IF NOT EXISTS automation_queued_decisions (
    jti         TEXT PRIMARY KEY,
    approval_id TEXT NOT NULL UNIQUE,
    user_id     TEXT NOT NULL,
    runtime_id  TEXT NOT NULL,
    token       TEXT NOT NULL,
    approval    JSONB NOT NULL,
    exp         TIMESTAMPTZ NOT NULL,
    result      TEXT CHECK (result IN ('applied', 'expired', 'refused_hash', 'refused_state'))
);
CREATE INDEX IF NOT EXISTS automation_queued_decisions_waiting
    ON automation_queued_decisions (user_id, runtime_id, exp) WHERE result IS NULL;

CREATE TABLE IF NOT EXISTS automation_plan_consents (
    user_id     TEXT NOT NULL,
    vendor      TEXT NOT NULL,
    accepted_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, vendor)
);
