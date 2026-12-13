# S9 delivery MCP handoff — dag_430510 / n_6847

Date: 2026-12-11. Status: S9 implementation written locally; compilation and tests intentionally NOT executed. This is not a deploy or a claim that S7/S8/S11 are integrated. Sentinel records lane completion, not production readiness.

## Surface Matrix

| Surface | S9 result |
|---|---|
| Desktop | Shared cloud backend written; S11/S13 host/UI wiring remains in its assigned lanes |
| Web + phone | Same backend; S11/S13 session/proof, first-run and location host wiring required |
| PWA | Same backend; separate PWA release remains coordinated |
| iOS | Same backend; S16 first-party/location/session-proof host wiring required |
| Android | Same backend; S14 first-party/location/session-proof host wiring required |
| Gizzi | Six model tools supported through the OAuth paths below; S15 must replace its device/API-key assumption |
| Backend | Protocol, 21 schemas, in-process REST dispatch, identity bridge, scopes, consent and resource/onboarding written; uncompiled |
| Docs | Contract §9.3 amended explicitly; this handoff and sentinel written |

## Files and preservation

- New `cmd/allternit-cloud-api/src/routes/mcp_edge_delivery.rs`: `/mcp/delivery` GET/POST and its exact RFC 9728 metadata route, six model tools and 15 tools tagged `_meta.ui.visibility=["app"]`, closed input schemas including nested objects, resource access, onboarding and shared REST dispatch. `tools/list` returns all 21 definitions; hosts filter app-only definitions out of model context. No runtime relay or HTTP self-fetch.
- New `cmd/allternit-cloud-api/assets/delivery-crew.v1.html`: deliberately minimal static placeholder for `include_str!`. S11 replaces this asset whole. It contains no tenant data and does not claim to be the finished crew UI.
- `routes/mcp_edge.rs`: ONE delivery router merge; existing `/mcp`, `/mcp/server`, `/mcp/phone` implementation unchanged. `routes/mod.rs`: module registration.
- `routes/delivery/mod.rs`: minimal `session_user` change to read the private task-local verified identity before ordinary Clerk resolution. User/intake limits still run. The private setter is scoped exclusively around `delivery::routes().with_state(...).oneshot(...)`. No caller-supplied identity header is forwarded or trusted. Context drops on completion/cancellation and is not inherited by spawned tasks.
- `routes/edge_auth.rs`: additive `delivery` trusted-issuer target, audience and scope selection. Existing token verification/signing/replay protection and org-consent implementation reused. Delivery defaults to read-only; explicit scope requests may contain only `delivery:read` / `delivery:write`. Existing agents/connectors grants keep their old scopes.
- `routes/mcp_oauth_approvals.rs`: additive valid consent target `delivery`.
- `src/lib.rs`: necessary transport CORS request headers `mcp-protocol-version`, `mcp-method`, `mcp-name`; exposes `WWW-Authenticate`. Preserved the existing S4 public-tracking and delivery CORS changes.
- `Cargo.toml`: enables the existing `tower` dependency's `util` feature in normal dependencies for production `oneshot`; it was previously explicit only in dev dependencies. No new package/version or install; existing lockfile retained.
- Contract §9.3 records these auth/onboarding/bootstrap/CSP clarifications explicitly.

The copied S4/S5/S6 handlers, migration edits, S3 handlers and account-erasure changes were preserved. No edits were made to `crew.rs`, `orders.rs`, `intake.rs`, `pings.rs`, `public_track.rs`, `routing.rs`, migration 184 or `account_erase.rs` during S9. Existing AGENTS/.codex changes and routing deployment files were left alone.

## REST and protocol behavior

The protocol uses the existing `mcp_protocol` preflight/finish, legacy initialize negotiation, modern server/discover/version/header validation, and result decoration. Ping returns an empty result; notifications receive empty HTTP 202. GET authenticates/consents then returns 405 with `Allow: POST`: no server-initiated stream, session id or persistent session. Responses are private/no-store. Missing/bad auth gets the delivery OAuth metadata challenge. Missing config gets 503.

Every operation uses the actual delivery REST router, forwarding only caller Authorization and the selected workspace header. Explicit `workspace_id` replaces the incoming workspace header; it cannot create membership. Request bodies are bounded at 12 MiB, REST response collection at 16 MiB, and model-photo decoded data at 8 MiB; the real photo handler also enforces MIME/magic/role/size. Query/path values are encoded, never interpreted as URLs. Errors remain `isError:true` plus `structuredContent.error`; REST OCC, roles, tenancy and limits remain authoritative.

`delivery_book` reads the current revision then calls the existing atomic REST book handler. That handler already confirms drafts and books in one transaction; there is no separate persistable confirmation in the adapter. Model schemas never accept/forward `approve` or `surface`. App mutations also reject inline approval; only `delivery_approve_texts` dispatches to `/messages/approve`. Exact text/recipient/hash/expiry and queue decisions remain S8's responsibility.

## S11 host credentials and onboarding — required wiring

- Endpoint: `<MCP_PUBLIC_URL>/delivery`, normally `https://mcp.allternit.com/mcp/delivery`. Connector id **`allternit-delivery`**, app/shelf ref **`delivery`**, resource **`ui://allternit/delivery`**, MIME **`text/html;profile=mcp-app`**.
- First-party host may use `Authorization: Bearer <Clerk session JWT>`. It must be a real verified Clerk subject with nonempty `sid` and no OAuth scopes; this grants the read/write session equivalent. All data operations still require membership and roles.
- Alternatively Authorization may be a supported, consented MCP OAuth bearer. The private identity bridge makes this work with the Clerk-only REST handlers. OAuth app-only calls additionally need **`X-Allternit-Human-Proof: <unscoped Clerk session JWT>`**, verified to have the SAME subject and a nonempty `sid`. Read/write scope checks remain independent; proof never widens a read-only token.
- **Every approval needs X-Allternit-Human-Proof even when Authorization itself is a Clerk session.** The trusted host must attach it only after showing the exact body/recipient and receiving the real review tap. Never expose the token to the iframe/model, put it in tool arguments/_meta, or let iframe/model-supplied headers choose it. Surface must be `delivery_app`, `ios_sheet`, `android_sheet`, `desktop_inbox`, `web_inbox` or `gizzi`; missing/notification/unrecognized surfaces return `review_required`. A text-only OAuth bearer plus a claimed surface is insufficient.
- Existing host wiring points: `allternit-ai/src/lib/ai/mcp/app-bridge-api.ts` and the runtime bridge `cmd/allternit-api/src/mcp_apps.rs::run_bridge_from` / `bridge_to_connector`. S11 must carry trusted Authorization/proof/workspace into the cloud call rather than assume the existing generic bridge injects them. iOS first-party checks are in `surfaces/allternit-mobile/ios/Features/Chat/Views/AnswerCards/McpAppBridge.swift` (`AnswerAppRegion.isFirstPartyApp`); Android host is `surfaces/allternit-mobile/android/feature/chat/.../McpAppHost.kt`. S14/S16 own their adaptations.
- **First run clarification from Eoj:** an authenticated user with zero delivery memberships CAN list/read the static crew resource. Bootstrap with `{}` returns `{workspaces:[],selection_required:true,can_create_workspace:true}`. Use the operations below to create a workspace or accept an invite; then bootstrap the selected id. Existing members' resource access resolves a real membership; multiple memberships need `X-Delivery-Workspace`, and a foreign selected workspace is refused. The resource contains no tenant data. Non-onboarding tools/operations still go through the real membership/role checks.
- With multiple workspaces, keep `X-Delivery-Workspace` on resource requests too; it is not a resource URI suffix. For tool requests use `workspace_id` or that header. No global server selection state exists.

### Bootstrap operations (explicit §9.3 amendment)

All use `delivery_bootstrap`; schemas are returned in `tools/list`, not an arbitrary URL/body escape hatch. Optional `workspace_id` selects membership. Omit `op` for aggregate configuration. `data` objects reject extra properties.

| op | Extra arguments | Actual REST handler |
|---|---|---|
| `workspaces` | none | GET `/workspaces` |
| `create_workspace` | `data:{name,brand_name?,reply_phone?,tz?}`; REST defaults brand to name | POST `/workspaces`, seeds owner/types/templates |
| `workspace_save` | `data` of §7.1 editable workspace fields | PATCH `/workspace`; REST enforces dispatcher field restrictions |
| `members` | none | GET `/members` |
| `invite` | `data:{email,role}` | POST `/members`; returns code, never sends email |
| `member_save` / `member_remove` | `id` (user id), `data:{role?,display_name?}` for save | PATCH / DELETE `/members/:user_id`; last-owner guard remains in REST |
| `accept_invite` | `code` | POST `/invites/:code/accept` |
| `trucks_list/create/save/remove` | create/save `data:{name?,capacity_units?,skills?,active?}`; save/remove `id`; create requires name | corresponding `/trucks[/:id]` route |
| `stores_list/create/save/remove` | create/save `data:{name?,address?,lat?,lng?,notes?}`; id for save/remove | corresponding `/stores[/:id]` route |
| `reps_list/create/save/remove` | create/save `data:{store_id?,name?,phone?,opted_out_at?}`; id for save/remove | corresponding `/reps[/:id]` route |
| `sender_phone_save` / `sender_phone_remove` | save `data:{device_id,label,sim_subscription_id?}` | POST / DELETE `/sender-phone` (S8) |
| `order_type_save` | `id`, `data:{label?,triggers?,required?,steps?}`, closed nested schemas | PATCH `/order-types/:id`; no flow/key/stops editing |

Create operations on master data require name. The default aggregate includes workspace/role, workspaces, trucks, stores, reps, order_types and templates. Other 14 app-only tools retain their §9.2 names; their exact argument schemas are in `tools/list` / `tools()` in the new source. Template preview uses the contract's **POST `/templates/:kind/preview`**.

## Exact catalog/shelf registration path for S11

These are existing source paths, not a claim registration was done in S9:

1. **Cloud app catalog snapshot:** `cmd/allternit-cloud-api/src/services/connections_catalog_apps.json` (entry id / connector id `allternit-delivery`, server URL above, interactive true). Its parser/availability policy is `cmd/allternit-cloud-api/src/services/connections_catalog.rs::build_items` (catalog construction) and `apply_online`, served by `routes/connections.rs` at **GET `/api/v1/connections/catalog`**. The current generic app path sets `runs_on:"computer"` and requires a computer online: S11 must explicitly handle this cloud-first-party app rather than inherit that gate. If adding a base connect-kit row, coordinate `BASE_IDS` so it is not duplicated.
2. **Actual app shelf registration:** `cmd/allternit-cloud-api/src/routes/apps.rs::shelf`, **GET `/api/v1/apps`**. This currently produces artifact and recorded vendor rows, with no delivery/first-party row. Add the trusted delivery row with **ref `delivery`** here in coordination with S13's first-party install/capability rules; do not mint an arbitrary per-user vendor id and expect ref `delivery` to appear. Relevant install policy is `apps.rs::install` and its target resolver. S9 does not alter shelf/install trust.
3. **Desktop/web/phone/PWA consumer:** `allternit-ai/src/components/apps/AppsShelf.tsx` → `src/lib/artifacts/runtime/api.ts` (`appsApi.shelf`) / `types.ts` (`ShelfRow`, currently artifact/vendor kinds) → `src/lib/apps/open-app.ts` (current row navigation). S11/S13 must make the trusted row open the MCP resource and accommodate its kind rather than route it to a nonexistent artifact/vendor page. Base connect-kit client catalog is `src/components/connect-kit/registry.ts`.
4. **MCP Apps Discover is a different list:** `allternit-ai/src/views/mini-apps/mini-apps-model.ts::OFFICIAL_SERVER_ITEMS` / `use-mcp-apps-data.ts`; do not edit generated third-party `official-servers.ts` and mistake that for shelf registration. Built-in runtime bridge dispatch belongs in `cmd/allternit-api/src/mcp_apps.rs::run_bridge_from`. Public edge Server Card/AI catalog is separately `routes/mcp_edge_cards.rs` (unchanged in S9); add the remote there if S11 exposes Delivery in that catalog.
5. **Consent UI:** S11 must extend `allternit-ai/src/lib/gateway/mcp-approvals-api.ts` target parsing and `src/components/mcp/McpApproveView.tsx` copy for target `delivery`. Backend now accepts that target. Without the UI change the profile-token approval link cannot complete through the current page.

## S15 / Gizzi auth handoff

Supported model access is **Clerk OAuth `profile` with a named client + an active user approval for target `delivery`**, OR the existing **trusted-issuer ID-JAG → `/oauth2/edge/token`** grant for resource `<MCP_PUBLIC_URL>/delivery`, with org consent for `delivery` and explicit `delivery:read delivery:write` when writes are needed. Audience-bound tokens for agents/connectors/phone do not open delivery. Trusted-issuer delivery grants default to read-only and check org membership/consent again on every call.

The PR #3854 device/API token assumption does **not** authenticate delivery. `allternit_*`, project `alt_live_*`/`alt_test_*` and bot CLI keys are refused; unrelated `alt_oat_*` platform OAuth tokens are not accepted by this MCP verifier either. S15 must obtain the supported Clerk OAuth/consent flow (or configured ID-JAG flow), not forward the device key as if it were a Clerk session. No API-key-to-user/header shortcut was added. The six model tools can create holds but cannot approve them. An interactive Gizzi review using surface `gizzi` still requires matching host-controlled Clerk session proof; if unavailable, open the first-party Delivery review screen and leave the hold unapproved.

## Resource metadata and precise CSP

Resource content carries `_meta.ui.permissions.geolocation={}`, `_meta.ui.prefersBorder=true`, `_meta["allternit.com/firstParty"]=true`, `connectorId=allternit-delivery`, `appRef=delivery`, and `capabilities:{location:true}` under that `allternit.com/` namespace. S13/S14/S16 must bind trust to the known first-party connector/server and granted location capability; arbitrary vendor metadata is not authority.

Coordinator-approved CSP amendment: `resourceDomains=["https://cdn.jsdelivr.net","https://tiles.openfreemap.org"]`, `connectDomains=["https://tiles.openfreemap.org"]`, `frameDomains=[]`, no base domain or arbitrary network. S11 must keep glyph/sprite URLs on the permitted tile origin. No blob grant was added. The current `allternit-ai/mcp-sandbox-proxy/sandbox.js::cleanDomains` drops `blob:` and its CSP has no dedicated worker directive. If S11's MapLibre integration needs a blob worker, S11/S13 must add a narrowly validated first-party worker policy; adding `blob:` to generic domains will silently fail today. This is a concrete host integration dependency, not a reason to broaden general script/connect permissions.

## Verification and train checks

Executed only: `rustfmt --edition 2021` on the new file, its `--check`, rustfmt parse-to-stdout with `skip_children=true` on changed existing Rust modules, and `git diff --check`. These passed. Rustfmt proves parse/format, not types or runtime behavior. No build, typecheck, suite, dev server, commit, push, deployment, installation, agent, paid operation or external send was run.

Written, NOT executed: focused schema/visibility/selector/range tests; nested approval-smuggling refusal; audience/scope/profile/session separation; absent/bad/project credentials; missing/bad human proof and non-review surfaces; actual REST tenant isolation and task-local cleanup; external valid API-key refusal; bootstrap create/selection; protocol initialize/unknown method/tool/resource/notifications/GET; resource authorization; zero-workspace static-resource → data refusal → workspace-create → bootstrap flow; regression existing `/mcp`, `/mcp/server`, `/mcp/phone` stay auth-gated. Adjacent edge-AS tests cover delivery scope default/selection and rejection of other servers' scopes.

Exact train commands from repo root, when the train is authorized (NOT run here):

```sh
cargo test -p allternit-cloud-api --lib routes::mcp_edge_delivery::tests -- --test-threads=1
cargo test -p allternit-cloud-api --lib routes::edge_auth::tests -- --test-threads=1
cargo test -p allternit-cloud-api --lib routes::mcp_oauth_approvals::tests -- --test-threads=1
cargo test -p allternit-cloud-api --lib routes::mcp_edge::tests -- --test-threads=1
cargo test -p allternit-cloud-api --lib routes::mcp_edge_cards::tests -- --test-threads=1
cargo test -p allternit-cloud-api --lib routes::delivery:: -- --test-threads=1
```

Use the repository's existing schema-per-test PostgreSQL fixture with pg_trgm available in public; fixture applies migration 184. Run the train's normal cloud-api production build/smoke check too, which checks the normal-dependency `tower::ServiceExt` path. After S7/S8 integration, verify every Square/messages/sender/template-preview route through BOTH REST and the corresponding MCP tool, including hash mismatch/expiry/quiet-hours/driver-own-route/daily-cap and proof denial. On each client, verify zero-workspace creation, multi-workspace selection, spoofed header rejection, model/app tool separation, actual review gesture proof wiring and location permission/stop teardown. Those client/queue checks were not executed here.

## Real remaining integration dependencies

- S7 `square.rs` and S8 `texts.rs` / `outbox.rs` in this checkout are still their pre-existing stubs. Their router functions return empty routers; text hold/approve helpers fail safe. S9 maps their specified real REST paths, but does not replace them with a second business implementation. Pay link, Square, messages, sender registration and template preview need those lane implementations before end-to-end acceptance.
- S11 replaces the included placeholder and registers the catalog/shelf/host entry and consent target above. S13 owns trusted location/install and any necessary worker policy; native lanes own their hosts. This lane cannot claim those screens work yet.
- Tests are authored and source parsed, not compiled/executed. Train must resolve any compile/integration failure before claiming verified delivery.
