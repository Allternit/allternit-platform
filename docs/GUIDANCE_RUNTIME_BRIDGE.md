# Guidance scoped bridge — integration contract

Owner split: this runtime lane owns the wrapped dispatch catalog, state, and command-scoped transport in `guidance-shell.ts`. The integration lane owns proving and adapting frontend/transport placement through each existing sandbox/VM environment. No new MCP client or provider credential path is needed or permitted.

## Implemented local transport

`GuidanceShell.register(sessionID, entries, remote)` is called after registry, connector, mobile composer, bot, session rules, agent/model-facing disabled tools, and deferred-family filtering. Entries include authorized native tools (skills, memory, files, computer tools when offered) and MCP tools. Bash, invalid, and recursive mcp_script are excluded. Deferred tools become available on a later step after normal tool search. Zero, one, and many entries use the same interface.

`GuidanceShell.transport(ctx)` binds a private Unix socket for one foreground Bash call. A private temp directory contains the socket and an executable `guidance` shell frontend. Mode 0700 directory/0600 socket; random per-command Bearer token. Environment: `ALLTERNIT_GUIDANCE_SOCKET`, `ALLTERNIT_GUIDANCE_TOKEN`, `ALLTERNIT_GUIDANCE_BIN`, and PATH prepends that bin directory. These contain no provider or host account credentials. The token is never in model tool descriptions. Existing child-env secret redaction handles it. The internal per-step token stays in Tool.Context and cannot be supplied in JSON.

Requests: POST `/guidance`, Authorization Bearer scoped token, JSON max 1 MiB. Operations:

- `{ "op": "list" }` → `[{ "name", "description"? }]`.
- `{ "op": "schema", "name": "tool_name" }` → `{name,inputSchema,outputSchema?}`.
- `{ "op": "invoke", "name": "tool_name", "args": {} }` → wrapped, redacted/truncated tool result.
- `{ "op": "context", "action": "status" }` → current Guidance state.
- Context `compact`/`clear` → explicit unsupported `provider_safe_context_codec_required`, nextAction new_session.

Use `guidance '{"op":"list"}' | jq ...`; JSON on stdin also works. Generated Python/JS scripts can execute the frontend or use HTTP over the named Unix socket. Frontend needs sh and curl with Unix-socket support. Compatibility shortcut `guidance {raw JSON}` remains inside BashTool; that shortcut alone is not composable access.

The server binds session, agent, message, approval context and abort signal from the Bash invocation, ignoring any supplied identity (strict request schema rejects extra fields). Each invoke gets its own child call ID. Calls reuse the same wrapped native/MCP execute used by the model and Code Mode, including validation, account hard bans, connector-off gates, permissions, confirmation, dedupe policy, hooks and canonical output formatting. Trace kind guidance.capability records child ID/name/outcome, without arguments or secrets. Every request checks the live scope; expiry or cancellation rejects further dispatch. Abort closes connections; normal completion closes the listener and removes temp files. Background Lean commands are refused because they cannot outlive the bounded scope.

## Placement integration still required

This lane does not weaken sandbox policy. VM, cloud-environment and Windows transport placement is unsupported; ordinary canonical Bash still uses its established environment. Never expose a host socket to a guest by falling back to unsandboxed local execution. Lean also refuses the existing VM-failure local fallback.

Default macOS Seatbelt blocks outbound Unix-socket connections when network is off. Linux strict mode masks /tmp; ordinary bwrap only binds selected paths. The integration worker must provide a narrowly scoped IPC allowance/mount using the existing sandbox contract, preserving network policy and arbitrary filesystem restrictions. Until that is proven, the bridge must report `capability_frontend_sandbox_placement_unsupported`. Do not disable sandbox or open network to make this work. This is a concrete remaining integration dependency, not full Freehand parity.

Unrun acceptance: run actual generated sh/Python/JS invocation under each supported sandbox; pipe list/schema/invoke results; deny a child approval; revoke a blocked tool/connector; cancel an in-flight child; prove cleanup; confirm another session/token receives 403; verify no provider secrets in child env/model output. Existing server authority and output redaction remain canonical.
