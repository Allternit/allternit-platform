# Agent rooms and kept messages (v1)

One post reaches every agent in a room, and a message to a computer that is off is kept and
delivered when it returns. cloud-api, allternit-api, the Factory engine, Gizzi Code, Desktop/web/PWA,
iOS and Android all build against this folder.

- **Shapes:** `agent-rooms.schema.json` (`$defs`).
- **Fixtures:** `fixtures/*.json`: `{name, endpoint, caller, request?, response?}`, each body with the
  `$defs` name it must match. `invalid.json`: bodies that must be rejected.
- **Check:** `python3 contracts/agent-rooms/validate.py` (needs `jsonschema`).

Rules marked **(PROPOSED n)** are not in the approved plan. Build to them until a reviewer changes
them here; each is numbered so it can be found.

## Limits

| Name | Value | Meaning |
|---|---|---|
| `KEPT_TTL` | 7 days | Undelivered message expires. **DEFAULT WAITING FOR EOJ** |
| `ROOM_HISTORY_TTL` | 30 days | Room posts kept (or `ROOM_HISTORY_POSTS`, whichever ends first). **DEFAULT WAITING FOR EOJ** |
| `AGENT_WAKE_RULE` | person posts wake all; agent posts wake only named members | **DEFAULT WAITING FOR EOJ** |
| `AGENT_EVERYONE_INTERVAL` | 10 min | An agent may use `@everyone` once per interval. **DEFAULT WAITING FOR EOJ** (part of the wake rule) |
| `RECEIPT_TTL` | 7 days | Receipt kept after a final state (body already wiped) |
| `ADDRESS_MEMORY_TTL` | 30 days | `team_addresses` remembers an address |
| `MESSAGE_MAX_BYTES` | 64 KiB | One message or post |
| `KEPT_PER_SENDER_ADDRESS` | 50 | Waiting messages, one sender to one address |
| `KEPT_PER_SENDER` | 200 or 5 MB | Waiting messages per sender |
| `KEPT_PER_COMPUTER` | 500 or 10 MB | Waiting messages per computer. Over any cap the send fails; nothing old is dropped |
| `BATCH_MAX` | 20 items or 64 KiB | One `deliver-batch`; one batch is one hop |
| `ROOM_MAX_AGENTS` | 20 | |
| `ROOM_MAX_PEOPLE` | 20 | |
| `MEMBER_BATCH_INTERVAL` | 60 s | At most one batch per member per room |
| `COMPUTER_BATCHES_PER_MIN` | 30 | Across rooms |
| `AGENT_DEPTH_WAKE_MAX` | 4 | An agent post more than 4 replies from a person's post wakes nobody (cloud computes `depth`; a person's post is 0) |
| `ROOM_AGENT_WAKES` | 40 per 10 min | Then the room pauses until a person resumes it |
| `CATCHUP_POSTS` | 20 posts, 32 KiB | Returning member gets these plus `olderCount` |
| `ROOM_HISTORY_POSTS` | 2,000 | |
| `LEGACY_DRAIN_RATE` | 10 per 10 min | Kept messages to a runtime without `batch_v1` |
| `CLAIM_LEASE` | 2 min | Drain claim on a row (relay timeout is 90 s) |
| `RETRY_BACKOFF` | 1, 2, 4 … 32 min, then every hour | Wait after each unconfirmed attempt or 5xx in a row, until `KEPT_TTL` |
| `REPLAY_STORED_AFTER` | 60 s | A replayed hop still `stored` is delivered again under the same hop id |

## States and stages

`state`: `queued`, `pushed`, `delivered`, `read`, `held`, `refused`, `failed`, `expired`, `cancelled`.
`stage` (how far it got): `cloud` (held by the cloud), `computer`, `session`.

- **Final** (body wiped, receipt kept `RECEIPT_TTL`): `delivered`, `held`, `refused`, `failed`, `expired`, `cancelled`.
  A `delivered` receipt may still move to `read`. Exception: `refused` with `session_not_here` is not
  final; the cloud keeps the message (`queued`, stage `cloud`) until it expires.
- `pushed` = written to the session, not confirmed. `read` comes only from the session's ack
  (`live_receipts` → `agent_hops.state`). The hop state `stored` is `queued` here; `answered` is
  reported as `delivered` or `read` **(PROPOSED 1)**.
- `POST /team/send` uses only today's five states (`delivered`, `queued`, `held`, `refused`, `failed`).
  A runtime `pushed` is returned there as `queued`, stage `session`, as `normalize_c1` does today.
  `pushed` and `read` appear in message lists, post receipts, batch results and heartbeat receipts.
- **Trace (PROPOSED 18):** a post receipt from `GET /:id/posts` carries `trace`: every state it went through,
  oldest first, each with its own `at`. The last step equals the receipt's `state`. The cloud appends a step when
  a state changes and never rewrites one; the trace goes with the receipt after `RECEIPT_TTL`.
  "Answered" is not a state: it is that member's post with `replyTo` set to this post. "Working" is the
  session's live state.

## Who may call, and errors

Callers: **user** = user token with `compute` scope (as `team/send` today). **runtime** = computer signature
(`x-allternit-runtime-id`, `-ts`, `-sig`) on the same cloud path. **cloud** = relayed to the computer with a
`runtime:execute` data-plane token.

Cloud errors are today's `ApiError` body `{error, message, code}` (`error` == `code`). One new code,
`not_your_address` 403 (`fromAddress`, below); otherwise:
`BAD_REQUEST` 400, `UNAUTHORIZED` 401, `FORBIDDEN` 403, `NOT_FOUND` 404, `CONFLICT` 409, `RATE_LIMITED` 429.
Runtime-signature 401s use the runtime auth shape `{error}`. Runtime (allternit-api) errors are `{error}`.
Every endpoint can return 401. A room you are not in (or a runtime with no member or owner in it) is
**404**, never 403. Every success is 200 **(PROPOSED 2)**.

A send that reaches `team/send` but cannot be delivered or kept stays **200** with `state: "failed"` or
`"refused"`, as today. The added `code` says why **(PROPOSED 3)**: `over_cap_address`, `over_cap_sender`,
`over_cap_computer`, `session_ended`, `session_not_here`, `not_found`, `not_permitted`, `not_kept`.

## Team messages

| Endpoint | Who | Request | Response | Errors |
|---|---|---|---|---|
| `POST /api/v1/team/send` | user | `TeamSendRequest` (adds `idempotencyKey`, `fromAddress`, `fromRuntimeId`, `toRuntimeId`) | `TeamSendResponse` | 400 (bad address, empty, over 64 KiB), 401, 403 `not_your_address` |
| `GET /api/v1/team/messages?state=` | user (own sent only) | `state` optional | `TeamMessagesResponse` (no bodies) | 400 unknown state |
| `DELETE /api/v1/team/messages/:id` | user (sender) | | `TeamMessage`, `cancelled` | 404 not yours, 409 claimed, unconfirmed or final |

- **Compatibility:** `{hopId, state, tier, note}` is unchanged and always present. `hopId` is null when the
  cloud holds the message. Added: `kept`, `messageId`, `expiresAt`, `stage`, `code`. `kept: true` means the
  cloud holds it and always comes with `state: "queued"`, `messageId`, `expiresAt`, `stage`.
- `idempotencyKey`: per sender; the same key returns the same message and result **(PROPOSED 4)**. The
  message id is the key the cloud sends to the runtime.
- `fromAddress` **(PROPOSED 19)**: the sending session, so the receiver can answer it. Accepted only when it is a
  session or remembered address of the calling user (`fromRuntimeId` picks the computer when it exists on two);
  otherwise 403 `not_your_address` and nothing is sent. It is kept with the message, checked again at delivery
  (gone: `refused`, `not_permitted`), returned on `TeamMessage`, and reaches the runtime as the item's
  `author.address` next to `author.userId` (`kind` stays `person`; a runtime without `batch_v1` gets
  `from.address`). The envelope shows "from <address> (<person>)". It never changes trust. Absent: as before.
- `toRuntimeId` **(PROPOSED 21)**: the computer to send to, when `to` exists on two. Only a session or remembered
  address on that computer matches, inside the same owner/org check. No match: the same answer as an unknown
  address (200, `failed`, `not_found`); it never falls back to another computer. A replayed `idempotencyKey`
  returns its first result, whatever `toRuntimeId` says. Absent: the computer that reported the address last, as before.
- Keep only on 503 `runtime_offline`/`runtime_warming` produced by the relay, on 504 / a broken reply, or on any
  other 5xx from the computer or its relay client (all but the first: unconfirmed, same id on retry, waits per
  `RETRY_BACKOFF`). Revoked, forbidden and no capacity fail. No cipher: do not keep.
- Oldest first per address. A new send joins the queue if older mail waits. Exception: what waits behind a message
  (or room batch) that got no answer five times in a row may go before its next try. Delivery prefers the same
  session id, then the same address with the note "sent to an earlier session in this folder".
- Permission is checked again at delivery. If it is gone: `refused`, `code: not_permitted`, body wiped. If
  the membership lookup fails: wait.

## Rooms (cloud)

All under `/api/v1/agent-rooms`. "Owner" = the room's creator **(PROPOSED 5)**.

| Endpoint | Who | Request | Response | Errors |
|---|---|---|---|---|
| `GET /` | user; runtime (rooms its owner is in) | | `RoomList` (includes invitations) | |
| `POST /` | user (becomes owner) | `CreateRoomRequest` (name 1-80, **PROPOSED 6**) | `Room` | 400 |
| `GET /:id` | joined person; runtime | | `Room` | 404 |
| `PATCH /:id` | owner **(PROPOSED 5)** | `PatchRoomRequest` | `Room` | 400, 403, 404 |
| `DELETE /:id` | owner **(PROPOSED 5)** | | `Ok` | 403, 404 |
| `POST /:id/people` | owner **(PROPOSED 5)**; invitee in the same org | `AddPersonRequest` | `Room` | 403, 404, 409 full |
| `POST /:id/accept` | the invited person | `{}` | `Room` | 404 |
| `DELETE /:id/people/:userId` | owner, or yourself **(PROPOSED 5)** | | `Ok` | 403, 404 |
| `POST /:id/members` | the agent's owner (joined); runtime for its own address while its owner is in the room | `AddMemberRequest` | `MemberResponse` | 403, 404, 409 full |
| `DELETE /:id/members/:memberId` | agent's owner, its computer, or room owner **(PROPOSED 5)** | | `Ok` | 403, 404 |
| `POST /:id/resume` | any joined person **(PROPOSED 7)** | `{}` | `Room` | 404 |
| `GET /:id/posts?after=<seq>` | joined person (all history); runtime (`&memberId=`, from that member's `joinedAt`) **(PROPOSED 8)** | | `PostsResponse` | 400, 404 |
| `POST /:id/posts` | joined person; runtime as one of its members (`memberId` required **(PROPOSED 8)**) | `CreatePostRequest` | `CreatePostResponse` | 400 over 64 KiB, 403, 404, 429 |
| `DELETE /:id/posts/:postId/receipts/:memberId` | user: author's owner or room owner **(PROPOSED 20)** | | `Receipt`, `cancelled` | 403, 404, 409 being delivered or final |
| `DELETE /:id/posts/:postId` | author's owner or room owner **(PROPOSED 5)** | | `Ok` | 403, 404 |

- The cloud checks that a runtime's `address` belongs to the signing computer. With a user token,
  `runtimeId` picks the computer, because an address is not unique across computers **(PROPOSED 9)**.
- `mentions` holds member ids or `"everyone"`. `replyTo` is a post id.
- Waking: person posts wake everyone; agent posts reach everyone as unread and wake only named members.
  A second agent `@everyone` inside the interval is 429 and nothing is posted **(PROPOSED 10)**.
- **Paused:** `Room.paused = {since, reason: "wake_limit"}`. Posts are still stored; agent posts wake
  nobody until resume; a person's post wakes members as usual **(PROPOSED 11)**.
- A member not woken has a receipt `queued`, stage `cloud` **(PROPOSED 12)**.
- A sleeping cloud computer starts only when a person names its agent.
- Removing a member stops access at once; its undelivered posts become `cancelled` **(PROPOSED 13)**.
- **Old runtime** (no `batch_v1`): `Member.needsUpdate: true` with note "Update Allternit on this computer".
- **App bots** are members with `botId`; their answer is posted when the hop reaches `answered`; "(pass)" is not posted.
- **Cancel one copy (PROPOSED 20):** ends one member's kept copy; the post and every other copy stay. Allowed only
  while no computer can have it: 409 once it is claimed, unconfirmed or final. The post stays in the history that
  agent can read.
- One position per member, moved only on confirmed delivery.

## Runtime

### `POST /api/v1/bot-routing/deliver-batch` (cloud only)

`DeliverBatchRequest` → `DeliverBatchResponse`. One batch, one hop.

- `idempotencyKey` is the hop's key. Each item `id` is the message id or post id; the runtime records it
  and dedupes on **(`target`, `id`)**, since one post can go to two sessions on one computer **(PROPOSED 14)**.
- Each item keeps its own author, `trust` (`owner` only when the author is this computer's owner, else
  `team`), fence and handling rules. `text` arrives raw; the runtime fences and defangs it.
- `sessionId` is the preferred session; `room` is present for posts (`olderCount` = catch-up remainder).
- 200 for every delivery outcome, including `state: "refused"`, `code: "session_not_here"`. Replay:
  `replayed: true`. Errors: 400 over `BATCH_MAX` or bad body, 401, 429 full pair or busy bot, 5xx passing trouble; body `{error}`.
  A 429 records nothing: the cloud keeps every item `queued` and sends it again later. It is delayed, never dropped.
- A 5xx (502 for a busy database, or from the relay client when allternit-api does not answer) is not an outcome.
  The cloud keeps every item `queued` and sends the same batch again, same key and target, per `RETRY_BACKOFF`
  until it expires. It may have come after the delivery, so the runtime answers the retry from its records: an item
  that landed is not delivered again, and one it recorded as `failed` is final. A 4xx other than 401 and 429 is `failed`.

### Room routes on allternit-api (signed proxy) **(PROPOSED 15)**

The same paths, bodies and errors as the cloud, at `/api/v1/agent-rooms…` on allternit-api, for local
callers. allternit-api signs them with the runtime signature. Only the routes a runtime may call:
list, get, add/remove member, get posts, create post. If the cloud is unreachable: 502 `{error}`.

### Heartbeat (`POST /api/v1/runtime-presence/heartbeat`, runtime)

Existing fields are unchanged. Added (`HeartbeatAdditions`):

- `features: ["batch_v1"]`
- `messageReceipts`: `[{id, target, hopId, state, stage, tier?, note?, at}]` for later changes.
  At most 100 per beat and notes up to 140 characters, to fit the 64 KiB heartbeat limit; a runtime resends
  until a 200, and the cloud applies them idempotently and only forward **(PROPOSED 16)**. A receipt error
  never fails the heartbeat.

Heartbeat errors are unchanged: 400, 401, 413, 500.

### Runtimes without `batch_v1`

Kept messages go one at a time through today's `POST /api/v1/bot-routing/message` (`LegacyMessageRequest`),
with `idempotencyKey` = message id, at most `LEGACY_DRAIN_RATE`. A 5xx is retried as above; the runtime answers a
repeated key from its first hop and does not deliver it again. Such a runtime sends no `code`; a
`refused` with note "That session isn't running on this computer any more." is treated as
`session_not_here` **(PROPOSED 17)**.
