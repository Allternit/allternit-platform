-- 175_computer_stop_epochs.sql
--
-- Agents wall, plan step B5 (handoffs/agents-wall-2026-12-04/PLAN.md, D6).
-- One row per cross-runtime Stop all of an owner
-- (POST /api/v1/computer-agents/stop-all, src/routes/computer_agents.rs).
-- cloud-api forwards the stop to each of the owner's online runtimes and keeps
-- the row here, so a runtime that was offline gets the newest epoch when its
-- relay connects again and stops only the runs it started before created_at.
--
-- epoch: 1, 2, 3, ... per owner (the runtime remembers the last one it applied).
-- source: who pressed it (person | hotkey | driver | agent), as the caller said.
-- origin_runtime_id: the runtime that sent it up (runtime signature), else NULL
-- (a person's session on the web or a phone).
--
-- Number: 173 is #3598, 174 is #3621 (open PRs), so this is 175.
-- Erased with the account (services/account_erase.rs). Additive and
-- re-runnable. Prod runs with ALLTERNIT_SKIP_MIGRATIONS=1; deploy-contabo.sh
-- applies it with psql before the binary swap (ops_applied_migrations).

CREATE TABLE IF NOT EXISTS computer_stop_epochs (
    owner_user_id     TEXT NOT NULL,
    epoch             BIGINT NOT NULL,
    reason            TEXT,
    source            TEXT NOT NULL DEFAULT 'person',
    origin_runtime_id TEXT,
    created_at        TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (owner_user_id, epoch)
);
