# Codex takeover — 2026-12-08
Resume the EXISTING interrupted changes in this worktree. Eoj asked Codex to take over the Claude Projects redesign session. Last feedback: no $540 Google assessment, because value is unproven. Preserve approved H2 / shared hold+Undo / Spaces beta. You are not alone in this workspace: do not revert others, touch only your lane, preserve pre-existing edits.

IMPORTANT OVERRIDES of old briefs: Do not commit, push, open PRs, merge, deploy, install dependencies, run builds, typechecks, dev servers or test suites. User instructions prohibit those without explicit authorization. Do not follow old BRIEF-common.md finish steps. Cheap diff/whitespace and source inspection are allowed. No paid services, no Google restricted scopes, no untested claims. Read applicable AGENTS.md and Libraries.dev skill for relevant UI. Keep actual status honest. Coordinator owns docs, integration and remaining lanes.

Deliverable: docs/PROJECTS_TAKEOVER_NOTES.md with changes made, concrete remaining gaps and suggested verification; then docs/PROJECTS_TAKEOVER.sentinel only after your assigned task is complete. Do not produce an artifact page or send any external message. Do not clean/remove worktrees.


## Original authorized scope (overrides above take precedence)
Lane P1 (backend trash) of the Projects redesign. Read ~/Desktop/allternit-workspace/handoffs/projects-redesign-2026-12-07/BRIEF-common.md and follow it exactly; then CONTRACT.md §1 in the same folder.

Build in the platform repo (Agent Tree, branch feat/projects-redesign-p1-trash): the server side of "hold → Undo → Recently deleted 30 days → purge" in allternit-api (and cloud-api only if one of the undoable kinds lives there).
1. Sweep the delete routes for every undoable kind in CONTRACT §1 (grep `delete(` route registrations in cmd/allternit-api/src for projects, threads, sessions, chats, bots, files/uploads, artifacts, routines, templates). List them in the PR body with file:line.
2. Make each soft: `deleted_at`/`deleted_by` (additive migration where missing; bb_projects/bb_threads already have deleted_at — check they're honored), hidden from lists/gets, response shape per contract. Deleting a project soft-deletes its threads with the same timestamp so restore brings them back.
3. Add `/api/v1/trash` list, restore, purge-now, empty routes, scoped to the caller. Add OpenAPI entries if the repo keeps an openapi spec for these routes.
4. In-process hourly purge task (no cron/launchd) that hard-deletes rows past 30 days and their blobs.
Keep it to allternit-api unless a kind truly lives elsewhere. Size: keep the run tight (target under ~250k tokens). Do not touch UI repos.

## What this can break
Impact of allternit/cmd/allternit-api/src/cowork_routes.rs
  Part of: none
  Features: Project org sharing [building], Project status pages [building]
  Shipped surfaces reached: none
  Products reached: ai.allternit.com
  Could be affected: 4 components (run without --summary for the list)
