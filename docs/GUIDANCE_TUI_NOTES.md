# Ink Guidance execution — dag_835813 / n_9933

Implementation written; runtime verification NOT RUN. The sentinel closes this coding lane, not a tested or shipped result. No builds, tests, typechecks, dev servers, commits, pushes or model calls ran.

## Surface Matrix

| Surface | Actual lane status |
| --- | --- |
| Desktop | Outside Ink ownership; unchanged |
| Web + phone | Outside Ink ownership; unchanged |
| PWA | Outside Ink ownership; unchanged |
| iOS | Existing changes preserved |
| Android | Existing changes preserved |
| Gizzi interactive Ink | Implementation written; executable verification unrun |
| Backend / other CLI | Copied native modules read as inputs; no edits |
| Docs | These notes and sentinel written |
| Cloud console / sites | Unchanged |

## Actual requests and tools

`query.ts` pins Guidance before main REPL/SDK execution. Full keeps existing prompt/tools/compaction/continuation behavior. Auto resolves Full: Ink supplies no exact task/environment evaluation identity and does not guess one from a model name. The native Mode, State and transition helpers are reused, without calling native session APIs with Ink UUIDs.

Lean sends a short runtime prompt, explicit custom/append prompts, workspace instructions, user context and system context. Total tokens depend on real instructions; no fixed prompt-size claim. The actual request exposes only wrapped Bash. Refresh preserves that tool exposure. Anthropic requests disable advisor/extra-tool schemas and tool-search additions. Local-provider requests render the scoped Bash prompt instead of serializing a description function.

Effective Lean bypasses the optional alternate REPL harness and enters the canonical query loop. Full retains that harness loop, with its own Guidance turn lease and started-history pin. External CLI/fabric models follow their actual provider path and report unsupported.

Lean disables automatic snip, microcompact, autocompact, reactive compact, Sleep reminders, memory prefetch, tool/task summary calls and token-budget continuation nudges. Stop hooks and authorization remain. Lean refuses model fallback instead of stripping model-bound thinking. At context limits it surfaces recovery; no hidden transcript rewrite. The frontend's compact/clear operations report unsupported and direct the user to existing /compact or /clear.

## Persistence and transitions

`utils/guidanceClient.ts` stores `<canonical transcript>.guidance.json`, binding both transcript path and Ink identity. Resolution follows getTranscriptPath, including cross-project resume. Existing proper-lockfile guards updates, writes use atomic replacement and 0600 permissions, and malformed/mismatched records fail closed. Missing legacy records inspect assistant/compact history conservatively. A separate heartbeat-backed turn lease prevents simultaneous execution across processes.

Changes during execution remain pending/wait. A different profile after execution requires a new session; the existing effective profile continues. `/clear` captures the requested choice, refuses active execution, and initializes the regenerated conversation before SessionStart hooks. The canonical bot-chat clear guard remains in place and reroutes to /compact.

`/branch` copies the executed profile, desired/pending selection and compatible Lean protocol marker using explicit source/target transcript paths. The existing processResumedConversation utility has the equivalent hook when supplied its source transcript path. Ordinary resume reads the target registry. No UUID-to-native-session alias is created.

Launcher compatibility: app accepts optional `options.guidance` and `options.args.guidance`; thread forwards full|lean|auto. The choice is consumed against the actual target transcript, respecting retained-history restrictions. `configureGuidanceClient(url, fetcher)` remains an intentional compatibility export: HTTP configuration does not own Ink execution state. `sessionGuidance` controls only the current Ink identity. External history requires /clear before returning to native execution; merely selecting a mode never makes it active.

## Meter, bounds and capabilities

Append-only meta messages expose iteration, elapsed time, context estimate/source, input/cache-read/cache-write/output usage. Usage is collected after streaming mutates response records and deduplicated by provider response ID. Cost and child usage are explicitly unknown. Final system diagnostics expose the meter; system Guidance events also reach headless consumers of this loop.

Lean has a ten-minute cancellation deadline and at most forty tool-loop iterations, or the caller's smaller maxTurns. Shell timeout is clamped to 120 seconds and remaining turn time. Lean Bash disables timeout, assistant-mode, explicit and Ctrl+B backgrounding. Execution still uses existing cooperative cancellation: this is not a guarantee against an arbitrary shell program deliberately detaching its own processes or an uncooperative vendor tool.

`gizzi-cap` is now a real executable in a private command-scoped directory, backed by a Unix HTTP socket in `query/guidanceTransport.ts`. It accepts a JSON argument or stdin, so the **existing governed Bash process** can use discovery/schema/invoke in scripts, pipelines, loops and parallel shell jobs. For example, `gizzi-cap '{"op":"list"}' | jq .` and `printf '%s' '{"op":"schema","name":"NAME"}' | gizzi-cap`. The standalone virtual command interceptor has been removed.

Transport design was inspected in runtime/session/guidance-shell.ts as input only. Ink uses no native dispatcher, Session identity or native registration. Each Bash call creates a fresh directory (0700), frontend (0700), socket (0600) and bearer nonce. Only the socket/nonce/bin environment is added to this spawned shell; provider keys are never injected. PATH is prefixed after snapshot/login environment setup as well as at spawn. No global process environment or sandbox policy is changed. Curl disables user curlrc and proxy routing; it talks only over the Unix socket. The frontend requires system curl; no package was installed.

The broker accepts only bounded authenticated POST /cap requests (1 MiB body, 128 requests per Bash call). It serializes calls, including parallel pipeline clients, without allowing an aborted waiter to overtake an active dispatch. List/search/schema work with zero, one or many capabilities. Invoke composes up to sixteen children per request. Catalog and Code Mode labels come from the live Ink tool pool.

Each child uses canonical runTools. Existing hard bans, hooks, approval, connector/sandbox handling and result processing remain. A guarded Tool.call rechecks the command/invocation lifetime, deadline and live catalog immediately before side effects. Approval waits race both command and invocation abort. Command timeout, shell return/throw, explicit disposal, parent cancellation and disconnected IPC clients propagate to child contexts; late approval cannot start a side effect. Hook stop aborts the shell command. Child receipts contain only canonical processed tool_result blocks, with generic failure responses; raw toolUseResult, structuredContent, display metadata and host exceptions are not serialized over IPC or forwarded in progress payloads. Prior receipts survive partial-batch errors. Context modifiers retain shell-only exposure.

Disposal revokes the nonce, aborts children/waiters, closes connections/server and removes the command directory. This is command-owned, not turn-owned: a spawned background copy cannot keep an endpoint after its Bash tool returns. Cooperative cancellation limits still apply to effects already dispatched by a non-cooperative tool; failures explicitly allow effect-unknown status.

**Placement limitation:** Windows, remote mode, VM flags/configuration and a shell-prefix wrapper are rejected before any local shell/transport is started. Sandboxed IPC is also explicitly unsupported by the current Ink adapter. Evidence: utils/sandbox/sandbox-adapter.ts wrapWithSandbox ignores customConfig; its macOS builder returns the command unchanged, and its socket setting is a broad boolean. This lane does not claim exact socket isolation exists there. Both the Lean wrapper and Shell.exec refuse IPC with shouldUseSandbox enabled; no allowAllUnixSockets, whole-temp-directory grant, network widening, sandbox disabling or local fallback is introduced. Local Bash already authorized to run without that sandbox can use IPC. A sandboxed placement requires an actual enforcing adapter with a per-command exact socket grant before support can be enabled safely.

The registry marks new Lean conversations with `leanProtocol: command-ipc-v1`. Retained conversations created with the previous virtual tool prefix report pending/tool_prefix_changed/new_session and refuse another request until /clear. The code never silently replaces that old provider tool prefix with the IPC description.

Ink's Code Mode bridge retains the prior cancellation-aware approval and canonical processToolResultBlock correction. No native source was edited.

## Evidence and exact unrun checks

Performed source inspection, caller searches and `git diff --check -- cmd/gizzi-code/src/cli/ui/ink-app` (exit 0). No compiler, test runner, linter, live model, dialog or replay ran. Runtime correctness is unverified.

Coordinator/train acceptance checks, all UNRUN:

1. Launch full/lean/auto through both thread args and the non-Ink launch prop. Capture Anthropic and local-provider requests: Lean has exactly Bash, its capability description, and no advisor/tool-search additions; Full/Auto preserve Full behavior.
2. Repeat with the alternate harness enabled. Lean enters query.ts; Full retains the alternate loop and marks history started even without tool use.
3. Change Full→Lean, Lean→Full and Lean→Auto during and after a tool. Verify busy/wait, then pending/new_session, then the actual first request after /clear. Canonical bot clear must stay guarded.
4. Resume Lean in the same and another project directory; branch and resume a Lean conversation. Check registry binding, compatible tool prefix and signed blocks. Exercise the startup fork utility with a source transcript path. The app launcher's pre-existing limited --continue/--fork handling was not replaced with a new resume implementation here.
5. Two processes on one transcript: concurrent turn fails the lease; status/selection observes busy; crash/exit does not leave permanent busy state. Corrupt/mismatched registry fails closed. No native session is patched.
6. Discover/schema/invoke zero, one and many MCP tools plus built-ins/skills. Test denied/disconnected/revoked tools, modified hook input/output, invalid scope/JSON and partial errors. Prior receipts survive; post hooks run; stop attachments prevent continuation.
7. Use discovery/schema/invoke from an executable script, JSON stdin, a jq pipeline and parallel clients. Test more than one invocation in the same governed Bash call. Confirm PATH survives shell snapshots and login initialization. No external daemon or virtual-command interception should be involved.
8. Save an IPC nonce/path in a shell script, finish the Bash tool, then attempt reuse: the old endpoint must be gone. Dispose/timeout while a child approval is open, then approve late: no side effect. Disconnect a waiting client and verify later clients cannot overtake the active child.
9. Reject Windows, remote/VM/prefix wrappers and sandboxed IPC before starting host execution; confirm no sandbox/network/socket setting changes. Capture HTTP responses and progress payloads to verify absence of raw structuredContent, toolUseResult, display metadata and host exceptions.
10. Resume a previous virtual-prefix Lean record; require pending/tool_prefix_changed and /clear before the next request. New command-ipc-v1 records should resume normally.
11. Cancel before/during/after permission approval and during execution, including through mcp_script. Late approval must never dispatch. A PostToolUse rewrite must not be bypassed by structuredContent. Check pending-dialog cleanup.
12. Exceed shell timeout and turn limit; confirm no automatic background escape. Abort/return/throw the generator; verify lease/timer/listener release. Context-limit recovery must preserve signed history.
13. Meter split streaming responses, caches and local responses. Count usage once; label context estimates and unknown cost/children. Verify headless diagnostics match actual execution.
14. Run an external CLI/fabric brain, then select native on its retained history. Require an explicit clear; never claim active Lean for a vendor-owned loop.

Only the Ink subtree, these notes and the sentinel were written by this lane. Existing mobile edits, Factory AGENTS changes and runtime/session input modules were preserved.
