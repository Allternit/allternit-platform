# Delivery S7 — Square backend handoff

Task: `dag_430510/n_9`, 2026-12-11. Implementation complete as a local diff; not compiled, tested, committed, deployed or connected to a seller. Frozen reference: [delivery contract](contracts/CONTRACT-delivery-2026-12-11.md), §§7.6 and 12.4. No production credentials were read. No Square/connector API operation, install, build, typecheck, test suite, commit, push or deployment ran. Public Square documentation was browsed.

## Surface Matrix

| Surface | Program requirement | S7 status |
|---|---|---|
| Desktop | BUILD | Shared backend implemented; client integration belongs to its assigned program lane. Not surface-verified here. |
| Web + phone | BUILD | Same REST contract available in source; client integration/verification in its program lane. |
| PWA | BUILD | Same backend handoff; client integration/verification in its program lane. |
| iOS | BUILD | Same backend handoff; native integration/verification in its program lane. |
| Android | BUILD | Same backend handoff; native integration/verification in its program lane. |
| Gizzi | BUILD | Shared REST handlers ready for the delivery tool adapter; no MCP signature changed. |
| Backend | BUILD | Connector, REST handlers, durable webhook acceptance and reconciliation implemented. Awaiting train checks. |
| Docs | BUILD | This implementation/configuration/runbook handoff written. Product guides remain with the documentation lane. |

## Files owned and changed

- `cmd/allternit-cloud-api/src/routes/delivery/square.rs`: connect/status/location/disconnect and pay-link handlers; enum restricts delivery to `list_locations`, `create_payment_link`, `retrieve_payment_link`, `get_payment`. Existing delivery module registration was sufficient and was not edited.
- `cmd/allternit-cloud-api/src/routes/delivery/square_webhook.rs`: signature verification before JSON, IDs-only durable inbox, atomic event dedup, retrying reconciliation worker and payment state updates.
- `cmd/allternit-cloud-api/src/routes/delivery/square_tests.rs`: real-Postgres route regressions, upstream connector stub only.
- `services/open-connector/src/providers/square/{definition,actions,runtime,executors}.ts`: OAuth alongside existing personal-token auth/customer actions; hosted-link create/read and payment read; shared bearer adapter; sanitized provider errors.
- `services/open-connector/src/providers/square/runtime.test.ts`: focused connector regressions.
- Required OAuth integration fix: `services/open-connector/src/oauth/oauth-token.ts` accepts Square's absolute `expires_at` so the existing refresh service can refresh its tokens. Existing `expires_in` precedence remains. `oauth-token-square.test.ts` covers code exchange, refresh and existing-provider precedence.
- This notes file and `docs/DELIVERY_S7.sentinel`.

Pre-existing changes to `AGENTS.md`, `.codex/`, the delivery task/map and frozen contract were preserved. No sibling lane file was edited. No dependencies or migrations were added.

## Interface handoffs

All crew routes use the existing Clerk-session/workspace `ctx` and role capabilities. `X-Delivery-Workspace` selects the workspace; there is no caller-supplied connector alias, merchant id, Square order id or Square link id. Owner controls connect/location/disconnect; owner or dispatcher can read status/create a pay link. Drivers cannot use these routes.

- `POST /api/v2/delivery/square/connect` returns `{connect_url}` from the connector's actual `/api/oauth/authorizations` response. OAuth state and callback handling stay in the connect kit. The authorization URL is checked against the two Square OAuth hosts. Missing app/service configuration returns actionable `503 square_not_connected`.
- `GET /api/v2/delivery/square/status` returns `{connected,merchant_id,location_id,locations:[{id,name}]}`. On unavailable/disconnected service it returns `connected:false`, empty locations and safe `error/message` fields. It never reports cached credentials as a working connection. Live active USD locations establish merchant ownership. Merchant changes are refused once a link or a durable creation intent exists.
- `POST /api/v2/delivery/square/location` accepts `{location_id}` only from that live merchant's active USD locations. Response `{status:"connected"}`.
- `POST /api/v2/delivery/square/disconnect` removes only this workspace's connector alias and clears selected location/alias; returns 204. Historical merchant binding remains. Existing hosted links remain in Square; disconnect is not cancellation or refund. Reconciliation resumes after reconnecting the original merchant.
- `POST /api/v2/delivery/orders/:id/pay-link` accepts the frozen optional `amount_cents/note` shape. The amount must equal positive stored `price_cents`; callers must edit the order to change the amount. Optional `revision` or `If-Match` is validated when supplied; the no-revision shape used by existing callers remains supported. Returns `201 {payment:{url,amount_cents,status:"open"}}`. Every successful new link increments the order revision.
- The row locks serialize workspace connection changes and order writes. A separately committed append-only `square.link.intent` fixes the original `<order_id>:<revision>:<amount>` key and checkout inputs before the remote request. Retries after a timeout/process failure reuse it even if a non-price order edit changed the revision. Only a note digest is stored. An existing open same-price link is verified/reused; conflicting or already-paid/refunded links are refused. This lane never creates a second link to resolve an outstanding/uncertain first link.
- Connector inputs: `create_payment_link {idempotency_key,location_id,name,amount_cents,currency:"USD",note?,redirect_url?}` → `{id,url,order_id}`; `retrieve_payment_link {id}` → `{id,url,order_id}`; `get_payment {payment_id}` → `{payment}`. No create/complete/cancel/refund payment action exists.
- The webhook stores only `{event_id,merchant_id,payment_id,square_order_id}`. The private `square.payment.pending` inbox uses reserved system `workspace_id="square:inbox"`, not an arbitrary merchant workspace. `dl_events` has no workspace FK in migration 184. It has no order/route association and is not public. Reconciliation resolves exactly one actual workspace through persisted `dl_payment_links.square_order_id` + order workspace + merchant; ambiguous matches cannot change money.
- Both Square REST and webhook routers start the reconciliation worker on their first request after boot. A webhook alone starts it; no crew status poll is required. It scans durable pending rows every 15 seconds with pagination (failed/unmatched older rows cannot permanently starve later rows). Connector outages roll back completion dedup and retry. Process restart replays durable pending rows once either router is used.
- Reconciliation calls `get_payment` using that workspace alias. Returned payment id, Square order, original checkout location, cents and USD must match the persisted link/intent. Completed payments become `paid`; nonzero valid refunds become `refunded`. A later stale event cannot regress `refunded` to `paid` or mark a paid order unpaid. Link paid time is set once. State changes append a safe public event and emit `delivery.payment.updated` through the existing member event helper. No text send occurs.

## Explicit contract amendments / adapter clarifications

1. **Coordinator payment-correctness amendment (implementation review; no deployment approval):** replace §12.4's unconditional verified-event 200 rule. Verified events return 200 only after durable storage/dedup or an irrelevant-event decision. Database failure during durable acceptance returns **503 `square_inbox_unavailable`**, so Square retries. Bad signatures remain 401; missing signature configuration is 503. Raw notification bodies are neither stored nor logged.
2. **Task-directed amount restriction:** §12.4's optional `amount_cents` is a consistency assertion, never a substitute for the saved order price. No arbitrary caller amount is charged or linked.
3. **Existing connect-kit authentication:** runtime actions use `OPEN_CONNECTOR_URL` / `OPEN_CONNECTOR_TOKEN` exactly as frozen. OAuth start and connection removal are existing **admin** endpoints, requiring the additional server-only `OPEN_CONNECTOR_ADMIN_TOKEN`. A runtime token is not silently elevated and no global connector auth policy was weakened.
4. **Existing connect-kit configuration model:** app ID/secret use the kit's built-in required `clientId/clientSecret` settings. `clientConfigFields` describes only extra metadata, so it is empty instead of introducing duplicate app-secret fields that the exchange would ignore. Production OAuth endpoints, JSON exchange, secret-post authentication, `session=false`, space-separated scopes and the five frozen scopes are retained. Dedicated sandbox deployments can set `SQUARE_ENVIRONMENT=sandbox` for generation **and** runtime; credentials/environments must not be mixed.
5. **Durable implementation detail:** IDs-only system inbox rows and immutable creation intents reuse append-only `dl_events`, with completion in `dl_webhook_events`. No migration/schema drift or token columns. The private system inbox avoids selecting an arbitrary workspace when several workspaces share a merchant.

## Required deployment configuration (names only)

| Process | Name/config | Required value/source |
|---|---|---|
| cloud-api | `OPEN_CONNECTOR_URL` | Internal origin of the hosted connector reachable from cloud-api; no `/v1` suffix, query or embedded credentials. No localhost default. |
| cloud-api | `OPEN_CONNECTOR_TOKEN` | Same secret as connector `OOMOL_CONNECT_RUNTIME_TOKEN` (or a valid issued runtime token). Never sent to clients. |
| cloud-api | `OPEN_CONNECTOR_ADMIN_TOKEN` | Same secret as connector `OOMOL_CONNECT_ADMIN_TOKEN`, for OAuth start and alias deletion only. |
| cloud-api | `SQUARE_WEBHOOK_SIGNATURE_KEY` | This Square app/environment's subscription signature key. |
| cloud-api | `SQUARE_WEBHOOK_URL` | Exact external notification URL, normally `https://api.allternit.com/api/v2/delivery/webhooks/square`. Register precisely this URL in Square; no inferred proxy host, normalization or added trailing slash. Staging uses its own exact HTTPS URL/key. |
| connector | `OOMOL_CONNECT_ORIGIN` | Actual public HTTPS connector origin. The app's registered OAuth redirect URL must be exactly `<OOMOL_CONNECT_ORIGIN>/oauth/callback`. This is the connector callback, not a cloud-api callback. |
| connector | `OOMOL_CONNECT_ADMIN_TOKEN`, `OOMOL_CONNECT_RUNTIME_TOKEN` | Distinct protected admin/runtime secrets; admin endpoints remain private to trusted services/operators. |
| connector | `OOMOL_CONNECT_ENCRYPTION_KEY`, `OOMOL_CONNECT_DATA_DIR` | Existing encrypted persistent connector storage configuration; retain it across restarts. |
| connector + catalog generation | `SQUARE_ENVIRONMENT` | `sandbox` for a separate sandbox deployment; unset/production defaults to `https://connect.squareup.com`. Sandbox uses `https://connect.squareupsandbox.com`. Regenerate catalog in the same environment as runtime. |
| operator provisioning only | `SQUARE_APPLICATION_ID`, `SQUARE_APPLICATION_SECRET` | Suggested deployment secret names mapped to connector `PUT /api/oauth/configs/square` fields `{clientId,clientSecret}` or entered in its existing OAuth settings UI. These env names are **not** automatically read by cloud-api/connector. Never put their values in this repository. |

Register only `payment.updated` for this webhook. Requested OAuth scopes: `MERCHANT_PROFILE_READ ORDERS_WRITE PAYMENTS_WRITE ORDERS_READ PAYMENTS_READ`. No customer/refund/payout/subscription scope. Existing personal-token/customer actions remain available to existing users with appropriate personal tokens.

For a dedicated delivery connector, an operator may limit `OOMOL_CONNECT_ALLOWED_ACTIONS` to `square.list_locations,square.create_payment_link,square.retrieve_payment_link,square.get_payment` and disable proxies using the existing policy settings. Do not impose that restriction on a shared legacy connector without reviewing its existing clients.

### Source-only runtime/deployment findings and real activation blockers

Read `routes/connections.rs` and **`services/connections_catalog.rs`** (there is no `routes/connections_catalog.rs`). They implement the cloud connect-kit catalog/runner flows, not a hosted Square runtime transport. No existing cloud `OPEN_CONNECTOR_URL/TOKEN` wiring was found. The new adapter therefore calls the connector's actual supported APIs rather than inventing a connect URL.

`services/open-connector/src/server/connect-server.ts`, `server/api/{auth,runtime-api}.ts`, `oauth/{oauth-flow-service,oauth-client-config-service}.ts` establish the endpoints, response envelopes, `x-oo-connector-alias` support, distinct admin/runtime authentication and `/oauth/callback` state flow used here.

`services/open-connector/src/server/index.ts` defaults to `HOST=127.0.0.1`, `PORT=3000` and a localhost OAuth origin. `scripts/dev-stack-watch.cjs` starts a loopback Desktop/local connector at port 8014; **that is not a cloud service address**. `services/open-connector/docker-compose.yml` is a standalone upstream-image example with port 3000 and persistent storage, not evidence of a deployed Allternit Square runtime. The inspected cloud-api deploy source does not deploy/configure this connector. **Cloud-to-connector reachability and a public connector callback origin remain unproven deployment blockers.** Use a hosted connector built from this source, not an unmodified upstream image that lacks these actions.

Generated connector registry/catalog files are absent/ignored in this checkout and were not generated during this no-build task. They must be generated from the updated source for the deployed connector (including sandbox environment selection). Missing developer app credentials, seller consent, webhook subscription/key and selected location are activation gates, not reasons to omit code. No production or sandbox environment was contacted to test these gates.

## Verification performed vs written

**Executed:** `rustfmt --edition 2021` on the three owned Rust files, then `rustfmt --edition 2021 --check` on them; `git diff --check`. These are formatting/syntax and whitespace checks only, not Rust compilation or behavior verification. Caller/route/schema/provider interfaces were inspected by source. No LSP/typecheck success is claimed.

**Written, NOT executed:**

- Rust pure regressions: amount from saved order; exact external URL/raw-byte HMAC binding; payment/order/location/amount/currency binding and refund classification.
- Rust real-Postgres route regressions: role/tenant rejection, foreign location rejection, concurrent duplicate link creation, original idempotency key after lost response and revision edit, invalid signatures, merchant and amount mismatches, duplicate events, refund followed by an old completed event, retryable failed inbox acceptance, same merchant in two workspaces resolving the matched order, and actionable missing configuration. The upstream stub refuses every action outside the four delivery actions.
- TypeScript: fixed-price quick-pay mapping, invalid amounts/redirects, encoded link/payment reads, personal token/OAuth validation, no charge/refund/complete/cancel actions in provider metadata, safe errors, absolute Square token expiry and existing relative-expiry precedence.

### Exact train checks (not run here)

With the train's existing dependencies and isolated Postgres configured through `TEST_DATABASE_URL`:

```sh
cargo test -p allternit-cloud-api --lib routes::delivery::square
```

From `services/open-connector` in the **train**, with `SQUARE_ENVIRONMENT` matching the intended deployment:

```sh
pnpm run generate:catalog
pnpm exec vitest run src/providers/square/runtime.test.ts src/oauth/oauth-token-square.test.ts src/oauth/oauth-flow-service.test.ts src/server/connect-server.test.ts
pnpm run typecheck
```

The coding lane ran none of these commands. The train also compiles cloud-api and checks the existing delivery/MCP consumers in its normal shared-backend validation. No S3 public signature was changed and the router was already registered.

### Manual sandbox acceptance (human-authorized staging only; not performed)

1. Provision a separate Square Sandbox app, connector store, sandbox-generated catalog, public callback origin, exact webhook URL and signature key. Configure its five scopes and `payment.updated`. Never use a production token for these checks.
2. Owner taps connect and completes the real Square seller OAuth consent. Verify callback state is single-use and alias is the workspace id. Status must be disconnected/actionable before credentials or service exist; after consent it shows the correct seller and active USD locations. Foreign/inactive/non-USD location selection fails. Dispatcher cannot connect/disconnect/select; driver cannot use Square settings/pay-link routes.
3. Create an order with a saved test price. Verify mismatched `amount_cents` fails, two simultaneous pay-link requests return the same link, and the order revision advances once. Simulate loss of the first connector response, edit a non-price order field, retry and verify the original idempotency key/link is reused. Verify an outstanding link is not replaced after a price change.
4. Pay through the **Sandbox hosted checkout** using Square's documented sandbox test mechanism. Observe IDs-only durable acceptance followed by paid state/event within worker polling latency, without opening any crew page. Replay the event; no duplicate state transition. Exercise wrong raw bytes, URL/key/signature, wrong merchant/order/location/money/currency and an unrelated payment; no false paid state.
5. Temporarily deny staging inbox writes; the verified webhook must return 503. Restore writes and retry; it returns 200 only after durable acceptance. Simulate connector unavailability after acceptance and restart cloud-api; a webhook request alone restarts the worker and pending IDs reconcile when the connector returns.
6. Connect the same sandbox seller to two workspaces. Pay one workspace's persisted link and verify only its order changes, irrespective of which workspace sorts first. Verify neither an unknown order nor ambiguous stored matches affect money.
7. Perform a sandbox refund from Square's own dashboard (Allternit has no refund action), then replay an old completed notification. State remains refunded. Change the workspace's selected location and verify historical payments still bind to the location captured by their link intent.
8. Exercise token refresh using Square's absolute expiry and persistent store. Disconnect; alias is removed, status becomes not connected and no token reaches a delivery response/log. Reconnect the original merchant to resume pending reconciliation. No text should be sent by any pay-link/webhook operation.

Authoritative Square references inspected on 2026-12-11: [CreatePaymentLink](https://developer.squareup.com/reference/square/checkout-api/create-payment-link), [RetrievePaymentLink](https://developer.squareup.com/reference/square/checkout-api/retrieve-payment-link), [GetPayment](https://developer.squareup.com/reference/square/payments-api/get-payment), [webhook verification](https://developer.squareup.com/docs/webhooks/step3validate), [OAuth authorize](https://developer.squareup.com/reference/square/o-auth-api/Authorize), [ObtainToken and absolute expiry](https://developer.squareup.com/reference/square/o-auth-api/obtain-token), [token refresh/revocation](https://developer.squareup.com/docs/oauth-api/refresh-revoke-limit-scope).
