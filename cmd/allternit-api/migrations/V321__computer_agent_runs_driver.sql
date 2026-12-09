-- Who drives a computer agent run (`src/computer_agents.rs`, Agents wall B4).
-- Additive only: one nullable column, no rewrite of existing rows.
--
-- driver: 'server' a task of this API process drives the run (ACU planning,
--                  phone web, a run_subtask / run_parallel child loop). The
--                  idle sweep skips it; at API start a still-open one whose
--                  task is gone ends as `failed` with stop_reason
--                  'api_restart'.
--         'client' a toolset client drives it (gizzi, Desktop, an MCP
--                  driver). Ends by `/end` or the 120 s idle sweep.
--         NULL     a row written before V321: treated as 'client', except a
--                  phone row (target 'phone'), which was always server-driven.
ALTER TABLE computer_agent_runs ADD COLUMN driver TEXT
    CHECK (driver IS NULL OR driver IN ('server', 'client'));
