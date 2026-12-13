# Delivery recovery S6 — local handoff

DAG `dag_430510`, node `n_9435`. Based on backend core #3857; contract #3851.
Recovery instructions in `DELIVERY_S6_TASK.md` override the original publication
brief. Worktree preserved; local diff only. Implementation is **not compiled,
tested or live**. Sentinel means this local handoff is written, not train approval.

## Surface Matrix

| Surface | Program plan / actual S6 status |
|---|---|
| Desktop | BUILD, client owned by S11; shared endpoint implemented locally, client untouched/unverified |
| ai.allternit.com + phone layout | BUILD, S11/S13; shared endpoint implemented locally, client untouched/unverified |
| m.allternit.com PWA | BUILD, S11/S13; shared endpoint implemented locally, client untouched/unverified |
| iOS | BUILD, S16; shared endpoint implemented locally, native code untouched/unverified |
| Android | BUILD, S14/S15; shared endpoint implemented locally, native code untouched/unverified |
| Gizzi Code | BUILD, S9/S17; endpoint implemented locally, MCP/CLI untouched/unverified |
| Backend + routing stack | BUILD, S6 source/configuration written; requires train and deployment approval |
| Docs | BUILD, S6 operator README and these notes written; program user/API docs remain S18-owned |

No accounts, billing or public tracking page changes belong to this lane. Scope
is `routing.rs`, `deploy/routing/*` and the required recovery handoff files.
Existing AGENTS.md changes, `.codex/` and the task brief were preserved.

## Implemented

- Owner/dispatcher-only `POST /api/v2/delivery/routes/optimize` with a local
  ISO date, optional distinct active workspace truck IDs and explicit unlock.
- `ROUTING_URL`, optional forwarded `ROUTING_TOKEN`, 20-second HTTP timeout,
  redirects disabled, response-size bound and static errors without router PII.
- Per-workspace attempt admission (six/minute, including failures), tenant
  filters, operational row locks, transactional persistence, archived revisions,
  stable same-route stop IDs, assignment updates and post-commit route events.
- VROOM vehicles, rounded hundredth-unit capacities, stable integer maps saved
  privately, civil time windows, ready times, service times, pickup coordinates,
  empty item-required skills (as specified), locked vehicle steps and per-truck
  skills, full assigned/unassigned partition validation and capacity simulation.
- Removal pickups increase load at the customer and keep it until the dump.
  Loads over 85% return dump-run suggestions. Combined visits use a bounded
  two-pass assignment/grouping solve rather than independent full-solve grouping;
  details and acceptance fixtures are below.
- OSRM Minnesota MLD preparation and private VROOM Compose, restart policies,
  3 GiB combined routing memory cap, optional separately budgeted Nominatim.
  Operator README covers Tailscale, Docker forwarding ACLs, setup, refresh,
  rollback, resources and exact train scenarios. No deployment hosts were contacted.

## Coordinator review addressed: order types

The order query now joins `dl_order_types` by both type ID and workspace and
loads `type_key`. Routing explicitly handles all four S3 seed keys:

| Key | Generated kinds / VROOM meaning |
|---|---|
| delivery | pickup → delivery shipment |
| delivery_removal | pickup → delivery plus customer removal → dump shipment |
| removal_only | **only** removal → dump; no warehouse pickup or normal delivery |
| transfer | pickup → delivery/handoff, with no en-route state or tracking work |

Removal-only counts all listed items as hauled load, including unflagged legacy
items. It needs customer and dump coordinates but no order pickup location,
store or `ready_at`. Vehicle start/end still uses the warehouse. Transfer uses
its configured store/warehouse origin and the order's destination coordinates.
Missing either transfer destination coordinate returns 422 `missing_fields`;
there is no origin-substitution fallback.

Focused fixtures were added for each type, alongside the six-stop/two-truck
fixture and HTTP-edge fixture. The type fixtures also assert S3's real public
`orders::stop_effect` results rather than mocking S3 code. None were executed.

Read-only S3 completion review:

- `orders.rs::finishing_stop` treats a `removal` as order-finishing for
  `removal_only`. Its `start` sets en_route; its delivered action sets delivered.
  `run_stop_action` therefore requires proof or `no_proof_reason` for that stop.
- A `delivery_removal` removal step is completed by `delivered` without moving
  the order again; proof/removals-loaded checks run on the normal delivery.
- `dump` supports arrived/delivered, sets the stop done and does not transition
  the order, including when customer completion already delivered the order.
- Transfer pickup sets picked_up; handoff delivery sets delivered and requires
  proof/reason. `actions_for` refuses transfer start. `crew.rs::start_route`
  already filters transfer out of on-the-way holds.

**No small caller change is required to complete these generated stop kinds.**
Neither `orders.rs` nor `crew.rs` was edited. Coordinator should exercise the
full DB-backed actions in the train; the source review is not a runtime claim.

Related pre-existing S3 issue for its owner: `crew.rs::load()` currently reports
`used_units` from non-removal delivery rows only and assigns zero size to removal
rows; it does not simulate dump unloading. S6's optimizer independently simulates
those changes correctly. For agreement between `/load` and S6, the coordinator's
crew owner must accumulate pickup/delivery/removal/dump quantities in stop order
(pickup + normal, delivery - normal, removal + hauled, dump - hauled), honoring
completed/skipped stops and the API's intended current-versus-planned load. This
file is outside S6 ownership and was left intact.

## Contract amendments / interpretations requiring coordinator review

1. **Active/history-bearing route guard:** returns 409 `route_in_progress` for
   selected started/done/cancelled routes or any non-pending stop. Contract §12
   says not to resend active/done stops but does not specify the remaining
   starting load/location. Guarding the whole affected route prevents incorrect
   empty-truck replanning and history deletion. Remaining pending-only routes
   can be optimized separately with `truck_ids`.
2. **Lock enforcement:** dedicated per-truck skills pin the locked customer's
   shipments in addition to `steps`. The returned sequence and fixed service
   bounds are checked; a moved lock gives 502 and no operational changes.
   Real VROOM v1.15.0 behavior is unverified. There is no plan-mode fallback that
   silently changes hard capacity constraints into soft violations.
3. **Unassigned causes:** `capacity` only when the amount exceeds every selected
   truck capacity; otherwise `unknown`. No speculative `window`/`skill` reason
   and no unlocked diagnostic rerun. Item-required skills remain empty per
   contract; synthetic private skills express locks, grouping affinity and
   capacity-derived truck eligibility only; they are not new workspace settings.
4. **Combined removals (acceptance fix):** the first pass contains normal
   shipments and standalone removals. A private capacity-derived eligibility
   skill ensures a candidate truck can fit both the normal and removal amounts
   individually. The second pass pins both shipments of each assigned order to
   the first-pass truck using private per-truck skills. It fixes normal delivery
   service start to the first-pass time and removal pickup to that service's
   end, enforcing one adjacent customer visit. The zero-service removal pickup
   records load collected at visit completion; the original booked window still
   bounds shared visit service start, rather than imposing an independent second
   customer service-start window after that shared service has finished. No
   incidental grouping choice by the second solver is trusted. Both HTTP calls and response reads share one
   20-second deadline; there are at most two calls, no retries, no plan mode and
   no weakened capacities/windows. Locks are retained and revalidated, including
   deriving delivery service time from an already locked removal time.

   If either shipment is unassigned, all tasks of the order are returned
   unassigned, with no surviving partial customer visit. Unknown/duplicate/missing
   task IDs are rejected even on a subsequently pruned order. A locked order
   cannot be pruned. Geometry and aggregate totals for pruned routes are cleared;
   persisted per-step loads are recomputed from validated quantities. Final
   assignment, adjacency, fixed service times, work hours, load at every step,
   shipment precedence and locked sequence are checked before persistence.
   First-pass assignment/truck/time choices are conservative: they may leave
   more jobs unassigned than a solver with native cross-shipment grouping, but
   this construction avoids relying on an independent full solve to keep
   related visits together. Real-solver acceptance remains a train check. First-pass request/answer and grouping maps are stored under
   private `_delivery.grouping` for reproducibility; they are never sent as
   solver fields or logged.
5. **Transfer destination (acceptance fix):** existing order lat/lng is the
   destination. Missing either field returns 422 `missing_fields` with the exact
   absent fields. The schema has no explicit same-location collection field;
   the optimizer never infers collection from the absence of a destination and
   does not invent a schema field. A distinct destination-store contract remains
   the coordinator's concern if the program needs it.
6. **Response metadata:** each route adds `stops[].late_by_s` and
   `dump_run_suggestions`; top-level revision is the maximum route revision.
   Stored request adds a private `_delivery` vehicle/task/skill map, stripped
   from HTTP. Missing item sizes are refused instead of silently treated as 0.
   All non-removal-only orders with removal items require a removal-capable type.
7. **Local time edge:** ambiguous/nonexistent ETAs during DST are rejected;
   exact timezone/date semantics must be exercised in the train.

Added focused acceptance fixtures for two-pass HTTP grouping, per-truck skills,
exact adjacent visit times, removal capacity eligibility, whole-order unassignment,
invalid split/reversed/overloaded answers and missing/partial transfer destinations.
These are written but were not executed.

No shared contract file was modified. These are explicit review items, not
claims that coordinator approval has happened.

## Verification evidence and train handoff

Executed only:

- `rustfmt --edition 2021 --check cmd/allternit-cloud-api/src/routes/delivery/routing.rs`
- `bash -n cmd/allternit-cloud-api/deploy/routing/prepare-osrm.sh`
- `git diff --check`

These pass as formatting/syntax/whitespace checks. They do not establish Rust
compilation, SQL correctness, container startup or behavior. No builds,
typechecks, test suites, installs, dev servers, agents, external messages,
commits, pushes, PRs, labels, merges or deployments were run.

Train must compile cloud-api, run `routes::delivery::routing::tests`, and run
the DB-backed endpoint checks in `deploy/routing/README.md`. In particular the
current fixtures cover request/response mapping and stop-effect logic; they do
**not** replace a persisted-sequence/revision endpoint test against PostgreSQL.
Check DB rollback under bad responses, all four type action flows, isolation,
subset trucks, stale assignments, concurrent writes, repeated optimization,
rate limits and empty/unassigned days. Also verify token-unset 503, HTTP timeout,
PII-free errors and real VROOM locked/grouped-removal behavior, including a
routine multi-order furniture-plus-removal day and the shared 20-second budget. Docker config, real map
preparation, private reachability and geocoder resource needs remain unverified.

Upstream VROOM API, Docker README and vroom-express config were read for field
and configuration names; links are recorded in the operator README. Existing
local failover/backup runbooks supplied the private-host connectivity pattern.

Preserve this worktree and local diff for coordinator review. The required
`DELIVERY_S6.sentinel` is written only after the source/config/notes handoff.
