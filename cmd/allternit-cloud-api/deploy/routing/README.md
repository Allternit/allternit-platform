# Delivery routing (S6)

Local implementation, awaiting train verification and Eoj's deployment go.
Based on backend core #3857; contract #3851, §§7 and 12.
No server changes are made by adding these files.

## What runs

OSRM serves Minnesota car routes using MLD; VROOM exposes `POST /` and talks to
`osrm:5000` on an internal Docker network. Only VROOM is published, on loopback
by default. The two containers are capped at **3 GiB combined** (2304 + 768 MiB),
with 3 + 2 CPU quotas and `unless-stopped` restart policies. Preparation has a
separate 6 GiB / 4 CPU cap and runs sequentially. These are configured ceilings,
not measured peak usage or a promise the extract will fit.

The recorded standby headroom was 8 cores, 16 GB available RAM and 35 GB free
disk on 2026-12-11. Recheck it before deployment: this host also holds the HA
Postgres replica and off-host backups. Preserve their capacity. Image tags are
versioned defaults; operator-reviewed digest pins can be supplied with
`OSRM_IMAGE` / `VROOM_IMAGE`. Prepare and serve with the identical OSRM image.

## Approved operator procedure (not executed in this lane)

1. Copy this directory to a dedicated standby service directory. Check Docker
   Compose availability, free disk/RAM, image availability and versions. Allow
   space for the PBF, working preprocessing graph and a staged replacement. Do
   not run an import while another large standby workload is active.
2. Export image overrides in the shell if used. The preparation script does not
   source `.env`; an override in `.env` alone must also be exported for prepare.
3. For initial setup run `./prepare-osrm.sh`. It downloads the Minnesota extract
   over HTTPS and runs extract with `/opt/car.lua`, partition and customize.
   For a refresh, stop `vroom` and `osrm` first with
   `docker compose stop vroom osrm`. Keep a filesystem snapshot of the working
   data directory until the replacement passes smoke checks. The script uses a
   staging directory and refuses publication while OSRM is running. A stale
   `data/.prepare-lock` after a host crash needs inspection before removal.
4. Choose private access below, then run `docker compose up -d osrm vroom`.
   `depends_on` orders startup, but does not prove readiness: check a real route
   before setting the API environment. Do not interpret container-up as healthy.
5. On cloud-api set `ROUTING_URL` to the private VROOM base URL, then use its
   normal separately approved deployment/restart procedure. Do not change its
   public proxy. `ROUTING_TOKEN`, if set, is forwarded as Bearer; the stock VROOM
   service does **not** enforce that token. Token authentication needs an
   operator-managed authenticating proxy, in addition to private networking.
6. Run the checks below from cloud-api's actual network context. On failure,
   unset `ROUTING_URL` and stop the routing pair; manual booking/reordering still
   works. Do not deploy this stack on the primary as an unreviewed fallback.

Rebuild the extract monthly during a maintenance window, using the same staged
procedure. Stop the services before replacing mmap-backed graph files. Retain
only the current graph after the replacement is verified. The script removes its
own staging directory on normal exit; interrupted refreshes must not be served.

## Private connectivity

Follow the existing primary-to-standby **Tailscale** pattern in
[`FAILOVER_RUNBOOK.md`](../../../../../docs/Operations/FAILOVER_RUNBOOK.md) and
[`OFFHOST_BACKUPS.md`](../../../../../docs/Operations/OFFHOST_BACKUPS.md).
The runbooks record primary `100.108.37.126` and standby `100.83.199.24`.
Verify those identities with the operator at deployment; this lane did not
contact either host.

On standby set `ROUTING_BIND=100.83.199.24` in the service's private `.env` and use
`ROUTING_URL=http://100.83.199.24:3000` on the primary. Tailnet ACLs must allow
only the cloud-api host/identity to standby TCP 3000. Apply matching host Docker
forwarding restrictions (`DOCKER-USER`/the installed nftables equivalent); a UFW
INPUT rule alone does not protect a Docker-published port. Verify that the
public interface and an unauthorized tailnet node cannot reach the service.
OSRM has no host port. Never bind either HTTP service to `0.0.0.0` or a public IP.
For same-host use leave the loopback default. No public DNS entry is needed.
Changing the routing host, including a future approved Cloudflare Container,
changes only `ROUTING_URL` and its private connectivity policy.

## Optional private geocoder

`docker compose --profile geocode up -d geocode` imports the downloaded PBF into
Nominatim. This is an **additional 6 GiB** memory budget and a persistent database
volume, separate from the 3 GiB routing pair. Reassess disk and HA capacity
before enabling it; the recorded 35 GB free is not a proven import budget. It
needs outbound network access while importing. PostgreSQL is not published.
Set `GEOCODER_URL=http://100.83.199.24:8088/search` after a private lookup succeeds,
with the same primary-only ACL/forwarding rules for TCP 8088. Never point customer
addresses at the public Nominatim instance. Docker stdout logs are disabled;
inspect/restrict internal Nominatim web access logs before accepting customer
queries. Addresses in query strings must not enter retained HTTP logs.

## API behavior and handoff

`POST /api/v2/delivery/routes/optimize` accepts `{date, truck_ids?, keep_locked?}`,
with a single local ISO date. Owner/dispatcher only. Missing `ROUTING_URL` gives
503 `routing_unavailable`; transport errors, unsafe/malformed solutions and the
shared 20-second HTTP budget give 502 `optimize_failed` with a static `detail_code`.
The body, URL, token, names and coordinates are never emitted in errors/events.
Attempts are admitted at most six times per workspace per minute, including
failed solver calls. HTTP redirects are disabled and responses capped at 8 MiB.

Integer vehicle/task/skill maps live under `_delivery` in the stored private
request; that metadata is stripped from the HTTP request. Sizes are hundredths
of a unit; null or negative sizes need crew correction. Positions are `[lng,lat]`
and windows are civil seconds from local midnight. Ambiguous/nonexistent local
ETAs are refused, rather than silently choosing an offset.

- `delivery`: pickup at the configured origin, then customer delivery.
- `delivery_removal`: normal shipment plus customer removal → dump shipment.
  Removal service is accounted once in the customer visit. A bounded two-pass
  solve first assigns normal shipments (with capacity-derived eligibility for
  their removals), then pins each order's shipments to the assigned truck using
  private skills. Delivery service starts at the first-pass time; removal is
  fixed to the end of that same service. Exact windows plus positive other task
  durations enforce an adjacent customer visit; the final response must also
  pass adjacency, fixed-time, truck, lock, complete-shipment and load checks.
  Both passes share a 20-second budget, with no retry loop or plan-mode fallback.
  A partially unassigned order is dropped as a whole, with all its tasks returned
  as unassigned. Locked orders cannot be dropped. Pruned route geometry/totals
  are cleared, and persisted step loads are recomputed. Fixed first-pass trucks
  and visit times are conservative and may schedule fewer orders than a global
  solver with native cross-shipment grouping; they never loosen hard constraints.
- `removal_only`: only removal at the customer and delivery to the dump. All
  listed items count as hauled load, including legacy unflagged removal items.
- `transfer`: pickup and handoff (`pickup`/`delivery` stop kinds); no transition,
  text hold or tracking grant is initiated by optimizing. The order pin is its
  destination; missing either coordinate returns 422 `missing_fields` naming
  `lat`/`lng`. There is no explicit same-location collection field in the shared
  schema, so the optimizer never substitutes the pickup origin.

Locked stops have vehicle steps, fixed service-time bounds when an ETA exists,
and per-truck skills to pin their shipments. The response must retain their
vehicle, relative sequence and bounded time. `keep_locked:false` explicitly
unlocks pending stops. In-progress/history-bearing routes are not rebuilt:
selected routes with any non-pending stop or started/done/cancelled status get
409 `route_in_progress`. This guard is a recorded contract amendment pending
coordinator review. No `picked_up`, `en_route`, `arrived`, `done` or skipped stop
is deleted/replayed. Unselected trucks and their assignments are excluded.

Operational updates are one transaction, with bounded lock waits and the HTTP
call inside its row-lock lifetime. On success, pending stops are upserted (ids
retained on same-route updates), obsolete pending stops removed, assignments
updated, revisions archived and `delivery.route.updated` fired after commit.
The admission event is deliberately retained on solve failure. DB deadlock or
serialization errors roll back; concurrent booking/stop actions need train
stress coverage. Moving a pending stop to another truck gives it a new stop id.
The response's top-level `revision` is the largest current route revision; each
route also returns its own revision, `stops` with `late_by_s`, and
`dump_run_suggestions` at load >85% of capacity. These are advisory, not extra
dump stops automatically inserted into a crew plan.

Unassigned tasks return `capacity` when no selected truck can fit the task's
amount, otherwise `unknown`. VROOM does not supply reliable window/skill reasons
for all unassigned tasks; this lane does not invent a cause or launch an
unlocked diagnostic solve. This is recorded for contract review.

## Focused train checks (not run here)

- Compile cloud-api and run its `routes::delivery::routing::tests` filter. The
  fixtures cover six stops/two trucks, civil windows, size rounding, locked
  steps, mapped sequence/ETA, malformed/partial/duplicate tasks, removals and
  dump suggestions, each order type, and the mocked HTTP boundary. Only the
  VROOM HTTP edge is mocked.
- Against disposable Postgres with migration 184, exercise the real endpoint
  with two tenant workspaces, owner/dispatcher/driver sessions and three booked
  orders on two trucks. Assert stored stop sequence/ETA/ids, request maps,
  archived revisions, order assignments and post-commit event recipients.
  Repeat optimize, move a pending order, unassign all jobs, remove an item's
  removal flag, and optimize an empty day. No ghost stops may remain.
- Assert cross-tenant truck IDs and driver callers cannot optimize. Test subset
  trucks with another truck's locked stops, terminal/in-progress routes, explicit
  unlock, missing sizes/coordinates, invalid timezone and DST edges. Race a
  booking, item edit, manual reorder and stop start against the HTTP wait;
  either safe serialization or a full rollback is required.
- Make the HTTP mock fail, time out, return invalid JSON, >8 MiB, unknown/duplicate
  ids, a partial shipment, changed locked sequence, split removal trucks and
  overloaded intermediate load. Compare operational tables before/after; only
  attempt admission events may differ. Seventh attempt within a minute is 429.
- Exercise the grouped HTTP fixture: only normal/standalone shipments in pass
  one, both shipments pinned to the same selected truck with exact visit windows
  in pass two, and at most two requests under one 20-second deadline. Verify
  whole-order unassignment, capacity eligibility, split/reversed/overloaded
  response rejection, stale load/geometry cleanup, and missing/partial transfer
  destination errors. Pinning is deterministic given the first validated answer;
  it does not depend on the second solver choosing a convenient grouping.
- Validate Compose (`docker compose config`), shell syntax, pulls/digest pins
  and runtime image compatibility. Prepare a real Minnesota graph only on the
  approved standby. Check an OSRM route and a six-stop VROOM solve, including a
  locked-stop re-optimize. If VROOM ignores `steps`, verify skill pinning and
  response rejection; do not call the lock contract verified until this passes.
- Smoke the resulting routes via each crew surface's `/today` consumer. Confirm
  S3 removal-only `start`/`arrived`/`delivered` and dump `arrived`/`delivered`, and
  transfer pickup/handoff while refusing transfer `start`. No customer location
  should appear for a transfer. Client changes belong to the other named lanes.

Upstream references consulted for configuration and semantics:
[VROOM API](https://github.com/VROOM-Project/vroom/blob/master/docs/API.md),
[VROOM Docker](https://github.com/VROOM-Project/vroom-docker), and
[vroom-express config](https://github.com/VROOM-Project/vroom-express/blob/master/config.yml).
