# Contract: one Needs you list, and reviewing before a send (2026-12-25)

Clients: Desktop, ai web and phone layout, m PWA, iOS, Android, Gizzi Code. Server: `cmd/allternit-api/src/inbox_needs.rs`.
Fixtures: `docs/contracts/need-you/*.json`. MUST and MUST NOT are normative. Every id, name and address in the fixtures is invented.

## 1. The list

`GET /api/v1/inbox?scope=needs_you` answers `{ "needsYou": [Item], "needsYouCount": n }`: every item waiting on the person, from every source, newest first.
A client MUST show this list as it is. It MUST NOT build a second list, and MUST NOT add Factory approvals or another source to it or to its count: they are already in it.

Item (only what this contract fixes; other fields are unchanged):

| Field | Meaning |
|---|---|
| `id`, `kind`, `subkind?`, `summary`, `at`, `botId`, `botName`, `actions`, `primary` | As today. `actions` holding `deny` and no `approve` means Deny is the only answer |
| `approveInline` | `true`: a row, card or notification may offer Approve. **Missing means `false`.** |
| `approveFrom` | On items that need a review: the surfaces that may approve |
| `contentHash` | Hash of everything the person approves. Send it back unchanged. Treat it as opaque text |
| `expiresAt?` | RFC 3339. After it, approve answers 409 `expired` |
| `review` | Present on items that need a review (section 2). `null`: the whole message is not on file, so it can only be denied |
| `reviewUnavailable?` | `{ code, message }`, only when `review` is `null`. Show `message` as it is |

`GET /api/v1/inbox/{id}` answers `{ "item": Item }`, the same Item with its `review`, for anything of the person's own still waiting, **also when it was dismissed or snoozed**. Dismissing hides an item, it decides nothing. 404 `NOT_FOUND` once it is decided. Open a review from here when the item is not in the list.

## 2. Texts, calls and emails need a review

`approveInline` is always `false` for these. The row shows **Review**, never Approve or Send. Deny may be on the row.

| Item | How to tell |
|---|---|
| Email | `kind: "email_draft"` |
| Text from the phone | `subkind: "text_send"` |
| Message from Messages on the Mac, SMS, iMessage or WhatsApp post | `kind: "held_send"` with a `review` key |
| A call or text by a bot's own number, or on a phone it drives | `review` key present |

A Slack or Discord post keeps its approve on the row. A client decides by `approveInline` and `review`, never by its own list of kinds.

```json
{ "review": {
    "kind": "email",
    "from": { "name": "Mia", "address": "mia@example.invalid" },
    "recipients": [ { "role": "to", "name": null, "address": "ann@example.invalid" } ],
    "subject": "Invoice 12", "body": "the full text", "bodyHtml": null, "purpose": null,
    "attachments": [ { "filename": "invoice.pdf", "contentType": "application/pdf", "size": 48213, "sha256": "<64 hex>" } ] } }
```

- `kind` is `text`, `call` or `email`. `role` is `to`, `cc` or `bcc`. Show **every** recipient, bcc included.
- `subject`, `from`, `bodyHtml`, `purpose` may be `null`. `body` is never cut. For an email with no plain text part it is the HTML source. `purpose` is why a call is made; `body` is then what it will say, or empty.
- `bodyHtml` is what most mail apps show the recipient. When it is not `null`, the review MUST show it too, in a sandboxed frame with no scripts and no remote content, or as its source text. Never show only `body`.
- `attachments[]` names each file. The bytes are not sent.

**Same shape for the Unified Inbox.** One review component fits both. From a mail ask (`GET /api/v1/connectors/mail-asks`): `account.label` is `from.address`; `arguments.to/cc/bcc` are `recipients` with that role; `arguments.subject` and `arguments.body` map straight across; `arguments.attachments` already has these four fields. Only the shape is shared: its approval route, proof and 5-minute rule stay in its own contract, and nothing here changes them.

## 3. Deciding

`POST /api/v1/inbox/{id}/approve`

```json
{ "decision": "approve", "surface": "web_inbox", "contentHash": "<from the item>" }
```

- `surface` is one of `ios_sheet`, `android_sheet`, `desktop_inbox`, `web_inbox`, `gizzi`. Send it only from a screen that shows the whole `review`. A notification, widget, Live Activity, Siri, a shortcut or a list row sends its own name and is refused.
- An item that needs a review is approved only with one of those surfaces **and** the `contentHash` the screen showed. `payloadHash` still works for `text_send` and `device_write`.
- `{ "decision": "deny" }` works from anywhere, with no surface and no hash.
- `POST /api/factory/mail/decide` `{ thread, decision, surface, contentHash }` follows the same rule when the thread holds an email. An email in the bot's mail folder (`needs_ok`) names its list item in `inboxId`.
- Approving any held send, a Slack, Discord or other channel post included, or a held Mac write needs the person's own proof, whatever the server's settings are: the header `x-allternit-human-proof` with their Clerk token, or Desktop's own marker. Without it: 403 `PERSON_REQUIRED`, nothing is sent and the item stays. The same on `POST /api/v1/gateway/approvals/{id}/respond` and `POST /api/factory/mail/decide`. Send the header on every approve, for all kinds of item. An owner who presses Allow on a signed channel webhook has already proved it. Deny never needs it.
- Every other approve route (a thread's approval card, the kernel inbox, a Slack button) refuses a text or call with `review_required`. Open the list item instead: its id is `approval:<approval id>`.
- Only a person approves. An agent, run or API key credential gets 403 `PERSON_REQUIRED` on a send and 403 `FORBIDDEN_CALLER` on any other approval.
- Not covered: a developer's own app answering for its own bots through the Platform API, and a text sealed for Desktop (`detail.phone.desktopReview`), which Desktop shows before it sends (approving that one still needs the proof).

A refusal is 409 with `{ "error", "code", "message"?, "id"? }`, and nothing is sent:

| `error` | `code` | What the client does |
|---|---|---|
| `review_required` | `REVIEW_REQUIRED` | No full review surface, or no hash. Open the review |
| `changed` | `CHANGED` | The content is not what was shown. Load the item again and show the new review; never approve it by itself |
| `full_text_missing` | `FULL_TEXT_MISSING` | Held before the whole message was kept. Offer Deny, and say to ask the bot to send it again |
| `expired` | `EXPIRED` | Drop the item |

**200 means it went out.** Anything else is 502, with `message` to show as it is:

| `code` | `waiting` | `send` | What the client does |
|---|---|---|---|
| `SEND_FAILED` | `true` | `{ "state": "not_sent", "reason" }` | Nothing was decided. Keep the item and offer Review again |
| `SEND_FAILED` | `false` | `{ "state": "not_sent", "reason" }` | The approval is spent. Reload the list, don't put the item back |
| `SEND_UNCONFIRMED` | `false` | `{ "state": "unconfirmed" }` | It may have gone out. Never send it again by itself |

`reason` is `channel_offline`, `no_binding`, `recipient_changed`, `rejected`, `rate_limited`, `expired`, `error` or `unknown`. A 200 with no `send` has nothing to report (a tool approval, a call, or a text queued on the phone).

**A late answer to an email** is 409 `ALREADY_DECIDED` with its `state` (`sent`, `rejected`, `sending` or `unconfirmed`), from the inbox and from `mail/decide`. Nothing changes. Only one approve of an email can send it.

An older app gets `review_required` with a message that says to open the review in an updated app.

## 4. Workflows

A flow step waiting on a person is `kind: "approval"`, `subkind: "flow_step"`, with `detail.flow { runId, stepId, name, approvalId }`, `approveInline: false` and a `contentHash`.
One flow approval can hold several texts, calls and app actions, so the row carries no `review` key. A client opens the flow's own review screen from **Review**, and never reads the missing key as deny only. `POST /inbox/{id}/approve` always answers `409 review_required` for it: the yes goes only to the Workflows decision route. Deny from the list rejects it.
After a yes, `result` may be `{ "state": "approved_waiting", "validUntil": "<RFC 3339>" }`, at most 24 hours ahead. The item leaves the list and the run shows the wait. Workflows owns that decision. If its step sends a text, call or email, section 2 applies.

## 5. Adding a source

Company view, Workflows and any later source add items on the server, in `inbox_needs::collect`, with the fields above. Never in a client.

## 6. Computer off

The list is read from the person's runtime. When it cannot be reached a client says so and keeps the last list visibly out of date. It MUST NOT show "nothing needs you".
