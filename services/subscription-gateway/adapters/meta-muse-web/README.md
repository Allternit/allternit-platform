# meta-muse-web: Meta Muse via its website (ui_bridge)

Lane `ui_bridge`, guarantee `best_effort`, mode `linked`, account = the user's own Meta account. Vendor `meta`, look pack `muse`, catalog profile `meta-web` (`gateway-catalog.json`, `adapterPending: true`, PR #3612). Plan: `handoffs/runtime-views-everywhere-2026-12-03/PLAN-vendor-bot-cards.md` section 7 and step 14.

**Status: OFFLINE ONLY: not checked live.** Eoj has no Muse account (12-04), so this adapter was built and tested without ever opening Muse. Every selector, the entry URL and the fixtures are inferred. Nothing here is live-verified until a consented session runs (plan step 28).

## What is inferred, what is not
| Item | Status | Basis |
|---|---|---|
| Muse is Meta's and has a web app | public evidence | muse.ai footer "© Meta 2026"; Meta's launch post names muse.ai as a web app (FINDINGS-muse-public-check.md) |
| `ENTRY_URL` = `https://ai.meta.com/muse/` | **UNVERIFIED** | matches the catalog `loginUrl`; that page only links downloads |
| `WEB_APP_URL` = `https://muse.ai/` | **UNVERIFIED** | public "Log in" field seen there; the signed-in host is gate G-Muse-1 |
| every selector in `selectors.ts` (pack `muse-v1`) | inferred / guess | public descriptions only: chat, Activity log, goals/action plans, approvals |
| fixtures (`fixtures/*.html`, from `fixtures/markup.ts`) | inferred | written, not captured; each file carries an "INFERRED fixture" comment |
| plans (Free, Power, Maximum), US-only | second-hand | press, not Meta |
| MCP connector use, WhatsApp fallback | not covered here | gates G-Muse-2 and G-Muse-3 |

## Surface
| AAI | Behaviour |
|---|---|
| `agent.list` / `identity` | one agent, `meta-muse:main`, "Muse", look pack `muse` |
| `context.open` | opens Muse's one thread; history before the open is not replayed (`resume: false`) |
| `context.message` | paced, idempotent by `correlationId` (one UI send) |
| events | `message.delta/completed`, `activity.started`, `tool.called` (one per Activity log entry, same `entryId` re-emitted when its status changes), `approval.requested/resolved`, `task.updated` (goals) |
| approval | `payload.variant = "approve"`; only a human answers, by clicking inside that card |
| takeover (Muse needs the person) | `payload.variant = "handoff"`, `needsYou = true`; `POLICY_DENIED` even for a human |
| `agent.tasks` | read-only goals with progress; cannot create or cancel |

Failures: usage allowance banner => `RATE_LIMITED` (cooldown that outlives the banner); verification, captcha, unusual-activity or checkpoint => `LANE_BLOCKED`, **latched, never retried, never solved**; selector drift => `ADAPTER_DRIFT`, latched until `clearHalt()`; signed out => `AUTH_REQUIRED` (`AUTH_REVOKED` after a good session); region block => `VENDOR_UNAVAILABLE`.

## Auth and launch
`browser_session`: the user signs in themselves in a dedicated Chrome profile. No password or cookie paste, ever; the adapter never reads cookies, storage or profile files. Nothing opens Chrome unless `SUBS_GATEWAY_MUSE_CONSENT=1` and a profile exists (`SUBS_GATEWAY_MUSE_PROFILE_DIR`, or the profile the gateway resolves for provider `meta`). The window is a real Chrome window placed off screen, never headless (claude.ai shows Cloudflare to headless Chrome; Meta is assumed the same).

## Live window (needs PR #3617)
`browser-driver.ts` exposes `cdpSession()` and `WINDOW_SOURCE_KEY = "meta-muse-web"`. This PR does not touch `hidden_chrome.ts`, `pool.ts`, `_shared/screencast.ts` or `window-input.ts` (step 8a, #3617, `feat/gateway-window`). Once #3617 is merged, `aai.ts` registers the source the same way Grok Bot does:
`registerWindowSource(WINDOW_SOURCE_KEY, () => driver.cdpSession())` (done in `aai.ts`), plus the off-screen launch flag in the shared hidden-Chrome code.

## Still to do (live session, plan step 28)
Confirm the signed-in host (G-Muse-1), record the real selectors, rewrite `selectors.ts` and the fixtures from them, fix the wording guesses (Approve/Deny, Stop, Activity, Goals), and add `look-profile.json` (plan step 5).
