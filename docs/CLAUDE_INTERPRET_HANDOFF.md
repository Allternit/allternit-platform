# Surface Matrix

All BUILD rows remain open until verified on their actual surface. This is an implementation takeover, not permission to call source-only work finished.

| Surface | Plan | Verified state at transfer | Remaining acceptance |
|---|---|---|---|
| Backend | BUILD | Interpretation/agency source and tests written; Rust and database tests unrun | Compile, isolated migration, positive/negative auth, money, retention, media and live transport |
| Desktop | BUILD | Shared source typechecked only | Packaged runtime, existing voice/model startup, all customer/staff flows |
| ai.allternit.com desktop | BUILD | Shared app typecheck passed; landing/start/desk source | Real account/service, browser flow, error recovery, billing and source review |
| ai.allternit.com phone | BUILD | Responsive source only | Real phone layout, touch/accessibility, account and audio lifecycle |
| m.allternit.com PWA | BUILD | Same shared source only | PWA visibility/background/reconnect, audio routes and release verification |
| iOS | BUILD | Simulator Debug build8 passed; earlier build7 Home/entry/Close observed | Authenticated live conversation, photo-to-spoken-Somali, human room, physical device/headsets and final visual QA |
| Android | BUILD | Native media/text/correction source; human audio opens browser | Compile/device verification; finish native human audio rather than treating browser fallback as full native parity |
| Gizzi CLI/TUI | BUILD | Interpretation/agency commands and attached-media tool source | Compile and real scoped session/document/recovery/staff commands; external MCP/plugin still missing |
| Platform console | BUILD | Agency policy/staff/vocabulary/budget controls source | Compile/browser, real active-org role enforcement, accounting and revocation |
| User/dev/operator docs | BUILD | Docs link checker passed | Match the final verified implementation and close gaps in the same change |

# Claude takeover — finish Allternit Interpret

Eoj's latest instruction: “lets work on the not done items then because this wont work give me a hand off to claude to finish.” He wants the remaining implementation and real demonstration finished. Do not respond with another general roadmap or merely create more planning documents. Work on the existing code, fix integration failures, and produce real evidence. This transfer does not claim that the product already works.

## Start here: preserve work, then reconcile current main

Two authoritative dirty source trees hold all implementation work:

| Repository | Path | Branch | Current HEAD/base | Behind last-fetched origin/main |
|---|---|---|---|---|
| Platform/backend/native/CLI/console/docs | /Users/joe/Desktop/allternit-workspace/allternit-interpret-core | factory/interpret-core | 75b435f5cbec4d8233ed59c2e840d8b06a324b20 | 17 commits |
| Shared Desktop/web/phone/PWA | /Users/joe/Desktop/allternit-workspace/allternit-ai-interpret | factory/interpret-web | 228961bebb5753067dc6d298a833939d89ddd4e8 | 421 commits |

These counts are against the locally fetched remote refs at handoff, not a new network fetch. **The web tree is substantially stale.** Check current main for overlapping work before adding features or trusting earlier checks. Preserve all uncommitted source first. Reconcile the candidate with fresh main in isolated checkouts if needed; port selective changes and settle conflicts rather than overwriting current auth, voice, billing or shell behavior. Do not discard either dirty tree or apply old lane exports over the current integration. You are not alone in the workspace; preserve unrelated edits and other agents' work.

Durable backup files:

- /Users/joe/Desktop/Allternit/Research/live-interpretation/implementation-review/patches/platform.patch — 102 manifested product/contract files.
- Same directory: platform-manifest.json, web.patch and web-manifest.json — 35 shared-app files.
- Both patch SHA-256 values and every manifested source hash matched the dirty worktrees at this transfer. See implementation-review/CLAUDE_TRANSFER_VERIFICATION.json for exact heads/counts/check time.
- Factory-injected AGENTS.md changes, LANES.md and this internal handoff are **not product changes to publish**. Never `git add .` across these trees. Stage only reviewed owned files.
- Earlier lane trees (allternit-interpret-ios, -android, -support) are historical. The core tree above is authoritative. READY sentinels describe earlier lane source handoffs, not completed product acceptance.

## Product decisions already settled

- Interpret is optional inside Allternit's existing voice controls: waveform → Talk to Allternit / Interpret. **Do not restore a Home card, prominent Home promotion, or a new main rail tab.** Eoj rejected that UX.
- Dedicated Interpret experience after selection: speak, show a photo/screenshot/document/video, hear faithful translation, ask a spoken follow-up, retain the source, and optionally choose a distinct plain-language explanation.
- Low-literacy users must not configure models or disclose literacy difficulties. Use understandable voice-first controls, clear spoken/readable states, accessible tap targets and reviewed language copy.
- Languages in scope: English, Somali, Amharic, Oromo, Arabic and Spanish. Evaluate each direction and variety separately; ask about Maay. Do not substitute Amharic for Oromo or count catalog entries as quality evidence.
- Twin Cities agency-led pilot. Surad is a researched prospect, not a customer/partner. Minnesota Language Bridge and SCRS are alternatives/community leads. No interpreter is assigned and nobody was contacted.
- Human review/correction/takeover and organization policy matter. The current source is not just a personal translation widget.
- Do not use the separate “Interpret Preview” mockup app as proof the real Allternit product works. Mockup recordings contain fictional outputs and unmeasured waits. Preserve the approved design intent, then verify the real app.

## Honest current state

What exists in source:

1. Managed Cloud API interpretation sessions, independent A/B track directions/epochs, PCM/WebSocket and HTTP paths, media contexts, speech/caption events, idempotency/recovery, strict wallet reservations/refunds and bounded retention.
2. Candidate text/vision, Azure speech and Oromo Addis adapters. Azure REST recognition buffers until an utterance boundary; independent capture/playback is **not evidence of low-latency incremental duplex translation**. Review the actual pipeline against the requested experience.
3. Bounded JPEG/PNG/WebP and video; additive PDF (20MiB/four pages via isolated Poppler runner) and retained UTF-8 text (8,000bytes), original-source views and PDF page evidence.
4. A registered agency backend extension: verified org/member roles, immutable sponsor/controller/source-owner separation, budget/policy, declared staff language directions, terminology, consented queue/assignment, immutable corrections and LiveKit human rooms. This newer ~1,100-line agency module has not been compiled, exercised or independently security-reviewed.
5. Shared web /interpret landing, /interpret/start and /interpret/desk; request/consent/audio controls and review/correction desk. Existing account billing links, not a new paid Interpret SKU or entitlement implementation.
6. Native iOS source using its existing LiveKit dependency. Android currently pauses native AI and opens the same-account browser for human help. That is a labeled fallback, not finished native human-audio parity.
7. Console staff/policy/vocabulary/cap controls; CLI agency/request/claim/complete and media commands; earlier Desktop/Gizzi model startup safeguards.
8. Sign-in/up relative return-URL hardening with regression source. The shared app typecheck passes; the new regression test has not run.

Still absent/unverified:

- Real live interpreted conversation, photo-to-spoken-Somali and retained spoken follow-up against an authenticated configured service.
- Cloud API/Rust compilation; isolated PostgreSQL migration and auth/security/billing/deletion tests; Android, CLI and console compilation/runtime.
- Measured phrase delay, simultaneous capture/playback, echo suppression, queue age/backlog, interrupt/reconnect/background and physical AirPods/Bluetooth behavior.
- Actual staffed agency request, positive Clerk-org membership cases, authorized source review/correction and real room end/revocation/recovery.
- Unauthenticated sponsor-funded guest admission. Guest tables/types are placeholders; no usable guest endpoint or guest transport exists.
- Packaged external Interpret plugin, scoped MCP server/App and account-linking/distribution. The narrow Gizzi media tool is not that product.
- Completed acquisition/trial/entitlement/usage/checkout/failure/cancellation acceptance. No Interpret trial, price or commercial grant was approved.
- Fluent-speaker language validation, native-copy review, buyer/pilot commitment, real measurements/costs, agreed support/retention/region/staffing and investor-ready demonstration.

## First execution work — make the real demonstration possible

1. Read the applicable current instructions and source, preserve the candidate, reconcile both repos with main, and audit migration numbering against current main AND open PRs. Migration183 is uncommitted/unapplied; do not overwrite a deployed migration or assume the number is free. Update include_str references/tests if renumbered.
2. Review the new agency/media/auth/funding code before enabling it. Fix confirmed defects rather than carrying them into a demo. Positive and negative tenant/role tests are required; an API-key spoof rejection alone does not establish correct Clerk membership behavior.
3. Finish build-train integration under the standing workflow. Coding sessions prepare source/checks and permitted Simulator builds; the train owns heavy compilation/tests. If publication approval is needed, prepare the exact reviewed files and draft PR/train cards first, then ask for that specific approval. Do not use the train rule as a reason to stop at a checklist.
4. Inspect existing provider/storage/media/LiveKit configuration through approved operator paths without printing secrets. Determine actual missing prerequisites and propose exact bounded changes and paid-test cost before any spend. Keep unconfigured/unverified states honest. No fake readiness IDs, automatic model fallbacks, seeded partner names or invented results.
5. Run a controlled, authenticated real journey with fictional material: two people in English/Somali; photo/PDF letter → faithful Read → saved speech → separate Explain → spoken follow-up; consented review → assigned human → correction → human audio → room close/AI recovery. Include network failure and account switching. Record the real behavior and exact source/build identity.
6. Finish and verify each surface row. Review phone, reduced motion, accessibility, empty/loading/error states and the actual entrance/exit against the approved mockup. Physical headsets require real hardware; Simulator UI is insufficient. Ask Eoj only for concrete physical actions that cannot be completed autonomously, with a prepared test protocol.
7. Use the pilot package for agency discovery, recruitment and measurement. Record external pending decisions honestly; do not call a draft email, synthetic report or a potential buyer a completed pilot. Price only after measured costs and willingness to pay exist.

Prioritize a verified English/Somali end-to-end demonstration without dropping the other required language directions or product surfaces. Do not quietly redefine the objective to a UI shell, PDF import or a personal-only translation app.

## Files to read and own

Backend/core:
- cmd/allternit-cloud-api/src/interpret/{agency,routes,store,worker,transport,media,providers,policy,types,tests}.rs
- cmd/allternit-cloud-api/src/routes/{files,livekit_admin}.rs
- cmd/allternit-cloud-api/src/services/{account_erase,r2}.rs
- cmd/allternit-cloud-api/migrations_pg/183_interpret_managed_contract.sql
- cmd/allternit-cloud-api/tools/interpret-media-runner.py
- docs/INTERPRET_CONTRACT_V1.ts and INTERPRET_AGENCY_CONTRACT.ts; the older prose contract has historical design text, so inspect the current code and additive guides rather than copying obsolete provider assumptions.
- docs/INTERPRET_CORE_PEER_AUDIT.md describes eight earlier-foundation bugs and fixes; it is not a peer audit of the later agency extension.

Clients:
- Web src/lib/interpret/, src/views/interpret/, src/pages/Interpret{Landing,Start,Desk}Page.tsx, src/routes.tsx, src/pages/Sign{In,Up}Page.tsx and src/lib/auth-relative-redirect*.
- iOS surfaces/allternit-mobile/ios/Features/Interpret/, composer voice menu, share extension and InterpretShareInbox.
- Android feature/shell/.../interpret/, Composer.kt, WorkspaceShell.kt and manifest/share handling.
- Console surfaces/platform.allternit.com/src/pages/console/analytics/Interpret{Page,AgencyPanel}.tsx and src/lib/interpret* plus hosted API client.
- Gizzi cmd/gizzi-code/src/runtime/interpret/, src/cli/commands/interpret.ts and attached-media tool. Earlier model-server/desktop voice fixes are in the existing manifests; retain and verify their callers too.
- User/API/operator guides surfaces/docs/{guides,api,operations}/interpret.mdx; dependency-map features/runtime links.

## High-risk checks to perform, not assumed bugs or passing tests

- Separate payer, active controller, source uploader and recipient. Reject org spoofing/API-key privilege expansion; test current membership, staff removal, org switching and pending mutation races.
- shareSources=false must hide historical transcripts/documents/corrections, including original-media routes. Reassignment, cancellation, expiry, deletion and account removal must revoke future reads. Test concurrent reads and room grants.
- Human entry must stop stale AI capture/output on BOTH sides, including when the WebSocket is revoked before its session.updated event can be delivered. No already-spoken text is silently rewritten by corrections. Verify what the user hears when a correction is issued; current saved speech remains the AI original.
- Room token expiry limits joining, not ongoing connections. Prove actual room deletion/retry, staff/account revoke and service disable behavior. Cleanup must work with new-admission flag off; deletion must not report completion while related audio rooms remain active.
- Audit transport/human/support cost accounting, not only model debits. Owner/agency reservations, strict caps, uncertain outcomes, cancellation and reconnect cannot double-charge or incorrectly refund dispatched work.
- Review isolated PDF/video decoding, actual page/frame/timestamp evidence, encrypted/oversized/malformed input, source ownership and retained media deletion. Poppler is not installed/validated by this task.
- Fresh main may have changed billing/auth/shell/audio contracts. Existing billing links do not establish Interpret entitlements, sponsored guest limits or subscription correctness.
- Near-instant full duplex needs phrase commits and bounded lag under overlap, not just a fast initial sound or independent microphones. Initial targets only: captions500ms p50; translated audio1.5s p50/3s p95 after stable phrase, plus onset lag and oldest backlog. These are NOT measured results.

## Evidence already available — do not overstate it

Research root: /Users/joe/Desktop/Allternit/Research/live-interpretation/

- implementation-review/ios-sim/build-8.log: BUILD SUCCEEDED; snapshot-8.json matches21 source inputs at transfer. Build8 was installed on iPhone17Pro Simulator UUID1E73576C-0D36-4AA9-B29A-7E130D1CFCFC, bundle com.allternit.mobile.
- Build7 normal Home → waveform choices → unavailable Interpret → Close was observed in Device Hub. The unavailable DEBUG fixture does not exercise providers, documents, agency staff or a human room. Earlier voice-entry/entry.mp4 verifies placement only; old native-ui/Home-card clips show rejected UX.
- Shared-app pnpm typecheck passed, including the final auth-return helper. A temporary symlink used the existing sibling allternit-ai/node_modules; it was removed. No dependencies were installed. Recheck on reconciled current main.
- Docs checker:896 nav entries,884 pages,0 problems. Dependency map validated; final helper-only files came after that graph count. Rerun against your final candidate.
- Seven offline evaluator regression tests passed on explicitly synthetic data. pilot/evaluation.report.json is correctly blocked with no actual sessions, reviewer evidence or complete costs. It cannot certify consent, fluency or safety.
- Rust formatting/parser checks passed. Rust tests were written but never compiled or run. Neither fact implies backend correctness.
- No git commits/pushes/PRs/merge/deploy, paid provider requests, account creation, terms acceptance, outreach, reviewer booking or financial commitments occurred.

## Simulator and resource notes

Scratch: /Users/joe/Desktop/allternit-workspace/allternit-interpret-sim (historical preview build source). The owned .derived cache was removed after build8 installation. Do not point xcodebuild at a missing cache and assume it is warm. Read workspace Simulator/build guidance and seed permitted warm dependencies safely if rebuilding. No active build or recording was left running by this task. Native UI on this Xcode is “Device Hub” (com.apple.dt.Devices).

The old build command, if needed after preparing a valid scratch snapshot, was Simulator-only Debug, schemeAllternit, -destination 'platform=iOS Simulator,id=1E73576C-0D36-4AA9-B29A-7E130D1CFCFC', -derivedDataPath .derived, -jobs4, CODE_SIGNING_ALLOWED=NO. SDK27.2 built for the iOS26.4 Simulator runtime. Do not use this as device/signing/release permission. Existing -sample-workspace -shell-mode home -mode chat arguments are DEBUG navigation fixtures only.

Preserve real account data and other sessions. Never delete shared targets, another worktree or someone else's processes. Clean your owned output after verification; retain dirty source and evidence until landed.

## Pilot and business continuation

All files are in the research root's pilot/ directory:

- README.md: live demo script and five-step evidence ledger.
- outreach.md: exact **unsent** Surad email to surad@suradinterpreting.com; it says development-stage discovery, not validated product results. No send approval was received. Reconfirm public contact before an approved send.
- protocol.md: proposed tests, two independent fluent reviewers per sample, critical-error blocks and explicit uncertainty.
- fixture-letter.svg: fictional name/reference/date/time/room and negation, no real customer information.
- reviews.csv, measurements.csv, costs.csv: empty evidence templates.
- evaluate.py, test_evaluate.py, evaluation.empty.json and evaluation.report.json: offline reporting only; synthetic data never becomes pilot evidence. It counts session wall-clock duration once and requires STT/translation/TTS/transport/storage/human/support cost evidence.
- offer.md: unpriced agency package and cost-based worksheet; no approved trial, allowance or charge.
- ../PILOT-PROSPECTS.md: sourced prospect shortlist. No prospect is a partner or an available interpreter.

The five business outcomes Eoj requested are: (1) working demonstration; (2) show the agency and learn its workflow; (3) agreed controlled evaluation with actual reviewers/consent/terms; (4) measured accuracy/speed/backlog/cost; (5) an approved paid agency offer with real billing behavior. None is complete just because its paperwork exists.

## Instructions and authorization

Read /Users/joe/Desktop/allternit-workspace/AGENTS.md, applicable repo instructions and /Users/joe/.codex/build-offload.md. Read Libraries.dev before React UI and ui-motion before transitions; keep existing design/accessibility and frame-review real motion. Use the Allternit Brain guidance for business/product claims.

Eoj authorizes continued implementation and completion work. There is no explicit approval yet for commits/pushes, merging, deployment, paid calls, real Stripe writes, exact outreach, contracting or sensitive customer-data processing. Follow the actual current rules and ask only when the next concrete gated action is ready. Do not ask him again to choose the already-settled voice-controls entry, languages, location or overall product concept.

If you delegate further, use Allternit Factory and the agent-orchestrator workflow. The legacy ~/.agent-orchestrator/ORCHESTRATOR.md path is absent; the installed skill points to ~/.allternit/factory/ORCHESTRATOR.md. Do not use Terminal keystrokes or Ctrl-C to drive agents. Prior DAG dag_594708/root n_1700 and UX node n_9942/wih_4923 were left unfinished; verify current Factory state before reusing them. Do not count historical READY sentinels as completion.

This handoff is internal and intentionally outside the product patch manifests. Do not commit/publish its company research paths or local task metadata as product documentation.

## Required completion report

Start with each surface's actual status. Link the real demo recording, exact source/build identity, executed checks, per-direction reviewer evidence and measured costs. Identify any remaining external approval/input specifically. Do not say “production ready,” “full duplex,” “all six languages supported,” “pilot secured,” or “done1–5” unless the relevant evidence exists. No substitute plan or polished unavailable screen counts as the requested demonstration.

## What this can break

The last dependency-map impact output is included below. It is a floor, not a current-main validation. Rerun after reconciliation and any route/contract changes.

```text
Impact of allternit/cmd/allternit-cloud-api/src/interpret
  Part of: Allternit Cloud API (allternit-cloud-api), Allternit Platform API (v1)
  Features: A2A v1.0 public edge, contacts and peer-agent policy [building], Attention alerts (no silent failures) [building], Authority kernel and model shell [building], Background tasks pane [building], Bots operate real phones [live], Cloud computers on paid plans [live], Cloud phones in Phone Link [building], Code mode cloud environments [building], Company admin (admin.allternit.com) [building], Cloud computer backups and restore points [live], Connect kit and day-one setup (one Connections page, four status words) [building], Files drive: every Allternit computer as a location in Files, Finder, Explorer, Linux, the web Files tab and gizzi files [building], Picker catalog [building], Gizzi Code work views (decisions, PR checks, projects, routines, computers, artifact share) [building], Inbox approvals [building], Interpret: read, translate and explain shared material [building], Mail triage (needs you / can wait) [live], Allternit Meetings (Gizzi joins Meet, Zoom and Teams calls) [building], Notification quiet hours [building], Open models (open lane) and refusal handoff [building], Run a model on your phone (model host relay) [building], Review and sign [building], Runtime and brain selector (ready runtimes only, Set up more, thinking per model) [building], Setup checklist [live], Start anywhere [building], Team roster of teammates' live sessions [building], Usage, credits and spend limits [live]
  Journeys: Get a cloud computer with a paid plan (step 2), Show material and ask about it in your language (step 4)
  Shipped surfaces reached: ai.allternit.com, Allternit Android app (Google Play), Allternit Desktop app, gizzi CLI (brew, npm), Allternit iPhone app (App Store), platform.allternit.com, m.allternit.com PWA
  Products reached: 30 (through shared code; Part of is the direct list)
  Could be affected: 938 components (run without --summary for the list)

Impact of allternit-ai/src/pages/InterpretDeskPage.tsx
  Part of: ai.allternit.com, Allternit Desktop
  Features: Agency Kernel configuration [live], Customize directory (skills, connectors, plugins) with the A://TERNIT OFFICIAL shelf, Add from Git, Import an agent, and per-bot Capabilities [live], Desktop pets and animated avatars (Petdex standard) [building], Files drive: every Allternit computer as a location in Files, Finder, Explorer, Linux, the web Files tab and gizzi files [building], Freeweights in the apps (catalog, verified pulls, verification labels) [building], iPhone system surfaces: notification buttons, Live Activities, widget, controls, Shortcuts, share, pause all bots, text-message drafts [building], MCP Apps and events [live], Allternit Meetings (Gizzi joins Meet, Zoom and Teams calls) [building], Sign in with Allternit (OAuth apps) [building], Self-Hosted Agents server (customer-run, no calls to Allternit) [live], Share a thread by link [building], Sign-in screen [live], System drawer (developer tool: Needs you, Bots, Workspace, Running, Problems) [building], Waiting games (Play in the message box) [building]
  Shipped surfaces reached: ai.allternit.com, Allternit Android app (Google Play), Allternit Desktop app, gizzi CLI (brew, npm), Allternit iPhone app (App Store), platform.allternit.com, m.allternit.com PWA
  Products reached: 30 (through shared code; Part of is the direct list)
  Could be affected: 928 components (run without --summary for the list)

```
