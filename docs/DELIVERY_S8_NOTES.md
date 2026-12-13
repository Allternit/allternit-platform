# S8 local handoff — dag_430510 / n_5057

Status: implemented as a local diff on the supplied S8 checkout; not built, tested, committed, published or live. No actual SMS was sent. No agents were spawned. The copied S4 implementation and other pre-existing edits remain in place.

## Surface Matrix

| Surface | Actual S8 status |
|---|---|
| Desktop | Shared backend/review contract implemented; S11 UI integration and verification belong to this same delivery program, not verified here. |
| Web + phone | Same shared backend/contract; S11 integration not verified here. |
| PWA | Same shared backend/contract; S11 integration not verified here. |
| iOS | Review contract implemented; native integration not verified here. iOS does not dispatch. |
| Android | Secure outbox contract implemented; S15 native secure storage, SIM inventory, classification and SMS service integration not verified here. |
| Gizzi | Shared review/hash contract implemented; S17 integration not verified here. |
| Backend | S8 implementation and focused tests written; only formatting/syntax parsing and whitespace checks executed. |
| Docs | Native Bridge §13 and delivery §11.10 amendments, this handoff and local sentinel written. |

## Owned files and required integration edits

- `cmd/allternit-cloud-api/src/routes/delivery/texts.rs`: template validation/rendering/preview; timezone/minute handling; persisted blocked and dry-run holds; order-type triggers; manual holds and custom update edits; exact hash binding; safe review serialization; list/detail; per-item approval/deny; current membership and own-route enforcement; workspace-serialized daily cap; expiry, quiet hours, kill switches and optouts; after-commit event fanout; hourly maintenance helper.
- `cmd/allternit-cloud-api/src/routes/delivery/outbox.rs`: owner-only registered Android selection and one-time scoped credential issuance/rotation/revocation; authenticated content-free list; single atomic claim, selected SIM inventory validation; per-claiming-sender result; ambiguous failures/timeouts become unknown; terminal PII scrubbing; strict known-source inbound classification and timestamp-ordered optouts. No SMS transport exists in this module.
- Existing unmerged migration `184_delivery.sql`: **only** S8's permitted sender credential hash/created/revoked columns and unique non-null hash index added. S4's encrypted token column/index additions preserved. No request handler creates schema.
- Required S3 integrations in `orders.rs`: workspace lock before order/stop locks, held-event fanout after commit, order-read expiry/timeout handling, exact review number only on held/queued message summaries, approved picked_up seed default and matching seed expectation.
- Required S3 integrations in `crew.rs`: workspace locking before template/member/master/order-type/route edits; malformed template rejection; `/today` uses shared pending serializer with blocked reasons and exact recipient; route-start held-event fanout after commit.
- `delivery/mod.rs`: existing hourly retention calls `texts::maintain` for expiry/unknown cleanup and events. Existing S4 middleware/retention edits preserved.
- `docs/contracts/CONTRACT-native-bridge-2026-12-04.md`: §13 delivery-source amendment only.
- `docs/contracts/CONTRACT-delivery-2026-12-11.md`: explicit §11.10 wire/security clarifications and exact-review-recipient amendment. This file was already untracked when S8 began; preserve/include it when integrating.

Preserved public S3 interfaces: `HoldRequest`, `Approval`, `create_hold(&mut PgConnection, &HoldRequest)`, `approve(&PgPool, &Ctx, Option<&str>, &[Approval])`, `cancel_live_holds(&mut PgConnection, order_id)`. No general Phone Link SMS guard edits.

## Interface handoffs

S11/S15 review: show **both** `recipient_e164` and the full `body`, with `recipient_label`, `order_no`, `to_last4`, `body_hash`, `expires_at`, `status`, optional `blocked`. Full E.164 is from the hold snapshot that was hashed, not a fresh order lookup. `recipient_e164` and `body` appear only while held/queued, never in terminal summaries/events/push. Unrenderable holds have null recipient/body and an explicit block. If no usable sender is connected, `sender_phone_required:true` and `sender_notice:"Connect your business phone"` prompt setup without blocking approval. Hash approval uses `{message_id,body_hash}` on an authorized full review surface. Deny needs no review surface. Custom wording: staff `PATCH /messages/:id {body,body_hash}`, held update only, or literal `body?` with a manual update request. Every edit returns a new hash and still needs a tap.

S15 registration: human owner calls `POST /api/v2/delivery/sender-phone` with Clerk bearer + `X-Delivery-Workspace`; body `{device_id:<registered_phones UUID>,label,sim_subscription_id?}`. Registry account and non-revoked linked runtime owner must equal the session owner. Response `{sender_phone:{id,workspace_id,device_id,label,platform,sim_subscription_id,active},sender_token}` returns the random `dlsend_<64 hex>` secret once. **Store only in Android Keystore-backed secure storage** for that account/workspace/device; never logs, agents, analytics, ordinary preferences or web storage. Only its SHA-256 is persisted. Re-registration and DELETE invalidate old credentials, and loss of owner/registry/runtime linkage refuses them.

All four phone operations (`GET /outbox`, claim, result, inbound) require these exact headers:

```text
Authorization: Bearer <Clerk session JWT>
X-Delivery-Workspace: <dlw_id>
X-Delivery-Device-Id: <registered_phones.id UUID>
X-Delivery-Sender-Token: <one-time sender_token>
```

Workspace header can be omitted only for a sole membership. The token is not accepted as a general bearer. Secret and credential hash must never be exposed through model tools; S9 does not get a sender-registration tool.

Claim body:

```json
{"device_id":"<same registered UUID>","sim_subscription_id":2,"available_sims":[{"subscription_id":2,"sms_capable":true}]}
```

At most 16 unique nonnegative subscription ids, no other fields. Native reads current SIM inventory immediately before claiming. Selected subscription must be present/SMS-capable and match configured subscription if set. Unset registration still requires explicit selection at claim. Native rechecks that same subscription before submitting and never falls back. Only claim returns dispatch `{id,to,body,body_hash,expires_at,sim_subscription_id}`. A second/competing/lost-response claim cannot return another send job. Persist the claimed id natively before calling SMS; never resend on uncertain response or process restart.

Result: same headers, `{outcome:"submitted"|"failed",code?}`. Only the claiming sender row can report. `submitted` is service submission, not delivery. Definite pre-service failure codes: `permission_denied`, `sim_unavailable`, `invalid_recipient`, `service_unavailable_before_submit`; all other failed outcomes become `unknown` with a safe constant code. Repeated terminal result calls return the stored status; late results do not rewrite unknown. Replacement credentials cannot report an old sender's claim.

Inbound: same headers, exactly `{from_e164,kind:"stop"|"start"|"other",at:<RFC3339>}`. Unknown fields/reply bodies are rejected. Native classifies trimmed case-insensitive STOP/STOPALL/UNSUBSCRIBE/CANCEL/END/QUIT and START/UNSTOP locally, sending only the classification. Source must match a workspace order customer/rep. STOP cancels held/queued jobs for that source. START uses timestamp ordering and a cleared tombstone to resist out-of-order classifications. `other` only prompts the crew to inspect the phone, never relays reply contents.

S4: `public_track::current_url(conn, order_id)` recovers the same encrypted issued URL when a template needs `track_url`; S8 does not store a plaintext bearer or issue/rotate a token on rendering. Missing/unrecoverable links block the hold safely. `on_the_way` uses the existing issued URL and optimized ETA, or the booked window start when no optimized ETA exists.

S6/S7: mutations of ETA/payment/template inputs must acquire `texts::lock(conn, workspace_id)` before dependent row locks, consistent with S3/S8. Claim/approve re-render current inputs and reject changed order revision/template version/recipient/body. Pending bodies include the STOP footer conservatively on every text; no recipient history is guessed from last4 or mutable order records.

S10: S8 calls `notify::spawn_crew_push` with content-free messages after approval/inbound other. That helper is still a **stub in this checkout**; S10 must replace it in this same program. Outbox polling works independently. No S8 code claims notification delivery.

## Verification actually executed

- `rustfmt --edition 2021 --config skip_children=true --check` on texts/outbox/orders/crew/mod: passed after formatting. This parses Rust syntax; it does **not** prove Rust type correctness or SQL correctness.
- `git diff --check`: passed.
- Static caller/route/schema review only. No cargo, builds, typechecks, dev servers, unit/integration tests, suites, installs, publication, deployment or SMS.

## Focused tests written, NOT executed

- Hash binds exact order/kind/recipient/body; required review surfaces; unknown/missing/malformed/overlong templates; local dates and partial hours; quiet-hour boundaries.
- Real Postgres/HTTP tests: hash/surface/optout/template/expiry gates; duplicate approval and cross-tenant manual-hold refusal; persisted dry-run holds and disabled triggers; custom update hash and deny scrubbing; exact E.164 review and terminal response/database redaction.
- Parallel cap approval and competing claim tests use separate four-connection pools so the workspace lock, rather than a one-connection fixture, proves serialization. The claim test also checks that a replacement sender credential cannot report the original sender row’s in-flight claim.
- Registered sender ownership/rotation/revocation; owner session plus sender credential requirement; content-free list; one claim only; result scrubbing; rejected reply content/unmatched inbound; STOP/START ordering; unknown timeout/no requeue; stale order, optout and kill-switch claim rechecks; selected SIM validation; ambiguous failure classification.
- Driver approval requires an assigned active route and stop-action kind; stale membership contexts are rechecked in the approval transaction.

## Exact train checks (handoff only; do not run in this coding session)

Use an isolated PostgreSQL test database with schema-creation permissions and pg_trgm available (existing schema-per-test harness). Test process must not have `DELIVERY_SMS_DISABLED=1`; do not use production credentials or an actual SMS device. Run under the normal build-train/queue rules:

```sh
cargo test -p allternit-cloud-api --lib routes::delivery::texts:: -- --test-threads=1
cargo test -p allternit-cloud-api --lib routes::delivery::outbox:: -- --test-threads=1
cargo test -p allternit-cloud-api --lib routes::delivery::orders::tests::seeds_cover_four_types_with_the_default_texts -- --exact
```

Train also runs its standard cloud-api build and delivery integration checks on the merged lane set. With an isolated fake tracking key configured per S4, verify booking then on_the_way renders the *same* URL; changing an order/template after review refuses both approval/claim; a 30-minute queued expiry and a ten-minute sending timeout clear number/body; two genuine concurrent claim requests return exactly one body/recipient. Verify S11/S15 exact-number review and secure storage on their actual surfaces without sending SMS. Exercise S10 notifications separately when that lane is present.

## Real integration limits / cadence

- Rust types, SQL, integration tests, native setup/secure storage and review UI remain unexecuted/unverified by explicit instruction, not claimed passed.
- S10 push is not implemented here; see its same-program handoff above.
- No new timer: active reads/claim/result/inbound convert sending→unknown at ten minutes. In an idle workspace the existing hourly retention tick can lag the threshold by up to approximately 60 minutes. No automatic retry occurs during that gap.
- A re-registered/revoked sender cannot report an old in-flight claim; the safe terminal fallback is unknown, never a replacement-device resend.
- Sentinel records completion of the local S8 edit/handoff, not test success or release readiness.
