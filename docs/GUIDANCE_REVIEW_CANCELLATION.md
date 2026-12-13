# Canonical cancellation re-review — dag_835813 / n_9933

Result: the remaining P1 from GUIDANCE_REVIEW_FINAL.md is addressed in CURRENT source. No additional actionable issue found in this targeted cancellation review. This is a source-review conclusion, not executable proof or a guarantee against all exploit paths.

## Evidence

- `cmd/gizzi-code/src/runtime/session/guidance-shell.ts:42`–`:53` supplies the raw shortcut's command/deadline signal; `:68` and `:90`–`:97` supply and abort the transport lifetime signal. `cmd/gizzi-code/src/runtime/tools/builtins/mcp-script.ts:82`–`:85` preserves that signal in wrapped child call options.
- `cmd/gizzi-code/src/runtime/session/prompt.ts:1917`–`:1934` checks the reconstructed child signal before permission work, passes it to PermissionNext.ask, and checks again after approval. The current session permission rules are reloaded before asking.
- `cmd/gizzi-code/src/runtime/tools/guard/permission/next.ts:281` accepts the optional signal without putting it into the public request payload (`:290`). Checks at `:291`, `:295`, `:381` and `:424` reject aborted work at entry and after asynchronous gate preparation.
- `next.ts:392`–`:420` removes the pending request on abort, publishes its rejected reply, rejects the waiting tool promise, removes the abort listener on settlement, and records denial with source `command_cancelled`. The immediate aborted check after listener installation covers cancellation around registration. `:408` also rejects an approval resolution if the signal has already aborted.
- `next.ts:684`–`:687` returns without action for a late reply whose pending request was removed. It therefore cannot resume the expired write or create an always/task grant from that removed request.
- `cmd/gizzi-code/src/runtime/tools/builtins/tool.ts:105` checks cancellation immediately before entering native execution, covering expiry during preceding asynchronous dispatcher hooks. For the reported native write path, a cancelled permission wait now rejects before `cmd/gizzi-code/src/runtime/tools/builtins/write.ts:45`; it cannot resume the write after a late approval.

## Regression and limits

Read, but did not run, `cmd/gizzi-code/test/session/guidance-shell.test.ts:35`–`:59`. It initializes the actual WriteTool, waits for the actual PermissionNext request, aborts its signal, expects rejection, sends a late approval, and checks that the file does not exist. This directly covers the previously missing native permission boundary. It supplies the signal explicitly; it does not execute the complete Bash transport/prompt reconstruction path. That wiring was inspected separately above.

No builds, tests, typechecks, servers, product edits, commits or pushes were performed. Only this review and its DONE sentinel were written. Live command timeout/disposal integration, native platform compilation, and actual OS sandbox behavior remain unverified here. Cancellation cannot undo an external effect already dispatched to an implementation that ignores cancellation; existing effect-unknown reporting remains the appropriate limitation. This does not reopen the distinct, now-fixed late-approval path.

DONE — targeted canonical cancellation source re-review complete; previous remaining P1 closed in source.
