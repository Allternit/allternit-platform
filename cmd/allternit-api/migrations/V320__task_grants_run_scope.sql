-- "For this task" on a computer action (plan D9, Agents wall step B3).
--
-- A person's "For this task" on a computer approval card writes a
-- `task_grants` row scoped to ONE run on ONE computer
-- (`task_grants::create_for_run`). actions_json then holds one server-computed
-- computer action class, `computer.<member>.<op>@<app or domain>`.
--
-- Such a grant ends at run end, Stop, Stop all, a breaker trip, Revoke or
-- expiry (`task_grants::live_computer_grant` checks the run row and the
-- breaker event log; `task_grants::revoke_for_run` writes revoked_at on stop).
-- Bot-thread grants keep both columns NULL and behave as before.
--
-- Additive only: two nullable columns and one partial index.
ALTER TABLE task_grants ADD COLUMN run_id TEXT;
ALTER TABLE task_grants ADD COLUMN computer_id TEXT;
CREATE INDEX IF NOT EXISTS idx_task_grants_run ON task_grants(run_id, revoked_at) WHERE run_id IS NOT NULL;
