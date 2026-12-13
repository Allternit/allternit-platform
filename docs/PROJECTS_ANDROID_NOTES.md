# Android Projects source handoff

Date: 2026-12-08. HEAD inspected: `1dc20f1223` (no freshness claim).
Task: `docs/PROJECTS_ANDROID_TASK.md`. Root owns `dag_631506 / n_5542 / wih_6355` bookkeeping; this lane did not claim, close or alter it.

Status: INCOMPLETE source handoff at Eoj's explicit stop request; initial sentinel was not accepted. Current consolidated review is not fully verified. Uncommitted, unbuilt, untested and not live. The sentinel records this restricted source handoff, not integration acceptance or a completed Factory node.

## Surface matrix and ownership

| Surface | Actual status in this handoff |
| --- | --- |
| Android | BUILD: native Kotlin/Compose source prepared; compilation, interaction and release checks remain unperformed. |
| Desktop, web/phone, PWA, iOS, Gizzi, backend, public docs/maps | Outside this lane's ownership; root and the other lanes retain their shared-contract requirements. No completion claim here. |

Only Android source and these two requested handoff files were written. Existing coordinator-owned ProjectPad compatibility edits were retained, including raw Al preservation and the Pad/List fallback selector. Other native/backend/docs/AGENTS edits were not reverted or edited. No worktree/branch switching or cleanup of another session's work occurred. No artifact page, builds, tests, typechecks, servers, installs, commits, pushes, PRs, deploys, external setup or live delete requests were performed.

## Source changes

- Chat, bot-backed Projects and design overview use Al / Pad / Threads with a waiting count. Code Projects has the same native segmentation while retaining its folder, new-session, customize and membership controls. Existing pad/list/styles, added views, folder card and design editor remain accessible. Al uses the existing conversation/composer and status view. Threads groups/sorts actual thread/session rows, leads with question/status/approval text, opens existing full-screen session navigation, and includes project-filtered content artifacts with version-specific New marks and a native read-only body view. Missing creation dates are labelled rather than invented.
- Pad GET negotiates `supported_views`. Al is sent only to a runtime advertising it; older runtimes receive Pad; local Al survives only an exact complete raw fallback echo. Runtime selection recreates the pad store. Project runtime reads/writes now use the shell's existing authenticated selected-computer relay; account-owned project/template routes retain their cloud boundary.
- Shared hold confirmation uses the existing native HoldButton. Its actual one-second deadline is independent of animator duration scale; release/disposal cancels the gesture and a generation gate prevents delayed/duplicate completion. Screen-reader activation remains available. Destructive icon actions expand to a hold control; row, dialog, chat/code menu, swipe, delegate, account/key/connection, Files, bot/group, routine and local-content deletion paths were swept. Known permanent operations explicitly say they cannot be undone. No local callback manufactures a thirty-day trash entry or a server Undo receipt.
- ApiCall observes successful DELETE responses (including runtime relay envelopes) before typed/unit decoding drops their bodies. Only complete recognized receipts create Undo; returned `kind` and `id` are authoritative, including artifact-file UUIDs. Restore retains the original HTTP client and origin or specific runtime-proxy URL. Shared states show Deleting, ten-second Undo, Restoring and retryable restore errors. Restore jobs survive ordinary navigation; account epochs reject late results after sign-out/account change. Expired banners are removed without another deletion. Empty/malformed legacy responses do not grant Undo; genuinely empty JSON successes and malformed bodies are handled distinctly.
- Recently deleted lives in Settings, Privacy/Your data and Library, with no rail tab. It reads selected-runtime aggregate trash, follows its cursor, restores individual items, and uses holds for purge/empty. Coverage warnings remain visible, and Empty is disabled for missing/partial sources or errors. Mutations report failure without optimistic row disappearance. Project, Library, session/bot and automation lists observe deletion revisions. Chat deletion no longer destroys local image history before the server confirms; comment/group/Files deletion failures are surfaced, and heartbeat removal retains a row when its server delete fails.
- Spaces has a visible Settings/Labs Beta switch, default OFF. Off keeps flat Projects. On uses authenticated cloud spaces/members/folders/items, merges actual local projects into Private and preserves existing project cards. Account-only project provenance is explicit: those placements go directly to cloud; runtime projects use canonical cowork IDs through the selected-runtime placement proxy. Team-only items open read-only summaries, without fetching owner-only threads/files. Existing-account member add/role changes, space rename/delete, folder create/rename/ungroup and artifact folder placement use real routes; no email invitations.
- Root's stale-summary review is addressed: the dialog stores only an ID and resolves it against CURRENT items. Loading/mutation starts by clearing all cloud data; refresh/error/revocation/space/account changes dismiss the summary. State is account-bound, and invalidation tickets reject old responses. Resume, window focus, network changes and a 15-second foreground poll refresh memberships; stop/disposal clears cloud state. This is periodic detection, not a claim of instantaneous server-push revocation.
- Drive uses selected-runtime source/mount/list/search/text APIs and read-only virtual descriptors, with native entries in Project, Bot, selected Computer/Files, Library, Settings and the composer. Files descriptors are kept separate from Files engine root/item IDs and opened on their owner runtime. Paths come from that runtime's source record. One chosen readable preview can be attached through the existing upload mechanism; no whole-folder text is pasted into a prompt. Google pointer files get readable-export guidance. Picker configuration is read, but configured:false is shown with local/upload alternatives; configured:true still does not pretend this native app has OAuth/import support.
- Read `docs/PROJECTS_SESSION_CONTEXT_NOTES.md`. The composer's existing current-session ID is passed as a session target only for an established non-local, non-plan chat. The runtime must verify the stored owned session and current visibility; unknown/older runtimes return an explicit error. No metadata-supplied context ID, invented session, automatic other-chat grant, Google connection or selected-file OAuth was added.

## Source-observed route use

All runtime paths below have `/api/v1` and use the selected-computer relay unless an owner runtime is explicitly pinned by the existing Files screen. These are contracts/source observations, not successful live requests.

| Area | Routes / responses consumed |
| --- | --- |
| Pad | GET/PUT `/project-pad/{scope}`; `{pad,supported_views}`. Legacy Al fallback is local only. |
| Project data | Existing cowork/projects, bot-projects, project-workspaces, agent-sessions, threads, project membership/coordinator/status/appearance routes. Existing cloud account-projects and account pad-template routes remain cloud-owned. |
| Artifacts strip | GET `/content-artifacts?project={canonical_id}&limit=50`, `{artifacts,next_cursor}`; GET `/content-artifacts/{id}`, `{artifact:{projectId,body,...}}`. Preview rejects a mismatched project. |
| Trash | GET `/trash?cursor=...`, `{items,next_cursor,coverage,warnings}`; POST `/trash/{returned_kind}/{returned_id}/restore`; DELETE `/trash/{kind}/{id}` and `/trash`. Undo dispatch uses the actual deletion origin/relay. |
| Spaces — CLOUD | GET/POST `/spaces`; PATCH/DELETE `/spaces/{id}`; POST `/spaces/{id}/members {email,role}`; DELETE `/spaces/{id}/members/{user_id}`; GET `/spaces/{id}/items`; POST/PATCH/DELETE folders; PUT `/artifacts/{id}/space`. GET spaces expects `{spaces:[...]}`, items expects `{items:[...]}`. |
| Placement | PUT `/projects/{canonical_cowork_id}/space {space_id}` through runtime for local projects. Account-only projects use their account project ID and authenticated CLOUD route, never runtime. Source proof: bot_project_overview selects `cowork_projects p.id`; project-workspaces supplies `projectId`. |
| Drive | GET `/drive/google/config`, bare-array `/drive/sources`, `{mounts:[...]}` `/drive/mounts?target_kind=&target_id=`; POST mounts `{source_id,path,targets,access:read}`; DELETE mount; GET `/drive/mounts/{id}/files?limit=100&offset=`; POST search `{query,limit:50}`; GET chosen file text. No ask_write or space target is advertised. Additive session target requires root's combined backend. |
| Files virtual locations | Existing `/files/v2/roots` additive `drive_mounts` descriptors; read-only mounts open the dedicated native Drive browser, not Android filesystem paths or ordinary Files engine item IDs. |

## Authored regression coverage — NOT RUN

- `DeleteReceiptTest`: returned file UUID/kind, bounded window, numeric timestamps, legacy/empty/malformed/incomplete/non-undoable receipts.
- `HoldGateTest`: early release, late callback, single completion and superseded gesture.
- `ProjectPadNegotiationTest`: legacy local-Al preservation and accepted wire views; capability-aware remote choice.
- `SpacesBoundaryTest`: refresh/revocation/account-switch invalidation, anonymous refusal, canonical cowork placement and account-only cloud routing.
- `DeleteRestoreRequestTest`: direct-cloud Space restore route, original owner Authorization/origin, removal of deletion-only request tags, original runtime proxy and returned file UUID.
- `LocalDeleteGateTest`: cancellation/late wake, exact-once deadline completion and superseded targets.
- `DriveCitationTest`: virtual-versus-Files locator parsing, inert inline code, invalid ranges, fixed exact UTF-8/CRLF digest fixture, changed-text feedback and metadata-notice rejection.

No LSP diagnostics tool was available. Inspected changed signatures and callers, existing module source sets, route envelopes, account/runtime boundaries and destructive producers. `git diff --check -- surfaces/allternit-mobile/android` passed. A text-only whitespace scan includes new/untracked source, since git diff alone omits it. These checks do not establish Kotlin compilation, rendering, accessibility behavior or HTTP correctness.

## Integration gaps and suggested authorized release checks

1. Assemble root's combined backend first: P1 trash follow-up, P2 spaces/placement, P3 Drive and the owned session-target/visibility change. Neither that combined runtime nor migrations were run here. Test the precise response envelopes, actual paired-owner auth, two accounts, multiple runtimes, disconnected computers and older runtimes. In particular, verify deleting from every existing native transport and listing from aggregate Recently deleted reaches the intended storage origin; Undo itself remains pinned to its original origin.
2. P1 notes still exclude several soft-delete producers (including skill/webhook/raw filesystem paths and other unsupported families). Native receipt handling cannot create backend soft deletion. Existing v2 artifact/comment, plan chat, Files-provider and cloud account-project delete paths offer server Undo only if they actually return a recognized full receipt; the current in-flight shared pre-commit cancellation changes aim to supply the same ten-second window; the complete caller audit is unfinished. Recoverable device-local changes and local chats instead have a ten-second pre-commit cancellation window; they do not appear in server trash. Verify preservation/restore/active-work refusal and no thirty-day claim for local-only content. Recently deleted's selected runtime and backend cloud-spaces bridge must be exercised together, including capped/partial sources and partial Empty failures.
3. Picker remains configured:false. Selected-file OAuth/import is PENDING and NOT IMPLEMENTED in this lane; no connection has been verified. Native controls intentionally stop at truthful capability/error guidance. Check local discovery, pointer-file notices, readable extraction/truncation, index failures, virtual mount browsing and explicit per-session isolation against the combined runtime. The attached object is an explicit text preview copy, not live sync or a physical OS mount. System DocumentsProvider roots are not fabricated from mount IDs.
4. Spaces backend listing caps/pagination and durable project-delete/restore summary reconciliation remain backend integration concerns from P2/P1 notes. Native refresh is conservative: it clears cloud summaries before every reload, and shows local flat Projects on source failure. Exercise an open summary during member removal, role changes, app background/focus/reconnect, poll refresh, account switch and a delayed old response. Verify no owner-only thread/file request is made for a shared-summary card.
5. Run the authorized Android compilation and the authored suites in the release/build lane, then real-device/emulator checks for phone and narrow layouts, dark/light, large text/TalkBack, reduced animation, lifecycle interruption and double/late holds. Check all destructive final confirmations, 10-second Undo versus thirty-day restore, receipt ID mismatch cases, errors/retry and retained local history. No screenshot, live deletion, app execution, store build or shipping claim follows from this handoff.
6. The strip currently shows up to 50 project content artifacts with a read-only native body view; existing Library/editor paths remain. Runtime omissions of question/created-at are labelled or fall back to existing status/title. Confirm these choices against the actual combined data, and coordinate public docs/maps in root's docs lane.

## Additional review: Undo, local cancellation and Drive citations

- Authoritative P2 cloud `routes/spaces.rs` defines `POST /api/v1/trash/space/:id/restore`. That generic route is retained for direct cloud Space receipts; `/spaces/trash/:id/restore` is not used. `DeleteRestoreRequest` uses the actual returned kind/ID and retains the original origin or exact runtime proxy. ApiCall now passes the actual successful response request, retaining its owner Authorization header, to receipt handling. Restore requests retain the same client/account epoch, clear deletion-only tags, and set their own JSON body/headers. No live cloud Space Undo was invoked or verified.
- Recoverable local removal uses a shared ten-second pre-commit cancellation control. Local chat, pad links/tiles, folder association, cover image, downloaded model/voice pack, personal source, shortcut, custom extension and draft teach step/input/profile-row removal are wired. Cancel, disposal, target changes and app stop invalidate the generation; the due callback commits at most once. Destructive controls remain held first. UI says removal is scheduled and is absent from Recently deleted; it does not claim a server receipt, post-success restore or thirty-day retention. Permanent account/key/connection/wipe paths remain explicit hold-only. Pad removals read the current pad and selected item identity at commit, preserving unrelated edits; draft row removals resolve the original object rather than a stale list index. Folder-association failures leave its previous visible path in place.
- Read root's approved `docs/PROJECTS_DRIVE_CITATION_CONTRACT.md`. Native assistant Markdown now renders complete `[[cite:file:gdrive:...#Lstart-end]]` references as native clickable source links plus accessible 48dp chips, using existing reply/link styling. Fenced and inline code stay inert. The renderer has a native source sheet; Markdown surfaces without a backend report unavailability. These references never enter the ordinary Files engine item-ID/provider path.
- Citation opening reads a fresh authenticated `/api/v1/runtime-devices` list, checks the named owned runtime and the account that opened the sheet, then sends only `GET /api/v1/drive/mounts/{encoded_mount}/files/{encoded_file}/text` inside that runtime's original proxy URL. It does not call the mutable runtime resolver, create grants/mounts, change accounts, use document URLs, or guess a Desktop-local path. `local` references are unavailable on a phone. Current general relay wake behavior requires a conservative guard: hosted/provisioned/cloud, wakeable and unknown runtime types are not read here; only a listed online native computer of a known type is eligible. A dedicated wake-safe transport is required before widening that eligibility. This is source behavior, not a successful connection/read claim.
- The returned exact bounded UTF-8 text is SHA-256 compared before line-ending normalization or line extraction. Matching hashes show only the actual 1-based cited lines; changed hashes show a changed-source warning and require explicit Show latest text. Missing/out-of-range, unauthorized, wrong-account, offline, removed and timed-out sources have honest feedback without substitution. Metadata/pointer/binary extraction notices cannot verify factual citations, even when their own text hash matches. The same classifier prevents attaching such notices as a readable document preview. The native source sheet renders fetched content as plain selectable text, with no automatic document-link navigation.
- Suggested authorized citation checks: real model tool output through MessageRow/Markdown; original computer A while B is selected; same-owner other session isolation; signed-out and switched accounts; revoked/missing mounts; changed file; matching UTF-8/CRLF text; truncated text and impossible ranges; Google pointers/metadata notices; malformed locators; inert code examples; local Desktop locator on phone; offline and hosted/wakeable refusal; TalkBack, narrow/dark layouts and Close/Retry cancellation. The seven regression suites are authored only. No app execution, test, build, typecheck, deployment, paid wake, provider setup or live delete/read was performed.

## Final restricted handoff — supersedes older completion wording

Eoj requested an immediate handoff with no further audits or refactors. This lane is INCOMPLETE and not accepted. All existing edits remain in place. Root still owns DAG/node/WIH bookkeeping; nothing was claimed or closed here.

Current in-flight fix finished: Drive citation verification now validates the complete requested range against the exact hashed text, lazily extracts at most 40 preview lines, labels shortened previews and offers fuller returned text only on explicit activation. Added an unrun 100,000-line range regression. No source was executed.

Pad changes now compare complete raw JsonObjects: only the local Al payload with view replaced by pad can preserve Al on a legacy runtime. Explicit remote List, changed notes, timestamps or unknown fields win; supporting runtime views win. Store cache is scoped to account/runtime, requests pin the resolved runtime, every load and PUT resets/re-reads capability, and pad-store remember keys include account and selection. New-project template initialization loads/binds the store before saving. Exact-echo/List/changed-notes regressions were authored, not run. Runtime/account switching and restart/downgrade behavior still require independent review and execution.

Recoverable deletion changes in source: LocalDeleteAction/RecordDeleteAction hold first and defer the callback ten seconds, show Undo/cancellation, cancel on lifecycle stop/disposal, use a generation gate and check starting account/runtime/epoch. DeferredDeleteContext and launchDeleteBound carry that binding into asynchronous callbacks; HTTP dispatch checks it and runtime wrappers pin the starting runtime. Receipt observation suppresses a second timed Undo for requests tagged as already deferred. Thirty-day retention requires an actual complete backend receipt. The confirmed cloud restore route remains /api/v1/trash/space/:id/restore with original transport/auth; the mistaken /spaces/trash route was not introduced.

Remaining failures / unfinished acceptance work:
- The broad deletion caller sweep and propagation of launchDeleteBound have NOT received a final complete signature/caller review. Universal ten-second coverage and absence of intermediate/double windows are NOT established.
- New deferred account/runtime context propagation, receipt-window suppression and their coroutine/lifecycle interaction lack dedicated authored regressions and execution. Existing LocalDeleteGate regressions cover deadline/cancel/one-use only.
- No compiler, typechecker, LSP diagnostics, tests, emulator, live HTTP/delete/restore, Google connection or citation read was run. Kotlin/module/callback compatibility remains unverified.
- Existing successful Spaces ID-only summary invalidation, account-bound state, canonical cowork placement and cloud/account-only routing are preserved; no new live verification is claimed.
- Picker remains configured:false; selected-file OAuth is pending, not implemented. Backend integration, owned-session visibility and original-runtime citation access remain unverified.

Concrete hold-only exception inventory currently intended by source: credentials/SSH/API/Files keys and device grants revoke access; organization/connector/MCP/calendar/Zoom unlinking removes access; Space member/delegate grants revoke membership/access; account destruction and computer unpair/rebuild/disk reset are destructive identity/device operations; share-link stop removes access; explicit memory/history purge and Recently deleted purge/empty permanently destroy already retained data. ResourcePages treats cloudInstances_delete registration removal as recoverable; its other credential/access/computer destruction actions remain irreversible. This inventory is not a completed exhaustive audit; review ambiguous controls before acceptance.

Only static whitespace inspection completed: git diff --check -- surfaces/allternit-mobile/android passed after the final edits. No builds, tests, typechecks, servers, installs, commits, pushes, PRs, deployments, page rendering or external setup were performed. This is a preserved source handoff, not an implementation or integration acceptance claim.

## Exact Android file manifest

Current modified/new Android paths relative to surfaces/allternit-mobile/android (shared working tree inventory; preserves pre-existing edits):

- `core/api/src/main/java/com/allternit/core/api/ApiCall.kt`
- `core/api/src/main/java/com/allternit/core/api/DeferredDeleteContext.kt`
- `core/api/src/main/java/com/allternit/core/api/DeleteRestoreRequest.kt`
- `core/api/src/main/java/com/allternit/core/api/DeletionReceipts.kt`
- `core/api/src/main/java/com/allternit/core/api/FeatureFlags.kt`
- `core/api/src/test/java/com/allternit/core/api/DeleteReceiptTest.kt`
- `core/api/src/test/java/com/allternit/core/api/DeleteRestoreRequestTest.kt`
- `core/auth/src/main/java/com/allternit/core/auth/AllternitAuth.kt`
- `core/design/build.gradle.kts`
- `core/design/src/main/java/com/allternit/core/design/DeleteActionPolicy.kt`
- `core/design/src/main/java/com/allternit/core/design/HoldButton.kt`
- `core/design/src/main/java/com/allternit/core/design/HoldDeleteButton.kt`
- `core/design/src/main/java/com/allternit/core/design/HoldGate.kt`
- `core/design/src/main/java/com/allternit/core/design/LocalDeleteAction.kt`
- `core/design/src/main/java/com/allternit/core/design/LocalDeleteGate.kt`
- `core/design/src/test/java/com/allternit/core/design/HoldGateTest.kt`
- `core/design/src/test/java/com/allternit/core/design/LocalDeleteGateTest.kt`
- `feature/artifacts/src/main/java/com/allternit/feature/artifacts/ArtifactSheets.kt`
- `feature/artifacts/src/main/java/com/allternit/feature/artifacts/ArtifactsLibrary.kt`
- `feature/artifacts/src/main/java/com/allternit/feature/artifacts/ArtifactsV2.kt`
- `feature/artifacts/src/main/java/com/allternit/feature/artifacts/DriveMounts.kt`
- `feature/artifacts/src/main/java/com/allternit/feature/artifacts/LibraryChrome.kt`
- `feature/artifacts/src/main/java/com/allternit/feature/artifacts/LibraryNet.kt`
- `feature/artifacts/src/main/java/com/allternit/feature/artifacts/RecentlyDeleted.kt`
- `feature/artifacts/src/main/java/com/allternit/feature/artifacts/V2Artifact.kt`
- `feature/artifacts/src/main/java/com/allternit/feature/artifacts/V2ArtifactEditor.kt`
- `feature/artifacts/src/main/java/com/allternit/feature/artifacts/WorkspaceRuntime.kt`
- `feature/automation/src/main/java/com/allternit/feature/automation/AutomationHeartbeat.kt`
- `feature/automation/src/main/java/com/allternit/feature/automation/AutomationHub.kt`
- `feature/automation/src/main/java/com/allternit/feature/automation/AutomationLocal.kt`
- `feature/automation/src/main/java/com/allternit/feature/automation/AutomationUi.kt`
- `feature/bots/src/main/java/com/allternit/feature/bots/Agents.kt`
- `feature/bots/src/main/java/com/allternit/feature/bots/BotChat.kt`
- `feature/bots/src/main/java/com/allternit/feature/bots/BotPage.kt`
- `feature/bots/src/main/java/com/allternit/feature/bots/BotsMore.kt`
- `feature/bots/src/main/java/com/allternit/feature/bots/GroupChat.kt`
- `feature/bots/src/main/java/com/allternit/feature/bots/ImpactMap.kt`
- `feature/bots/src/main/java/com/allternit/feature/bots/TeamMapSheet.kt`
- `feature/chat/src/main/java/com/allternit/feature/chat/ChatBackend.kt`
- `feature/chat/src/main/java/com/allternit/feature/chat/ChatViewModel.kt`
- `feature/chat/src/main/java/com/allternit/feature/chat/DriveCitationReader.kt`
- `feature/chat/src/main/java/com/allternit/feature/chat/DriveCitationSheet.kt`
- `feature/chat/src/main/java/com/allternit/feature/chat/DriveCitations.kt`
- `feature/chat/src/main/java/com/allternit/feature/chat/Markdown.kt`
- `feature/chat/src/main/java/com/allternit/feature/chat/MessageRow.kt`
- `feature/chat/src/main/java/com/allternit/feature/chat/ThreadShare.kt`
- `feature/chat/src/test/java/com/allternit/feature/chat/DriveCitationTest.kt`
- `feature/code/src/main/java/com/allternit/feature/code/CodeHome.kt`
- `feature/computer/src/main/java/com/allternit/feature/computer/AciAppsShelf.kt`
- `feature/computer/src/main/java/com/allternit/feature/computer/AciConsole.kt`
- `feature/computer/src/main/java/com/allternit/feature/computer/AciConsoleDetail.kt`
- `feature/computer/src/main/java/com/allternit/feature/computer/AciConsoleManage.kt`
- `feature/computer/src/main/java/com/allternit/feature/computer/AciExtensions.kt`
- `feature/computer/src/main/java/com/allternit/feature/computer/AciFileActions.kt`
- `feature/computer/src/main/java/com/allternit/feature/computer/AciFiles.kt`
- `feature/computer/src/main/java/com/allternit/feature/computer/AciMcpApps.kt`
- `feature/computer/src/main/java/com/allternit/feature/computer/AciScreen.kt`
- `feature/computer/src/main/java/com/allternit/feature/computer/AciTeach.kt`
- `feature/computer/src/main/java/com/allternit/feature/computer/AciTeachExtras.kt`
- `feature/cowork/src/main/java/com/allternit/feature/cowork/CoworkScreens.kt`
- `feature/models/src/main/java/com/allternit/feature/models/OnPhone.kt`
- `feature/phones/src/main/java/com/allternit/feature/phones/PhonesScreens.kt`
- `feature/projects/src/main/java/com/allternit/feature/projects/FolderCover.kt`
- `feature/projects/src/main/java/com/allternit/feature/projects/ProjectCoordinator.kt`
- `feature/projects/src/main/java/com/allternit/feature/projects/ProjectCustomize.kt`
- `feature/projects/src/main/java/com/allternit/feature/projects/ProjectDetail.kt`
- `feature/projects/src/main/java/com/allternit/feature/projects/ProjectGapsClient.kt`
- `feature/projects/src/main/java/com/allternit/feature/projects/ProjectMembership.kt`
- `feature/projects/src/main/java/com/allternit/feature/projects/ProjectPad.kt`
- `feature/projects/src/main/java/com/allternit/feature/projects/ProjectPadNegotiation.kt`
- `feature/projects/src/main/java/com/allternit/feature/projects/ProjectRuntime.kt`
- `feature/projects/src/main/java/com/allternit/feature/projects/ProjectSpaces.kt`
- `feature/projects/src/main/java/com/allternit/feature/projects/ProjectSpacesFreshness.kt`
- `feature/projects/src/main/java/com/allternit/feature/projects/ProjectThreadsControls.kt`
- `feature/projects/src/main/java/com/allternit/feature/projects/ProjectsList.kt`
- `feature/projects/src/main/java/com/allternit/feature/projects/ProjectsStore.kt`
- `feature/projects/src/main/java/com/allternit/feature/projects/SpaceLoadBoundary.kt`
- `feature/projects/src/test/java/com/allternit/feature/projects/ProjectPadNegotiationTest.kt`
- `feature/projects/src/test/java/com/allternit/feature/projects/SpacesBoundaryTest.kt`
- `feature/settings/src/main/java/com/allternit/feature/settings/AccountPages.kt`
- `feature/settings/src/main/java/com/allternit/feature/settings/CustomizeExtras.kt`
- `feature/settings/src/main/java/com/allternit/feature/settings/CustomizePages.kt`
- `feature/settings/src/main/java/com/allternit/feature/settings/DevicePages.kt`
- `feature/settings/src/main/java/com/allternit/feature/settings/FilesDashboardPage.kt`
- `feature/settings/src/main/java/com/allternit/feature/settings/FilesKeyPage.kt`
- `feature/settings/src/main/java/com/allternit/feature/settings/ManagePages.kt`
- `feature/settings/src/main/java/com/allternit/feature/settings/McpOtherApps.kt`
- `feature/settings/src/main/java/com/allternit/feature/settings/MemoryPages.kt`
- `feature/settings/src/main/java/com/allternit/feature/settings/OperatorPages.kt`
- `feature/settings/src/main/java/com/allternit/feature/settings/ProjectsLabsPage.kt`
- `feature/settings/src/main/java/com/allternit/feature/settings/ResourcePages.kt`
- `feature/settings/src/main/java/com/allternit/feature/settings/SettingsExtras.kt`
- `feature/settings/src/main/java/com/allternit/feature/settings/SettingsKit.kt`
- `feature/settings/src/main/java/com/allternit/feature/settings/SettingsRoot.kt`
- `feature/settings/src/main/java/com/allternit/feature/settings/TestCasesPage.kt`
- `feature/settings/src/main/java/com/allternit/feature/settings/VoiceKeySync.kt`
- `feature/settings/src/main/java/com/allternit/feature/settings/VoicePackSections.kt`
- `feature/settings/src/main/java/com/allternit/feature/settings/VoicePage.kt`
- `feature/shell/src/main/java/com/allternit/feature/shell/ChatPage.kt`
- `feature/shell/src/main/java/com/allternit/feature/shell/Composer.kt`
- `feature/shell/src/main/java/com/allternit/feature/shell/Inbox.kt`
- `feature/shell/src/main/java/com/allternit/feature/shell/PlusSheet.kt`
- `feature/shell/src/main/java/com/allternit/feature/shell/SessionOverview.kt`
- `feature/shell/src/main/java/com/allternit/feature/shell/ShellDrawer.kt`
- `feature/shell/src/main/java/com/allternit/feature/shell/ShellScreens.kt`
- `feature/shell/src/main/java/com/allternit/feature/shell/WatchingRows.kt`
- `feature/shell/src/main/java/com/allternit/feature/shell/WorkspaceShell.kt`
- `feature/shell/src/main/java/com/allternit/feature/shell/firstrun/ConnectSheets.kt`
- `feature/shell/src/main/java/com/allternit/feature/shell/firstrun/MeetYourBotsScreen.kt`
- `feature/shell/src/main/java/com/allternit/feature/shell/firstrun/SettingsConnections.kt`
