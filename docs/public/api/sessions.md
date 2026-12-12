# Sessions API

Cloud Agent sessions. A session is a scoped context for one agent: it binds
an agent (by id or inline definition), a computer kind, and an event history
you can stream or page through. All routes are nested under `/api/v1` and
require a Clerk JWT session or API key.

> Base URL: `http://localhost:8013/api/v1`
> Auth: `Authorization: Bearer <clerk_jwt>`
> No `OpenAI-Beta` header is required.

The older `/api/v1/beta/sessions` routes remain available as an alias over
the same sessions table. New integrations should use the routes documented
here. Beta routes keep their original request/response shapes and stored
event vocabulary; this surface translates to Allternit names on read.

---

## Create a session

`POST /sessions`

### Request body

| Field | Type | Required | Description |
|-------|------|----------|-------------|
| `agent` | string \| object | no | Existing agent id, `{ "id", "version" }` reference, or an inline agent: `{ "model", "instructions"?, "tools"?, "name"? }`. Inline agents create an `agents` row (`instructions` becomes its system prompt); the default name is `cloud-agent`. |
| `computer` | object | no | `{ "kind": "none" \| "sandbox" \| "desktop" \| "fabric" \| "local", "id"? }`. Default `none`. |
| `input` | string \| object | no | Initial user message: a plain string or `{ "type": "user.message", "content": "…" }`. Enqueues a run, like sending `user.message` after create. |
| `stream` | boolean | no | If true, the response is an SSE stream of the session's events (same as `GET /sessions/:id/events/stream`), starting with `session.created`, instead of a JSON session body. |
| `vault_ids` | string[] | no | Vault ids the session may use. Each id must exist (`created_by` = caller) or create returns `400`. Recorded on session metadata and returned as top-level `vault_ids`. |
| `budget` | object | no | `{ "max_tokens"?, "max_turns"?, "max_tool_calls"?, "max_cost_usd"? }`. Usage plus USD telemetry (`estimated_cost_usd`, `charged: false`). Not a charge. |
| `metadata` | object | no | Arbitrary key/value object. Defaults to `{}`. |
| `brain_id` | string \| null | no | Brain to attach. Must exist for the caller or create returns `400`. Stored on the session row and returned as `brain_id`. |
| `bot_id` | string | no | Bot Agent id (`is_bot` agent). If `agent` is omitted, this agent is used. Returned on the session. |

Computer kinds:

- `none` — no computer. The session is valid; a `computer.ready` event is
  recorded immediately.
- `sandbox` — Computer Cloud desktop, ephemeral. Provisioned on Allternit's
  Cloud Desktop plane (Incus/Tart), not Fly. Returns `503` if no VM driver
  is configured. Never silently becomes `none`.
- `desktop` — Computer Cloud desktop, session-lived. Same plane as sandbox.
- `local` — descriptor only in this release. The session records the intent
  (`computer.pending`) and accepts events, but no worker is attached and
  nothing is awaited.
- `fabric` — Computer Cloud desktop, session-lived (same plane as `desktop`).
  Cloud Agents do not use Fly.

### Example

```bash
curl -X POST http://localhost:8013/api/v1/sessions \
  -H "Authorization: Bearer $CLERK_JWT" \
  -H "Content-Type: application/json" \
  -d '{
    "agent": { "model": "kimi-k2", "instructions": "Be terse." },
    "computer": { "kind": "none" },
    "input": "Summarize the repo layout."
  }'
```

### Response `201`

```json
{
  "session": {
    "id": "9f1c2a…",
    "agent_id": "3c8e…",
    "name": null,
    "status": "running",
    "metadata": {},
    "budget": {
      "max_tokens": null, "max_turns": null, "max_tool_calls": null,
      "tokens_used": 0, "turns_used": 0, "tool_calls_used": 0
    },
    "computer": { "kind": "none", "id": null },
    "created_at": "2026-09-10 12:00:00",
    "updated_at": "2026-09-10 12:00:00",
    "archived_at": null
  }
}
```

`status` is `running` while the initial input's run is queued or
executing. Runs are executed by the node's in-process session worker: it
leases the work task, runs one turn on the Gizzi runtime
(`TERMINAL_SERVER_URL`, default `http://127.0.0.1:4096`) with the agent's
model, instructions and effective tool permissions, and appends
`agent.tool_use` (tool calls; `ask` tools carry `requires_approval`) and
`agent.message` (the reply). The turn then ends with `turn.completed` or
`turn.failed`, followed by `session.idle`, and the session returns to
`idle`. A `turn.failed` carries `error`, `code` and `retryable` (for
example `code: "gizzi_unreachable", retryable: true` when the runtime is
not running; send the input again once it is). Session budgets are
enforced: an exhausted budget fails the turn with `code:
"budget_exhausted"` or `"budget_exceeded"`.

Operators can turn the worker off with `ALLTERNIT_SESSION_WORKER=0`; runs
then wait for an external worker on [`/beta/work`](./work-queue.md).
`ALLTERNIT_SESSION_WORKER_CONCURRENCY` (default 2) bounds concurrent turns
and `ALLTERNIT_SESSION_WORKER_TURN_TIMEOUT_SECS` (default 600) bounds one
turn. With no input the session is `idle`.

---

## List sessions

`GET /sessions`

Returns the caller's sessions, newest first, with public status names.

### Response `200`

```json
{ "sessions": [ { "id": "…", "status": "idle", "computer": { "kind": "none", "id": null } } ] }
```

---

## Get a session

`GET /sessions/:id`

### Response `200`

```json
{ "session": { "id": "…", "status": "idle", … } }
```

### Status values

| Status | Meaning |
|--------|---------|
| `idle` | No run in flight. |
| `running` | A run is queued or executing. |
| `waiting` | Reserved for runs blocked on input. |
| `failed` | The session failed. |
| `archived` | Terminal. Further event sends fail. |

---

## Archive a session

`POST /sessions/:id/archive`

Archiving is one-way. Subsequent `POST /sessions/:id/events` calls return
`400`.

### Response `200`

```json
{ "archived": true }
```

---

## Send events

`POST /sessions/:id/events`

Accepts user events. `user.message` enqueues a run exactly like the beta
surface's `POST /run`; `user.interrupt` cancels queued and running work
(the worker aborts the Gizzi turn), records `turn.failed` with `code:
"interrupted"`, and returns the session to `idle`; `user.tool_result` is accepted and recorded.

### Request body

```json
{
  "events": [
    { "type": "user.message", "content": "Keep going." },
    { "type": "user.interrupt" },
    { "type": "user.tool_result", "data": { "tool_call_id": "…", "output": "…" } }
  ]
}
```

### Response `200`

```json
{ "accepted": true }
```

---

## List events

`GET /sessions/:id/events`

Returns the session's full event history, oldest first, with Allternit type
names.

### Response `200`

```json
{
  "events": [
    {
      "id": "7b…",
      "sequence": 1,
      "type": "session.created",
      "session_id": "9f1c…",
      "created_at": "2026-09-10 12:00:00",
      "data": {}
    }
  ]
}
```

### Event types

**Lifecycle** — `session.created`, `session.running`, `session.idle`,
`session.waiting`, `session.failed`

**Computer** — `computer.pending`, `computer.ready`, `computer.failed`

**Turns** — `turn.started`, `turn.completed`, `turn.failed`

**Agent output** — `agent.message`, `agent.tool_use`, `agent.tool_result`

**User input** (send only) — `user.message`, `user.interrupt`,
`user.tool_result`

Each event is `{ "id", "type", "session_id", "created_at", "data" }` plus a
monotonic `sequence` for ordering.

---

## List turns

`GET /sessions/:id/turns`

Turns are derived from the public event stream. A `turn.started` event
opens a turn; `turn.completed` or `turn.failed` closes it. The turn `id`
is the `turn.started` event id. Oldest first. No pagination in this
release.

### Response `200`

```json
{
  "turns": [
    {
      "id": "7b…:turn.started",
      "status": "completed",
      "started_at": "2026-09-10 12:00:00",
      "completed_at": "2026-09-10 12:00:05"
    }
  ]
}
```

A turn still in flight has `status: "running"` and `completed_at: null`.
`user.interrupt` returns the session to `idle` but does not require a
`turn.failed` event; the open turn may still list as `running`.

---

## Stream events

`GET /sessions/:id/events/stream`

Server-sent events stream of the same public events. On connect, stored
history is replayed from the beginning (or from `?after=<sequence>`), then
live events follow. Each SSE frame's `data` is one event JSON and its
`event` field is the event type.

---

## Agents

`POST /agents/:id/archive` archives an agent (`status: "archived"`,
`archived_at` stamped). There is no unarchive. Agent JSON includes a
`version` integer (default `1`) that increments on every config-changing
update; pass `{ "id", "version" }` as the session's `agent` reference to
have mismatches rejected with `400`.

---

## Beta alias

`/api/v1/beta/sessions` (create/list/get/update/archive, `/run`, `/events`,
`/events/list`, `/events/ws`, `/interrupt`, resources, files, context)
continues to work unchanged on the same table. Beta responses keep the
stored event vocabulary (`session_created`, `run_requested`, …); the public
surface above is the one that translates to Allternit names.

## Status codes

| Code | When |
|------|------|
| `201` | Session created. |
| `200` | Retrieve, list, archive, send, list events. |
| `400` | Archived session, unknown event type, `computer.kind: fabric`, version mismatch, unknown `brain_id`/`vault_ids`/`parent_thread_id`. |
| `503` | Error handling: Computer Cloud could not provision (`code: computer_unavailable`). The API process has no Incus/Tart VM driver. This is fail-closed — the session is not silently created as `kind: none`. |

Session `budget` includes usage counters (`tokens_used`, `turns_used`,
`tool_calls_used`) plus **cost telemetry for the user**:
`estimated_cost_cents`, `estimated_cost_usd`, `charged: false`, optional
`max_cost_usd`, and `over_budget`. Allternit does not charge this amount.
The field is in place so a later billing change does not need a new shape.
Token estimate uses `pricing.rs` (`llm_tokens:tokens`).

`permission: always_ask` records the policy and **does not** auto-provision a Cloud Desktop (the client binds `computer.id` later or recreates with `always_allow`). `always_allow` and `auto` provision immediately when a driver is present.

## Threads

`GET /sessions/:id/threads` lists child sessions whose `parent_thread_id` is
this session. Create accepts `parent_thread_id` (must be a session you own).

## Outputs

`GET /sessions/:id/outputs` lists files stored on the session (`session_files`).
There is no separate `/workspace/outputs` route.

## Schedules

`/api/v1/schedules` is an alias of `/api/v1/beta/deployments` (cron bound to
an agent). Credential-style subroutes for vaults stay on beta; schedule
create/list/get/patch/delete and runs are on both prefixes.

## Permission

Create may set `permission`: `always_allow`, `always_ask`, or `auto`. It is
recorded on the session and returned in JSON. It is not enforced on this
surface (Bot Agents use the ACI policy gateway).

## Vaults

`GET/POST /api/v1/vaults` and `GET/DELETE /api/v1/vaults/:id` are aliases of
`/api/v1/beta/vaults`. Credential subroutes stay on the beta path this
release. Vaults are organization-scoped; session `vault_ids` must refer to
vaults the caller created.
| `404` | Unknown session id. |

## Async tool calls (in development)

Use `GET /beta/sessions/{id}/tool-calls?status=running` to recover running calls for a session you own. To stop one call, send `POST /beta/sessions/{id}/tool-calls/{call_id}/cancel` with an optional JSON `reason`. A successful cancellation returns the updated part. A missing call returns 404 and a settled call returns 409. The engine also accepts `POST /v1/session/{id}/tool-calls/cancel-all`. Stopping a reply leaves detached calls alive.
