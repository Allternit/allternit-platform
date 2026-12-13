# S10 source handoff — dag_430510 / n_2250

2026-12-11. Source prepared locally; not built, tested, deployed or live.

## Surface Matrix

| Surface | S10 source status |
|---|---|
| Desktop | Shared crew event/push backend integrated; screen/deep-link receiver belongs to other lanes |
| Web + phone | Same crew backend; responsive customer Worker proof/push controls prepared |
| PWA | Same shared backend and customer Worker; permission/support states prepared |
| iOS | Existing Web Push sender already fans out to APNs; no duplicate APNs call; receiver owned elsewhere |
| Android | Existing foreground outbox polling unchanged; no Firebase project or native edits |
| Gizzi | Shared delivery events preserved; CLI presentation belongs to its lane |
| Backend | Token-scoped push routes, bounded subscriptions, status sender and post-commit hook prepared |
| Docs | This source, configuration and verification handoff |

## Source and ownership

Read local/workspace AGENTS, S10 task, frozen contract §§8/10/15, S4 public_track.rs, web_push.rs, notifications.rs and Worker host/index/track. Impact command returned `No mapped path` (exit 1); applied task's manual impact floor. No stale S10 sentinel existed.

Platform edits: notify.rs and exactly one post-commit `notify::after_event` call in delivery/mod.rs. Secondary repo: only app-host-worker/src/host.ts, track.ts, new track-sw.ts and adjacent track.test.ts. Existing index.ts already dispatches the tracking host first; preserved it. Other existing edits, catalog, crew HTML and native files were preserved.

Crew uses the existing durable notification sink: canonical event claims, event preferences, quiet-hour holds and existing Web Push/APNs fanout. spawn_crew_push retains its signature and wakes that sink rather than producing duplicate notifications. Delivery push preferences currently default off; users must enable wanted event types.

GET token/push exposes publicKey; POST subscribes or unsubscribes with `{subscription:null,endpoint}`. Both reuse S4 lookup and root public_edge. Body cap 4096 bytes, five subscriptions per order, production push-provider allowlist, key/curve validation, serialized token/order/workspace locks and refresh-stable ids. Sends revalidate active token, tenant, deletion and current status; fixed customer status text contains no customer details or values. Existing VAPID encryption/transport is reused; 404/410 removes the row. Durable claims give best-effort, at-most-once attempts per event/subscription; failed transport is not replayed. Token revoke/retention owns cleanup.

Worker photo proxy always fetches the fixed token/photo upstream and accepts only bounded JPEG/PNG. Requests/upstream bodies and deadlines are bounded. Opt-in requires a click; denial/unsupported/error/off states are visible. Opt-out removes only this order, preserving other orders sharing the browser endpoint. Generic service worker has no cache/fetch/poll handlers; clicks accept only same-origin token paths. Visible page polling stops when hidden. CSP permits same-origin service worker and MapLibre blob workers/OpenFreeMap resources.

## Configuration and cross-lane code

Human configuration: existing VAPID pair/subject, existing APNs credentials, DELIVERY_TOKEN_KEY and tracking origin/domain. No credentials were read or changed. No notifications were sent.

Ingress requirement: Worker rebuilds headers from Cloudflare's verified CF-Connecting-IP, strips caller XFF/X-Delivery-Client-IP, sends X-Delivery-Client-IP. Operator must authenticate Worker-to-API ingress, preserve that header only for the authenticated Worker, strip/overwrite it for all other callers, and allowlist only exact trusted TCP peers in DELIVERY_TRUSTED_PROXY_IPS. Peer allowlisting alone does not authenticate arbitrary client headers. Backend trust was not weakened.

Outside-owned code gap: notifications.rs delivery message_for currently opens `/`. S9/S11/native owners must agree the delivery app deep-link contract/receiver, then update that exact formatter branch to the supported app/order link. Crew push delivery works through the existing sink; direct delivery-screen navigation is not claimed complete. No other caller signature changes are needed.

## Verification

Passed: rustfmt notify.rs; node --check all owned Worker sources/tests and existing index; parse-only embedded client/SW JavaScript; scoped whitespace checks; docs link checker: `checked 893 nav entries, 881 pages: 0 problem(s)`.

Train must run `cargo test -p allternit-cloud-api routes::delivery::notify::tests` with isolated Postgres/pg_trgm, S4 public-edge regressions, existing notification/Web Push suites, and `pnpm exec vitest run app-host-worker/src/__tests__/track.test.ts app-host-worker/src/__tests__/host.test.ts` in the secondary repo. Added tests cover token/erase privacy, unsubscribe isolation, cap, SSRF/keys, proof proxy, body limits, permission denial and safe SW clicks. Train additionally verifies concurrent revoke/subscribe, encrypted customer delivery/gone cleanup, dedupe, preferences/quiet hours and phone/browser permission flows with fake transports only. Builds/typechecks/suites/publication/deploys remain deferred by instruction.
