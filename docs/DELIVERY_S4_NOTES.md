# Delivery recovery S4 — local handoff

DAG `dag_430510`, node `n_4496`; 2026-12-11. Existing worktree preserved at `64a26e8bdc` (based on S3 #3857; contract #3851). This is a local diff, not a tested or deployed result. Current recovery instructions supersede publication/cleanup directions in the original task. No builds, typechecks, test suites, commits, pushes, PRs, deploys, installs, other agents, secrets access, or external messages were performed.

## Surface Matrix

| Surface | Program classification | Actual S4 status |
|---|---|---|
| Desktop | BUILD | Shared backend contract implemented locally; client integration belongs to other lanes, unverified |
| ai.allternit.com desktop | BUILD | Same backend contract; S11/S12 integration unverified |
| ai.allternit.com phone | BUILD | Same backend contract; phone integration unverified |
| m.allternit.com PWA | BUILD | Same backend contract; location and customer-page integration unverified |
| iOS | BUILD | Ping contract available locally; S16 integration unverified |
| Android | BUILD | Ping contract available locally; S14 integration unverified |
| Gizzi Code | BUILD | Shared helper available for S9/S17; integration unverified |
| Backend | BUILD | S4 implementation in local diff; no compilation, database execution, or runtime verification |
| Docs | BUILD | This handoff and sentinel; product guides/nav remain S18-owned |

## What changed

- `public_track.rs`: token-authenticated tracking, customer requests, proof photo fetch, and the reserved custom-host 404. Tracking serializes a whitelist, first greeting name only, configured public steps, window/ETA, items, payment, and capability flags. Unknown/expired/revoked tokens share one indexed hash lookup and `404 {"error":"not_found"}`. Successful lookups update `last_seen_at` at most once/minute. No token secrets derive `Debug`.
- Location requires the order and its delivery stop to be `en_route`, route `started`, and a ping matching both stop and an assigned driver, not before the current stop start, not in the future, and under five minutes old. Other states return `crew: null`.
- `proof_photo_url` is an additive nullable response field. When a delivered order has a retained proof photo, it is an absolute cloud-API URL ending `/api/v2/public/delivery/track/<token>/photo`. The fetch revalidates the live token, workspace, delivered order, completed delivery stop, photo kind and expiry. It exposes proof bytes only, never signature or intake photos.
- Customer requests validate kind/note/window, serialize the daily cap under an order lock, store at most three/order/workspace-local day, append a PII-free public event, emit `delivery.customer.request` after commit, and call S10's existing push hook. Request text remains in `dl_requests`, not event payloads. Requests on finished orders fail closed.
- `pings.rs`: driver-assigned, workspace-authorized 1–20-point batches; stop/route locks; `409 not_en_route` outside the active stop; 12 batches/min/route; invalid coordinates, accuracy over 200m, old/future timestamps, and pre-start samples dropped. Inserts are batched and duplicate timestamps ignored. Per-route pruning complements S3's existing hourly 48h retention.
- `mod.rs`: signed-in user ceiling 120/min, intake 20/min, optimize 6/min/workspace. An internal HTTP path marker is overwritten before auth; limiter keys use authenticated users and authorized workspaces. Delivery 429s include Retry-After. Maintenance clears encrypted copies of expired/revoked tokens.
- `services/account_erase.rs`: carry-over #5 integration into the existing erasure transaction. Owned workspaces (current owner membership), their orders/routes and non-FK events are erased; workspace children cascade. Other-workspace membership, pings, sender phones and relevant invites are removed. Remaining actor/approval attribution is anonymized and route driver arrays scrubbed. The append-only bypass is transaction-local, solely for erasure.
- `lib.rs`: coordinator explicitly expanded ownership for these delivery-only changes. The legacy public limiter delegates unchanged for every other path; only recognized customer tracking/request/photo/push and reserved host paths use delivery's own limiter. The outer delivery edge enforces 120/min/IP, 120/min/token, 20 404 misses/min/IP, exact Worker-origin CORS, no credentials or wildcard, GET/POST/OPTIONS preflights, and privacy headers on success, errors, 404s and 429s. It wraps the global CORS layer, including permissive development CORS. Unrelated limits, CORS and headers are preserved. Existing generic limits on signed-in crew endpoints are retained as instructed; the added per-user limits are additional ceilings.

The previously reported root public-limiter/CORS gaps are fixed in code in this diff; they are not deferred integration work.

## Contract amendments for coordinator review

1. **Encrypted token recovery:** the original hash-only storage rule now permits an AES-256-GCM encrypted bearer copy in nullable `dl_tokens.token_encrypted`. Edited the still-unmerged `184_delivery.sql` additively with `ADD COLUMN IF NOT EXISTS`; no new migration number. Reuses `allternit_cloud_core::CredentialCipher` and its versioned nonce/ciphertext/tag format, with separate key material `DELIVERY_TOKEN_KEY`. Plaintext inside encryption binds order id and token; decryption verifies the stored hash. There is no plaintext fallback. Revocation clears ciphertext. Ciphertext/key rotation requires an explicit operational plan; replacing the key makes existing encrypted copies unreadable.
2. **S8 helper unchanged:** `pub async fn current_url(conn: &mut PgConnection, order_id: &str) -> DlResult<Option<String>>`. It returns the live link, `None` for old hash-only/no-live-token rows, or a generic error for cryptographic failure. It never rotates tokens on a read. Preserve S8's current integration with this signature. `issue_token`, `revoke_tokens`, and `extend_on_delivered` signatures remain unchanged; expiry on delivery uses persisted `delivered_at + ttl_days`.
3. **Customer proof:** `proof_photo_url: string | null` and token-scoped `GET .../track/:token/photo`. S12 must display this field in variant C; an image can use the absolute URL without a new Worker proxy route. Worker CSP must allow the cloud API image origin.
4. **Driver semantics:** owner/dispatcher roles can submit GPS only if explicitly included in `driver_ids`, like drivers. Unassigned staff cannot upload someone else's location. Routes must be started; samples preceding the current stop start are dropped.
5. **Forwarded client IP:** `DELIVERY_TRUSTED_PROXY_IPS` optionally lists exact TCP peer IPs allowed to supply `X-Delivery-Client-IP`. The ingress/Worker chain must strip caller input and overwrite this header with the verified customer IP. Without this opt-in the implementation conservatively keys by TCP peer, ignoring arbitrary forwarded headers; behind a proxy that aggregates customers into one bucket. Missing TCP metadata falls back to one conservative `unknown` bucket. Do not broadly trust all proxies.

## Runtime configuration and lane handoffs

- **Required new secret:** high-entropy `DELIVERY_TOKEN_KEY`, consistent across cloud-api replicas/restarts, must be provisioned before booking/token issuance. No values were inspected or provisioned in this session. Issuance fails closed if absent.
- **Optional new nonsecret setting:** `DELIVERY_TRUSTED_PROXY_IPS` plus sanitized `X-Delivery-Client-IP` forwarding as above. Deployment must verify real customer IP attribution; no ingress/Worker files were in S4 scope.
- **Existing settings reused:** `DELIVERY_TRACK_ORIGIN` defaults to `https://track.allternitusercontent.com`; it is also the sole allowed browser Origin for public tracking. `ALLTERNIT_PUBLIC_API_URL` defaults to `https://api.allternit.com` for proof URLs. Serve the API/Worker over HTTPS. Their actual production values were not accessed.
- S9 should use shared `ctx`/`session_user` and `pings::run_ping` for authenticated delivery tools. The intake/optimize special HTTP limits are applied by their classified REST paths; MCP dispatch must enforce equivalent special limits when calling lane implementations directly. No S9 files were edited.
- S10's push implementation is still its lane-owned stub in this base. S4 calls its existing `spawn_crew_push` interface after request commit; S10 can use `public_track::lookup` for token authorization of `/push`. The root delivery edge already covers that reserved public path's limits, CORS and privacy headers.
- S18 owns product documentation/nav and customer/crew guides; this local handoff does not claim those guides shipped.
- Existing unrelated `AGENTS.md`, `.codex/`, and the recovery task file were preserved.

## Checks actually performed

Only source review, `git diff --check`, Rust formatting of the three edited delivery modules, and Rust syntax parsing by rustfmt of the two narrowly edited integration files. These checks do **not** establish type correctness, SQL validity, test success, live behavior, or deployment readiness.

```sh
rustfmt --edition 2021 --config skip_children=true --check \
  cmd/allternit-cloud-api/src/routes/delivery/public_track.rs \
  cmd/allternit-cloud-api/src/routes/delivery/pings.rs \
  cmd/allternit-cloud-api/src/routes/delivery/mod.rs
rustfmt --edition 2021 --config skip_children=true --emit stdout cmd/allternit-cloud-api/src/lib.rs > /dev/null
rustfmt --edition 2021 --config skip_children=true --emit stdout cmd/allternit-cloud-api/src/services/account_erase.rs > /dev/null
git diff --check
```

## Focused train checks — not run here

Six regression tests are written, using the real delivery schema/routes for data behavior and the actual root router for root quota behavior. The permissive-CORS case layers real tracking handlers behind permissive CORS without mutating shared process env. Only the unused external gateway seam uses the existing fixture stub.

```sh
cargo test -p allternit-cloud-api routes::delivery::public_track::tests::
cargo test -p allternit-cloud-api routes::delivery::pings::tests::ping_refused_when_stop_is_not_en_route
```

Exact tests: `expired_guessed_and_revoked_tokens_have_identical_404`, `public_location_requires_current_en_route_stop_and_fresh_matching_ping`, `encryption_round_trip_binds_order_and_hash_and_rejects_wrong_key`, `root_delivery_limits_preserve_other_public_buckets`, `public_cors_overrides_wildcards_and_covers_preflight_errors_and_misses`, and `ping_refused_when_stop_is_not_en_route`. The root quota test replaces the fixture's generic public ceiling with 30/min, confirms 120 valid tracking responses, independent token/IP rejection, then confirms an unrelated public endpoint still gets its original bucket and error shape. Postgres fixtures need the normal CI database and pg_trgm available in public when installed.

Also run existing erasure inventory and real-schema regressions:

```sh
cargo test -p allternit-cloud-api services::account_erase::tests::every_table_with_a_person_is_classified
cargo test -p allternit-cloud-api services::account_erase::tests::every_actor_column_is_erased_retained_or_scrubbed
cargo test -p allternit-cloud-api services::account_erase::tests::erase_on_the_real_schema
```

Train integration review should additionally verify:

- Rerun amended migration 184 on the stacked schema; test configured-key token issuance → `current_url`, old nullable rows, wrong/missing key, revoke, and TTL anchored to delivered_at. Never log bearer links/key values.
- Fetch proof bytes after delivery; token B cannot read order A's proof, revoked/expired tokens return the same 404 body, intake/signature/expired photos remain inaccessible. Check absolute image URL and Worker CSP on variant C.
- Customer request 202, fourth request 429, concurrency never exceeds three/local day, preference/note validation, PII-free event payloads, and actual crew push once S10 is integrated.
- Valid/duplicate/invalid ping batches, tenant and driver rejection, finished routes, stop switch/restart, future and stale samples, driver removal, concurrent transitions, and idle-route 48h retention. Confirm no old stop's location is returned after switching stops.
- Owner erase removes the entire owned workspace, including photos/tokens/customer push/events. Member erase preserves other owners' business data while removing their membership, pings, sender, route assignment and all attribution. Check transaction rollback and append-only protection outside erasure.
- Actual ingress overwrites forwarded client-IP metadata, unknown peer fallback remains conservative, all customer status/error/preflight responses have no-store/noindex/no-referrer/nosniff, and unrelated routes retain their original behavior. Rate buckets reuse the existing process-local limiter; they are not distributed across replicas.

## Completion marker

`docs/DELIVERY_S4.sentinel` denotes a reviewable local recovery diff and handoff only. It does not attest to successful builds/tests, deployment, or completion of other lanes.
