# Guidance runtime contract ready — dag_835813 / n_9933

Actual implementation: `src/runtime/session/guidance.ts` exports `Guidance.Mode`, `State` (GuidanceStateV1), `Patch`, `get(sessionID)`, `patch(sessionID, {mode, expectedRevision?})`, `begin`, `reportExternal`, `initialize`, `fork`, `remove`. Paths are relative to cmd/gizzi-code.

Native routes implemented: GET/PATCH `/session/:sessionID/guidance`. Existing session lookup supplies 404; validator supplies 400; stale revision returns 409 `{error:"guidance_revision_conflict",state}`. Success returns validated GuidanceStateV1 directly. New session `guidance` is an optional mode string. Prompt selection wiring and native execution work continue now.

State: `{version:1,requested,effective,status,revision,reason,context,pending?,nextAction?,actualHarness?}`. nextAction is `wait|new_session|native_session`. Full is default; Auto conservatively resolves Full, `no_evaluation_evidence`. No model-name heuristic. Storage uses `session_guidance/<sessionID>.json` through existing Storage locks. Fork inherits executed profile and requested choice with retained context; removal deletes the record. No SQL migration.

No proven live provider-prefix transition codec exists here. Once execution starts, a different profile remains pending `new_session_required`; existing thinking/history is untouched. Busy changes say `turn_in_progress`, then resolve at the next read/turn boundary. External harnesses return unsupported. Clients must show actual returned state and reason, including pending and unsupported. The optional Session.Info field is not needed: use the dedicated endpoint. CLI lane may import these exports directly in Instance context.

This is an integration handoff, not completion or executable verification. No builds or tests run.

## Final contract additions

Composable bridge and remaining placement work are specified in `GUIDANCE_RUNTIME_BRIDGE.md`. Catalog now includes authorized native and MCP tools after all existing exposure/permission filters. Default sandbox placement remains explicitly unsupported until integration proves a narrow IPC allowance. The in-process raw-JSON shortcut is compatibility only.

Auto configuration: `guidance.autoEvidence` entries `{version:1,id,providerID,modelID,task,environment,profile:"lean"}`. Exact matches only; task comes from prompt metadata.guidanceTask (default unspecified); environment is the actual session environment ID or local. Empty/missing evidence keeps Full. Evaluation ID is an optional state diagnostic. Auto Lean is rechecked at actual LLM dispatch, including fallback routes; missing authorization blocks with pending auto_evidence_context_changed/new_session. No paid evaluations run.
