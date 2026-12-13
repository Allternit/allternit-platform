# Final independent current-source review — dag_835813 / n_9933

Read `docs/GUIDANCE_REVIEW_RESOLUTION.md` and re-reviewed CURRENT source, including the command lifetime controller, bounded raw shortcut, explicit output/media projection, wrapped canonical dispatch, permission waits, and current-result media forwarding. Source review only; no executable proof. No product edits, builds, tests, typechecks, servers, commits or pushes.

## Remaining actionable finding

### P1 — Expired command can still authorize a not-yet-performed native write

Locations:

- `cmd/gizzi-code/src/runtime/session/guidance-shell.ts:42`–`:53`: raw shortcut races the request against an abort, but the request continues if its permission wait ignores that signal.
- `cmd/gizzi-code/src/runtime/session/guidance-shell.ts:93`: transport disposal aborts the child signal; this does not reject its outstanding canonical permission wait.
- `cmd/gizzi-code/src/runtime/session/prompt.ts:1917`–`:1927`: reconstructed child `ctx.ask` directly awaits `PermissionNext.ask` without checking/racing the child abort signal or checking it after approval.
- `cmd/gizzi-code/src/runtime/tools/guard/permission/next.ts:380`–`:403`: the permission promise remains in pending state until a reply; command lifetime abort is not an input to this wait.
- `cmd/gizzi-code/src/runtime/tools/builtins/write.ts:35`–`:45`: after permission resolves, the native write runs without an intervening abort check.

Concrete trigger: in Lean, invoke the authorized native `write` capability through the raw shortcut with a short Bash timeout, targeting a writable file whose `edit` permission asks the user. Leave that approval unanswered until the command times out, then approve it while the session/instance remains alive. The timeout has already returned an error and aborted the child signal, but the outstanding permission promise resolves and execution reaches `Filesystem.write`. The transport path has the same issue if its shell exits/times out while the approval is pending. The bridge's abort check at `guidance-shell.ts:145` happens only after `entry.call` completes, after the write. An `effect_unknown` receipt does not prevent this deferred side effect.

This is a preventable post-expiry authorization path, distinct from an external service already performing a dispatched side effect and ignoring cancellation. The current raw-shortcut fixture uses a fake entry that explicitly listens for abort; it does not exercise the real permission/native-write path.

Required correction: make the child permission boundary cancellation-aware, reject expired calls before requesting permission and after an awaited approval, and ensure an abandoned wait cannot later resume tool execution. Re-check cancellation after other asynchronous pre-dispatch gates as appropriate. Add an unrun regression through the actual canonical native permission/write path; no product changes were made by this reviewer.

## Resolved findings and media review

The previous host-only MCP metadata disclosure is addressed in the inspected source: `guidance-shell.ts:160`–`:164` serializes only canonical output and validated attachment fields, excluding wrapped metadata, raw MCP content and MCP App `_meta`. I found no remaining route to the original host metadata through that projection.

The prior missing command-owned abort signal is addressed structurally: transport children use the composite signal at `:68`, disposal aborts it at `:93`, and the raw shortcut supplies a deadline/race at `:42`–`:53`. The remaining permission-boundary issue above prevents declaring the lifetime finding fully closed.

Media forwarding is scoped to the current outer Bash call: `guidance-shell.ts:149`–`:157` records media under its call ID; `:32`–`:37` drains that ID once; `bash.ts:266` and `:556` attach it to the current result. `prompt.ts` assigns canonical part/session/message identities when the outer wrapped tool returns. No mutation of an earlier provider turn or cross-call media forwarding was identified. This is a source-review conclusion, not a runtime verification.

## Verification limits and unsupported requirements

No additional concrete issue was established in this targeted fix review. Absence of further source findings is not proof of absence of exploit paths. Real Seatbelt/bwrap placement and TCP denial, canonical approval cancellation, attachment rendering, and native Swift/Kotlin startup/compilation remain unverified here. VM/cloud-environment/Windows composable broker placement and provider-safe context compact/clear remain explicitly unsupported. No full Freehand parity claim is supported.

DONE — final targeted read-only review complete; one remaining P1 above.
