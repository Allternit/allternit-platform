# Guidance runtime notes — dag_835813 / n_9933 / wih_3562

Status: scoped runtime implementation written; executable verification remains unrun. Full Freehand parity is not complete. Sandbox bridge placement is an explicit integration dependency, documented in GUIDANCE_RUNTIME_BRIDGE.md. This lane does not claim that unsupported capabilities work.

## Modified files

Paths below are relative to cmd/gizzi-code/ unless prefixed docs/ or .steering/:

- src/runtime/session/guidance.ts — versioned validated schema, JSON store, revision serialization, native/external diagnostics, conservative Auto evidence, durable execution pin, fork/removal helpers.
- src/runtime/server/routes/session.ts — native GET/PATCH session Guidance with validated response schemas and 400/404/409 behavior.
- src/runtime/session/index.ts — initial selection on create/createNext; fork copies choice/executed profile with retained context; removal cleans store after SQL deletion.
- src/runtime/context/config/config.ts — optional guidance.autoEvidence, exact version/provider/model/task/environment matches only.
- src/runtime/session/prompt.ts — prompt guidance field/metadata.guidance, native profile execution, final-filtered shell catalog, policy-preserving Lean instruction assembly, resource meter, command deadline context.
- src/runtime/session/llm.ts — Lean runtime/safety header, Codex instructions path, preserved provider reasoning options, external adapter detection, actual-route Auto evidence recheck.
- src/runtime/session/guidance-shell.ts — command-scoped Unix socket and executable shell frontend; current-context identity, random scoped tokens, cancellation/revocation/cleanup, capability receipts, explicit context/placement unsupported responses.
- src/runtime/tools/builtins/bash.ts — same executor/permission path, Lean deadline bounds, scoped bridge child environment, cleanup, no VM-failure local fallback in Lean. Full keeps its prior timeout/background/fallback path.
- src/runtime/session/trace.ts — explicit guidance.updated/guidance.meter/guidance.capability kinds.
- test/session/guidance.test.ts and test/session/guidance-shell.test.ts — focused regressions, deliberately unrun.
- docs/GUIDANCE_CONTRACT_READY.md, docs/GUIDANCE_RUNTIME_BRIDGE.md, docs/GUIDANCE_RUNTIME_NOTES.md, docs/GUIDANCE_RUNTIME_DONE.sentinel, .steering/checkpoint.md — handoff/evidence.

Pre-existing AGENTS.md and task/map/review files are not this lane's source edits. No native client, Rust proxy, CLI/TUI command, docs-nav or allternit-ai files were edited.

## Actual behavior

Full remains the default and retains its established system/tool assembly, context projection/compaction and authorization. Guidance does not change provider reasoning parameters, permissions, connector grants, audit settings or budgets. Lean retains safety text, user/project/workspace instructions, explicit agent/bot persona, answer constraints, plan restrictions and relevant validation/limit notices. It omits the preset provider workflow stack, repo-map/MCP instruction preload, scratchpad/past-chat decoration and routine goal/sleep/wrap-up nudges. No fixed minimal token count is promised.

Fresh native Lean exposes Bash (and an explicitly requested structured-output tool when JSON-schema output is required). Existing canonical Bash remains responsible for policy, shell parsing, sandbox, grants, redaction and cancellation. Foreground timeout is bounded by actual remaining turn/goal time; bounded Lean background execution is refused. The model-visible persisted tail includes numeric estimated context, estimate source, turn/step, cumulative stored assistant input/cache/output tokens, elapsed time, recorded USD and known/partial/unknown price coverage, and direct-child usage. Zero provider prices are treated conservatively as unknown; no invented price or free-cost claim. Child monetary totals are labelled recorded rather than fully priced.

The bridge catalog is materialized after connector/mobile/bot/session/agent/user-tool and deferred-family filters. It covers authorized native and MCP tools, not only MCP. Calls reuse wrapped dispatch, approvals, hooks and output formatting. Commands/scripts can use the private Unix transport/frontend when placement supports it. The raw exact-command interceptor remains only a compatibility shortcut. Credentials are command-scoped capabilities, not host/provider secrets; the child gets no new independent provider credential path.

User selection and execution profile are stored through the existing Storage JSON convention, with no SQL migration. Busy changes persist pending/turn_in_progress. At idle read or the next turn boundary, same-profile changes settle; different profiles remain pending/new_session_required. Once execution starts, neither direction changes the pinned profile or rewrites historical thinking/system/tool definitions. Older sessions with assistant history are inferred Full/retained. Clear does not erase the execution pin. Forks retain executed profile and requested selection and explicitly disclose retained context. Restart reads the stored pin and settles stale busy state when idle. External terminal/subprocess/subscription-fabric contexts are unsupported and expose actualHarness.

Auto resolves Full/no_evaluation_evidence unless trusted configuration has an exact versioned evidence match. Config entry: `{version:1,id,providerID,modelID,task,environment,profile:"lean"}` under guidance.autoEvidence. Task is metadata.guidanceTask or unspecified; environment is actual environment ID or local. No model-name inference. Evidence-backed Auto Lean is checked at actual LLM dispatch, including provider fallback; an unevaluated route yields pending/auto_evidence_context_changed and requires a new session.

## Unsupported and remaining work

- Default sandbox bridge placement: intentionally unsupported. No sandbox/network allowances were broadened. The generated frontend returns capability_frontend_sandbox_placement_unsupported. The raw compatibility interceptor also refuses invoke there. Integration worker must prove a narrow IPC allowance/mount; see GUIDANCE_RUNTIME_BRIDGE.md. The working transport code by itself does not prove sandbox integration or full Freehand parity.
- VM/cloud-environment/Windows composable transport is unsupported. Canonical shell environment execution remains in place. No host unsandboxed fallback is introduced; Lean refuses VM-failure local fallback.
- Context compact/clear is explicitly unsupported until a provider-safe codec exists. Existing automatic compaction remains enabled; no automatic-compaction safety recovery is invented.
- Guidance live profile transitions require a new session once execution starts. No bound-thinking prefix edit or silent thinking removal is attempted.
- Handoff/import paths without explicit Guidance metadata conservatively use legacy Full/retained inference; automatic Guidance choice propagation through every handoff importer is not implemented here. Session.Info intentionally omits the optional guidance field; clients use the dedicated endpoint.
- Scoped transport currently depends on sh/curl Unix-socket support; placement/capability checks and sandbox executable access need integration verification. No model/provider executable request has been run.
- Actual source typing, HTTP behavior, dispatch parity, child effect receipts and provider transcript behavior need train verification. Source inspection is not executable proof of no Full regressions.

## Exact unrun checks for train

Run from cmd/gizzi-code after coordinator integration:

`bun test test/session/guidance.test.ts test/session/guidance-shell.test.ts`

Also run existing related tests:

`bun test test/session/system-prompt-selection.test.ts test/session/guardrails-loop.test.ts test/session/import.test.ts test/session/context-accounting.test.ts`

Confirm the existing test filenames in the train checkout before invocation. Add/run integration checks for real native Full/Lean prompt and tool payloads, Codex OAuth instructions, signed-thinking replay, authenticated GET/PATCH validation/conflict/404, process restart, provider fallback evidence, exact allow/deny/confirmation parity, connector/account revocation, zero/one/many native+MCP tools, script pipelines, cancellation and cleanup, secret/output redaction, strict sandbox placement and unsupported VM behavior. These are required acceptance work, not claimed tests already written or passed. Paid model evaluation remains unauthorized.

## API sample states (illustrative)

Fresh selection response:

```json
{"version":1,"requested":"lean","effective":"lean","status":"active","revision":1,"reason":"selected","context":"fresh"}
```

Existing Full conversation after selecting Lean and reaching idle:

```json
{"version":1,"requested":"lean","effective":"full","status":"pending","revision":3,"reason":"new_session_required","context":"retained","pending":"lean","nextAction":"new_session"}
```

Stale PATCH: HTTP 409 `{error:"guidance_revision_conflict",state:<current validated GuidanceStateV1>}`. Clients must show returned requested/effective/pending/reason, not optimistic success. Missing endpoint on old runtime is unavailable.

## Evidence and bookkeeping

`git diff --check` passed. No builds, typechecks, test suites, dev servers, commits, pushes, deploys or paid eval runs were performed. No agents were spawned by this lane. `gizzi workspace node claim dag_835813/n_9933` returned `node not found`; this is a concrete bookkeeping blocker, not a reason to create another DAG. Work remains in the existing isolated feat/adaptive-guidance-runtime worktree for coordinator review.
