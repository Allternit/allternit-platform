> Consolidation note: all Ink-subtree changes described below were EXCLUDED. The authoritative implementation is GUIDANCE_TUI_NOTES.md and its transport follow-up. Other integration changes were applied. This report preserves the lane history.

# Guidance integrations — dag_835813 / n_9933

Source implementation complete for this lane; executable verification is pending. No builds, tests, typechecks, servers, dependency installs, commits, pushes, deploys or paid evaluations were run. `git diff --check` was the only git validation command; it returned no whitespace errors. Runtime snapshots (`guidance.ts`, `guidance-shell.ts`), Sandbox.wrap, Bash and dispatcher transport were not edited by this lane. Read `GUIDANCE_COORDINATOR_REVIEW.md` and addressed its startup/ownership findings.

## Surface Matrix

| Surface | Lane result |
| --- | --- |
| CLI/TUI | BUILD — native run/start flags, registered slash command, native-session Ink client implemented; unrun |
| Backend/API | BUILD — authenticated selected-computer proxy, startup gates, canonical creation ownership implemented; unrun |
| SDK | BUILD — native TypeScript methods/types and public TypeScript/Python initial selection implemented; distributions not rebuilt |
| Factory | BUILD — versioned team-bot selection, native TUI startup passthrough and external-harness reporting implemented; unrun |
| Eval | BUILD — paired coordinator, stable manifest and accounting implemented; no evaluations run |
| Docs | BUILD — guide, API contract, navigation, SDK/API/Factory docs and feature map added; link check deferred |
| Desktop/web/phone/PWA/iOS/Android | Other coordinator lanes; not edited or verified here |
| VS Code/GitHub Action | N/A native startup: inspected actual clients; both call chat completions. Documented this limit instead of adding a fake native setting |

## Changed entrypoints

- `cmd/allternit-api/src/guidance_routes.rs`, `lib.rs`, `main.rs`: protected GET/PATCH `/v1/session/:id/guidance`; authoritative `owned_session` check; preserve runtime status/body; native directory query/header; no anonymous route or claim-by-id shortcut. Shared `selection_active` rejects pending, unsupported, mismatched and external state.
- `cmd/allternit-cloud-api/src/routes/agent_sessions.rs`: cloud Guidance routes use existing scoped authentication and owner relay; `x-allternit-runtime-id` selects a computer, otherwise default resolver. Explicit runtime ownership remains checked by the existing relay.
- `cmd/allternit-api/src/agent_session_routes.rs`: initial selection forwarded at authenticated creation, owner recorded, state confirmed before returning successful explicit selection.
- `cmd/allternit-api/src/session_start_routes.rs`: preserve Guidance through rebuilt start body, register native session ownership before first prompt; explicit selection verified through endpoint. First prompt uses real `/message` route asynchronously after registration/gating. External runtime selection is unsupported.
- `cmd/gizzi-code/src/runtime/server/routes/session-start.ts`: consume published Guidance import and validate selection before first prompt; no snapshot edits.
- `cmd/allternit-api/src/cloud_agents_routes.rs`, `session_worker.rs`: public create accepts/exposes initial selection; reserved native-id metadata is removed from client creation input; managed native creation/recreation applies initial mode and checks active state. Trusted beta-session owner is registered for the native id before first task. Resumed turns do not reapply initial defaults or reset later live choices.
- `cmd/gizzi-code/src/cli/commands/run.ts`, `guidance-state.ts`: `--guidance full|lean|auto`, GET first and revision-checked PATCH only when requested choice differs. Explicit pending Lean cannot run the task under Full. Omission preserves selection. Actual state printed for accepted selection; failed selection includes actual state/reason in error.
- `cli/commands/start.ts`, `factory/spawn.ts`, `computers.ts`, `cli/work/start-session.ts`, `api.ts`: initial selection passes through local/remote starts. Explicit client start withholds prompt until endpoint confirmation even when an older gateway ignores fields. Remote native run checks state before message. Native fallback retains daemon Basic credentials when configured. Existing owner relay remains the remote transport. Explicit CLI start may wait for the first native message response after validation.
- `cmd/gizzi-code/packages/sdk/src/guidance.ts`, `index.ts`, `gen/allternit-client.ts`: native `GuidanceMode`, `GuidanceStateV1`, `GuidancePatch`, `session.guidance` and `session.setGuidance` with normal configured client transport/auth. Generated distribution artifacts intentionally not edited or rebuilt.
- `sdk/allternit-sdk/src/ai-runtime/cloud-agents/{types,client}.ts`, `sdk/allternit-python/src/allternit/sessions.py`: public initial choice accepted, serialized and exposed. Public response field is explicitly initial selection, not fabricated current execution state.
- `cli/ui/ink-app/thread.ts`, `app.tsx`, `screens/REPL.tsx`, `hooks/useNativeGuidanceSession.ts`: root `--guidance` creates/resumes a canonical native worker session before render/first task. Canonical resumes preserve selection; native forks use native fork endpoint. Fresh native sessions receive the explicitly configured permission mode; existing native permission state is not overwritten by a default. Turns execute through native HTTP SessionPrompt, not legacy Ink query/provider/tool assembly. Transcript/tool statuses, native permission/question prompts and abort use existing controls and native routes. Unsupported attachment/question shapes and unsupported local slash mutations fail visibly. No local compaction or native-history rewrite.
- `cli/ui/ink-app/commands.ts`, `commands/guidance/{index,guidance}.ts`, `utils/guidanceClient.ts`: `/guidance full|lean|auto|status` is in the actual command registry; shared native worker route returns requested/effective/pending/retained/external/reason/revision/next action. Legacy UUID conversations with no native mapping report unavailable. Native `/guidance` is dispatched locally as a command rather than sent to the model as prompt text.
- `factory/engine/src/agents/{team,delivery,team_apply}.rs`: optional `guidance_v1: {version:1,mode,prompt?}` session extension. Native Gizzi gets `--guidance` and optional `--prompt`; unknown versions/modes fail delivery. External executables receive no Guidance flags, with unsupported/actual-harness notes surfaced in step facts. Remote team delivery includes extension and requires delivery acknowledgement; older peers cannot silently claim success. Closed model-pool ABI untouched.
- `runtime/eval/live.ts`, `guidance-comparison.ts`: stable config hash, paired Full/Lean arms with alternating order, fresh identical workspace restoration, partial/cancelled manifest retention. Existing effect denial retained; effect-enabled cases require explicit consent. Unknown root-session cost/token totals remain null; child usage unknown; no Auto promotion. Initial Guidance only on the first CLI turn; resumes retain it.
- `surfaces/docs/guides/guidance.mdx`, `api/guidance.mdx`, `docs.json`, existing API/SDK/Factory/VS Code/action pages; `docs/dependency-map/features.json`: status building, no shipped/performance claim. Local macOS/Linux scoped bridge implemented but unrun. VM/cloud-environment/Windows transport and provider-safe compact/clear unsupported; no full Freehand parity claim.

## Ownership evidence boundaries

The gateway accepts only canonical owner records. Session-start and agent-session creation register ids from the actual native create response under authenticated identity. Managed-worker creation/recreation registers ids under the user loaded from the durable beta session. Direct native CLI/TUI worker sessions use their native transport, not an unauthenticated gateway bypass. Existing native sessions with no authoritative gateway ownership mapping remain 404 through the public proxy. No arbitrary session-id adoption route was added. An approved migration is needed if those older sessions must become publicly addressable.

## Authored fixtures, not executed

- `cmd/gizzi-code/test/cli/guidance-state.test.ts`: pending Lean-on-Full, unsupported/external state, requested/effective mismatch, conservative active Auto.
- `cmd/gizzi-code/test/eval/guidance-comparison.test.ts`: paired order, unknown accounting, stable configuration identity, explicit effects guard.
- `cmd/allternit-api/src/guidance_routes.rs::tests`: pending/unsupported/effective mismatch startup gate.
- `factory/engine/src/agents/delivery.rs::guidance_integration_tests`: native flags/task, omitted initial prompt, external flag isolation and unknown extension version.

## Train commands — not run here

Run only in the authorized build train after combining the runtime/parent changes:

```bash
cd cmd/gizzi-code
bun test test/cli/guidance-state.test.ts test/eval/guidance-comparison.test.ts test/eval/live.test.ts
pnpm exec tsc --noEmit -p tsconfig.sdk.json
cd ../..
cargo test -p allternit-api guidance_routes::tests
cargo test --manifest-path factory/engine/Cargo.toml guidance_integration_tests
python3 surfaces/docs/scripts/check_links.py
```

The train should also compile the changed allternit-api/cloud-api/Factory/CLI targets under the standard combined lane. No standalone source or runtime performance claim substitutes for that.

## Required executable acceptance

- Exercise all owner paths (agent-session create, session-start local/selected computer, managed worker create/recreate). Foreign/missing/unmapped sessions must remain inaccessible. Proxy 400/404/409 and runtime failures must survive end to end; directory selection must reach the intended native instance.
- Fresh/resumed native CLI/TUI with Full/Lean/Auto: explicit pending/unsupported selection sends zero tasks; missing endpoint never claims success; omitted flags preserve state; native permission defaults are not reset on resume. Native TUI initial prompt must go to native SessionPrompt exactly once. Verify text/image attachments, live tool statuses, allow/deny, native questions, malformed/unrenderable questions and cancellation. `/guidance` must be command-dispatched; `/compact` and other unsupported local mutations must never rewrite native context.
- Factory native per-agent mode/prompt before first task; external harness receives no foreign flag; old remote peer reports unconfirmed delivery. A delivered startup flag is not itself proof of active execution.
- Native sandbox broker acceptance remains with runtime/parent: discovery/search/schema/invoke, zero/one/many tools, grant/connector revocation, cancellation, cross-token isolation, redaction and cleanup on local macOS/Linux. VM/cloud-environment/Windows/context compact/clear remain unsupported.
- Paired coordinator should be exercised first with the existing eval stub binary; paid runs remain separately authorized. No evaluation evidence was produced in this lane.
