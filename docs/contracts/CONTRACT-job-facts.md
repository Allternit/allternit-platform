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
- It is never `null` in an answer. A job from before this change, or one the server cannot place, is `{ "kind": "unknown", "id": null, "name": null, "via": null }`. Show **Not recorded**. `unknown` can still carry a `via` (a stranger's call is `phone`, an API key or an email is `outside_app`, a plan made with the CLI is `terminal`): a client may ignore it. Never guess from `createdBy`, the bot's owner or the gate's name.
- An older server sends no `orderedBy` at all: show the same "Not recorded".
- A person is recorded only when the request carries that person's own session: a signed-in web or phone session, or Desktop's `X-Allternit-Human-Proof: desktop` marker, which Desktop's main process replaces with its proof. Desktop's plain requests use a token it shares with gizzi, so without the marker they are `unknown`. Desktop must send it when a person starts a thread, a project message, a board task or a Factory run.
- A routine, a webhook trigger and an app event are ordered by the person who owns them (`via`: `routine` or `outside_app`).
- A bot that hands work on is the one who ordered it, even when a person started the bot.

Where it is:

| Route | Field |
|---|---|
| `GET /api/v1/threads`, `GET /api/v1/threads/{id}` | `orderedBy` on each thread |
| `GET /api/factory/dags/{dagId}` | `orderedBy` beside `dagId`, and on each card |
| `GET /api/factory/nodes`, `GET /api/factory/campaigns/{id}/board` and the node page | `orderedBy` on each card |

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
- `state` and `checks` are the stored values. Open ones are brought up to date after the answer, at most once a minute, so the next read shows a merge.
- Read it when a job board opens and when it refreshes. If it fails, show the board without chips.
