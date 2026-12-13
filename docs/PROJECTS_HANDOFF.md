# Projects redesign from Eoj's reference shots (12-07)

Source: ~/Downloads/Projects Redesign (12 images + 2 videos: Claude Projects beta threads pane, team spaces, settings, mounted Google Drive, delete pill).
Page: https://artifacts.allternit.com/Projects-redesign-from-the-reference-sho.html (draft.md here; re-render with am render --replace).

Current state (2026-12-08): BUILD IN PROGRESS, interrupted by Claude rate limit and resumed by Codex at Eoj’s request. No production deployment. The historical design rounds below are superseded by the approved picks and takeover notes at the end. No picks remain open for the approved H2, shared delete, and Spaces beta scope.

Already on main (12-02): Al coordinator, THREAD_GROUPS, Library/Routines tabs, model pickers in Customize, G1-G6/G8 (ai #1563 #1586 #1593, platform #3464 #3494 #3514).
Gaps the mockups cover: question-first thread rows, full-window thread, Al status table, Artifacts strip, Group/Sort/Show menu (+ web "Created" sort), settings dialog (General/Memory/Environment/Usage/Advanced, continue on limit reset), team spaces, Drive mount in Library, delete pill with undo.
Next after picks: planner subagent writes the build plan with the Surface Matrix.


## Round 2 — Eoj's answers 12-08 (his words, recorded as given)
- **Project page:** keep today's tab card + project pad ("we did good with that"), hybrid in the split (Al left / threads right) and its look. Mockup C offers H1 (pad on top, Al below, threads right; fold pad) vs H2 (card tabs Al·Pad·List). **Which hybrid = OPEN.**
- **Spaces:** "don't know about spaces in the shell rail yet, not understanding it to add it" → PARKED, not in this build. Page panel G explains it in plain words. Do not build.
- **Delete:** the pattern is for EVERY delete pill/option in the UI, not just projects. Keep hold-to-delete (HoldToConfirm / RailHoldDelete) and hybrid it with the new one: hold = confirm → Deleting → "Deleted · Undo" 10 s → Restoring. Can't-undo items (API keys, account, wipes) = hold only. **After-undo destination (Recently deleted 30 d vs gone) = OPEN.**
- **Google Drive:** Eoj asked "only in projects?" and "do it right, really mount it with backend code, context and files connected". Answer on page: connect once on the account; mount a folder into project / bot / computer (~/Google Drive via Files drive) / Library; composer "+ Drive file"; gizzi files + /context. Backend: own Google OAuth, sync worker on the Drive changes feed, text extraction + index in user's storage, mount records, drive search/read tools. **OPEN:** Google scope (drive.readonly + Google security review vs drive.file + picker) and mount places (everywhere vs projects+Library).
- **Artifacts strip:** still OPEN (no answer).
- Code facts: 24 files already use HoldToConfirm/RailHoldDelete, 7 dialog deletes, 2 browser confirm(), ~70 one-tap deletes; no soft delete/restore endpoints; Drive = Composio connector only (search/list/read), nothing mounted; project context files are server-side only for bot projects (/api/v1/cowork/projects/:id/files), other modes per device.
- Page: https://artifacts.allternit.com/Projects-redesign-from-the-reference-sho.html (v-latest 12-08 00:37, steer tag #742a11). Draft: draft.md here.
- Next: when the 5 open picks arrive → planner subagent writes the plan with Surface Matrix (Desktop, web+phone, PWA, iOS, Android, Gizzi, backend, docs). No build before approval.

## Round 2 picks — Eoj 12-08 ("1. h2, the rest use ur suggestions")
1. Project page = **H2**: tab card holds Al · Pad · List tabs; threads pane on the right (open by default); thread can fill the window.
2. Artifacts strip = **top of the Threads pane**, with a Show switch in the filter menu.
3. After the 10 s Undo = **Recently deleted for 30 days, then gone** (needs purge job).
4. Google permission = **whole Drive, read-only** (drive.readonly; needs Google's security review).
5. Drive mounts = **everywhere**: project, bot, computer, Library (+ composer "+ Drive file", gizzi files / /context).
Spaces: parked (not built). Next: planner plan + Surface Matrix → Eoj approval → build.
6. **Spaces = BETA** (Eoj 12-08 "we can add spaces as a beta"): Private + team spaces per mockup (draft panel G), behind a beta switch (off by default, "Beta" label), built on G6; production-grade data model. Replaces "parked". Sent to the planner.

## BUILD started 12-08 (Eoj: "you don't need 70k tokens for a plan. build this now")
- Planner stopped. Contract: CONTRACT.md (trash, spaces beta, Drive, page) with the Surface Matrix. Lane rules: BRIEF-common.md.
- Google Drive: drive.readonly = restricted scope → yearly CASA security assessment (Tier 2 was $540/yr in 2024, price unconfirmed for 2026) → it COSTS, so per Eoj we build the zero-cost paths: (1) Google Drive for desktop folder on the user's own computer via Files drive, (2) Google Picker with non-sensitive drive.file (free brand verification). drive.readonly stays a later option if Eoj pays.
- Wave 1 (running): P1 trash backend, P2 spaces backend, P3 Drive backend, W1 project page H2, W2a DeleteAction + Recently deleted + shell/components deletes.
- Wave 2 (after wave 1 contracts push): W2b src/views deletes, W3 spaces beta UI, W5 Drive UI, P4 gizzi (tools, gizzi files, /context, gizzi trash), iOS x2, Android x2, docs.
- Eoj gate: Google Cloud project + OAuth consent + brand verification for drive.file (free) — see GOOGLE-SETUP.md. Not started.
- Settings dialog (mockup E) NOT in the build: never picked.


## Codex takeover — 2026-12-08

Eoj explicitly requested takeover of Claude session `c51d05f0-f2fe-42cd-b233-3e147e4031d0`, then said continue. Latest constraint: no payment for the Google assessment. Do not ask again about paying it or make the redesign depend on it. The quoted $540 was historical third-party assessment pricing, not a verified current Google charge.

Preserve approved H2 Al/Pad/List card and existing pad, split Threads pane, top Artifacts strip, hold-to-delete with 10-second Undo and 30-day Recently deleted, Spaces beta off by default, and mounts available across contexts. No paid Google verification or restricted OAuth scope is authorized. Existing local folders and drive.file-selected files are the proposed non-restricted sources; neither is verified working in this build. Do not advertise automatic discovery of new folder children through drive.file. No Google Cloud resources, billing, credentials or consent configuration has been changed.

Recovered five uncommitted worktrees without resetting changes:
- H2: `allternit-ai-wt-pr-w1` (Factory worker `worker@pr-takeover-page`, node n_3688).
- Shared delete: `allternit-ai-wt-pr-w2a` (coordinator review and bug fixes).
- Trash backend: `allternit-feat-projects-redesign-p1-trash` (worker `worker@pr-takeover-trash`, node n_3889).
- Spaces backend: `allternit-feat-projects-redesign-p2-spaces` (worker `worker@pr-takeover-spaces`, node n_2596).
- Drive backend: `allternit-feat-projects-redesign-p3-drive` (partial source files; no router/startup/tool integration at takeover).

Factory DAG: `dag_631506`, root `n_671`. Workers must write notes and a sentinel; a running pane is not completion evidence. Build, typecheck, dev-server, commit, push, merge and deploy restrictions remain in force. Original BRIEF-common.md finish instructions are superseded by these restrictions.

All surfaces remain required. Native iOS/Android, Gizzi, client Spaces/Drive and the remaining view deletes have not been verified or completed by the takeover. Do not label the redesign complete or live until those rows are accounted for.


### Review progress
- W1 source pass finished: H2 card/composer/thread wiring; default pane and remembered close; grouping/sort/Artifacts; phone tabs; additive Al capability handling. Worker stopped; node n_3688 closed for this source pass only.
- P2 source pass finished: Spaces membership, folder/item placement, restore cutoff and paired-owner project placement bridge. Worker stopped; node n_2596 closed for source pass only. Client UI and durable deletion/refresh reconciliation are not complete.
- W2a review corrected late-Undo races, synchronous failures, missing delete actions, disabled controls, screen-reader errors, Strict Mode mounted state, swallowed Office deletion errors, and session-card hold bypass. Client displays partial trash coverage and disables Empty for unavailable sources.
- Native compatibility: iOS retains view=al during pad decoding/encoding, and both native pad selectors present a valid Pad fallback without discarding the stored value. These edits are compatibility only, not full native H2 implementation.
- Docs: added unreleased preview guide and nav entry, linked the existing pad guide, documented supported_views, and added a building feature record. Offline docs link checker: 870 nav entries / 858 pages, 0 problems. Dependency map validation passed before native compatibility edits; no executable app verification performed.
- The optional Drive scope question was sent in this Codex conversation: keep free paths or omit Drive entirely. No response has been received at this checkpoint. Existing free-path approval remains the working scope; no paid setup or external Google action is allowed.


### Backend/engine review evidence
- P3 source pass written: runtime startup/routes, local mount discovery/index/list/search/read, read-only Files descriptors and session-scoped engine tools. No physical OS mount, no picker/OAuth implementation. Space targets fail closed with space_unavailable until membership is integrated. Not built or runtime-verified.
- Coordinator fixed session-specific Drive tools mutating the potentially cached base tool catalog; each session now receives a derived array. Drive source reads remain authenticated and may return text to agent callers; local indexing is not a promise that content never leaves the computer.
- P1 first source handoff is explicitly incomplete across all user-item families. Review rejected acceptance until local trash remains usable during cloud failure and deletion cannot hide active work. Follow-up task: allternit-feat-projects-redesign-p1-trash/docs/PROJECTS_REVIEW_FIXES_TASK.md; require PROJECTS_REVIEW_FIXES.sentinel in addition to the original source sentinel.
- Freshness: git fetch origin succeeded; platform HEAD/origin/main both 1dc20f1223. Main runtime migration max V317, cloud max172. Exact open-PR searches via GitHub connector found no V340, migration181 or V345 matches. This is not a complete audit of unpushed branches or all PR file lists.
- Dependency map revalidation after native compatibility/Drive wiring: Valid, 35 products, 193 features, 26 journeys, 1774 components, 9929 relationships. No app build/test/typecheck was run.


### Drive release acceptance is open
The follow-up static audit in P3’s PROJECTS_DRIVE_TAKEOVER_NOTES.md identifies six unresolved defects: Windows stale snippets after timestamp-preserving changes, overbroad volume discovery, unenforced parser execution/memory budget, unmount/index race, crash-retained temporary snapshots, and conditional index permission/link integrity problems. These are not proof of executed exploits. The source recovery sentinel does not close them or approve release. User’s optional scope choice is pending; no further OAuth/picker/CLI expansion or Google setup was done.


### Eoj scope approval — latest Codex message
Eoj: “approve question inputs.” The single pending scope question’s selected option was Keep only the free Drive paths. Coordinator proceeds on that basis: free local-folder and selected-file scope retained; paid Google assessment/restricted scopes excluded. Drive audit fixes are now authorized within this scope. No Google setup, billing, deployment or release acceptance follows from this preference approval.
