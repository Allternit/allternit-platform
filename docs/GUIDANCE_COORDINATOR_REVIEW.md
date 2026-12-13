# Integration source review before completion

- `run --guidance lean` on resumed Full can receive pending/new_session. Do not proceed to run the user's paid task under Full after explicit initial selection fails. Print actual state and exit nonzero on pending/unsupported. Same rule for runOnRuntime after PATCH and any Factory launch path.
- Every session start path with explicit selection must confirm server active/no pending before first prompt. Omitted flags preserve durable selection. No duplicate PATCH side effects on already selected newly-created sessions are necessary.
- Native SDK sourceRef harness gizzi-cli is native; parent fixed sourceRef whitelist in guidance.ts. Do not classify our own CLI as external. Current runtime snapshots may lag this internal fix; public shape unchanged.
- Parent has added local command-scoped sandbox IPC placement and search operation on capability broker. Local macOS/Linux bridge is implemented but unrun; VM/cloud-environment/Windows/context compact/clear remain unsupported.
- `/v1/session/:id/guidance` ownership checks must cover all sessions created through session-start and agent-sessions, preserving owner relay. No authenticated claim-by-id route without authoritative owner evidence. Do not widen to arbitrary passed-in session IDs just to fix a 404.
- CLI startup of TUI --guidance must actually select the initial native session. Flags passed to unrelated Factory harness executables must never be forwarded blindly; report external unsupported.
- Train test commands must name real files. SDK/generated types: update closed callsites/constructors; Rust struct fields require every initializer updated.
