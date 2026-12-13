# Projects takeover — P2 spaces backend

Date: 2026-12-08. Node requested: `dag_631506/n_2596`.
Checkout: `feat/projects-redesign-p2-spaces`, based on HEAD `1dc20f1223c5c6a63d3b5b2c28f374ca3bc2adf7`.

Status: assigned backend source work completed for coordinator review; uncommitted, unbuilt and untested. The sentinel records completion of this restricted takeover pass, not integration or production acceptance.

## Ownership and preserved state

Read PROJECTS_TAKEOVER_TASK.md, PROJECTS_TAKEOVER_MAP.md, PROJECTS_CONTRACT.md, PROJECTS_HANDOFF.md, the original common brief, CONTRACT section 2 and draft panel G. Applied the takeover overrides instead of the old finishing steps. No UI or other lane's source was edited. No artifact page or external message was sent. No dependencies installed, builds, typechecks, test suites, dev servers, commits, pushes, PRs, merges, deployments or worktree cleanup performed.

The first status inspection already showed AGENTS.md modified (+20), the cloud router/auth/artifact/erasure wiring modified, and migration 181 plus spaces.rs untracked. All were preserved. AGENTS.md's diff is a self-described Factory-managed `allternit:bot` block for `worker@pr-takeover-spaces`, with role, context-pack and autonomy instructions. This identifies the block's apparent provenance; this session did not create, edit or revert it. Shared contract/handoff/task/map files were not edited. The existing unrelated .steering/checkpoint.md was left untouched; these notes serve as this lane's checkpoint.

Factory bookkeeping: `gizzi workspace node list --dag dag_631506 --json` returned `{"nodes":[]}`. Attempting the requested claim with `gizzi workspace node claim dag_631506/n_2596 --json` returned `not_found: node not found`. No replacement DAG/node was created, and no DAG completion is claimed. Coordinator must reconcile the requested node with the engine/workspace that contains it.

## Backend changes

- Retained the interrupted additive PostgreSQL migration `cmd/allternit-cloud-api/migrations_pg/181_spaces.sql`: spaces, members, folders and placements, indexes and cascade behavior. Private is implicit (`id: "private"`), with no space row. Cloud-api is the account boundary: G6 authenticates Clerk org claims or the paired runtime's stored org through account_projects/member, and stores account project summaries/project_listings here. There is no local org-membership table to make authoritative on each computer.
- Retained spaces routes, cloud router/startup wiring, artifact read-only access grant and account-erasure cleanup. Spaces remain server-accessible regardless of the client beta flag. Team reads enforce membership; space rename/delete and all member changes require owner role. Members cannot remove themselves; the maker cannot be demoted or removed.
- Added transaction-held space-row locks for team writes: membership changes, rename/delete, item placement, folder mutations and computer summary refresh. Membership is rechecked after acquiring the lock, serializing those writes against removal/deletion. Member removal returns their placements to private.
- Cloud project shelves now read the current account_projects summary instead of stale placement snapshots. Deleted cloud projects cannot be published as computer projects. UUID placement IDs are normalized; cloud placements use the canonical stored summary rather than client summary overrides. Team covers are limited to https.
- Space deletion returns the soft-delete receipt, including a ten-second undo window and thirty-day purge date. Restore rejects an expired receipt even if the hourly purge has not run. Purge rechecks expiration when deleting, preventing an earlier selection from purging a restored/redeleted space. Immediate purge checks whether a row was actually removed. Space purge removes membership/folders/placements, not the underlying projects/artifacts; those become private. Deleting/restoring a space temporarily makes its items private/restores the shelf.
- Added `cmd/allternit-api/src/project_space.rs`, registered through tiny additions to allternit-api lib.rs/main.rs. `PUT /api/v1/projects/{project_id}/space` accepts `{space_id}`, checks the authenticated caller is the runtime's paired owner, loads an owned cowork project in a blocking DB task, then uses SignedAccountCloud to call cloud-api with the read-only title/description/instructions summary. Caller-supplied threads/files/summary fields are not forwarded. Cloud status/JSON are passed through; failures return structured errors. It does not claim a successful move or mutate local placement state when cloud is unreachable.
- Added cloud-only `PATCH /api/v1/projects/{id}/space {title,description?,instructions?}` for refreshing an existing computer summary without creating or moving a placement. The existing project_share follow_edit hook invokes the spaces refresh independently of G6 org visibility. Removed members cannot recreate a placement through this hook. Missing/private placements return 404 and are normal; refresh failures are logged. This is best effort, not a retry queue.
- Extended the existing route regression coverage for owner-only membership changes, summary refresh/revocation, canonical cloud summary edits, cloud tombstones and the restore cutoff. Tests were edited only; none were executed.

Files newly edited by this takeover: cloud-api routes/spaces.rs; allternit-api src/project_space.rs, lib.rs, main.rs and project_share.rs; these notes and the sentinel. The other cloud edits and migration were already present and were preserved.

## Actual API envelopes and contract clarifications

These are source-observed shapes, not live API verification. CONTRACT section 2 names Space and the routes but does not define most response wrappers. Clients must use the shapes below; in particular, GET spaces is not a bare array.

| Route | Actual success response |
| --- | --- |
| GET /api/v1/spaces | 200 `{spaces: [Space]}`, implicit private first |
| POST /api/v1/spaces | 201 bare `Space`; color optional, defaults to #3b82f6 |
| GET/PATCH /api/v1/spaces/{id} | 200 bare `Space` |
| DELETE /api/v1/spaces/{id} | 200 `{id,kind:"space",name,deleted_at,undo_until,purge_at}` |
| POST /api/v1/spaces/{id}/members | 200 bare updated `Space`, not `{member}`; existing account email required; role defaults to member |
| DELETE /api/v1/spaces/{id}/members/{user_id} | 200 `{space_id,user_id,removed:true}` |
| GET /api/v1/spaces/{id}/items | 200 `{items:[...]}` as specified; no cursor |
| POST /api/v1/spaces/{id}/folders | 201 folder object with `type:"folder",id,title,name,space_id,updated_at,updated_by,owner` |
| PUT /api/v1/projects/{id}/space | 200 `{id,space_id,item}` for team, `{id,space_id:"private"}` for private; no bare Project |
| PATCH /api/v1/projects/{id}/space | 200 `{id,space_id}`; additive internal refresh endpoint, not in CONTRACT |
| PUT /api/v1/artifacts/{id}/space | 200 `{id,space_id,folder_id}`; additive placement endpoint, not in CONTRACT |
| GET /api/v1/spaces/trash | 200 `{items:[TrashItem],next_cursor:null}`; spaces-specific bridge, not aggregate trash |
| POST /api/v1/trash/space/{id}/restore | 200 `{id,kind:"space"}` |
| DELETE /api/v1/trash/space/{id} | 200 `{id,kind:"space",purged:true}` |

Items omit absent optional fields; updated_by is a display-name string (possibly empty), with an additional `owner:{user_id,name}`. Project items may include description/instructions/https cover/source; they contain no thread or file access. Folder filtering is an additive `folder_id` query. Extra folder PATCH/DELETE routes were preserved: maker or space owner may rename/remove a grouping, and removal keeps its artifacts loose; these are hard ungroup operations, not trash receipts. Handler errors use `{error:{code,message}}`; upstream middleware/extractor failure behavior still needs integration verification.

G6's existing org list/copy and owner project-get permissions are unchanged. Space membership grants the same *kind of read-only summary* through `/spaces/{id}/items`; it does not grant an owner-run project/thread endpoint, org-wide visibility or copy rights in a different org.

## Concrete integration gaps for the coordinator / other lanes

1. **Trash P1:** root `GET /api/v1/trash`, empty-trash and its pagination/dispatch must include spaces. This lane exports `spaces::trash_items(db,user)` and serves individual restore/purge plus `/spaces/trash`; it does not modify the other lane's aggregate implementation. Individual spaces trash URLs live on cloud-api; a local trash client needs authenticated forwarding or cloud dispatch. Reconcile explicit `/trash/space/:id` routes with any generic `/trash/:kind/:id` dispatcher when composing routers.
2. **Project/artifact deletion P1:** runtime computer summaries have no cloud existence check and remain until their placement is removed. Wire local soft-delete/restore/purge to hide/remove/restore the computer placement in the aggregate trash integration, including offline/retry behavior. Cloud project tombstones are already hidden here. When P1 introduces local project/artifact deleted_at columns, add the corresponding filters to the runtime summary load and spaces artifact list/place/access queries in the integrated version. This lane did not invent columns owned by P1 or edit its deletion handlers.
3. **Client routing and private items:** only project placement has a new local runtime proxy. Space CRUD/members/items/folders and artifact placement are cloud-api routes. If a client points its spaces service at the runtime `/api/v1/spaces`, it will get 404: use its authenticated cloud transport or add a paired-owner-checked proxy in the integration lane. `/spaces/private/items` lists private cloud projects and cloud artifacts/folders, not the runtime's private cowork projects. Client/integration code must merge local projects and exclude those placed on a live team shelf; the endpoint is not a complete local inventory. This pass did not change that interrupted boundary.
4. **Client flags/UI/native:** default-OFF Spaces Labs switch, Beta labeling, `{spaces}` normalization, selection, cards, member/folder controls and errors remain the active client/native lanes' responsibility. Local placement currently sends title/description/instructions only; mode/color/waiting_count are optional and absent on that path. The cloud direct-placement endpoint supports those fields. UI should not assume them.
5. **Refresh durability:** the computer edit hook is best effort and has no persistent retry/reconciliation. A failed refresh can leave an older summary until another edit or placement succeeds; no live shared threads are provided. Reconcile offline deletes/restores and retries together in the integration lane rather than implying durable sync.
6. **Drive P3:** space mount target authorization must consult live space membership, including revocation/deletion. This lane does not edit Drive source or use Google scopes/paid services.
7. **Migration coordination:** kept interrupted number 181. The cached origin/main tree inspected here ends at cloud migration 172, but no fetch/open-PR audit was performed and remote freshness is not claimed. Recheck current main AND active P1/P3 migrations before integration; renumber the migration and its source/test references if necessary. No migration was applied. Existing deploy-contabo.sh enumerates migrations_pg files; validate it in the authorized integration/release pass.
8. **Bounds:** item queries cap projects/artifacts at 500 each, folders at 200; spaces trash caps at 200 with null cursor. Aggregate trash must supply real cursor behavior and avoid silently dropping older spaces. Feature/docs/dependency-map integration remains coordinator-owned, as requested; this lane did not edit those shared files.

## Verification evidence and suggested authorized follow-up

Performed: source/route/caller inspection; checked router nesting (`project_space_router` is within v1_routes mounted at /api/v1); inspected G6 auth/summary and account erase; `git diff --check` passed. Whitespace inspection includes the new untracked source/migration/notes, which git diff otherwise omits. AGENTS.md remains the original +20-line managed block. No functional, compile, migration or production claim follows from these checks.

When explicitly authorized, use the build train to compile the affected Rust crates, apply/reapply migration 181 on isolated PostgreSQL, run the spaces regression cases with their schema-per-test pool, and exercise the composed router for overlaps. Add concurrency coverage for member removal versus placement/folder changes and restore versus purge. Verify paired-owner mismatch, non-owner project placement, cloud-unreachable errors and malformed bodies through the runtime bridge. Exercise real Clerk sessions and signed runtimes with member/stranger/owner accounts; confirm artifact members have View only and cannot write. Test P1 trash list/restore/empty/purge and deletion propagation together, then verify client/native Beta off/on and all response envelopes. Until that pass succeeds, this remains source prepared for integration.
