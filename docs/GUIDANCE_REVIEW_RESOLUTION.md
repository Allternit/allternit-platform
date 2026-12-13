# Independent review resolutions

P1 command lifetime: command transport now passes a composite per-command AbortSignal, aborts it on disposal/normal completion/timeout and records effect_unknown if dispatch may have begun. The exact-command compatibility shortcut now also has a bounded abort/race and receives the actual Bash timeout. No new request can survive an expired token. Host effects that ignore cancellation remain unknown and are never retried automatically.

P1 host-only metadata: bridge serialization is now an explicit allowlist of canonical already-truncated output and schema-validated media. It never serializes wrapped metadata, MCP App result._meta, raw content or unrelated result fields. Authorized media is also attached to the current outer Bash tool result, not an earlier provider turn. Regression tests exercise both private widget metadata exclusion and image forwarding.

New train fixtures (not run): the actual default sandbox invokes the private Unix frontend while TCP loopback remains denied; raw shortcut times out and aborts its child; bridge response excludes host metadata and drains media exactly once. Existing zero/one/many tools, wrong token/revocation, context-unsupported and deadline fixtures remain.

Local Unix placement is implemented but unverified on actual Seatbelt/bwrap. Arbitrary context compact/clear, VM/cloud-environment/Windows broker placement remain unsupported. No builds/tests/typechecks or paid evals were run.

Canonical approval cancellation: PermissionNext.ask now accepts a private signal, removes and rejects abandoned approvals, and ignores late replies. Prompt dispatch checks cancellation before and after approval; canonical tool entry checks before execution. The actual WriteTool late-approval regression is authored, unrun. Independent source re-review in GUIDANCE_REVIEW_CANCELLATION.md closes the remaining P1.

Coordinator follow-up: ToolDispatcher now also checks cancellation before gates and immediately after asynchronous pre-dispatch hooks, covering wrapped MCP and remote-host calls as well as native Tool.define. This narrow post-review addition has source inspection only; train must exercise cancellation during a delayed hook.

The same final dispatcher boundary reloads account blocked-tool state after pre-dispatch hooks, so a revocation during a wait is checked before the effect. This also checks hook-rewritten arguments against account blocks.
