# Adaptive Guidance V1 — implementation contract

Authorized by Eoj: “alright so lets build this out”. Build code across every surface. No commits, pushes, merges, deploys, builds, suites or paid model evaluations. Existing source may contain other work; do not revert it. This contract is the shared input before parallel lanes.

## Behavior
User-facing name Guidance. Selection: full | lean | auto. Execution profiles: full | lean. Current default full. Auto resolves full with reason no_evaluation_evidence until a versioned model × task × environment result authorizes lean. Never infer lean from model names. No weakening permissions, sandbox, connector grants, budget or audit settings.

## API contract
Native GET /session/:sessionID/guidance and PATCH same route. Workspace/native surfaces use existing authenticated /v1/session/:sessionID/guidance proxy (preserve computer/runtime routing and directory query/header conventions).
PATCH body {mode: "full"|"lean"|"auto", expectedRevision?: number}. Return GuidanceStateV1; conflict for stale revisions; unknown session 404; malformed mode 400. Session.Info optionally carries guidance with identical state. Session create/prompt metadata can accept initial guidance selection; workers must wire actual API path, not local-only storage.
GuidanceStateV1 = {version:1, requested:"full"|"lean"|"auto", effective:"full"|"lean", status:"active"|"pending"|"unsupported", revision:number, reason:string, context:"fresh"|"retained"|"external", pending?:"full"|"lean"|"auto"}. Optional diagnostic fields may be added backward compatibly. Missing feature endpoint on older runtime: show unavailable, never claim success. Clients display requested/effective/pending and reason, not optimistic fake state. User choice survives restarts; fork/copy behavior explicit.

## Live transitions and preserved thinking
Serialize updates with active turns and tool completion. Persist desired mode and pending state while busy; apply at safe boundary. Never rewrite earlier provider thinking, system or tool definitions just to change guidance. A fresh Lean session uses minimal descriptive instructions and shell-only tool exposure. Full-to-Lean in an existing conversation must label context retained if old Full material remains; do not claim a 350-token prompt. Use supported append-only provider features only through a proven codec; otherwise a visible new-session/checkpoint requirement is preferable to silent drop/rewrite. Lean-to-Full may need new provider conversation to add tools: do not silently report active. Expose supported next action to user. External CLI/fabric brains report unsupported and actual effective harness instead of pretending their prompt changed. Preserve authorization and canonical records independently.

## Native Lean execution
Reuse existing bash executor and actual authorization; profile-specific terse Bash description permits shell text/file tooling. Do not add a second unrestricted executor. Minimal runtime description, user/project instructions preserved as applicable, no unrelated preset workflow/todo/goal tail nudges. Bound requested command timeouts by real task/cancellation budget. Meter to model: turn, context estimate/source, input/cache/output tokens, cost known/unknown and elapsed; include child usage when available. Do not invent prices or hard-cap claims. Disable automatic compaction only with explicit provider-safe recovery; no arbitrary transcript rewrites on preserved-thinking routes.
Capabilities stay accessible from shell by a frontend over the existing Code Mode catalog and wrapped dispatcher. Session-bound, scoped invocation token; no trusting model-supplied session identity, no independent credential path, no raw provider secret injection. Discovery/schema/invoke works for zero/one/many tools. Keep child permission/approval/connector-off/revocation/cancellation/output redaction and effect receipts. Unsupported VM/network placement must be visible, not a local unsandboxed fallback. Context command supports status and supported provider-safe compact/clear operations, never rewrites policy or authorization. If a capability cannot be provided safely, report unsupported with a reason rather than fake success.

## Surface Matrix
|Surface|Scope|
|Desktop|BUILD shared workspace session control and new-session initial selection|
|ai.allternit.com + phone|BUILD responsive shared control, requested/effective/pending/error states|
|m.allternit.com PWA|BUILD phone control using same contract|
|iOS|BUILD native existing session/settings/composer location, no new rail tab|
|Android|BUILD native Compose existing session/settings/composer location|
|Gizzi CLI/TUI + displaying integrations|BUILD --guidance, /guidance, status, headless metadata; integrations use persisted state|
|Backend/API/SDK/Factory|BUILD versioned shared state, routing, persistence, per-agent selection, unsupported external-harness reporting|
|Docs|BUILD guide, API/dev contract, constraints and verification steps|
|Cloud console/public websites|N/A account/billing/marketing changes; BUILD if existing execution settings surface needs the same state|

## What this can break
Impact query: allternit/cmd/gizzi-code/src/runtime/session and allternit/cmd/allternit-api. Reaches Desktop, web, phone/PWA, iOS, Android, CLI and platform console; 913/907 components transitively. Existing session prompt stack, deferred tools/Code Mode, raw history, memory, budgets, bot threads, approvals and external brains require review. Dependency map excludes no native surface. Full output retained in IMPACT.md when generated. Do not overwrite map edits from other lanes.

## Verification
Write focused tests for state revisions, busy boundary, unsupported routes, exact grant parity, zero/one tools, cancellation, recovery and retained-prefix disclosure. Do not run suites/builds; coordinator performs cheap source/diff gates and docs/map validation, train handles executable tests. Every lane provides NOTES.md and DONE.sentinel only after actual changes. Mark unrun checks honestly.
