# Interpret docs lane completion

Factory DAG `dag_594708`, node `n_8285`. Date: 2026-12-08.

## Owned implementation

- Added `surfaces/docs/guides/interpret.mdx`: Home entry and returning session, saved session language, natural voice intents, explicit Read/Explain, Show/Talk/Share, retained context, photos/screenshots/video and audio coverage, two-person membership, permissions/recovery, accounts, costs/caps, privacy/deletion and accessibility.
- Added `surfaces/docs/api/interpret.mdx`: all approved v1 endpoint paths, authentication, response types/statuses, source/audio retrieval, turn semantics, media/JSON bounds, WebSocket events/epochs/replay, errors and server reservation/idempotency ownership.
- Added `surfaces/docs/operations/interpret.mdx`: server-only environment names (no values), exact provider protocol requirements, six-language capability policy, retention, migration coordination, enablement/backout and outstanding train/live/physical checks.
- Added `surfaces/docs/api/interpret-contract-v1.ts`, copied exactly from the current approved wire contract, including `assist` and optional `resolvedOperation`. Treat this as a documentation snapshot; update it with future approved wire changes.
- Added all three pages to `surfaces/docs/docs.json`. Added a managed Interpret scope clarification/link at the top of the existing voice guide so local-audio and pricing statements cannot be read as Interpret promises.
- Added `feature:interpret` and `journey:interpret-shared-material` at building in dependency-map source data. Runtime-links entries identify real owned docs and approved wire-contract paths; edges explicitly describe contract documentation, not invented deployed runtime calls. No generated graph output was edited.

## Approved assist clarification

Default voice submits `assist` by contract: natural intents such as “read this” and “explain the appointment” resolve within the same bounded model call without mode setup or a first-turn parent. Optional result.resolvedOperation labels the resolved operation. Explicit Read/Translate/Explain keep their named operations. Read preserves original wording/order/names/numbers/dates and separates translated text. Ambiguous intent asks clarification in the preferred language. No external action is authorized. Docs and the copied wire snapshot include this clarification; client validation/submission belongs to the active client lanes and was not edited here.

## Source inspection and boundaries

Started from `docs/INTERPRET_MAP.md` and both approved v1 contract files. Read existing docs navigation, voice guide, migration guide, docs checker and dependency-map schema/validator. Inspected in-progress siblings read-only: core `cmd/allternit-cloud-api/src/interpret` and migration `183_interpret_managed_contract.sql`; native iOS `Features/Interpret`; Android shell `interpret`; shared web `src/lib/interpret` and `src/views/interpret`. These are source observations, not proofs of route registration, applied migrations, completed implementation or validated runtime behavior. Also inspected the console capability projection and Gizzi client/wire in this shared support worktree without changing them.

All changes stay within the assigned docs/map/notes/sentinel scope. Other lanes' edits were left intact. Root must update the final runtime footprint after integration; no pending lane was portrayed as shipped. No production language quality, headset duplex, latency, speech availability, subscription price or provider result was invented. Retention is marked proposed pending operator approval. Saved language is described at session scope, without inventing a global preference endpoint.

## Verification evidence

Allowed docs check:

```text
python3 surfaces/docs/scripts/check_links.py
checked 896 nav entries, 884 pages: 0 problem(s)
```

Default dependency-map validation encountered an existing reference absent from the default sibling checkout:

```text
python3.11 scripts/dependency-map.py --validate
features.json feature:customize: unknown touches component 'allternit-ai/src/components/connectors/ConnectionHardware.tsx'
```

That reference was not edited. The file exists in the local train checkout; validating the same source map against that actual checkout passes:

```text
python3.11 scripts/dependency-map.py --ai ../allternit-ai-train-20261204-1649 --validate
Valid: 35 products, 203 features, 27 journeys, 1819 components, 10550 relationships, 23110 files.
```

Source review confirmed focused additive map/nav changes and assist/resolvedOperation parity in the copied type snapshot. No builds, typechecks, test suites, dev servers, paid provider calls, dependencies, commits, pushes, PRs, merges, deployments or further agents were run. No artifact render/publish was run because the task restricts executable verification to the two named checks and prohibits deployment.

## Surface matrix

| Surface | Actual docs-lane status |
| --- | --- |
| Docs | BUILD complete: user/API/operator guides, nav, wire snapshot, existing voice clarification, curated feature/journey references |
| Backend | Active core lane; documented contract only, runtime and schema verification not claimed |
| Desktop / web desktop / web phone / PWA | Active web lane; individual behavior and device verification not claimed |
| iOS | Active native lane; physical verification outstanding |
| Android | Active native lane; physical verification outstanding |
| Gizzi CLI/TUI | Active Gizzi lane; runtime verification not claimed |
| Platform console | Active console lane; signed-in-owner scope documented, no org-policy endpoint invented |

## Integration/build-train verification

- Refresh the docs wire snapshot if the approved wire changes; ensure each actual caller accepts assist/resolvedOperation and defaults voice submission to assist without altering explicit operations.
- Verify route registration, all wire responses/errors/headers, hosted auth, ownership/participant isolation, migration numbering/application and account-erasure integration.
- Verify transactional reservations, aggregate caps, strict debit, stable provider IDs, crash/timeout reconciliation, replay, expired/used tickets, A/B epochs and no accidental duplicate paid turn.
- Verify sandboxed media decoding, timestamp/audio bounds, source fidelity, malicious media containment and honest media-not-ready behavior.
- Obtain operator-approved retention/commercial policy and authorized per-language text/vision/STT/TTS/live evidence. Configured is not ready. Human handoff remains unsupported.
- Verify physical headset duplex/echo, interruption/audio routing, phone/PWA lifecycle, permissions, offline/reconnect, accessible controls/captions/keyboard/screen-reader/reduced-motion/Arabic direction separately on each client surface.
- Update feature/journey/runtime links with final integrated source pointers. Re-run default map validation against the intended current allternit-ai checkout; the default sibling's pre-existing customize reference remains unresolved here.

The docs implementation is complete at `docs/INTERPRET_DOCS_READY.sentinel`; the remaining items above are service/client integration and operational acceptance, not assertions of completed validation.


## Review revision: intended web checkout and source footprint

The earlier train-checkout pass is historical evidence only. The required validation target is now `../allternit-ai-interpret`; no alternate checkout is used to claim completion.

Replaced the exact absent Customize hardware TSX/CSS touches with existing `allternit-ai/src/components/connectors`, preserving the feature, status, functionality description and 2026-12-07 decision. Validation then exposed additional absent source references. Applied the same existing-parent resolution without removing features or decisions: MCP Apps CatalogEvents.tsx → views/catalog; events-overview-api.ts → lib/ai/mcp; AutomationEvents.tsx and automation-events.ts → views/tasks; session-overview components/date-browser → components; desktop-rail and mode-switcher EditSheet.tsx/RailViews.tsx → shell/rail; projects-redesign-h2 lib/trash and lib/spaces → lib, components/spaces and components/delete → components; adaptive-guidance lib/guidance → lib. These are source-map scope corrections, not claims that absent files were implemented.

Added actual existing in-progress Cloud API, iOS, Android, web transport/stage, Gizzi runtime/CLI/TUI and console transport/status nodes, feature touches, journey steps and client-to-cloud links. Canonical node IDs identify integration destinations. Core/iOS/Android node path and edge evidence intentionally point through `allternit/../allternit-interpret-{core,ios,android}/...` to the actual sibling source, because these files are not yet present in this support checkout. All evidence resolves to existing files/directories. Root should normalize these sibling paths to canonical repo paths when it integrates those lanes. Web evidence resolves against the intended `--ai ../allternit-ai-interpret` tree. Status remains building and no live behavior is claimed.

Customer guide now focuses on Home/Show/Talk/Share, languages, media, permissions, recovery, privacy, costs and accessibility actions. Removed model-call mechanics, internal evidence requirements, rail design instructions and physical-validation procedure from customer-facing text; technical policy and acceptance requirements stay in the API/operator guides.

Read the actual core media caller and documented its server-only ALLTERNIT_INTERPRET_MEDIA_RUNNER setting, precise invocation shape, timeout/output caps and fail-closed state. Runner source/dependencies must be inspected before documenting an installation recipe.


### Runner source now available

Inspected `../allternit-interpret-core/cmd/allternit-cloud-api/scripts/interpret-media-runner.py` and its Rust caller. The actual source is scripts, not the anticipated tools directory. Operator docs now contain a concrete Linux Python 3/bubblewrap/ffmpeg/ffprobe dependency/install recipe, absolute executable environment configuration, namespace prerequisites, exact source-confirmed resource/time/format bounds and failure mapping. Added its real source evidence and core spawn dependency to the map. No dependency installation, runner invocation, service change or paid call was performed. Host sandbox/codec acceptance remains a train/operator check.

The customer guide does not contain this install recipe or internal validation procedure. Default voice assist and explicit Read/Explain behavior remain documented without requiring mode configuration.

### Final review verification (supersedes prior checkout limitation)

```text
python3 surfaces/docs/scripts/check_links.py
checked 896 nav entries, 884 pages: 0 problem(s)

python3.11 scripts/dependency-map.py --ai ../allternit-ai-interpret --validate
Valid: 35 products, 203 features, 27 journeys, 1816 components, 10228 relationships, 22914 files.
```

The required intended web checkout now passes. The historical missing-reference limitation above is resolved through existing-parent references; no alternate train snapshot is used for final acceptance. All original feature records and dated decisions remain. Sibling source paths remain intentionally explicit until root integrates core/native lanes. The source runner recipe is complete; physical/live/host acceptance remains documented and unperformed. Review changes stayed within docs/map/notes/sentinel scope. No builds, commits, pushes, installations, deployments or agents.


## Canonical clarification revision: app PCM and peer playback

Updated user/API/operator wording from the canonical contract MD. liveStt is provisional-caption support, not app PCM admission. Capture/connections use source stt readiness plus the applicable account/cap requirements. Azure buffers bounded utterances until VAD/audio.finish even when app microphone transport is continuous. Voice home chooses transport automatically, segments without repeated phrase taps and exposes Stop; queue/backpressure and interruption bounds still apply. Uploaded HTTP WAV remains separately utterance-based.

Two-device playback selects the other track translated into the recipient's own source/UI language, separate from the local outgoing target. A Somali→English / B English→Somali means A hears B in Somali and B hears A in English. Authorized peer events can drive playback while input stays bound to the local track. Local playback Stop must not cancel the peer microphone. Added these exact acceptance checks to operator verification.

These are orchestrator implementation clarifications of the original approved goals, not new verbatim Eoj quotations. No invented quote or newly attributed Eoj decision was added. Account grants/caps, proposed retention and all unverified language/device/latency/duplex acceptance remain explicitly pending in operator documentation; customer wording continues to state building and account-specific availability. No account/provider configuration or wire types were changed.


Core moved the runner to `cmd/allternit-cloud-api/tools/interpret-media-runner.py` during this revision. Inspected the current source; updated map node IDs/paths/evidence and the operator installation recipe to the tools path. Earlier scripts-path observations are historical only.

Clarification revision verification:

```text
python3 surfaces/docs/scripts/check_links.py
checked 896 nav entries, 884 pages: 0 problem(s)
python3.11 scripts/dependency-map.py --ai ../allternit-ai-interpret --validate
Valid: 35 products, 203 features, 27 journeys, 1816 components, 10229 relationships, 22914 files.
```

No runtime acceptance, paid calls, builds, commits, pushes, deployments or agents. Completion sentinel restored after both allowed checks passed.


## Additive upload tracking revision (2026-12-09)

Read current core media.rs check_upload_headers/register_upload/require_capture/verify_upload_completion and the Files begin/complete handlers. Documented the approved existing upload-initiation route with X-Allternit-Interpret-Session UUID and X-Allternit-Interpret-Role capture (microphone/audio-input WAV) or derivative (extracted video frames/audio). Session must exist before recording upload; context derivatives use the already-existing context session. Original photo/video sources omit both headers and retain independent Files lifecycle. Presigned PUT must receive no account Authorization or account/purpose/session/role headers; completion keeps its existing route/body.

Updated the Interpret API upload/recovery section, shared Files API, operator retention/train checks and customer privacy lifecycle wording. Recovery retains session/role/file/state and cannot silently downgrade to untracked uploads or resurrect expired/deleted/tombstoned uploads; core completion returns context-expired. Operator notes include actual interpret_uploads/interpret_upload_tombstones storage and account-erasure/unfinished-upload acceptance checks. No client provider keys or customer setup required. Existing pending validation/retention/caps disclosures remain.

Owned scope is docs/map/notes/sentinel. Runtime upload call-site and recovery-setting implementation belongs to the active native/web/Gizzi lanes; none of their files was changed or claimed verified here. All such callers and presigned header isolation remain explicit integration acceptance checks. No runtime or wire fields were invented.

Upload tracking revision verification:

```text
python3 surfaces/docs/scripts/check_links.py
checked 896 nav entries, 884 pages: 0 problem(s)
python3.11 scripts/dependency-map.py --ai ../allternit-ai-interpret --validate
Valid: 35 products, 203 features, 27 journeys, 1816 components, 10230 relationships, 22931 files.
```

Both allowed source-data checks pass. No builds, paid calls, commits, pushes, deployments, dependencies or agents. Docs-lane implementation sentinel restored; runtime acceptance remains unclaimed.


## Final core ops synchronization (2026-12-09)

Read authoritative core docs/INTERPRET_CORE_NOTES.md, current policy/providers/types/media/worker source and runner. Ops now documents ALLTERNIT_INTERPRET_TICKET_SECRET (server-only >=32 bytes), purpose/UUID/principal HMAC replay, secret stability and rotation invalidation/fresh-resource gate. Listed actual private R2 variables and current OpenRouter settings without credential values. Updated draft Responses/GPT-4.1 wording to implemented Chat Completions and pinned openai/gpt-4o-2024-11-20; updated actual Azure WAV format, media audio-interval CLI, decoder concurrency/deadlines, migration 183 and wallet hold/refund internals. Provider availability and acceptance remain unverified.

Documented conservative high-detail image accounting 85+170*16=2805 tokens per <=2048px normalized image, plus framing and all text/transcript/metadata; actual capability framesPerVideo=6 versus frozen wire maximum24. Combined selection preflight and exact assembled prompt reject above24k input/2k output BEFORE paid dispatch, with no silent selected-frame drops. User/API guide distinguish current six-frame policy from wire bound. Refreshed copied canonical TS snapshot exactly; its 24-frame maximum remains unchanged by lower server capability.

Documented ownerless exact-key upload tombstones, minute-by-minute re-delete through one hour (15-minute signed PUT TTL plus >=45-minute grace), and clearing only on successful post-window deletion. Storage failure retains cleanup key; account/session removal cannot erase cleanup obligations. Seven-day denial tombstone GC requires clear cleanup key. Added fault/late-PUT/storage/secret/model-accounting rollout checks and retained pending retention, commercial, language and physical evidence gates. No claim of immediate deletion during storage/provider outage.

Root handoff: sync the completed docs/map/notes/sentinel changes into integration. Current core notes supersede the old architecture draft's internal adapter choices; public wire shapes remain frozen. No runtime files, provider credentials or settings were changed here.

Final ops sync permitted checks:

```text
python3 surfaces/docs/scripts/check_links.py
checked 896 nav entries, 884 pages: 0 problem(s)
python3.11 scripts/dependency-map.py --ai ../allternit-ai-interpret --validate
Valid: 35 products, 203 features, 27 journeys, 1816 components, 10230 relationships, 22931 files.
```

Docs lane complete and ready for root integration re-sync. No builds, tests, commits, pushes, deployments, paid calls or agents. Runtime/provider/physical rollout acceptance remains pending as documented.
