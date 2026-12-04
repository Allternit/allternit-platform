-- Computer agents (`src/computer_agents.rs`): one row per computer-use run, so
-- every surface can list the agents working on the owner's computers (the
-- Agents wall), stop them, and show their last frame after a restart.
--
-- Written at the choke points only: `computer_toolset::execute` (every step of
-- a run that names a `run_id`, subtask steps included) and
-- `aci_routes::start_run` (ACU and phone web runs). A run with no call for
-- 120 s (the control-lease TTL) ends as `done` with stop_reason 'idle'.
--
-- target: this_device | cloud | sandbox | browser | phone.
-- status: working | needs_you | paused (live) or stopped | done | failed (ended).
-- session_id / thread_id / project_id are display links, checked against the
-- owner's own rows before they are stored; never an authority.
-- frame_step_id: the newest `computer_history` step of this run with a
-- redacted snapshot (GET /computer-agents/:run_id/frame).
-- Times are RFC 3339 UTC with milliseconds ("...Z"), compared as text.
CREATE TABLE IF NOT EXISTS computer_agent_runs (
    run_id        TEXT PRIMARY KEY,
    owner         TEXT NOT NULL,
    computer_id   TEXT,
    computer_name TEXT,
    target        TEXT NOT NULL DEFAULT 'this_device',
    bot_id        TEXT,
    agent_name    TEXT,
    session_id    TEXT,
    thread_id     TEXT,
    project_id    TEXT,
    parent_run_id TEXT,
    app           TEXT,
    status        TEXT NOT NULL DEFAULT 'working'
                  CHECK (status IN ('working', 'needs_you', 'paused', 'stopped', 'done', 'failed')),
    stop_reason   TEXT,
    step_count    INTEGER NOT NULL DEFAULT 0,
    step          TEXT,
    frame_step_id TEXT,
    started_at    TEXT NOT NULL,
    updated_at    TEXT NOT NULL,
    ended_at      TEXT
);
CREATE INDEX IF NOT EXISTS idx_computer_agent_runs_owner ON computer_agent_runs(owner, ended_at, updated_at);
CREATE INDEX IF NOT EXISTS idx_computer_agent_runs_live ON computer_agent_runs(status, updated_at) WHERE ended_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_computer_agent_runs_parent ON computer_agent_runs(parent_run_id) WHERE parent_run_id IS NOT NULL;

-- The breaker (`src/computer_breaker.rs`, plan step B2): one row per owner and
-- scope ('owner' = every run, 'computer:<id>', 'run:<id>'). Stored so an API
-- restart cannot silently resume paused agents.
-- state: closed | paused | tripped. epoch: bumped by every stop-all; a run
-- started before the current epoch is stopped when it next calls.
CREATE TABLE IF NOT EXISTS computer_breaker (
    owner      TEXT NOT NULL,
    scope      TEXT NOT NULL DEFAULT 'owner',
    state      TEXT NOT NULL DEFAULT 'closed' CHECK (state IN ('closed', 'paused', 'tripped')),
    reason     TEXT,
    since      TEXT NOT NULL,
    epoch      INTEGER NOT NULL DEFAULT 0,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (owner, scope)
);

-- Append-only log of every stop, stop-all, pause, resume and trip.
-- actor_kind: person | agent | hotkey | driver | breaker | cloud | system.
-- run_ids_json: JSON array of the run ids the event touched.
CREATE TABLE IF NOT EXISTS computer_breaker_events (
    id           TEXT PRIMARY KEY,
    owner        TEXT NOT NULL,
    kind         TEXT NOT NULL CHECK (kind IN ('stop', 'stop_all', 'pause', 'resume', 'trip')),
    scope        TEXT NOT NULL DEFAULT 'owner',
    actor_kind   TEXT NOT NULL,
    device       TEXT,
    reason       TEXT,
    run_ids_json TEXT NOT NULL DEFAULT '[]',
    epoch        INTEGER,
    created_at   TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_computer_breaker_events_owner ON computer_breaker_events(owner, created_at);
