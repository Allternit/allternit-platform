# Contract: who gave the order, and pull requests on a job (2026-12-25)

Clients: Desktop, ai web and phone layout, m PWA, iOS, Android, Gizzi Code. Fixtures: `docs/contracts/job-facts/*.json`.

## 1. `orderedBy`

```json
{ "orderedBy": { "kind": "person", "id": "user_ann", "name": "Ann", "via": "chat" } }
```

| Field | Values |
|---|---|
| `kind` | `person`, `bot`, `unknown` |
| `id`, `name` | Who. Either may be `null`; with no name, show "A person" or "A bot", never a raw id |
| `via` | `chat`, `routine`, `mention`, `coordinator`, `phone`, `outside_app`, `terminal`, or `null` |

- The server sets it from the credential on the request and stores it once, when the job starts. A value in a request body or header is ignored, and there is no way to change it later.
- It is never `null` in an answer. A job from before this change, or one the server cannot place, is `{ "kind": "unknown", "id": null, "name": null, "via": null }`. Show **Not recorded**. Never guess from `createdBy`, the bot's owner or the gate's name.
- An older server sends no `orderedBy` at all: show the same "Not recorded".
- A bot that hands work on is the one who ordered it, even when a person started the bot.

Where it is:

| Route | Field |
|---|---|
| `GET /api/v1/threads`, `GET /api/v1/threads/{id}` | `orderedBy` on each thread |
| `GET /api/factory/dags/{dagId}` | `orderedBy` beside `dag_id`, and on each card |
| `GET /api/factory/nodes` | `orderedBy` on each card |

## 2. Pull requests per job

`GET /api/factory/job-facts?dagId={dagId}`

```json
{ "dagId": "dag_1", "nodes": { "n_1": { "prs": [ PrRef ] } } }
```

- `PrRef` is the one threads use: `{ repo, number, url, state, checks, headSha }`. `state` is `open`, `closed` or `merged`; `checks` is `none`, `pending`, `passing` or `failing`. Show a value you don't know as plain text.
- `nodes` holds only jobs with at least one pull request, oldest first. A job that is not in it has none on record: show no chip, not "0".
- It covers the caller's own threads. Another person's job, or a job that does not exist, answers 200 with empty `nodes`, so the answer never says which.
- A worker that runs in a terminal with no thread has no pull request here.
- `dagId` missing or empty: 400 `{ "error": { "code": "usage", "fact", "action" } }`.
- Read it when a job board opens and when it refreshes. If it fails, show the board without chips.
