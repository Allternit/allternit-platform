# Independent current-source review — dag_835813 / n_9933

Source-only review of the actual working-tree changes, including coordinator corrections made after GUIDANCE_RUNTIME_DONE.sentinel. No product files changed. No builds, tests, typechecks, servers, paid model calls, commits or pushes run. Findings below are source reasoning, not executable proof.

## Actionable findings

### P1 — Capability work survives the command scope and its timeout

Locations: `cmd/gizzi-code/src/runtime/session/guidance-shell.ts:65` (dispose), `:114`–`:122` (child context/dispatch); `cmd/gizzi-code/src/runtime/tools/builtins/bash.ts:509` (command timeout).

Trigger: a Lean shell starts a capability invocation that waits for approval or performs slow cancellable work, then the shell exits (for example, a background frontend invocation followed by shell exit), or Bash reaches its timeout. Bash kills the process tree and disposes the transport. Transport disposal closes connections/removes files but never aborts the child operation. The child's signal is the parent turn signal, not a command-owned signal. An HTTP handler already awaiting `entry.call` continues running after `dispose` returns. A pending approval can therefore resume a side effect after the originating command has ended/timed out; on the same step its scope/token can still be valid. The raw-JSON shortcut at `bash.ts:263` likewise awaits capability execution before installing the Bash timeout timer.

Required correction: give the command transport/shortcut a bounded abort controller linked to the turn; abort and drain in-flight calls on timeout, disposal and command completion. Closing a socket is not cancellation of its handler. Preserve effect-unknown receipts when cancellation happens after dispatch.

### P1 — Bridge serializes host-only MCP metadata into shell/model output

Locations: `cmd/gizzi-code/src/runtime/session/guidance-shell.ts:122`; `cmd/gizzi-code/src/runtime/session/prompt.ts:2279`; metadata producer at `prompt.ts:2141`–`:2153` and `cmd/gizzi-code/src/runtime/tools/mcp/apps.ts:60`–`:73`.

Trigger: invoke an authorized MCP App tool whose response carries private widget hydration data in `_meta`, then print the frontend response (or use the raw-JSON shortcut). The entry returns the entire wrapped execute result, and the bridge JSON-stringifies that object. Its `metadata.mcp.result._meta` contains the original host-only `_meta`. This becomes ordinary Bash output available to generated code and the model. Canonical model-facing output deliberately excludes this host metadata (`prompt.ts:2143`). Shape-based secret redaction does not remove arbitrary private values (for example `_meta.customerDetails`) or make host-only data model-safe. The same path also exposes raw result content retained in metadata, bypassing the canonical content truncation for MCP App results below the metadata retention limit.

Required correction: project the wrapped result onto the canonical model-safe output before serializing it; retain widget metadata exclusively in host-side parts/events. Do not use a generic deep redactor as the visibility boundary.

## Scope and remaining unsupported requirements

Reviewed guidance persistence/revision/busy transitions, Auto evidence matching and dispatch recheck, native/external adapter reporting, Lean prompt/tool assembly, canonical wrapped child dispatch, per-command Unix transport, sandbox IPC grants, and iOS/Android selection/startup/state clients. No additional concrete native Swift/Kotlin signature mismatch was established by this source review. iOS project.yml includes Core recursively; project generation/compilation remains unverified.

The coordinator's current sandbox changes grant the private Unix socket rather than broad network access; no arbitrary-network grant was identified in those source changes. Actual Seatbelt/bwrap execution, TCP denial, cancellation behavior and native startup/session identity still need executable verification by the authorized train. This review did not run them.

VM/cloud-environment/Windows composable capability transport remains unsupported (`guidance-shell.ts:36`–`:37`, `:93`–`:94`). Context compact/clear remains unsupported without a provider-safe codec (`:96`–`:99`). Changing an already-started profile still requires a new session. These are explicit limitations, not full Freehand parity. Runtime bridge/contract notes still contain pre-correction sandbox-placement/deferral descriptions; the current coordinator delta describes the later implementation.

DONE — targeted independent source review complete; two actionable findings above.
