# Coordinator review
- iOS GuidanceStore.initialize must require status active, requested==mode and no pending before allowing first prompt. Current check status != unsupported accepts pending/new_session_required.
- Pending nextAction new_session needs a real Create new session with requested Guidance action in BOTH clients, not only text advising user to find New elsewhere. Preserve current history; use existing new-session flow, never delete/reset current session.
- Default Full startup must remain compatible with older runtimes. Do not issue required Guidance GET/PATCH for implicit Full on an old runtime and block existing chat. Only explicit selection requires server confirmation.
- Decode version ==1 and nonnegative revision strictly. Honor actual computer runtime identity and auth.
- No runtime schemas/AGENTS edits beyond task. Keep both native client implementations; note unrun checks.
