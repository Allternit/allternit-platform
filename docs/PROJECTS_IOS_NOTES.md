# Projects iOS source handoff

Date: 2026-12-08. Assigned source lane: dag_631506 / n_291 / wih_5273.
Root owns all DAG/WIH bookkeeping; this lane did not claim, query, close or replace a node.

Source handed off immediately at Eoj’s stop request. Acceptance is incomplete. **Unbuilt, untypechecked, untested, uncommitted and not live.** The sentinel records this restricted source handoff, not release acceptance, a working connection or full redesign completion.

## Surface Matrix

| Surface | Actual status in this lane |
| --- | --- |
| iOS | Handoff incomplete for acceptance; current source preserved, regressions unrun, no runtime verification. |
| Desktop, ai web/phone, m PWA, Android, Gizzi, backend | Other lanes; not edited or verified here. |
| Docs | This iOS handoff and sentinel only; root owns shared docs/maps. |
| platform.allternit.com | N/A for this native lane. |

## Boundaries and preserved work

Worked in the provided checkout without switching branches, creating/removing worktrees or touching other lanes' source. Existing AGENTS.md, Rust/OpenAPI/migration edits and all existing shared documents remain intact. The pre-existing native Al round-trip/Pad fallback edits in ProjectPadStore.swift, ProjectPadCard.swift and ProjectPadStoreTests.swift were extended, not reverted. No page was generated. No build, test, typecheck, server, install, live delete, commit, push, PR, merge, deployment, provisioning or external setup was performed. No SDK/project generator was run.

## Native behavior prepared

- H2 uses Al / Pad / Threads with a waiting count on chat, bot, code and design project cards. Existing folder covers, saved pad/list/style data, customization, instructions/files/memory, session membership, coordinator/composer, graph and approval/reopen controls remain reachable. New projects default to Al; saved pad selection is honored. Pad retains a separate Pad/List layout selector. Al includes the existing coordinator and a native work-status table. Threads leads with current needs/approval text, persists Group/Sort/Show per account/project, includes actual session-origin artifacts and per-artifact New marks, and opens the existing native thread route full screen. Older missing creation dates are called out instead of invented.
- Pad Al writes negotiate supported_views on the selected runtime. GET and PUT in this negotiation use one pinned runtime. Without Al capability, the wire pad remains valid view=pad while the local pad retains view=al and all its contents. Capability failures do not trigger a blind PUT. Saved legacy style/list data is preserved.
- A shared native hold gate wraps final destructive Buttons, including native alerts, context menus and swipe buttons across Projects, history/shell, bots/groups, automation, artifacts/comments, settings/keys/connections/account/computers, models, ACI and Office. It uses the existing ACIHoldButton. A one-use intent token prevents cancellation/late-callback double commits; scene inactivity cancels the pending confirmation. Existing bulk-session hold uses the same primitive. Code's accessibility Delete action now goes through the gate. Saved pad-tile/link/checklist/action and benchmark/prompt removal paths were covered too; unsent attachment chips and ordinary draft-field edits remain editing affordances.
- Runtime DELETE transport shows Deleting and consumes only an actual successful trash receipt, including the returned canonical id/kind. It pins the runtime/credential for restore, checks the account, honors the server deadline, shows the 10-second countdown, and provides Restoring/error feedback. A small non-key native banner window keeps Undo above existing sheets. Background housekeeping does not produce user Undo banners. Recoverable actions now receive one shared ten-second cancellation window before the callback runs, including legacy/no-receipt endpoints. Only concrete irreversible actions are hold-only. No delayed callback is advertised as 30-day trash, and no second server Undo window is stacked after the initial cancellation window. Existing stores retain/restore visibility on failures; swallowed explicit Cowork/group deletion errors were surfaced.
- Recently deleted is reachable from existing Settings > Privacy > Data and Library (Artifacts), with loading, error/retry, partial warnings, true empty versus unavailable-source text, cursor paging, restore, hold-purge and hold-empty. Empty requires both coverage flags, no warnings and all pages loaded. Partial/failed Empty is reported as possibly partially completed, followed by a fresh list. The runtime aggregate owns cloud-space dispatch.
- Spaces is default OFF under Settings > Labs (also linked from Data), with Beta labels and no rail tab. Off keeps the existing flat Projects cards. On adds Private/team shelves and preserves native folder cards for owned projects. Private merges actual local/account projects with cloud private items and excludes known live team placements. Cloud shelves open summary-only views, never owner thread/file routes. CRUD, existing-account member add/remove, folder list/create/rename/ungroup, artifact-to-folder placement and project placement use real source contracts. Runtime project placement uses APIClient; cloud CRUD/members/items/folders and cloud-made project/artifact placement use Clerk account transport. Offline errors retain local project visibility, and known capped project shelves disable moves. No invitation is sent.
- Drive is read-only, selected-runtime scoped, available from project/bot/computer/Library and composer +. It discovers returned sources, creates mounts, lists mounted state/errors, searches and lists actual virtual mount files, reads bounded text previews and unmounts metadata only. Computer/Library browse additive Files roots drive_mounts descriptors without treating them as writable Files roots. Composer requires a current nonlocal session; explicitly adding an existing mount grants that session only, with visible disclosure of mount-level tool access. A user-selected readable file preview can be attached alone; no whole-folder text is pasted. Changing session closes the Drive composer sheet. Account changes clear sensitive browsing state.
- Picker remains configured:false / unavailable. Even a future configured:true response does not pretend this native client implements OAuth/import. UI directs to the paired Mac local source or an explicit upload, and text/Markdown/CSV/TSV exports for Google pointers/Office/PDF. Windows local access remains unavailable under the current backend security policy. No restricted scopes, paid assessment, credentials, OAuth resources, writes, physical filesystem mount, guessed phone/server OS path or space-mount permission was introduced.

## Routes and envelopes used

All runtime paths below are relative to the selected APIClient's existing /api/v1 base. Cloud paths use AppConfig.cloudAPIBaseURL + /api/v1 with the account token, not the runtime relay.

| Area | Supported source routes |
| --- | --- |
| H2 | GET/PUT project-pad/{scope}; supported_views:[pad,list,al], existing pad envelope |
| Existing project data | Existing cowork/project/threads/coordinator/membership transports; account v2 artifacts list filtered by actual project session origins |
| Delete/Undo | Existing DELETE producers; actual {id,kind,name,deleted_at,undo_until,purge_at}; POST trash/{kind}/{receipt-id}/restore |
| Recently deleted | GET trash?cursor=; {items,next_cursor,coverage,warnings}; DELETE trash/{kind}/{id}; DELETE trash |
| Spaces cloud | GET/POST spaces ({spaces} / bare Space); GET items ({items}); PATCH/DELETE spaces/{id}; POST/DELETE spaces/{id}/members[/{user_id}]; POST/PATCH/DELETE spaces/{id}/folders[/{folder_id}]; GET items?folder_id=; PUT projects/{id}/space and artifacts/{id}/space |
| Spaces runtime | PUT projects/{canonical-id}/space, paired-owner proxy |
| Drive runtime | GET drive/sources (bare array), drive/google/config, drive/mounts ({mounts}); POST/PATCH/DELETE drive/mounts[/{id}]; GET mounts/{id}/files ({files,total}); POST mounts/{id}/search (bare hits, integer limit); GET mounts/{id}/files/{file_id}/text |
| Virtual locations | GET files/v2/roots additive drive_mounts descriptors; content stays on dedicated mount APIs |
| Explicit session context | PATCH drive/mounts/{id} targets includes only the current session id; POST mount creation can target that session. Root's PROJECTS_SESSION_CONTEXT_NOTES.md is authoritative for backend ownership/trash guards. |

## Regression source authored, not run

NativeProjectsRedesignTests covers cancelled/stale/duplicate hold token consumption, canonical file receipt restore identity, exact Undo deadlines, rejection of legacy non-receipts, and partial/legacy trash coverage. ProjectPadStoreTests adds real transport/store regressions for Al on capable and legacy runtimes without losing pad notes. Existing network-edge URLProtocol fixtures are reused; no new dependency or mirrored markup test was added. New app files and the new test are explicitly registered in Allternit.xcodeproj/project.pbxproj; project.yml's existing Core/Features/Tests source roots also include them.

## Precise integration limits and release checks

1. These routes are source contracts, not live availability. Root must integrate P1/P2/Drive/session-context backend changes, migrations, router composition and actual account/runtime auth before accepting the app. No native connection was exercised.
2. Trash is only as complete as actual backend receipt producers. Cloud account-project deletion, account v2 artifact deletion, raw Files trash, skills, webhooks, memory, groups and other ordinary non-receipt paths use pre-effect ten-second cancellation. Their lack of a receipt does not establish any 30-day server retention. Backend live-work refusals are surfaced as errors; the app does not force cancellation or hide refused work. This is not an all-item 30-day guarantee.
3. Runtime aggregate trash currently supplies the cloud Spaces bridge. With no reachable paired runtime, the aggregate view shows a retryable unavailable state; it does not falsely report cloud trash as empty. Cloud-space deletion can still return its direct Undo receipt. Root decides whether a separate account-only aggregate is added; none was invented here.
4. Source capabilities retain deliberate limitations: Picker/selected-file OAuth pending; Windows local Drive unavailable; space mounts unsupported; Drive text-only parsing; no OS File Provider domain/physical root is fabricated for virtual mounts. Existing sources/mounts may require remount after security changes; their server errors remain visible. A virtual preview/search response is not proof of a working sync or Google connection.
5. Spaces shelves inherit source caps (500 projects/artifacts, 200 folders; no item cursor). Known capped project inventories warn and disable project moves. Membership/revocation and durable cloud/runtime placement reconciliation, offline delete/restore propagation and summary refresh remain backend responsibilities. The native member view cannot grant private owner endpoints.
6. Authorized verifier should compile the existing iOS app and test target, then run the authored regressions. Verify all four project modes, saved styles/Pad/List, old/new capability negotiation across two selected runtimes, question/review/reopen/graph, real coordinator send and full-screen return, artifact origins/New marks and narrow/dynamic type sizes. Check light/dark themes, VoiceOver and Reduce Motion, especially inherited hold-button progress.
7. Exercise delete hold cancellation/backgrounding/rapid repeat, native alert and context-menu presentation transitions, signed-out/account switching during requests, Deleting/Undo/Restoring, expiry versus restore, network errors preserving rows, multiple bulk receipts and banner sizing above sheets/keyboard, partial/cursor trash and partially completed Empty. Do not use a live user's data as a fixture.
8. Exercise Spaces OFF/ON, Private merge, owner/member/stranger, existing-account-only member changes, revocation, folder/artifact/project placements, cloud offline/caps and failed moves. Exercise Drive on the intended paired Mac, missing source, unsupported format/pointer guidance, selected-file upload alternative, real virtual descriptor navigation, per-session mount attach isolation, session switching, trashed-parent refusal and account changes. Verify Windows/Picker/space/write attempts remain explicitly unavailable.

## Source inspection evidence

Performed only source/caller/route inspection, source membership inspection and git diff --check (clean for iOS). No Swift syntax parse, compiler, LSP/typecheck, test suite, simulator, HTTP probe or UI acceptance was run. Whitespace inspection also covers new files separately in the final pass. Root retains DAG/WIH and shared release/docs bookkeeping.

## Consolidated source review follow-up

Read docs/PROJECTS_IOS_REVIEW.md and the coordinator's additional pad/canonical-ID messages before closing this source pass. The earlier sentinel was marked review-in-progress while corrections were made. No additional scope, build or runtime acceptance was inferred.

- Drive search uses a typed Encodable body with numeric limit:20, preserving the bare hit-array response. Added an unrun network-edge regression that rejects a string limit and asserts returned file content metadata.
- NativeSpacesClient.place now resolves a code/design registration through GET project-workspaces/{mode}-{nativeId}, then verifies the returned actual owned cowork row through GET cowork/projects/{canonical-id}. It never treats the registration key/nativeId or stale cached registration ID as the canonical placement ID. The resolution and PUT run on one pinned runtime. Actual account-only rows use their account ID on the authenticated cloud route. Added an unrun registration/placement regression with deliberately different cached/native/canonical IDs.
- Cloud transport binds each request and its returned data to the actual user ID and captured account token. Spaces clears old summaries/shelves on account switches, failed/unauthorized/offline refresh and selected-shelf refresh; stale in-flight generations cannot publish. It refreshes membership/items every 15 seconds while active, on focus and on NWPathMonitor reconnect. A removed/missing selected team returns to Private. Folder refresh errors clear stale folder contents. This is source behavior, not a measured revocation latency guarantee.
- Pad legacy fallback now preserves local Al ONLY if the entire normalized remote pad equals the local document with just view changed to pad. Explicit remote List, changed notes/content, changed metadata/timestamp and all supporting-runtime server selections win over cached Al. The card's editable view now follows the store, preventing a stale local viewOverride from masking that result.
- Pad transport snapshots pin reads/writes to the selected runtime. Capability is reset/reloaded on runtime/account identity changes and negotiated again on every Al write, including restart/downgrade. Late loads and queued writes from a different identity cannot publish/commit into the new context. Device caches are scoped to account/runtime; an old unscoped pad/look can be conservatively adopted by only one identity. The legacy fixture key remains injectable in tests. Context changes reset the card's local Threads/read-only override state.
- Added unrun regressions for true fallback echo, explicit remote List, changed notes, changed timestamp, supporting-runtime Pad winning over the exact legacy shape, and runtime/account identity capability reset. Existing regression source and all other lane edits were preserved. New snapshot protocol behavior has a default implementation; native transport and callers were inspected.

All checks remain source/whitespace/caller inspection only. The iOS source handoff is still unbuilt, untypechecked, untested and not live; no connection is claimed to work.

## Final in-flight fix and immediate handoff — supersedes earlier completion wording

Eoj requested an immediate stop with no more scope additions or audits. Source work stopped after the current citation/auth/deferred-delete changes. This is an explicitly incomplete acceptance handoff. No new refactor, feature, build, test or audit was started after that request. Root owns dag_631506 / n_291 / wih_5273 bookkeeping; no Factory state was changed.

### Current source changes preserved

- **Mounted citations:** existing FileCitationChip.swift recognizes file:gdrive:<runtime>:<mount>:<file>:<SHA256>, separately from ordinary file:drive engine items. It authenticates the owning account, looks up the exact original owned runtime, and never substitutes the active computer or guesses a Desktop-local path. The sheet compares SHA256 of exact returned UTF-8 before exposing cited lines. Changed content requires an explicit Show latest text action. Missing, malformed, signed-out, wrong-owner, offline, removed-mount, metadata-only and invalid-line cases show unavailable/changed states. Citation text is rendered as plain text, not executable links. Existing chip styles and ordinary attachment/Files Quick Look remain intact.
- **No-wake transport detail:** native citation reads use the already-existing `/api/v1/files/v2/drive/mounts/{mount}/files/{file}/text` alias of the canonical authenticated Drive text handler. This is a virtual mount API, not a Files engine item API. The Files-v2 proxy gate is source-confirmed to use no-wake behavior without a wake ticket. This differs in URL spelling from the canonical `/api/v1/drive/mounts/.../text` named in the citation contract; it was chosen to avoid the legacy proxy path's automatic wake. No backend route was added or modified by this lane. Root should reconcile this explicit alias choice before acceptance. Neither route was invoked.
- **Auth renewal:** APIClient now snapshots its route, credential and starting account/session identity. Its HTTP/SSE 401 paths check identity before recovery and before replay, keeping the original route. Placeholder relay calls use the pinned token provider instead of the global relay singleton's mutable auth provider. A changed starting session aborts; it cannot renew/replay under a new session. Existing initializer callers retain defaults. Cloud project/artifact transports additionally check the deferred originating context around requests.
- **Universal cancellation:** recoverable shared hold actions defer the entire callback for ten seconds, before any local/server side effect. Undo cancels the pending intent. One-use state prevents duplicate commit; account/session/runtime changes and backgrounding cancel it. Deferred work carries its originating identity into child tasks/transport preflights. Bulk hold uses the same window. A later actual server receipt can establish Recently deleted retention but does not start another ten-second Undo window. Missing receipts never establish 30-day retention. Optional alert targets are captured before dismissal, preventing the native alert from clearing the item before the delayed action runs. Refresh-busy actions show a retryable error instead of silently disappearing.
- **Earlier review fixes retained:** numeric Drive search limit; canonical workspace-registration-to-cowork resolution; account-cloud versus pinned-runtime placement; Spaces membership refresh on focus/reconnect/poll, clearing stale shelves/summary/folder data; exact-echo-only legacy Al fallback; server view precedence; per-identity capability/cache handling; original H2/pad/layout/navigation work.

### Explicit hold-only exceptions

These are concrete irreversible/access operations, not a default policy for missing trash receipts:

| Source | Reason |
| --- | --- |
| Settings/DeleteAccountView.swift | Account erasure and auth/billing/resource removal. |
| ACI/Views/ACIComputerDetailView.swift | Reset disk destroys the computer's disk state. |
| ACI/Views/ACIComputersPane.swift | Remove sign-in key revokes computer access. |
| Settings/FilesKeysView.swift | Remove device Files credentials/access. |
| Settings/EnterpriseBYOCPanelView.swift | Revoke cloud provisioning credentials. |
| Settings/ConnectedAppsView.swift | Revoke an external app's authorization. |
| Settings/FilesDashboardView.swift | Revoke a Files share/access grant. |
| Settings/Connections/ConnectionsSettingsView.swift | Disconnect/unlink account/organization authorization. |
| Connectors/ConnectorsListView.swift; ACI/Views/McpDirectory.swift | Disconnect connector/MCP authorization. |
| Settings/MeetingsSettingsView.swift | Disconnect Zoom/calendar authorization. |
| Settings/SettingsPages.swift | Remove a stored voice/vendor key. |
| Settings/SelfHosted/SelfHostedSettingsView.swift | Clear self-hosted connection credentials. |
| Phones/AppPhonesSettingsView.swift | Unpair phone authorization. |
| Office/TeamMap/TeamNodeDetailView.swift | Remove a team node's access grant. |
| Projects/Views/NativeSpacesView.swift member removal only | Revoke existing membership/access; folder/grouping deletion remains cancellable. |
| Settings/MemoryDriveView.swift explicit Delete forever flow | User-selected permanent memory purge, distinct from ordinary memory deletion. |
| Projects/Views/NativeDeleteFlow.swift Recently deleted purge/empty | Explicit permanent trash purge; hold-only and no Undo by design. |

Node removal, saved VPS connection records, skill/plugin records, downloaded voice/model records, ordinary memory/artifact/comment/group/automation records and local pad data retain the cancellation window. Unsent attachment chips and ordinary draft text editing are editing affordances, not destructive persisted-item operations.

### Remaining failures / acceptance gaps — plainly

1. **No compile, typecheck, test, simulator, UI or live API acceptance exists.** The final in-flight source changes have not received another independent source review. Source completion is not full acceptance. Swift concurrency/type correctness, custom native hold/banner presentation, deferred callback lifecycle and screen-specific behavior remain unproven until root's authorized verifier checks them.
2. **Citation alias integration needs coordinator reconciliation.** The native no-wake Files-v2 virtual-mount alias is implemented in source, but the canonical citation document names the direct Drive URL. A real paired-owner read/hash comparison, changed/unavailable UI, same-owner multiple runtimes and no-wake behavior have not been exercised. Desktop-local refs deliberately fail closed on iPhone.
3. **Backend source must be integrated from combined P2.** This tree alone is not a runnable composed backend. Receipt coverage, membership/deletion propagation, canonical placement, per-session targets, migration/router composition and real account auth remain integration dependencies. No connection is claimed to work.
4. **No all-item 30-day trash guarantee.** Many legacy/cloud/raw Files item routes lack a supported receipt/restore producer. Native pre-effect cancellation covers those ordinary actions; server Recently deleted applies only where the backend really supports it. Aggregate trash without an available paired runtime remains unavailable rather than pretending the cloud list is empty. Backend Spaces caps and reconciliation limitations remain as recorded above.
5. **Drive limitations remain explicit:** Picker/selected-file OAuth not implemented/configured; Windows local Drive unavailable under current security policy; virtual space mounts unsupported; only supported text exports are readable; metadata notices do not verify factual citations. No File Provider domain, physical filesystem root, write grant, paid wake or provider credentials were fabricated.

### Regression source and checks

Added unrun regressions for deferred cancellation/deadline/one-use/context changes, 401 under a changed starting session, separate gdrive versus ordinary Files citation dispatch, known SHA256 vector/exact UTF8 and CRLF, verified line ranges, changed text, metadata/out-of-bounds refusal and Desktop-local fail-closed. Earlier numeric-search, canonical-placement, trash-coverage and pad regressions remain authored and unrun. Existing files are already part of the app/test project; the initial six new files were registered in project.pbxproj.

Last performed check before the stop request: `git diff --check -- surfaces/allternit-mobile/ios` had no output/errors. Earlier new-file whitespace inspection was clean. No additional check/audit was run after the stop request. The handoff file inventory below is bookkeeping from Git status/diff names, not a build or source acceptance check.

## Exact changed iOS files

The initial three pre-existing compatibility files were extended and preserved. All paths below are the cumulative iOS source handoff; non-iOS edits remain owned by other lanes.

- `surfaces/allternit-mobile/ios/Allternit.xcodeproj/project.pbxproj`
- `surfaces/allternit-mobile/ios/Core/API/APIClient.swift`
- `surfaces/allternit-mobile/ios/Core/API/AccountProjectsClient.swift`
- `surfaces/allternit-mobile/ios/Core/API/ArtifactsV2Client.swift`
- `surfaces/allternit-mobile/ios/Core/API/ProjectsRedesignClient.swift`
- `surfaces/allternit-mobile/ios/Core/API/ThreadsClient.swift`
- `surfaces/allternit-mobile/ios/Features/ACI/Views/ACIComputerDetailView.swift`
- `surfaces/allternit-mobile/ios/Features/ACI/Views/ACIComputersPane.swift`
- `surfaces/allternit-mobile/ios/Features/ACI/Views/ACIExtensionsView.swift`
- `surfaces/allternit-mobile/ios/Features/ACI/Views/ACIMcpAppsView.swift`
- `surfaces/allternit-mobile/ios/Features/ACI/Views/Files/FilesSheets.swift`
- `surfaces/allternit-mobile/ios/Features/ACI/Views/McpDirectory.swift`
- `surfaces/allternit-mobile/ios/Features/ACI/Views/TeachView.swift`
- `surfaces/allternit-mobile/ios/Features/Agents/AgentDetailView.swift`
- `surfaces/allternit-mobile/ios/Features/Agents/AgentHubView.swift`
- `surfaces/allternit-mobile/ios/Features/Artifacts/Views/ArtifactCommentsSheet.swift`
- `surfaces/allternit-mobile/ios/Features/Artifacts/Views/ArtifactsLibraryView.swift`
- `surfaces/allternit-mobile/ios/Features/Artifacts/Views/V2ArtifactView.swift`
- `surfaces/allternit-mobile/ios/Features/Automation/Views/AutomationHeartbeatViews.swift`
- `surfaces/allternit-mobile/ios/Features/Automation/Views/AutomationHubView.swift`
- `surfaces/allternit-mobile/ios/Features/Automation/Views/AutomationTaskDetailView.swift`
- `surfaces/allternit-mobile/ios/Features/Automation/Views/AutomationTasksPhoneView.swift`
- `surfaces/allternit-mobile/ios/Features/Automation/Views/LoopDetailView.swift`
- `surfaces/allternit-mobile/ios/Features/Automation/Views/RoutineDetailView.swift`
- `surfaces/allternit-mobile/ios/Features/Bots/BotChatSessionView.swift`
- `surfaces/allternit-mobile/ios/Features/Bots/BotLiveStageView.swift`
- `surfaces/allternit-mobile/ios/Features/Bots/BotPageView.swift`
- `surfaces/allternit-mobile/ios/Features/Bots/BotProjectPage.swift`
- `surfaces/allternit-mobile/ios/Features/Bots/BotProjectPanes.swift`
- `surfaces/allternit-mobile/ios/Features/Bots/ComputerDriveViews.swift`
- `surfaces/allternit-mobile/ios/Features/Bots/GroupChatViews.swift`
- `surfaces/allternit-mobile/ios/Features/Chat/Views/ComposerPlusSheet.swift`
- `surfaces/allternit-mobile/ios/Features/Chat/Views/FileCitationChip.swift`
- `surfaces/allternit-mobile/ios/Features/Code/CodeModeView.swift`
- `surfaces/allternit-mobile/ios/Features/Code/CodeOverviewSheet.swift`
- `surfaces/allternit-mobile/ios/Features/Connect/RoutineScheduleEditor.swift`
- `surfaces/allternit-mobile/ios/Features/Connectors/ConnectorsListView.swift`
- `surfaces/allternit-mobile/ios/Features/Cowork/Views/CoworkTaskDetailView.swift`
- `surfaces/allternit-mobile/ios/Features/Cowork/Views/CoworkWorkspaceView.swift`
- `surfaces/allternit-mobile/ios/Features/History/Views/HistorySidebarView.swift`
- `surfaces/allternit-mobile/ios/Features/Models/BenchmarkView.swift`
- `surfaces/allternit-mobile/ios/Features/Models/FreeweightsBrowseView.swift`
- `surfaces/allternit-mobile/ios/Features/Models/ModelsTabView.swift`
- `surfaces/allternit-mobile/ios/Features/Office/Floor/AutopilotSheet.swift`
- `surfaces/allternit-mobile/ios/Features/Office/TeamMap/TeamMapRows.swift`
- `surfaces/allternit-mobile/ios/Features/Office/TeamMap/TeamNodeDetailView.swift`
- `surfaces/allternit-mobile/ios/Features/Phones/AppPhonesSettingsView.swift`
- `surfaces/allternit-mobile/ios/Features/Projects/Board/ProjectPadStore.swift`
- `surfaces/allternit-mobile/ios/Features/Projects/Views/CodeProjectDetailView.swift`
- `surfaces/allternit-mobile/ios/Features/Projects/Views/DesignProjectCanvasView.swift`
- `surfaces/allternit-mobile/ios/Features/Projects/Views/FolderLookSheet.swift`
- `surfaces/allternit-mobile/ios/Features/Projects/Views/NativeDeleteFlow.swift`
- `surfaces/allternit-mobile/ios/Features/Projects/Views/NativeDriveView.swift`
- `surfaces/allternit-mobile/ios/Features/Projects/Views/NativeProjectThreadsView.swift`
- `surfaces/allternit-mobile/ios/Features/Projects/Views/NativeSpacesView.swift`
- `surfaces/allternit-mobile/ios/Features/Projects/Views/PadEditSheet.swift`
- `surfaces/allternit-mobile/ios/Features/Projects/Views/ProjectDetailView.swift`
- `surfaces/allternit-mobile/ios/Features/Projects/Views/ProjectPadCard.swift`
- `surfaces/allternit-mobile/ios/Features/Projects/Views/ProjectPadView.swift`
- `surfaces/allternit-mobile/ios/Features/Projects/Views/ProjectsListView.swift`
- `surfaces/allternit-mobile/ios/Features/Settings/BrainSpike/BrainSpikeView.swift`
- `surfaces/allternit-mobile/ios/Features/Settings/CapabilitiesSettingsView.swift`
- `surfaces/allternit-mobile/ios/Features/Settings/CloudComputerBackupsView.swift`
- `surfaces/allternit-mobile/ios/Features/Settings/CloudInstancesManagerView.swift`
- `surfaces/allternit-mobile/ios/Features/Settings/ConnectedAppsView.swift`
- `surfaces/allternit-mobile/ios/Features/Settings/Connections/ConnectionsSettingsView.swift`
- `surfaces/allternit-mobile/ios/Features/Settings/DeleteAccountView.swift`
- `surfaces/allternit-mobile/ios/Features/Settings/EnterpriseBYOCPanelView.swift`
- `surfaces/allternit-mobile/ios/Features/Settings/FilesDashboardView.swift`
- `surfaces/allternit-mobile/ios/Features/Settings/FilesKeysView.swift`
- `surfaces/allternit-mobile/ios/Features/Settings/KnowledgeReviewView.swift`
- `surfaces/allternit-mobile/ios/Features/Settings/McpServersSettingsView.swift`
- `surfaces/allternit-mobile/ios/Features/Settings/MeetingsSettingsView.swift`
- `surfaces/allternit-mobile/ios/Features/Settings/MemoryDriveView.swift`
- `surfaces/allternit-mobile/ios/Features/Settings/MemorySettingsView.swift`
- `surfaces/allternit-mobile/ios/Features/Settings/NodesManagerView.swift`
- `surfaces/allternit-mobile/ios/Features/Settings/PrivacySettingsView.swift`
- `surfaces/allternit-mobile/ios/Features/Settings/ReplyVoiceSection.swift`
- `surfaces/allternit-mobile/ios/Features/Settings/SelfHosted/SelfHostedSettingsView.swift`
- `surfaces/allternit-mobile/ios/Features/Settings/SettingsPages.swift`
- `surfaces/allternit-mobile/ios/Features/Settings/SettingsView.swift`
- `surfaces/allternit-mobile/ios/Features/Settings/SubagentsSettingsView.swift`
- `surfaces/allternit-mobile/ios/Features/Settings/TestCasesView.swift`
- `surfaces/allternit-mobile/ios/Features/Settings/TwinSettingsView.swift`
- `surfaces/allternit-mobile/ios/Features/Settings/VPSServersManagerView.swift`
- `surfaces/allternit-mobile/ios/Features/Settings/WebhooksSettingsView.swift`
- `surfaces/allternit-mobile/ios/Features/Shared/ImpactMapView.swift`
- `surfaces/allternit-mobile/ios/Features/Shell/QuietSessionRow.swift`
- `surfaces/allternit-mobile/ios/Features/Shell/SessionOverviewView.swift`
- `surfaces/allternit-mobile/ios/Tests/NativeProjectsRedesignTests.swift`
- `surfaces/allternit-mobile/ios/Tests/ProjectPadStoreTests.swift`
