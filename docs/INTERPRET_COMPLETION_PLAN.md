# Finish Interpret — implementation contract and acceptance

Eoj: finish the full researched product, 2026-12-09. The existing foundation is not full completion. Preserve optional Voice → Interpret entry; never restore a Home promotion. No commits/pushes, deployment, paid provider execution, Stripe writes, outreach or invented readiness evidence. Work in existing isolated core/web trees. No proactive delegation; shared infrastructure is reused.

## Surface Matrix

| Surface | Plan | Required coverage |
|---|---|---|
| Backend | BUILD | agency identity/roles/policy and sponsored accounting, bounded guest admission, review/correction/human audio, PDF/text context, reporting |
| Desktop | BUILD | complete polished reading/conversation, agency desk, human room, guest/client entry, account/usage |
| Web desktop | BUILD | same shared workspace plus public Interpret landing/start/guest routes |
| Web phone | BUILD | adapted voice/reading/guest and staff review sheets |
| PWA | BUILD | same phone flows with visibility/network/audio cleanup |
| iOS | BUILD | native document/text source, presentation polish, guest/human and agency controls inside existing feature |
| Android | BUILD | native equivalents; preserve preceding chat/page on close |
| Gizzi CLI/TUI | BUILD | agency/review/session/report commands, scoped external MCP server and installable plugin |
| Platform console | BUILD | organization settings, staff roles, terms, sponsored usage, review desk links |
| Docs | BUILD | all user/API/operator/developer guides, package instructions and benchmark protocol |
| Other marketing repos | N/A | focused public landing belongs to ai.allternit.com/interpret in the existing workspace repo; no new site deployment |

## Shared extension

Keep existing v1 client routes valid. Add optional metadata rather than changing A/B audio transport. Payer and speaker remain separate identities. All org endpoints use verified active Clerk org claims; API keys cannot invent an org. The workspace’s billing sponsor is server-bound, immutable from normal member requests. Roles are manager/reviewer/interpreter, with current org admin authority and explicit per-user assignments. Org settings never grant provider readiness or invent subscription prices.

Agency sessions bind to an org with a controller participant A and existing sponsor wallet; existing strict holds/refunds and caps remain authoritative. Approved vocabulary is bounded untrusted reference content. Agency budget checks include reserved and settled work. Review is explicit user consent, only assigned/current staff can fetch source records, and corrections append immutable records without pretending already-spoken text was replaced.

Human takeover uses a real short-lived private room via existing LiveKit infrastructure. Request/assignment/live/completed are separate states; no fake interpreter availability. AI capture/output pauses for human mode. Room grants/revocation bind to current requester, assigned interpreter and session participants. Microphone activation requires a user gesture. Human-room credentials are never stored in durable event history.

Guest invitation is one-use, short lived, explicitly sponsor-funded. Guest credential is hashed/reconstructable for idempotent recovery, scoped to one session/track with duration and turn limits. Guest HTTP gate refuses account/files/other-session access. No model keys, normal account or subscription is required for the guest. Use URL fragments for secrets and memory-scoped guest credentials. Expiry/revocation applies to live connections too.

PDF inputs are bounded and rendered by the existing isolated server media runner, preserving original PDF and page evidence. Selected text becomes an immutable retained source. No extraction result or page number can claim material outside the supplied source. Keep Read and Explain separate.

Public /interpret landing preserves language and destination through existing account sign-in/up. /interpret/start opens the focused feature. Existing verified billing catalog/checkout handles subscriptions; no new price, free allowance or charge is fabricated. Trial availability is operator-funded/configured and shown truthfully.

External plugin runs a real narrowly scoped MCP server using the signed-in Allternit account. Tool actions are explicit, media data untrusted, no arbitrary local file upload or external action. MCP App is a language/session/document card; live audio opens the dedicated app. No marketplace publication in this task.

## Acceptance

Pilot prospect research is saved at `/Users/joe/Desktop/Allternit/Research/live-interpretation/PILOT-PROSPECTS.md`. Eoj asked us to look up companies; Surad and Minnesota Language Bridge are agency prospects, with SCRS a separate community usability prospect. None is a partner or available staff member. Do not populate production directory/staff records from public listings. No outreach was authorized or sent; generic agency implementation does not depend on a named partner.

Source coverage is not completion. Build-train compile/database/billing/security regressions, every client surface, actual provider language directions and physical duplex still require execution. Prepare consented benchmark packs, measurement/annotation tools and operational checks without inventing reviewers, results, partner commitments or pricing. Final approval gates must identify concrete remaining external inputs. Do not repeat the earlier full-product completion claim.

## What this can break

Impact reached Cloud API, Desktop/web/phone/PWA, native mobile, Gizzi and console through auth, wallet, files, audio, scopes and shared routes; roughly938 components are reachable. New private media/guest credentials must not broaden ordinary Files or MCP access. Existing voice chat, sign-in, billing catalog, store billing and organization controls retain their contracts.
