# Native Guidance implementation — dag_835813 / n_9933

Source implementation complete; executable verification is unrun. No claim of a shipped or built app.
Read against ADAPTIVE_GUIDANCE_MAP.md, GUIDANCE_CONTRACT_READY.md, and GUIDANCE_COORDINATOR_REVIEW.md.

## Surface Matrix

| Surface | Lane status |
| --- | --- |
| iOS | BUILD: native source implemented in this worktree; unbuilt |
| Android | BUILD: native source implemented in this worktree; unbuilt |
| Desktop | BUILD: coordinator-owned lane, unchanged here |
| ai.allternit.com web + phone | BUILD: coordinator-owned lane, unchanged here |
| m.allternit.com PWA | BUILD: coordinator-owned lane, unchanged here |
| Gizzi CLI/TUI and displaying integrations | BUILD: coordinator-owned lane, unchanged here |
| Backend/API/SDK/Factory | BUILD: consumes frozen contract; unchanged here |
| Docs | BUILD: native user/developer handoff here; shared docs coordinator-owned |
| Cloud console/public websites | N/A for this native lane; applicability remains as recorded in MAP |

## User behavior

- Guidance has Full, Lean, and Auto. Permissions remain a separate control.
- Open Guidance immediately above the existing chat or Code composer. Existing sessions show server requested/effective/status/pending/reason/context, plus optional nextAction/actualHarness.
- Select initial Guidance before a first prompt from the same sheet or the Code launch screen.
- A fresh install uses implicit Full. That path does not require Guidance GET/PATCH to send a prompt. The mounted status control may still report an older runtime as unavailable.
- An explicit Full/Lean/Auto choice persists as a draft for new sessions. Explicit startup must receive V1 state with matching requested mode, active status, and no pending selection before the first prompt. Failure restores the normal draft/error flow without sending the prompt. Existing sessions use server persistence.
- “Use runtime default (Full)” clears the explicit draft preference, including on older runtimes. Auto is never inferred from the model name.
- Pending changes expose “New session with [mode] Guidance.” This invokes the existing fresh-session flow, carries the requested mode and computer/folder, and leaves the old server conversation and pending state untouched. The normal first Send creates the new session and confirms Guidance before its prompt. It does not copy/rewrite history, delete/archive the old session, or automatically resend a prompt. The action is disabled while streaming/creating.
- A failed startup that returned pending state keeps the returned state visible so the new-session action is usable.
- External terminal sessions display unsupported with the actual bound runtime; their prompt/session-start behavior stays external. There is no local assertion that their harness changed.

## iOS implementation

### Actual mounts

- `Features/Chat/Views/ChatView.swift`: GuidanceControl above both normal and Code/terminal-look composers in ChatContentView.chatSessionLayout. BoundTerminalThread's alternate layout also mounts it.
- `Features/Code/CodeModeView.swift`: GuidanceInitialPicker directly above the launch composer. The existing sessionChanged callback handles a fresh-thread transition from the Guidance action; no new rail tab.
- `Core/API/GuidanceClient.swift`: shared SwiftUI menu/Form sheet, native fonts/colors, accessible button labels, busy indicator, error and Refresh / Retry, strict V1 model, request target and observable store.
- `ios/project.yml` already includes Core and Features recursively. No generated Xcode project or dependency change is needed for the new source file.

### Routing and startup

- `Core/API/AgentChatClient.swift`: guidanceTarget uses the chat's resolved/pinned base, authenticated APIClient and existing RuntimeRaw/APIClient.send relay transport. A StartBinding uses its runtimeId, native sessionId and folder. Otherwise the selected computer's agent-session record supplies metadata.directory and metadata.gizziSessionId, or its canonical native record ID. Wrapper UI IDs are not sent to the native endpoint when a binding exists.
- Requests address `/v1/session/{encoded-native-id}/guidance?directory={encoded-directory}`. PATCH sends mode and expectedRevision; server response is decoded directly.
- `Features/Chat/ViewModels/ChatViewModel.swift`: normal create and picked-computer native create both gate their first stream on explicit initialization. Picked native startup already omitted the prompt; it now persists binding metadata and confirms Guidance before streaming. Failed binding writes are retried before a prompt, and the created native ID stays attached for retry.
- New-session actions carry relay folder/computer and existing bound permission choice. Direct computer actions retain the base and directory, including through Code's fresh-view recreation, and use the existing create API with x-gizzi-directory.

## Android implementation

### Actual mounts

- `feature/chat/.../ChatScreen.kt`: GuidanceControl immediately above the composer slot. The Code thread uses this same screen through ChatPage.
- `feature/shell/.../ChatPage.kt`: the alternate bound external terminal view also mounts GuidanceControl.
- `feature/code/.../CodeHome.kt`: GuidanceInitialPicker on the existing launch screen, before New session.
- `feature/chat/.../Guidance.kt`: shared Compose control and AlertDialog, native theme colors/type sizes, accessible labels, progress/error/retry and pending-session action, state validation, runtime target resolution and serialized store.

### Routing and startup

- Uses authenticated `ChatBackend.runtimeJson` on the selected or bound runtimeId. Resolves the selected computer's agent-session record and directory; binding.sessionId takes precedence over wrapper IDs. Calls the same `/v1/session/{native-id}/guidance` with encoded directory query.
- `feature/chat/.../ChatBackend.kt` loads the persisted initial draft at backend construction, before any programmatic first send.
- `feature/chat/.../ChatViewModel.kt`: initial choice is confirmed before normal AgentChatRequest streaming and before BoundEngine.send.
- Native session-start now always omits its prompt. The first text and files are sent through the existing remote-control path only after explicit Guidance is active. External terminal startup keeps its prompt. The native binding remains available after Guidance failure so Retry uses the same session.
- New-session action carries PendingStart computer/folder and bound permission mode. Existing session-start APIs and all callers remain compatible; removed the now-unused private hasFiles argument and updated its caller. No generated API changes or dependencies.

## State, failures and concurrency

- Exact version 1; required fields have no fallback defaults. Unknown modes/status/context/effective profiles, missing/invalid fields, and negative revisions become unavailable errors. Optional diagnostics can grow.
- PATCH uses expectedRevision. HTTP 409 asks for refresh/retry; it never blindly overwrites. HTTP 404/older endpoints, transport, authorization and malformed response errors stay visible.
- GET/PATCH never optimistically replace server state. Lower revisions cannot overwrite a newer loaded state. Pending state and retained/external context remain explicit.
- Store generation guards reject late results after session changes. Android uses a coroutine Mutex and cancellable runtimeJson. iOS serializes store requests with main-actor busy ownership and cancellable transport/tasks. Polling is view-scoped at three seconds; changing/disappearing sessions cancels it. Mutation cancellation does not assert server rollback; Refresh reads actual state.
- Startup and mounted polling/patches share the store gate; session changes reset it. Permission routes, grants and tool authorization are not changed.

## Source review and unrun train checks

Performed only source/caller review and `git diff --check` (clean). Confirmed the iOS recursive source inclusion and shared Code/chat mounts by reading their call sites. No compiler/runtime/simulator evidence exists.

Coordinator/train must verify on both native platforms:

1. Fresh implicit Full sends against an older runtime while Guidance shows unavailable.
2. Explicit Full/Lean/Auto uses the correct computer, native session ID and directory, and is active with no pending before the first model request (with/without files).
3. Startup 404/409/network/invalid V1 preserves draft and sends no prompt; Retry does not create a second native session after a Guidance failure.
4. Busy mode changes render pending/reason/context, and the new-session button opens a fresh native session on the same computer/folder without modifying old history.
5. Rapid switches, cancellation, concurrent device edits and decreasing revisions cannot overwrite another session's state.
6. Bound vendor terminals and runtime-reported external sessions display unsupported without claiming success or changing permissions.
7. VoiceOver/TalkBack, small screens, large text, chat/Code header transitions and both alternate terminal mounts.
8. iOS project generation/compile and Android Compose compile; normal native regression suites and runtime integration checks in the authorized train.

No builds (including simulator), tests, typechecks, installs, servers, paid evaluations, commits, pushes, merges or deployments were run. Existing dirty AGENTS.md and coordinator documents were left untouched.

## DAG / completion

`gizzi workspace node claim dag_835813/n_9933 --ci` returned `node not found` in this worktree's Factory context. No DAG node was closed or replaced. This handoff retains the exact assigned identifiers; the coordinator must reconcile Factory ownership/status. `GUIDANCE_MOBILE_DONE.sentinel` means both native source implementations and these notes are present, not that executable checks passed.
