# Ink Guidance composable transport follow-up — dag_835813 / n_9933

Source implementation finished. Executable verification remains **UNRUN**. This follow-up has its own `GUIDANCE_TUI_TRANSPORT_DONE.sentinel`; the earlier DONE sentinel is not evidence for this work. Earlier notes/sentinel remain historical. This document supersedes every earlier statement that the frontend is virtual-only, standalone-only, or unavailable to shell scripts and pipelines.

## Surface Matrix

| Surface | Follow-up status |
| --- | --- |
| Gizzi interactive Ink | Composable Unix IPC and cancellation source written; runtime checks unrun |
| Desktop/web/phone/PWA/iOS/Android | No writes by this follow-up; existing work preserved |
| Backend/native runtime/other CLI | Reference inputs only; no edits |
| Docs | These follow-up notes and a separate sentinel |

## Real shell frontend

`query/guidanceTransport.ts` creates one private Unix HTTP endpoint and an executable `gizzi-cap` per authorized Bash tool call. The original governed Bash executor launches the command. `gizzi-cap` accepts a JSON argument or JSON on stdin, so it can run inside scripts, pipelines, loops and parallel shell jobs. The old command-string interception is gone.

Examples for runtime verification, **not executed here**:

```sh
gizzi-cap '{"op":"list"}' | jq .
printf '%s' '{"op":"schema","name":"NAME"}' | gizzi-cap
gizzi-cap '{"op":"invoke","calls":[{"name":"NAME","input":{}}]}' | jq .
```

List/search/schema support zero, one and many live tools; invoke composes up to sixteen children per request. Context status exposes the meter; compact/clear remain explicit user actions. System curl is required; no dependency installation was performed.

The transport design in `runtime/session/guidance-shell.ts` was inspected as reference only. No native dispatcher, session identity, registration or native module was reused for execution. Child identities derive exclusively from the current Ink tool context.

## Canonical execution and model-safe output

`query/guidance.ts` supplies live catalog discovery and dispatch through canonical Ink `runTools`. The outer Bash approval does not authorize children. Existing hard bans, hooks, permissions, connector handling, sandbox decisions, result processing and canonical effect/audit records remain in that path.

The child tool wrapper rechecks its command lifetime, invocation cancellation, deadline and stable descriptor immediately before delegating its side effect. It does not compare JS object references. Canonical tool name, sorted aliases, connector/server identity, input schema, endpoint-config fingerprint and server-version information form the internal descriptor. Configuration and descriptor digests never leave the broker. Equivalent reconstructed MCP objects with the same descriptor remain valid.

The MCP tool factory records a host-only fingerprint of the connection configuration captured by each call closure. Current discovery resolves MCP implementations from the live app-state catalog and requires a connected server. Before dispatch, the fresh tool's bound endpoint fingerprint must match the current connection configuration and the original approved descriptor. Changed endpoint/connector/schema, disconnection or revocation rejects the call; an equivalent reconstruction dispatches the current implementation instead of the stale captured object. Context modifiers are retained without replacing Lean's shell-only tool exposure.

IPC returns only canonical processed tool_result content in a whitelisted result envelope. Known protected keys (_meta, mcpMeta, toolUseResult, structuredContent, mcpScript and the host-only endpoint fingerprint) are stripped from structured content as a further guard; text remains the canonical processed tool text. It does not return raw toolUseResult, MCP structuredContent, host-only display metadata or host exception objects. Progress carries only the capability name. Transport failures use generic errors; partial failures retain earlier canonical receipts and acknowledge potentially unknown effects. Existing Code Mode labels/catalog concepts are reused for discovery.

## Command-owned lifetime

- Each Bash call owns a fresh nonce, socket, server, directory and cancellation controller. Nothing is registered as a persistent daemon or an independently authorized engine.
- The deadline is the smaller of requested shell timeout, 120 seconds and remaining Lean turn time. Parent abort, command timeout, shell return/throw, explicit disposal and IPC-client disconnect reach the child context.
- Permission waits race command and invocation cancellation. A late approval cannot start the child. The canonical dispatcher also checks cancellation immediately before tool.call; the guarded child repeats lifetime/catalog checks there.
- Parallel HTTP requests serialize against the underlying dispatch promise. An aborted waiting client cannot let a later client overtake a still-running child.
- Hook stop aborts the command. Disposal revokes the nonce, aborts children/waiters, closes active connections and the server, and removes the private directory. A background client cannot retain a functioning endpoint after Bash returns.
- Already-dispatched tools remain subject to their existing cooperative cancellation behavior. This is not an OS-wide guarantee against arbitrary detached processes or non-cooperative vendor effects. Failures may have unknown effects; the code does not claim rollback.

## Narrow placement and credentials

The directory/frontend use 0700 permissions; the socket uses 0600. The endpoint accepts only authenticated POST /cap, caps bodies at 1 MiB and admits at most 128 requests per Bash call. Curl disables curlrc and proxy routing and uses the Unix socket exclusively. No TCP listener is created.

Only command-scoped socket/nonce/bin values are added to the real spawned shell. No provider key is added and no process-global environment is changed. PATH is prefixed after snapshot/login environment setup as well as at spawn, so the executable remains available inside ordinary child scripts.

Windows, remote/direct-connect mode, VM configuration and shell-prefix wrappers are rejected before starting a local substitute. Sandboxed IPC is also explicitly unsupported with the current Ink adapter: `utils/sandbox/sandbox-adapter.ts` ignores customConfig, its macOS builder returns the command unchanged, and its socket setting is a broad boolean. The wrapper and Shell.exec both refuse this placement. No allowAllUnixSockets setting, entire-temp-directory grant, network widening or sandbox disabling was introduced. Local Bash already authorized to run without that sandbox can use the broker. **Default sandbox IPC status is unsupported.** `/guidance status` now reports `unsupported (default_sandbox_requires_exact_command_socket_isolation)` separately from the effective profile; it does not advertise general IPC support in that sandbox.

The exact prerequisite is an enforcing Ink sandbox adapter that consumes a command-scoped policy for this single Unix socket and frontend, permits only the needed socket connection and frontend reads, preserves all existing filesystem/network denials and managed policy, and revokes/removes that grant with the Bash command. It must enforce this on the actual chosen platform rather than return the original command or ignore customConfig. The grant must not permit all Unix sockets, the whole temporary directory or a host fallback. Until that exists, the current shouldUseSandbox path remains rejected. An explicitly authorized unsandboxed command remains subject to its normal permission decision; no sandbox setting is disabled by this lane.

## Preserved conversation prefixes

New records carry `leanProtocol: command-ipc-v1`. Retained Lean records from the old virtual frontend report pending/tool_prefix_changed/new_session and refuse another request until `/clear`. This prevents a silent change of tool descriptions beneath retained provider thinking/history. Launcher compatibility and existing transcript identity/persistence rules remain.

## Source integration inventory

- `query/guidanceTransport.ts`: command-scoped socket, executable, auth, bounds, queue and disposal.
- `query/guidance.ts`: actual Bash wrapper, canonical child dispatch, model-safe receipts, placement and lifetime guards.
- `Tool.ts`, `tools/BashTool/BashTool.tsx`, `utils/Shell.ts`: internal command-owned environment passed into the existing executor; no model-exposed environment override.
- `utils/shell/shellProvider.ts`, `utils/shell/bashProvider.ts`: frontend PATH support after shell initialization.
- `services/mcp/client.ts`, `utils/toolEndpointFingerprint.ts`, `Tool.ts`: host-only stable binding between a generated MCP closure and its connection config.
- `utils/guidanceIpcPlacement.ts`, `commands/guidance/guidance.ts`: explicit default-sandbox unsupported diagnostic and shared base placement check.
- `utils/guidanceClient.ts`, `query.ts`: protocol compatibility and explicit new-session requirement for old Lean prefixes.
- Existing Ink cancellation/Code Mode corrections remain part of the authoritative subtree. The parent integrates Ink files; native inputs and mobile files were not changed.

## Verification and acceptance still required

Performed source/caller inspection and `git diff --check -- cmd/gizzi-code/src/cli/ui/ink-app` with exit 0. No suite, build, typecheck, dev server, live broker run, curl request, permission-dialog exercise, model call, commit or push was performed. The new sentinel attests to source completion only.

Unrun acceptance checks for the integrating parent/train:

1. Run discovery/schema/invoke through JSON arguments, stdin, an executable script and jq pipelines in the governed Bash process; repeat after snapshot/login setup. Verify zero/one/many capabilities and multiple calls within one Bash command.
2. Run parallel clients and cancel a queued client. Later clients must not overtake an active dispatch. Check body/request limits and malformed/auth-invalid requests.
3. End/dispose/timeout Bash with an approval pending, then approve late: no child side effect. Repeat on parent abort, IPC disconnect and command throw. Check timer/listener/server/directory cleanup.
4. Reconstruct equivalent MCP tool objects during approval: dispatch the fresh equivalent implementation without false revocation. Then change URL, stdio command/args/env, connector or schema while keeping the name: reject the stale approval. Revoke/replace a catalog entry during approval. The stale child must not execute. Exercise denials, hook input/output changes, hook-stop continuation and partial-batch failure receipts through canonical runTools.
5. Capture IPC/progress output and verify host-only metadata/raw result objects are absent; check canonical PostToolUse rewrites cannot be bypassed by structuredContent.
6. Save the socket/nonce and attempt reuse after Bash returns. The endpoint must be closed and removed. Confirm a background script cannot extend its lifetime.
7. Reject remote/direct-connect, VM, Windows, shell-prefix and sandboxed placements without changing sandbox/network/socket policy or starting a host fallback.
8. Resume an old virtual-prefix Lean record: require explicit /clear. New command-ipc-v1 records should resume with their normal pinned profile.

The complete user-visible behavior remains runtime-unverified until these checks run.

## Latest source review

The object-reference guard was replaced as requested. `/guidance status` distinguishes default-sandbox IPC unsupported status from profile selection. The separate follow-up sentinel was refreshed after these source edits. Only source review and git diff whitespace checks ran; all executable acceptance checks above remain UNRUN. Earlier handoff files were not edited by this review.
