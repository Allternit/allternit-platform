# Projects redesign — shared contract (12-08, Eoj: "build this now")

Every lane builds against this. Backend lanes own the real routes and must keep these shapes; if a shape must change, edit this file in the same PR and say so in the PR body. Mockups: `draft.md` here (panel C project page H2, D delete, F Drive, G spaces). Picks: `HANDOFF.md` bottom.

All routes are under the allternit-api the clients already call for projects (find the real base used by `src/views/project/workspace/project-coordinator-api.ts` and `src/lib/bots/bot-project-files.ts`); cloud-api routes only where accounts/orgs live (spaces, Google tokens). JSON, snake_case, errors `{ error: { code, message } }`.

## 1. Trash: hold → Undo → Recently deleted (30 days) → purge

Undoable kinds: `project`, `thread`, `session`, `chat`, `bot`, `file`, `artifact`, `routine`, `pad_tile_template`, `space` (and any other user item with a delete route found in the sweep; add it here).
Not undoable (hold only, delete for real, unchanged): `api_key`, `compute_key`, `account`, `computer` (wipe/destroy), `voice`, `connection` (disconnect).

- Existing `DELETE` routes for undoable kinds become soft: set `deleted_at` (+ `deleted_by`), hide from every list/get (404 on get), and return
  `200 { "id", "kind", "name", "deleted_at", "undo_until", "purge_at" }` (`undo_until` = deleted_at + 10 s, `purge_at` = deleted_at + 30 days).
- `POST /api/v1/trash/{kind}/{id}/restore` → `200 { "id", "kind" }` (restores children deleted with it, e.g. a project's threads). Works any time before purge, not only within 10 s.
- `GET /api/v1/trash?kind=&cursor=` → `{ "items": [{ "id", "kind", "name", "parent": {kind,id,name}|null, "deleted_at", "purge_at" }], "next_cursor" }` (only the caller's items).
- `DELETE /api/v1/trash/{kind}/{id}` → purge now (hold, no undo). `DELETE /api/v1/trash` → empty trash (hold).
- Purge job: in-process interval task (no launchd/cron), hourly, hard-deletes rows with `deleted_at < now - 30 days` and their blobs.
- Migrations additive only (`deleted_at`, `deleted_by` columns where missing; `bb_projects`/`bb_threads` already have `deleted_at`). Next V-number above origin/main AND open PRs.

Client (allternit-ai): one `src/lib/trash/trash-client.ts` (`softDelete(kind,id)`, `restore(kind,id)`, `listTrash()`, `purge(kind,id)`), one `DeleteAction` UI in `src/components/arc/delete-action/` built on `HoldToConfirm`: states `idle → holding → deleting → undo(10 s ring) → restoring`, and `final` for not-undoable kinds (label "Hold to delete · can't be undone"). Row variant: trash icon → tap opens the hold pill in place, folds back after 5 s. `RailHoldDelete` becomes a thin wrapper of it. A "Recently deleted" view (Settings › Data and Library sidebar) lists trash with Restore and hold-to-delete-now.

## 2. Spaces (beta)

Beta switch: `spaces` flag in `src/lib/feature-flags.ts` + Settings › Labs (reuse what exists), default OFF, every surface labels it "Beta". Flag off = no visible change. Server routes always enforce membership.

- `Space { id, name, color, kind: "private"|"team", role: "owner"|"member", members: [{ user_id, name, email, avatar_url, role }], created_at }`. Each user has one implicit private space, id `"private"`.
- `GET /api/v1/spaces` · `POST /api/v1/spaces {name,color}` · `GET|PATCH|DELETE /api/v1/spaces/{id}` (DELETE = trash kind `space`, owner only)
- `POST /api/v1/spaces/{id}/members {email, role}` · `DELETE /api/v1/spaces/{id}/members/{user_id}`
- `GET /api/v1/spaces/{id}/items?type=project|artifact|folder` → `{ items: [{ type, id, title, color?, mode?, updated_at, updated_by, waiting_count? }] }`
- `PUT /api/v1/projects/{id}/space { space_id }` (`"private"` = back to private). Built on G6 visibility: a project in a team space is visible to its members; threads stay owner-run, members see the read-only summary G6 shares today (open: live shared threads).
- `POST /api/v1/spaces/{id}/folders {name}` (folder = grouping of artifacts in a space).
- Drive mounts can target a space (§3).

## 3. Google Drive mounts (no paid assessment; updated 2026-12-08)

Eoj rejected paying for a Google security assessment. No restricted scopes, paid assessment, billing setup or scope escalation is authorized. This section describes intended behavior, not verified implementation. Local folder access depends on a paired computer and readable files; Google-native pointer files are not document content. `drive.file` covers files explicitly granted to the app, not every future child of a chosen folder. Keep selected-file import distinct from automatic whole-folder sync. The redesign must work without Google setup.

Two source kinds, no restricted Google scope:
- `gdrive_local`: Google Drive for desktop's folder on the user's own paired computer (macOS `~/Library/CloudStorage/GoogleDrive-*/`, Windows the Drive letter / `%USERPROFILE%\Google Drive`). Read through the Files drive relay of that computer; index runs on that computer. Linux: Google ships no client → use `gdrive_picked`.
- `gdrive_picked`: Google Picker with the non-sensitive `drive.file` scope (our own Google OAuth app; no security assessment). User picks files (multi-select / select all in a folder). We copy, extract and index them, and re-check picked files for changes every 10 min.

Routes:
- `GET /api/v1/drive/google/config` → `{ configured, client_id, api_key, app_id }` (`configured:false` until Eoj's Google Cloud setup lands → UI shows "Coming soon" for the picker path, local path still works)
- `POST /api/v1/drive/google/connect { code, redirect_uri }` → `{ account_email }` (token encrypted at rest, cloud-api) · `DELETE /api/v1/drive/google/connect` (disconnect: removes picked mounts + copies)
- `POST /api/v1/drive/google/picked { file_ids: [] }` → `{ source_id, files: [...] }`
- `GET /api/v1/drive/sources` → `[{ id, kind, label, computer_id?, path?, account_email?, status: "signed_out"|"syncing"|"ready"|"stale"|"error", files, indexed, last_sync_at, error? }]`
- `POST /api/v1/drive/mounts { source_id, path?|file_ids?, targets: [{ kind: "project"|"bot"|"computer"|"library"|"space", id }], access: "read"|"ask_write" }` → `Mount { id, source_id, label, path, targets, access, status, files, indexed, last_sync_at }`
- `GET /api/v1/drive/mounts?target_kind=&target_id=` · `PATCH /api/v1/drive/mounts/{id}` (targets/access) · `DELETE /api/v1/drive/mounts/{id}`
- `POST /api/v1/drive/mounts/{id}/search { query, limit }` → `[{ file_id, name, path, snippet, score, modified_at }]`
- `GET /api/v1/drive/mounts/{id}/files/{file_id}/text` → `{ name, mime, text, modified_at, truncated }` (Docs→Markdown, Sheets→CSV, PDF→text, others: name + metadata only)
- Computer target: the computer exposes the mount read-only at `~/Google Drive/<label>` through the Files drive layer.

Agent tools (gizzi-code engine + MCP, so Desktop, web sessions and the CLI all get them): `drive_search({ query, mount_id? })` and `drive_read({ mount_id, file_id })`, available when the session's project, bot or space has mounts. Answers cite files (UI shows file chips). `ask_write` mounts: a write goes through the normal approval card first.

## 4. Project page (client only, no new routes)
H2: `ProjectTabCard` gets tabs Al · Pad · List (Al default; Pad/List keep today's `PadView`); Threads pane open by default on wide screens; rows show the thread's question/needs text as subtitle; Group by (Status, Date, Worker, None) / Sort by (Last update, Date created, Name) / Show (Artifacts strip, Resolved) menu, persisted per project; Artifacts strip with "New" at top of Threads pane; Al status table for "where does everything stand"; thread fill-window with list on the left. Phone: segmented Al · Pad · Threads with a waiting badge.

## Surface Matrix
| Surface | Status |
|---|---|
| Desktop | BUILD (allternit-ai: project page H2, DeleteAction everywhere, Recently deleted, spaces beta, Drive UI) |
| ai.allternit.com + phone layout | BUILD (same code, phone shapes) |
| m.allternit.com PWA | BUILD (same code; bump fabric-session CACHE_NAME if assets change) |
| iOS | BUILD (project tabs + threads, undo toast + Recently deleted, Drive mounts list + picker, spaces beta in Projects; no new rail tabs) |
| Android | BUILD (same as iOS, native Compose) |
| Gizzi Code | BUILD (`drive_search`/`drive_read` tools, `gizzi files` lists Drive mounts, `/context` adds a mount, `gizzi trash` list/restore) |
| Backend | BUILD (trash, spaces, Drive) |
| Docs | BUILD (projects page, delete + Recently deleted, spaces beta, Google Drive) |
| platform.allternit.com | N/A: no billing/account page changes (spaces live in the workspace) |


## Takeover integration clarifications — 2026-12-08

- H2 pad API: successful GET responses add `supported_views: ["pad","list","al"]`. Supporting runtimes accept and preserve `view:"al"`; unknown views remain invalid. Clients negotiate per selected runtime and retain the legacy local fallback only for runtimes that do not advertise Al.
- Spaces CRUD lives on cloud-api. GET `/api/v1/spaces` returns `{spaces:[Space]}`. Runtime `/api/v1/projects/{id}/space` is a paired-owner-checked placement proxy; it is not a proxy for every Spaces route. Space list/members/folders clients use authenticated cloud transport.
- The Spaces backend exports its own trash list and individual restore/purge endpoints. Root trash must merge/dispatch cloud-owned spaces instead of assuming SQLite owns them. P1 is implementing that bridge; it is not verified.
- Local-only delete callbacks provide delayed commit with ten-second cancellation. They do not create a thirty-day server trash record. The remaining views and native delete sweep is still required before full coverage is claimed.
- Source-review receipts: W1 notes in `allternit-ai-wt-pr-w1/docs/PROJECTS_TAKEOVER_NOTES.md`; P2 notes in `allternit-feat-projects-redesign-p2-spaces/docs/PROJECTS_TAKEOVER_NOTES.md`; W2a fixes in `allternit-ai-wt-pr-w2a/docs/PROJECTS_DELETE_TAKEOVER_NOTES.md`.

- Aggregate trash availability: the list retains available local items when cloud spaces are unavailable. It returns `coverage:{local:boolean,cloud_spaces:boolean}` and `warnings:string[]`. The UI must show the warning and disable Empty for partial coverage. Missing cloud data must not be presented as an empty full list. Individual local operations remain usable. Empty must report failure/partial completion honestly.


### Eoj scope approval — latest Codex message
Eoj: “approve question inputs.” The single pending scope question’s selected option was Keep only the free Drive paths. Coordinator proceeds on that basis: free local-folder and selected-file scope retained; paid Google assessment/restricted scopes excluded. Drive audit fixes are now authorized within this scope. No Google setup, billing, deployment or release acceptance follows from this preference approval.
