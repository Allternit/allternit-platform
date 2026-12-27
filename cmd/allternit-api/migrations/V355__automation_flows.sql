-- V355: automation tasks and workflows (docs/contracts/CONTRACT-automation-tasks.md section 12).
-- One file for every allternit-api lane of the feature so the number can't race.
-- Additive only: new tables, nullable columns, indexes. The old `workflows` tables are untouched.

CREATE TABLE IF NOT EXISTS flow_definitions (
    id                   TEXT PRIMARY KEY,
    owner                TEXT NOT NULL,
    version              INTEGER NOT NULL,
    definition           TEXT NOT NULL,
    enabled              INTEGER NOT NULL DEFAULT 1,
    runs_on              TEXT,
    -- 'failures' after 3 failed runs in a row
    paused_reason        TEXT,
    consecutive_failures INTEGER NOT NULL DEFAULT 0,
    next_run_at          TEXT,
    -- the last time of the schedule that was dealt with (run, late or skipped); never used twice
    last_slot_at         TEXT,
    updated_at           TEXT NOT NULL,
    -- the account's copy as last seen: in step when `version` = `account_version`
    account_version      INTEGER,
    account_copy         TEXT,
    -- what is on its way to the account, so a lost answer is not taken for someone else's edit
    account_sending      TEXT,
    deleted_at           TEXT
);
CREATE INDEX IF NOT EXISTS idx_flow_definitions_owner ON flow_definitions(owner, deleted_at);
CREATE INDEX IF NOT EXISTS idx_flow_definitions_due ON flow_definitions(next_run_at);

-- `definition` is the full copy the run follows; later edits never change it.
CREATE TABLE IF NOT EXISTS flow_runs (
    id                 TEXT PRIMARY KEY,
    owner              TEXT NOT NULL,
    automation_id      TEXT NOT NULL,
    definition_version INTEGER NOT NULL,
    definition         TEXT NOT NULL,
    state              TEXT NOT NULL,
    test               INTEGER NOT NULL DEFAULT 0,
    -- {kind, source?, data?}; `data` is what {{start.*}} reads
    start              TEXT NOT NULL,
    inputs             TEXT NOT NULL,
    idempotency_key    TEXT NOT NULL,
    needs_you          TEXT,
    waiting            TEXT,
    error              TEXT,
    created_at         TEXT NOT NULL,
    started_at         TEXT,
    ended_at           TEXT,
    -- what the account was last told about this run
    account_sent       TEXT,
    UNIQUE (owner, automation_id, idempotency_key)
);
CREATE INDEX IF NOT EXISTS idx_flow_runs_automation ON flow_runs(automation_id, created_at);
CREATE INDEX IF NOT EXISTS idx_flow_runs_state ON flow_runs(state);

CREATE TABLE IF NOT EXISTS flow_steps (
    run_id     TEXT NOT NULL,
    step_id    TEXT NOT NULL,
    state      TEXT NOT NULL,
    tries      INTEGER NOT NULL DEFAULT 0,
    result     TEXT,
    error      TEXT,
    -- why it waits or needs the person: {reason, message, approvalId?, until?}
    detail     TEXT,
    -- when a waiting step is looked at again, or an unanswered ask runs out
    wake_at    TEXT,
    -- the agent session doing the work, for stop and for collecting it after a restart
    session_id TEXT,
    -- what the next try should know: a send-back note, or why the loop came back
    note       TEXT,
    started_at TEXT,
    ended_at   TEXT,
    PRIMARY KEY (run_id, step_id)
);
CREATE INDEX IF NOT EXISTS idx_flow_steps_wake ON flow_steps(state, wake_at);

CREATE TABLE IF NOT EXISTS flow_approvals (
    id          TEXT PRIMARY KEY,
    owner       TEXT NOT NULL,
    run_id      TEXT NOT NULL,
    step_id     TEXT NOT NULL,
    state       TEXT NOT NULL,
    hash        TEXT NOT NULL,
    detail      TEXT NOT NULL,
    created_at  TEXT NOT NULL,
    expires_at  TEXT,
    decided_at  TEXT,
    valid_until TEXT,
    decided_via TEXT,
    note        TEXT,
    -- the state the account was last told; '?' while a first report is on its way
    account_sent TEXT
);
CREATE INDEX IF NOT EXISTS idx_flow_approvals_owner ON flow_approvals(owner, state);
CREATE INDEX IF NOT EXISTS idx_flow_approvals_run ON flow_approvals(run_id);

-- One row per outside action: per recipient, per call, per app write.
CREATE TABLE IF NOT EXISTS flow_effects (
    id           TEXT PRIMARY KEY,
    run_id       TEXT NOT NULL,
    step_id      TEXT NOT NULL,
    item_index   INTEGER NOT NULL DEFAULT 0,
    approval_id  TEXT,
    state        TEXT NOT NULL,
    action       TEXT NOT NULL,
    action_hash  TEXT NOT NULL,
    external_ref TEXT,
    result       TEXT,
    tries        INTEGER NOT NULL DEFAULT 0,
    updated_at   TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_flow_effects_run ON flow_effects(run_id, step_id);
CREATE INDEX IF NOT EXISTS idx_flow_effects_state ON flow_effects(state);
CREATE INDEX IF NOT EXISTS idx_flow_effects_ref ON flow_effects(external_ref);

CREATE TABLE IF NOT EXISTS flow_consumed_decisions (
    jti         TEXT PRIMARY KEY,
    approval_id TEXT NOT NULL,
    result      TEXT NOT NULL,
    at          TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS flow_drafts (
    id         TEXT PRIMARY KEY,
    owner      TEXT NOT NULL,
    run_id     TEXT NOT NULL,
    step_id    TEXT NOT NULL,
    kind       TEXT NOT NULL,
    recipient  TEXT NOT NULL,
    subject    TEXT,
    body       TEXT NOT NULL,
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_flow_drafts_owner ON flow_drafts(owner, created_at);

-- Replays the Desktop window claims and reports on. `log` is a JSON list.
CREATE TABLE IF NOT EXISTS flow_replay_jobs (
    id           TEXT PRIMARY KEY,
    owner        TEXT NOT NULL,
    run_id       TEXT NOT NULL,
    step_id      TEXT NOT NULL,
    skill_id     TEXT NOT NULL,
    inputs       TEXT NOT NULL,
    state        TEXT NOT NULL,
    device_id    TEXT,
    lease_until  TEXT,
    log          TEXT NOT NULL DEFAULT '[]',
    vars         TEXT,
    receipt_hash TEXT,
    error        TEXT,
    created_at   TEXT NOT NULL,
    updated_at   TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_flow_replay_jobs_owner ON flow_replay_jobs(owner, state);

-- Copies of account data this computer needs while offline (plan consents, sync cursors).
CREATE TABLE IF NOT EXISTS flow_cache (
    owner      TEXT NOT NULL,
    key        TEXT NOT NULL,
    value      TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (owner, key)
);

ALTER TABLE webhook_triggers ADD COLUMN automation_id TEXT;
ALTER TABLE mcp_event_rules ADD COLUMN automation_id TEXT;
