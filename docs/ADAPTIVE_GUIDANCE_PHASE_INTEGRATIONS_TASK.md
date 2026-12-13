# Guidance integrations — DAG dag_835813 node n_9933
Read docs/ADAPTIVE_GUIDANCE_MAP.md. You are not alone; do not revert other edits. No builds, typechecks/test suites, servers, commits, pushes, dependency installs, paid evaluations or deploys. Implement actual functionality, not a proposal.

OWNERSHIP: cmd/allternit-api and relevant cloud-api proxy/session routing; cmd/gizzi-code/src/cli, packages SDK, Factory selection passthrough, eval comparison coordinator (runtime/eval only), surfaces/docs and docs/dependency-map feature entry. You DO NOT own native runtime/session/providers/tool execution or native/mobile/web UI. The runtime worker implements the frozen guidance store and GET/PATCH route. Consume those functions once types are published; coordinator can provide source snapshot. Main helper contract must match MAP exactly. If necessary add a thin HTTP client to existing CLI route instead of importing unimplemented helpers.

Deliver: authenticated /v1/session/:id/guidance routing for selected computer using existing relay and no unauthenticated shortcut; initial guidance selection must reach native session before first prompt. Preserve ownership/access checks. Public/SDK session API should accept/expose guidance wherever it forwards native execution. Factory per-agent start config forwards guidance to native Gizzi and reports unsupported external brains. Avoid changing closed ABI model pool schemas; use versioned session/agent extensions.

Gizzi: --guidance full|lean|auto on native run/start, /guidance full|lean|auto|status in actual TUI command registry, status result displaying effective/pending/retained/external; updates apply via shared native runtime route/store, never only local UI preferences. Initial flag is applied before prompt; session resume must not overwrite choice by implicit defaults. CLI names must not collide with runtime harness selector. VS Code/action integrations expose/passthrough where they already configure native sessions.

Shell capabilities: inspect existing Code Mode to design frontend over canonical authorized dispatcher, never duplicate registry or directly invoke MCP servers. Runtime worker owns underlying runtime; coordinate exact bridge implementation through docs/GUIDANCE_INTEGRATION_NEEDS.md. You may own new CLI capability frontend under cli/commands/guidance-capabilities.ts, but runtime must enforce child authorization, credential scoping, connector-off and cancellation. Context CLI exposes status and supported safe operations only; no arbitrary bound-thinking rewrites.

Eval: extend existing runLive with a paired arm/comparison coordinator, stable arm config and accounting; no paid runs. Include focused tricky-logic fixtures but do not execute. Do not replace existing eval subsystem or globally weaken no-effects safeguards.

Docs: add Guidance guide + developer/API contract, navigation, full behavior/limitations for live transitions and older runtimes, conservative Auto and unchanged authorization. Add feature map entry (status building), update relevant API/SDK docs. No unverified claims of shipped/benchmark performance. Record exact train commands in notes.

## What this can break
Impact query native session + allternit-api reaches Desktop/web/phone/PWA/iOS/Android/CLI/platform console, budgets, bot threads, approvals and provider dispatch. Ensure routes used by all native clients exist and error statuses survive proxy. Source/runtime default Full means backwards compatibility. Do not overwrite unrelated map features. APIs expected in MAP.

## Completion
Write docs/GUIDANCE_INTEGRATIONS_NOTES.md with exact changed entrypoints and unrun tests; docs/GUIDANCE_INTEGRATIONS_DONE.sentinel only after actual implementation. Tell coordinator immediately via docs/GUIDANCE_INTEGRATION_NEEDS.md if runtime helper is needed. No commits.
