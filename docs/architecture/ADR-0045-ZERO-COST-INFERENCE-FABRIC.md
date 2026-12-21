# ADR-0045: Zero company cost inference policy (Inference Fabric, slice 1)

- **Status:** Accepted (slice 1 built; not deployed)
- **Date:** 2026-12-03
- **Owners:** Cloud API

## Decision

Allternit Cloud gets an opt-in **zero company cost** policy on the existing `POST /v1/chat/completions`. A caller sends `X-Allternit-Cost-Policy: zero_company_cost`. The request then runs only on a route that costs Allternit nothing for tokens or GPU time, with a quota reservation, or it fails with a machine error. It never falls back to a route Allternit pays for. Without the header nothing changes.

The policy layer lives in `cmd/allternit-cloud-api/src/services/zero_cost/` and reuses the existing router, BYOK keys, model-host relay and metering. It is not a second router.

## Why

The goal is to serve inference without Allternit paying for model tokens or GPU execution. On 2026-12-03 every free provider tier and compute programme in the research inventory was checked against its official pricing, rate-limit and terms pages. None is eligible to serve paying customers on a company-held key today:

- some terms ban resale or sharing of API access;
- some free tiers use prompts for training or human review, or exclude EEA/UK/CH users;
- some need a card and bought credits, so they are not free;
- for some, the terms could not be read, and unknown means blocked.

Notebook compute (Colab) forbids serving. Rented GPUs are off by owner decision.

Two route classes already cost Allternit $0 and are fully under the user's own terms:

| Class | Route | Existing code |
|---|---|---|
| `user_byok` | the caller's own provider key | `services/inference_keys.rs`; metered with `charge_user=false` |
| `user_device` | the caller's own model host (browser WebGPU tab or device) | `routes/model_hosts.rs` relay, owner only |

Slice 1 therefore ships the registry with every company route disabled, and a working path over these two classes.

## Design

```
POST /v1/chat/completions + X-Allternit-Cost-Policy
  -> auth, Clerk restriction, project spend gate, hard-line check (unchanged)
  -> policy::from_headers        unknown value -> 400 POLICY_UNSUPPORTED
  -> resolve candidate           own BYOK key, else own online host serving the model
  -> registry::find + evaluate   fail closed (see rules)
  -> quota::reserve_at           one transaction; idempotency key
  -> dispatched -> dispatch      existing byok_chat_completions or model_hosts::relay_chat
  -> guard_stream / reconcile_json   reconcile actual usage, or release
```

Fail-closed rules (`policy::evaluate`, in order): no route → `NO_ELIGIBLE_ROUTE`; class is not `user_byok` or `user_device` → `PERMISSION_UNVERIFIED` (`allow_paid_fallback=true` never changes this; the company budget is 0); route disabled → `PERMISSION_UNVERIFIED` with its reason; company cost unknown → `PRICE_UNVERIFIED`; company cost not 0 → denied; commercial permission not recorded → denied; review date passed → denied.

Quota (`migrations_pg/173_zero_cost_quota.sql`): `zero_cost_quota_windows` (per user per UTC day, BIGINT counters) and `zero_cost_reservations` (states `RESERVED`, `DISPATCHED`, `RECONCILED`, `RELEASED`, `UNKNOWN`; unique `(user_id, idempotency_key)`; `company_cost_micro_usd` always 0; no prompt text). A conditional `UPDATE … WHERE used + reserved + estimate <= limit` makes concurrent reserves safe. A dispatched request that ends without usage becomes `UNKNOWN` and keeps its hold until the UTC day rolls. Defaults: `ZERO_COST_DAILY_REQUESTS=500`, `ZERO_COST_DAILY_TOKENS=2000000`.

Errors: JSON `{"error":{"type":"zero_cost_policy_error","code":…}}` with codes `NO_ELIGIBLE_ROUTE` (403), `PERMISSION_UNVERIFIED` (403), `PRICE_UNVERIFIED` (403), `QUOTA_EXHAUSTED` (429 + `Retry-After`), `DUPLICATE_REQUEST` (409), `POLICY_UNSUPPORTED` (400).

## Not covered by slice 1

- `/v1/responses` refuses the header with `POLICY_UNSUPPORTED`; it does not use the chat-completions gate.
- `plan/`, `copilot/` and linked Claude organisation models refuse the header with `NO_ELIGIBLE_ROUTE`.
- OAuth app tokens refuse the header.
- A duplicate idempotency key returns 409; the first response is not replayed.
- `PRIVACY_MISMATCH` is not implemented: requests carry no privacy class yet.
- The existing Cloud wallet still uses float USD. Only the new tables use integer units.

## Registry (code constants, `services/zero_cost/registry.rs`)

| Route | Class | Status 2026-12-03 |
|---|---|---|
| `user_byok:<provider>` (each provider in `key_provider_ids()`) | user_byok | enabled, except `google` (free-tier data use and EEA/UK/CH limits; owner decision) |
| `user_device:model_host` | user_device | enabled |
| `company_funded:cloudflare_workers_ai` | company_funded | disabled: conditional, terms read pending |
| `company_funded:groq`, `google_gemini`, `openrouter_free`, `ai_horde`, `pollinations`, `sambanova`, `public_ai` | company_funded | disabled: blocked (reason stored per route) |

Every record carries `verified_at` 2026-12-03 and `review_expires_at` 2027-03-03. After that date the policy denies the route until someone checks it again and updates the date. Admins see the live view at `GET /api/v1/admin/zero-cost/routes` and on `platform.allternit.com/admin/funding`.

## Later phases (spec phases 2–5)

- **Private workers:** extend `allternit-node` with an inference capability and leases. Reuse the Fabric node registry (`cmd/allternit-api/src/fabric/node_registry.rs`: enroll, heartbeat, capacity, assignments). Do not add a second overlay.
- **Company free routes:** turn one on only after its terms are read and approved in writing, on an account with a real hard stop, behind its registry record.
- **Community or volunteer pools:** only for explicitly public, non-sensitive work. Volunteers see prompts in plaintext.

## Personal free keys · 2026-12-20

The zero-company-cost header cannot establish that a provider charges the user zero.
Keep the existing credit and paid BYOK rules. Store checked personal keys under
a versioned free_only status. Ordinary routing reads only active keys. A key replacement
compares the previous nonce atomically. A stale proof cannot overwrite a newer key.
Clients select a provider first and confirm every change after a provider 429.
Free chat is session-only, text-only and never a default. Review expiry, regional
eligibility, model, endpoint, price and user quota are gates before dispatch.
See surfaces/docs/operations/free-keys.mdx for operational limits and review steps.
