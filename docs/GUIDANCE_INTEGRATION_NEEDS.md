> Superseded for interactive Ink: use GUIDANCE_TUI_NOTES.md and its transport follow-up. Integration native-session adapter was excluded from consolidation.

# Guidance integration handoff — dag_835813 / n_9933

Runtime snapshots and Sandbox.wrap/Bash/guidance-shell are runtime/parent owned and unchanged by this lane. Local macOS/Linux IPC placement is implemented by parent; executable verification is pending. VM/cloud-environment/Windows transport and provider-safe compact/clear remain unsupported.

## Native TUI bridge implemented

The pre-existing Ink query loop has UUID identities and independent provider/tool execution. This lane now uses the existing remote-execution seam for explicit `--guidance` and canonical `ses_*` resumes. The TUI creates/reads the session through the worker, confirms active state before the first task, and sends turns to native SessionPrompt's HTTP route. It never assembles a parallel Lean prompt or executor. Polling reads native transcript, permissions and questions. Approval answers and cancellation use native routes. `/guidance` uses the same worker route. Unsupported local slash commands are visibly refused; they cannot compact or rewrite a native conversation. A fresh Ink invocation without Guidance retains its existing behavior.

No further runtime dispatcher helper is requested. Native client bridge executable checks, permission/question UI and cancellation verification are still pending with the train. Unknown/unrenderable questions abort visibly instead of fabricating an answer.

## Ownership boundaries

Authenticated agent-sessions and start-anywhere creation register the native id from the actual response under the authenticated user. Managed public worker creation/recreation registers native ids using the owner loaded from the authenticated durable beta session. Existing unmapped direct native sessions remain 404 through the public gateway: no claim-by-id route was added. Native CLI/TUI worker sessions continue using the native transport itself. Parent should verify pre-existing ownership migration policy if older native sessions must become publicly addressable.
