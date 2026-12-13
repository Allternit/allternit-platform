# Projects takeover — P1 trash backend

Date: 2026-12-08. Requested node: `dag_631506/n_3889`.
Worktree: `allternit-feat-projects-redesign-p1-trash`; branch `feat/projects-redesign-p1-trash`.
Base HEAD and locally cached origin/main: `1dc20f1223c5c6a63d3b5b2c28f374ca3bc2adf7`.

## Actual status

Source handoff completed with the gaps below. **The original all-kinds P1 acceptance is not fully met and this is not ship-ready or runtime-verified.** The completion sentinel records this source handoff, not a successful build, completed Factory node, or production acceptance.

Preserved all interrupted edits, including pre-existing AGENTS.md and contract/handoff files. No worktree switching, cleanup/removal, dependencies, builds, typechecks, test execution, dev servers, commits, pushes, PR creation, merges or deploys. No artifact page or external message. Other lane worktrees were read solely for the spaces contract; none were edited. P2's `project_space.rs` was not edited.

Factory resume attempts (`gizzi workspace node claim dag_631506/n_3889 --json` and `gizzi workspace node claim n_3889 --dag dag_631506 --json`) both returned `not_found / node not found`. No node was claimed or closed; coordinator must reconcile its Factory context.

## Changes to interrupted implementation

- Retained the existing hybrid storage design: BB projects/threads and content artifacts use tombstones; other supported local kinds move row snapshots into `trash_items`. This makes ordinary readers of moved tables unable to return the removed rows. The ledger records deleted_at, deleted_by, expiry, parent and undo operations. This storage choice differs from adding deleted_at/deleted_by columns to every original table; see gaps.
- Extended V340 additively with deleted_by for BB projects/threads and content artifacts, and a durable `trash_cleanup` queue. Failed blob/engine/mailbox effects survive API restart and are retried by the hourly in-process sweep. Cleanup actions are queued individually. No cron or launchd was added.
- Restore is owner-scoped and rejects expired, corrupt, conflicting, missing-soft-row and parent-in-trash records. It runs under an immediate write transaction, as does purge selection/deletion, avoiding a restore/purge race.
- Project delete captures its live children as one entry. A BB project stamps its live child threads at the same millisecond; it does not revive earlier independently deleted threads on restore. Cowork project snapshots keep all moved children inside the parent's deletion boundary. Registered workspace reservation rows stay hidden and cannot be re-registered while trashed.
- Purge follows declared CASCADE versus SET NULL semantics, recursively consumes parent-linked trash entries, removes content/session file bytes, and schedules engine/mailbox cleanup. Engine cleanup removes stale metadata/membership so orphan import cannot recreate the deleted thread later.
- Added a per-resource gate on the production v1 router so trashed session message/branch/mutation routes and project subresources cannot bypass the top-level GET filter before placement/proxy dispatch.
- Added OpenAPI entries and schemas for the four trash endpoints in `cmd/allternit-api/openapi/app-v1.yaml`. Mobile code generation was not run.

## H2 compatibility — exact change

Only the requested H2 behavior was changed in `runtime_settings_routes.rs`:

- `validate_project_pad` accepts exactly `view=al`, `view=pad`, or `view=list` for non-null documents; all other existing validation remains.
- Existing `project_pad_validation` asserts acceptance for all three values and rejection for `view=unknown`. Null remains accepted by the existing assertion.
- Successful GET and PUT `/api/v1/project-pad/{scope}` both include `supported_views: ["pad", "list", "al"]`, alongside the existing `pad` field, including when `pad` is null. The exact capability order is the coordinator-fixed `["pad", "list", "al"]`.
- Assertions were authored, **not executed**.

## Supported DELETE producers for integration

All runtime paths below are under `/api/v1` unless the kernel router's existing prefix says otherwise. A normal supported delete returns HTTP 200 `{id,kind,name,deleted_at,undo_until,purge_at}`. Restore remains available for 30 days, beyond the 10-second UI Undo window.

| Kind | DELETE path | Handler source | Coverage / exceptions |
|---|---|---|---|
| project | `/cowork/projects/{id}` | `cmd/allternit-api/src/cowork_routes.rs:1766` | Project plus live bot threads/generations, project subagents, sessions, files and memberships; registered-workspace reservation remains. |
| project | `/bb/projects/{id}` | `cmd/allternit-api/src/bb/routes.rs:134` | Empty BB projects can be deleted. Projects with live BB child rows now refuse deletion because their engine idle proof is unavailable; the tombstone/cascade helper remains implemented. |
| thread | `/threads/{id}` | `cmd/allternit-api/src/thread_routes.rs:100` | New canonical durable-thread DELETE; captures generations and membership; prevents import from recreating deleted generations. |
| thread | `/bb/threads/{id}` | `cmd/allternit-api/src/bb/routes.rs:357` | Owner checked through the live project; currently refuses deletion because a trusted BB engine idle receipt is unavailable. No row is hidden. |
| session / chat | `/agent-sessions/{id}?kind=session|chat` | `cmd/allternit-api/src/agent_session_routes.rs:1639` | Canonical ownership required. Incognito remains immediate-delete/204. Regular sessions return the deletion stamp; engine delete is deferred. |
| session | `/cowork/sessions/{id}` | `cmd/allternit-api/src/cowork_routes.rs:771` | Moves session rows only after quiet preflight; unproved nonterminal runs refuse deletion. Retains existing best-effort DAG-finalization behavior. |
| session | `/beta/sessions/{id}` | `cmd/allternit-api/src/beta_session_routes.rs:545` | The trash producer remains, but DELETE now refuses managed sessions without trusted engine stop proof, including archived rows. Separate POST /sessions/{id}/archive remains archive. |
| bot | `/agents/{id}` | `cmd/allternit-api/src/agent_routes.rs:2765` | Captures declared CASCADE children including threads; mailbox revocation deferred to purge. |
| file | `/cowork/projects/{project_id}/files/{file_id}` | `cmd/allternit-api/src/cowork_routes.rs:1945` | Moves the attachment row; shared composer-upload bytes are intentionally retained. |
| file | `/beta/sessions/{session_id}/files/{file_id}` | `cmd/allternit-api/src/beta_session_routes.rs:1348` | Moves metadata and retains storage_path bytes until purge. |
| file | `/content-artifacts/{artifact_id}/files/{path}` | `cmd/allternit-api/src/content_artifact_file_routes.rs:281` | Captures inline body/hash/path; use the returned artifact-file-UUID stamp.id for Undo/restore/purge, not the path. |
| artifact | `/artifacts/{id}` | `cmd/allternit-api/src/artifact_routes.rs:763` | Moves the document artifact, sections and revision rows together. |
| artifact | `/content-artifacts/{id}` | `cmd/allternit-api/src/content_artifact_routes.rs:938` | Uses existing deleted_at plus new deleted_by; purge includes version bodies. |
| routine | `/cowork/routines/{id}` | `cmd/allternit-api/src/routine_routes.rs:259` | Deletion now refuses with 409 stop_unconfirmed because queued durable Cowork work has no cancellation receipt. No row or history is hidden. |
| routine | `/automation/routines/{id}` | `cmd/allternit-api/src/automation_routes.rs:1557` | Local/no-daemon only, after quiet preflight. Active local runs and remote jobs refuse deletion. Restoring a local routine leaves its status paused. |
| template | `/templates/{id}` | `cmd/allternit-api/src/templates_routes.rs:178` | Saved bot/team recipe; readable display name comes from its JSON. |
| template | `/desktop-templates/{id}` | `cmd/allternit-api/src/bot_desktop_templates.rs:390` | Owner-scoped desktop template registry row. |
| template | `{kernel-prefix}/templates/{id}` | `cmd/allternit-api/src/kernel_ui/templates.rs:126` | Existing kernel UI router prefixes are retained; stores the owner-scoped JSON document. |

`KINDS` recognizes `project`, `thread`, `session`, `chat`, `bot`, `file`, `artifact`, `routine`, `template`, `pad_tile_template`, `space`. **Recognition is not a claim that every kind has a local DELETE producer.** In particular, `pad_tile_template` has no dedicated persistence/delete route in this runtime source; templates embedded in client pad settings need coordinator mapping. `space` lives in P2 cloud routes.

**Client mismatch:** `skill` and `webhook` are not in `KINDS`. `GET ?kind=skill|webhook`, restore and purge return HTTP 400 `bad_kind`. Existing `/skills/{id}` and `/webhook-triggers/{id}` DELETE handlers remain outside this implementation and are not undoable. Do not wire their existing destructive routes to a success/Undo state or infer support from a client-side union. Generic `template` is an additional actual backend kind that the client needs to allow.

## Spaces integration — owner checks, forwarding and completeness

P2 owns the cloud routes and migrations. Runtime `trash.rs` calls them through `SignedAccountCloud`, only after verifying that authenticated `AuthUser.user_id` equals `relay_auth::process_secret().paired_owner()`:

- GET `/api/v1/spaces/trash` provides the cloud half of root GET `/api/v1/trash` and `?kind=space`.
- POST `/api/v1/trash/space/{id}/restore` and DELETE `/api/v1/trash/space/{id}` are forwarded to their exact cloud counterparts; ids must be UUIDs. Cloud mutation authorization/errors are preserved and successful payloads must identify the requested space.
- Root DELETE `/api/v1/trash` reads a complete cloud snapshot, purges its spaces individually, then purges local rows. There is no cross-store transaction. A cloud failure returns an explicit error with `space_purged` and `local_purged:0`; retry completes the remaining work. A local failure after cloud success reports partial completion; external cleanup remains durably queued.
- Root/space lists now return HTTP 200 with available local data, truthful `coverage` and nonempty `warnings` when unpaired, a foreign paired owner, unreachable cloud, or incomplete cloud pagination prevents the cloud read. Space-only missing-source lists have `items:[]`, both coverage flags false and a warning, not a full-empty claim. Space mutations and root Empty still refuse missing cloud coverage: unpaired is 409, foreign paired owner is 403, and cloud failures/caps are errors. Explicit local kind filters remain usable without a cloud request.
- Successful root list returns `coverage:{local:true,cloud_spaces:true}`; a filtered local-kind list returns `cloud_spaces:false`; space-only returns `local:false,cloud_spaces:true`. Every successful list includes `warnings:string[]`; warnings is empty when all requested sources were loaded. A local-only partial response never claims cloud coverage.

### Exact pagination adjustment

- The combined list is sorted by normalized UTC deleted_at descending, then kind ascending, then id ascending; page size is 50.
- `next_cursor` is opaque to clients; its current wire encoding is `trash-v1/{kind-or-all}/{offset}`. Repeat the same kind filter. Malformed, negative, legacy numeric, or mismatched-filter cursors return 400 `bad_cursor`.
- Both stores are reread on each page. These are offset pages, not a pinned cross-store snapshot; concurrent deletes/restores can move page boundaries.
- P2's observed cloud reader currently uses `LIMIT 200` but emits `next_cursor:null`. The cloud-read adapter refuses lists with 200 or more items using `cloud_trash_limit`; non-null upstream cursors also fail explicitly. Root/space GET converts this to `coverage.cloud_spaces:false` plus a warning while retaining local items. Root Empty still refuses the incomplete cloud result before any purge. It avoids falsely claiming completeness. **P2 must remove that cap or add a real cursor and P1 must follow it before large space-trash inventories can be supported.** Runtime code cannot recover entries the cloud endpoint never exposes. No P2 file was changed.

## Route sweep and remaining gaps

The sweep covered Axum `.delete(...)` / `delete(...)` registrations across `cmd/allternit-api/src`, including nested BB, kernel UI, Files v2 and LLM gateway modules. The supported producers above are the ones converted here. The following remain concrete gaps, not completed acceptance:

1. **Legacy raw filesystem DELETE `/files/delete` (`file_routes.rs:31`, handler near 298) remains permanent.** It has FilesScope/relay-grant authorization and no SQLite item identity or staging/restore adapter. A safe implementation must stage bytes and recheck file-scope authority on restore; it must not route through `move_owned`. Files v2 has its own item trash/restore protocol, and its POST item delete / roots trash are not yet federated into this ledger. `/uploads/{session_id}` in Files v2 aborts an incomplete upload; composer `upload_routes.rs` has no DELETE endpoint. Shared composer payloads are retained when attachment rows are purged.
2. **Unconfirmed scheduler work is explicitly refused with a safe 409.** Cloud-daemon jobs need transactional pause/resume/delete coordination. Cowork durable queue work has no trusted cancellation receipt, so its routine delete is also refused. Local automation-routine DELETE works only after excluding live work, and restore pauses it. Parent bot/project deletion refuses associated active/remote routine and loop jobs; if this owner has Cowork routine rows, parent delete is conservatively refused because pending durable work cannot be proven cancelled. A shared DeleteAction must display the error.
3. **The interrupted hybrid snapshot strategy is retained.** Missing original tables do not gain their own deleted_at/deleted_by columns. Their deletion metadata lives in the ledger, and their row data stays durably in its snapshots. This is a physical-storage deviation from CONTRACT §1's per-table-column wording and needs coordinator acceptance or conversion before full contract compliance can be claimed.
4. **Additional user-item families found in the sweep are not converted.** Examples: boards, canvases, bot groups, memory notes/facts/procedures, goals/loops, workflows, tasks, research tasks, eval datasets/cases/runs, studio apps and user-defined rules/skills/webhooks. Artifact-section DELETE (`artifact_routes.rs:41`) remains permanent. Admin sandbox templates and compliance hard erasure routes also remain unchanged. Do not advertise an all-user-items trash guarantee.
5. **Other operations deliberately retain their existing intent:** membership detach (`project_session_routes.rs:18`), PR unlink, share unpublish/revoke, connector disconnect, resources/credentials, and VM/computer destruction are not mapped to content trash. The separate POST `/sessions/{id}/archive` is still archive, not DELETE. Compatibility gateway `/v1/files/{id}` and realtime sessions keep their provider-compatible protocols; an account-owner-scoped adapter would be needed to federate them.
6. **Runtime side effects still need live verification.** The running-session release blocker has now been addressed in source by the quiet preflight and exclusion described below; it is not left as a caveat. Source-only work has not verified reclamation of provisioned bot desktops or every non-FK secondary table at purge. Existing Cowork DAG finalization still happens before delete, so restoring the row does not reopen that run. Mailbox credentials/secondary rows and shared upload retention need an explicit lifecycle audit. Current durable cleanup retry reports failure if any pending cleanup fails, including an older queued item; it is not yet partitioned by owner.
7. **Coordinator migration evidence received:** platform HEAD/origin/main are both `1dc20f1223`; main maxima are runtime V317 and cloud172. Coordinator exact GitHub open-PR searches for V340, migration181 and V345 returned no matches. This does not inspect unpushed branches. V340 was already in the interrupted work and has not been applied here. I did not fetch, rebase or inspect PRs independently.
8. **Transport identity is intentional:** old engine sessions without any canonical ownership row return 404 on delete rather than trusting editable metadata. Legacy ownership backfill, if needed, must use a trusted record. Incognito sessions preserve the pre-existing immediate-delete exception.
9. **Error-shape coverage is not universal.** New trash dispatch errors use nested `{error:{code,message}}`; several older handler branches retain their prior error shape. Clients must not assume every historical route now emits the shared error schema.

## Source inspection performed (not runtime validation)

- `git diff --check`: clean at the final source pass.
- `rustfmt --edition 2021 --emit stdout --config skip_children=true <edited Rust files> > /dev/null`: parsed source only; stdout discarded and no files formatted in place. It caught a misplaced BB helper, which was corrected, then parsing succeeded. This is not a compile/typecheck result.
- Read route registrations/callers, table schemas and P2 cloud trash contract. Preserved pre-existing changes and did not touch other lane worktrees.
- Added source regression assertions for corrupt/expired restore rejection, moved child data, CASCADE versus SET NULL handling, combined pagination/filter-bound cursor, paired-owner checks, and incomplete cloud-list rejection. Updated existing BB lifecycle delete status to 200. **None were run.**

## Suggested authorized verification later

Coordinator/build train: check migration numbering on current main/open lanes; apply the migration on a scratch database; compile both API variants; run the focused trash, BB, project/thread and H2 validator assertions. Then exercise owner versus foreign-user delete/list/get/subresources/restore/purge, 10-second versus 30-day restore, independent child deletion before project deletion, repeated/concurrent restore/purge, blob and engine/network failure plus process restart, local-only filtered trash offline, mixed local/cloud pages, cloud partial empty, foreign paired-owner refusal and a 200-space cloud result. Verify every shared client maps kind to the actual supported DELETE path and uses returned stamp.id. Do not call raw filesystem, skill/webhook, artifact-section or remote-routine delete Undo-capable until their listed gaps are closed.


## Follow-up review fixes — authoritative current behavior

Read `docs/PROJECTS_REVIEW_FIXES_TASK.md` and implemented its narrow follow-up. The first sentinel is preserved as the historical source handoff, not acceptance. This section and `PROJECTS_REVIEW_FIXES.sentinel` supersede its old H2 order/coverage descriptions. All remaining feature-family and storage-strategy gaps above remain incomplete; this is not an all-item program completion claim.

### Partial-coverage response contract

Successful GET `/api/v1/trash` and filtered GETs return `{items,next_cursor,coverage:{local:boolean,cloud_spaces:boolean},warnings:string[]}`. Root GET with a healthy local DB returns local items even when cloud is unpaired/unavailable, belongs to a different paired owner, exposes a non-null unsupported cursor, or hits its ambiguous 200-item cap. In each such case cloud_spaces is false and warnings is nonempty. No missing source is presented as an empty full source. Local DB failure still returns an error. Cloud-only partial lists return empty items with false flags and warnings.

Chose the explicit-partial option from review item 3: did not take ownership of, or edit, idle P2 source. Root Empty still performs cloud completeness preflight before any mutation and refuses partial coverage. Offset cursors still reread both stores; changing coverage between requests can change page boundaries and is explicitly not a pinned snapshot.

### Preventing hidden running work

- Added a per-database activity exclusion. Existing runtime turn leases now hold its read side for their entire lifetime. Thread/session creation and local routine/loop execution also participate; the small Cowork enqueue tick uses a nonblocking read lease. Delete tries the write side and immediately refuses if runtime work is active, leaving history and the item visible. This is intentionally coarse: unrelated active work in the same DB can also yield 409. It is a correctness-first refusal, not a background wait.
- All session, bot, project, durable-thread, BB and routine DELETE producers use quiet preflight before hiding records or finalizing Cowork deletion. Root ownership is checked before examining/cancelling child work. Native child sessions are discovered from thread generations/current sessions, canonical memberships, metadata and legacy session rows. Directly discovered sessions require canonical ownership.
- Native engine work that did not enter through the runtime lease uses the existing `abort_automation_session` primitive (preserves history; cancels the native turn/review loop), followed by the engine's atomic `membership_idle` hold. A stop request alone is not accepted as idle proof. A later refused delete can leave already-cancelled native work stopped, but its item and transcript stay visible; cancellation is never silently reversed. Missing/old engine support, placed/vendor work without local proof, or a failure to confirm idle refuses deletion.
- Enumerates the engine task tree after the hold. Queued/running/unknown delegated tasks refuse deletion, including shell tasks. Completed child sessions are walked independently, beyond the endpoint's three-level nested presentation, and each requires its own stop/idle hold. Failure, malformed task state or timeout leaves the parent visible.
- Blocking delete tasks own their quiet guard through transaction completion, even if the HTTP request disconnects. The request cannot release the exclusion while a late blocking task still hides rows.
- Idle holds are gathered under a five-second bound. The ledger write requires still-fresh proof for every engine-session hook, including newly discovered snapshot sessions, before its transaction can commit; an expired or missing proof rolls the deletion back. The full proved set is stored as deferred hooks so unthreaded child history stays hidden/restorable with the parent as well.
- Turn and voice entry points recheck session/parent visibility after acquiring their lease, closing a request-preflight race. Scheduler execution rechecks persisted active status for automatic triggers and trash state for routine/bot/project/session, so a claimed-before-delete task cannot restart a trashed or restored-paused item.
- Restoring routine snapshots writes `status=paused` (Cowork snapshot format uses `enabled=0`). Restore performs no engine resume. Transcript and generation data remain available for restore; cancellation is not undone.
- Unprovable execution is deliberately refused: BB thread deletion (and BB projects with live threads), managed beta-session deletion even if archived (archived is not an idle receipt), Cowork durable routine deletion/pending work, associated active/remote routine and loop jobs. These refusals close the invisible-work path while their owning runtimes lack a stop receipt; they are not advertised as successful soft deletes.

Necessary backend callers touched for this exclusion: `project_session_routes.rs`, `routine_local_scheduler.rs`, `voice_calls.rs`, existing delete/turn handlers and `trash.rs`. No client code or P2 `project_space.rs` was edited.

### Fixed H2 capability

Exactly `supported_views:["pad","list","al"]` on every successful GET `/project-pad/:scope`, including absent/cleared/invalid-stored-to-null pad results, and on successful PUT responses containing pad (including null). The validator still accepts al/pad/list and rejects unknown values. Page workers coordinate through this additive field; no client change was made here.

### Source review evidence and remaining verification

`git diff --check` and Rust source parsing through `rustfmt --emit stdout` succeeded after the review changes. This was syntax/source inspection only, with stdout discarded; no compile, typecheck or test suite ran. Added unexecuted regression assertions for partial local visibility at missing pairing/200-space cap, live-work refusal preserving visible history, paused routine restore, queued/running/nested background-task rejection, plus the original capability validator assertions.

Authorized runtime verification still belongs to the coordinator/build train: running native turns, delegated shells/subagents, project/bot children and local/remote scheduler jobs must either return 409 without hiding or supply the native stop+idle receipt before soft delete; a delete/turn race must not start work after hiding; restore must retain transcripts without resuming jobs. Verify partial list warnings and server-side Empty refusal under pairing, foreign owner, offline, malformed and capped cloud results. Builds/typechecks/tests/commits/pushes/PRs/deploys remain unexecuted.
