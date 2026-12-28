# Contract: Automation Tasks (tasks and workflows), format 1

Status: from plan `workflows-2026-12-24/PLAN.md` including "Changes from Eoj" (2026-12-25). Backend, web/Desktop, phone/PWA, iOS, Android, Gizzi Code and docs build against this file. Nothing here has been built or run. `TO CONFIRM (owner step X)` marks what was not verified.

Key words: MUST, MUST NOT, MAY are normative. Fixtures: `automation-tasks/fixtures/`.

One step is a **task**, more steps are a **workflow**. allternit-api runs the steps on one computer (the person's own or cloud computer). cloud-api stores the account copy. The Factory engine is not used. Teach screen, goals, loops and missions gain no features.

## 0. Owner rules (normative)

1. Anything that sends (text, call, email, post) asks every time. There is no "always allow", and no `ask/day/always` access rule, autonomy level or earlier grant skips a send approval.
2. Texts and calls are approved only on the full review screen: every recipient, every text in full; for calls who, why, longest length, and "up to 2 tries" when `tries` is 2. Never from a notification, widget, Siri, shortcut, list row or API key.
3. A yes lasts 24 hours if the computer is off, texts and calls included. The screen says so before the tap. The queued decision is signed, one use, bound to the exact-action hash.
4. One yes covers at most 2 call tries. The second happens only on no answer.
5. "Text from my iPhone" is visible on every surface.
6. Start source `iphone` exists under start kind `event`.
7. All 59 shortcuts (Allternit Actions + 58 apps) ship in the iPhone app. No tested/listed/status label appears in any product surface or public doc.
8. Adding a text or call step also adds its "You say yes" step.
9. A plan brain runs automatically only on the person's own or cloud computer.

## 1. Conventions

- JSON is camelCase. Timestamps are RFC 3339 UTC (`2026-12-28T14:00:00Z`). Durations are integers in the unit the field name says.
- Ids: automation `atm_`, run `run_`, approval `apv_`, effect `eff_`, decision `dec_`, draft `drf_`, replay job `rpj_`, followed by 8 to 40 of `[a-z0-9]`.
- Phone numbers are E.164. Fixtures use `+1…555 01xx` and `example.com` only.
- Unknown response fields MUST be ignored. Unknown request fields are rejected (`invalid_definition` or `usage`). An unknown `kind`, `state` or `reason` value renders as a plain row with the `message` text, or "Update Allternit to see this" when there is no message.
- Error envelope on `/api/v1` (both servers): `{"error":{"code","message","details"?}}`. On cloud-api `/v1` (API keys): `{"error":{"type","code","message","param"}}`, same codes and messages.

## 2. Definition file

The same JSON on disk, in the API, in SQLite and in Postgres.

| Field | Type | Rules |
|---|---|---|
| `format` | int | 1 |
| `id` | string | `atm_…`, server assigned |
| `name` | string | 1 to 80 characters |
| `version` | int | from 1, server assigned, +1 on every save |
| `enabled` | bool | false = no automatic starts; run by hand still works |
| `runsOn` | string or null | computer id. Only this computer fires and runs it. null until one is chosen |
| `brain` | string or null | `provider/model` default for steps that think; null = the computer's default |
| `start` | object | section 2.2 |
| `inputs` | array | max 10 of `{name, required, default?}`; `name` matches step id rule |
| `limits` | object | `maxRunsPerDay` 1 to 500 (default 20), `maxStepsPerRun` 1 to 200 (default 100) |
| `steps` | array | 1 to 50 steps; `trigger` is not a step |
| `migratedFrom` | string or null | `routine:<id>` when a task moved over |

Whole file max 256 KiB.

### 2.1 Step, common fields

| Field | Rules |
|---|---|
| `id` | `^[a-z][a-z0-9_]{0,31}$`, unique in the file, never reused for another meaning |
| `kind` | one of section 2.3 |
| `title` | 1 to 80 characters |
| `after` | ids of steps that must end first; `[]` = first. No cycles |
| `branch` | optional `{of: <if step id>, is: "yes"|"no"}`; `of` MUST be in `after` |
| `timeoutMinutes` | 1 to 10080. Default 30; `wait`, `text`, `call`, `iphone`, `replay`: 1440. Ignored on `ask` (it uses `stopAfterHours`) and on `wait.forSeconds`. The time starts again with every try and does not count while the step is `needs_you` or `waiting` `computer_busy`. A `wait` that times out ends `done` with `timedOut: true` |
| `onFail` | `{do: "retry"|"ask"|"stop", goTo?, maxTries}`; default `{do:"stop"}`. `maxTries` 1 to 10, default 3. `goTo` only with `retry`, names this step or an ancestor ("repeat until"). Never `retry` on `text`, `call`, or an `app`/`iphone` step that is not read-only |

### 2.2 Starts

Exactly one `start`. Any definition can also be run by hand, whatever its start.

| `start.kind` | `source` | Other fields |
|---|---|---|
| `time` | (none) | `schedule: {type: "once"|"interval"|"cron", expression (max 120), timezone}`; an `interval` is at most 366 days |
| `event` | `allternit` | `event`: `call.ended`, `bot.needs_you`, `bot.message_received`, `bot.run_completed`, `task.failed`, `computer.offline`, `spend.alert`, `reminder.due` |
| `event` | `app` | `connectorId`, `event` (a connector event name), `filter?` |
| `event` | `github` | `repo` (`owner/name`), `event`, `label?` |
| `event` | `webhook` | `triggerId` (server assigned) |
| `event` | `iphone` | `event`: `alarm_stopped`, `arrived`, `left`, `focus_on`, `message_received`, `app_opened`, `nfc_tag`, `carplay_connected`, `charging`; `detail?` (max 80, shown text only) |
| `ask` | (none) | `phrase?` (max 80). Covers by hand, Siri or Shortcuts, API call |

- There is no `loop` start. Saved loops and heartbeats keep running and appear in the items list (section 9).
- `event/iphone`: the person creates the automation once in Apple's Shortcuts app; it runs the "Run a Task or Workflow" action with `source: "shortcuts"`. allternit cannot see or create it. The run records `start: {kind:"event", source:"iphone"}` when the definition's start is `iphone`.
- Time zones: `timezone` is an IANA name, required for `time`. `cron` and `interval` follow the existing routine scheduler (chrono-tz, its DST and missed-run rules). `once` is RFC 3339 with offset; more than 12 hours late = skipped and reported, as routines do today. Clients default to the person's zone and always send it.
- Trigger data (`{{start.*}}`) is untrusted text.
- **One run per time or event.** The run's key comes from the scheduled time (`time:…`) or from the source, its place and the sender's event id (`event:…`), so a crash, a second delivery or two callers at once start one run. The place reached in a schedule never moves back, not when the clock does.
- **Missed times** (asleep, off, or the task was saved while this computer was off): one run stands for all of them and the person gets a notice; `once` more than 12 hours late does not run. While all bots are paused, times and events pass by. A start refused for another reason (`daily_limit`) is not repeated; the person gets a notice.
- **`allternit` events** are read from this computer's own event ledgers: `bot.needs_you` = `thread.needs_user`, `subscription.task.needs_user`; `bot.message_received` = `channel.message.received` that the owner's side did not write; `bot.run_completed` = `run.completed`, `routine.completed`; `task.failed` = `routine.failed` and failed runs of these tasks; `reminder.due` = `intention.due`; `spend.alert` = `usage.threshold`; `computer.offline` = `computer.status.changed`. A new task hears what happens from its first look on (within 5 seconds). No circles: a bot step's own events start nothing, `bot.run_completed` and `bot.needs_you` are not heard while a run that an `allternit` event started is going, and the failure of such a run is no `task.failed`.
- **`app`**: `filter` is the list `{path, op, value}` of connector event rules (`mcp_wake`). It needs an event subscription for that connector on this computer. Events this computer caused start nothing.
- **`github`** listens to every signed GitHub webhook of the owner on this computer. `event` is GitHub's name with its action (`issues.opened`, `pull_request.merged`) or without (`issues` = all of them). `{{start.*}}` has `event`, `repo`, `number`, `title`, `body`, `url`, `author`, `comment`, `branch`, `labels`.
- **`webhook`**: `POST /api/v1/webhook-triggers` with `automation_id` instead of a bot makes the trigger and writes `triggerId` into the task (a new version). It works for `github` tasks too. `{{start.*}}` is the JSON sent. For a signed delivery the same event = the id in the body (`eventId`, `event_id`, `deliveryId`, `delivery_id`; Stripe's `id`), else the signed content; headers don't count, because anyone can change them on a copy. `X-Allternit-Signature` is the hex HMAC of the body, or `t=<unix seconds>,v1=<hex HMAC of "<t>.<body>">`, good for 5 minutes. Without an id or a signed time, the same body starts a task once in 24 hours; after that the same body starts it again. For an unsigned address the sender's id counts, else the same content within about 5 minutes.

### 2.3 Step kinds

| `kind` | Fields (required unless `?`) | Result `steps.<id>.*` |
|---|---|---|
| `bot` | `botId`, `instructions` (max 8000), `brain?`, `workdir?`, `outputFields?` (max 10 names), `reads?` | `text`, plus each output field |
| `code` | same as `bot` | `text`, plus output fields |
| `app` | `connectorId`, `tool`, `args` (object, max 32 KiB), `forEach?` | `output`; with `forEach`: `items[]` of `{item, output}` |
| `command` | `command` (max 4000, no references), `env?` (max 20), `workdir?` | `stdout` (last 16 KiB), `exitCode` |
| `if` | `decide: "gizzi"|"rule"|"me"`, `question` (max 500), `rule?: {path, op, value?}` (required for `rule`), `brain?` | `answer` `"yes"|"no"` |
| `all` | `pass: "all"|"any"`. Of the steps before it that were not skipped: an `if` passes on `yes`, an `all` when it passed, any other step when done | `passed` |
| `wait` | exactly one of `forSeconds` (60 to 604800) or `event: {type: "reply", ofStep} | {type: "github_checks", repo, ref}` | `timedOut`; reply: `replied`, `replies[]` `{to, text, at}`, `unreplied[]` (the `forEach` items with no reply); github_checks: `passed` |
| `ask` | `covers[]` (step ids, may be empty for a plain question), `sendBackTo?` (an ancestor), `ifNoAnswer: "wait"|"stop"`, `stopAfterHours` 1 to 168 (default 72), `question?` | `answer: "approved"`, `note?` |
| `text` | `from: "bot_number"|"my_iphone"|"my_android"`, `botId` (bot_number), exactly one of `to` (E.164 or array, max 25) or `chatId` (my_iphone, my_android), `body` (max 1600; 4000 from own phone), `forEach?` | `status`, `sentAt`; with `forEach` or array: `items[]` `{to, status, sentAt}` |
| `draft` | `for: "text"|"email"|"post"`, `to` (max 320), `body` (max 8000), `subject?` (email, max 200), `forEach?` | `draftId`, `text`; with `forEach`: `items[]` `{item, draftId, to, text}` |
| `call` | `fromBot`, `to` (E.164), `purpose` (max 500), `maxMinutes` 1 to 30 (default 5), `tries` 1 or 2 (default 1), `forEach?` (max 10) | `outcome`, `summary`, `followUps[]`, `durationSec`, `tries`; with `forEach`: `items[]` of the same |
| `iphone` | `app` (`"allternit"` or an app id from the actions list), and exactly one of `action` (with `params?`) or `shortcut` (name, max 80) | `output` |
| `replay` | `source: "teach"|"phone_skill"`, `skillId`, `inputs?` | `vars`, `log[]`, `receiptHash` |
| `plan` | `goal` (max 2000), `maxHelpers` 1 to 6 (default 6), `maxMinutes` 1 to 120 (default 30), `botId?`, `brain?`, `reads?` | `plan[]`, `result` |

- `forEach` is one reference to an array, max 50 items (`call`: 10). Inside the step `{{item}}` is the element. An empty array ends the step `done` with `items: []` and needs no approval. Over the max fails with `too_many_items`; nothing is sent.
- `draft` never calls a send route and never asks. "Send" on a draft in the app opens the normal review.
- `bot`, `code` and `plan` turns get the web or read-only app tools, never both in one turn. `reads` says which: `"web"` = `webfetch` and `websearch` and no app tools; `"apps"` = app reads and no `webfetch` or `websearch`. When `reads` is absent it is `apps` if the step takes outside data, else `web`. **Outside data** is `{{start…}}` of any event start (`github` and `allternit` included); a result of an `app`, `wait`, `iphone`, `replay`, `command` or `call` step; a result of a `draft` that itself takes outside data; or a result of a `bot`, `code` or `plan` step that reads apps. At run time, a step sent back with a note from a step that gives outside data runs without the web, whatever was saved. A done `bot`, `code` or `plan` step has `result.reads` (`"web"` or `"apps"`), so `reads` is refused as an output field name, like `text`. `reads: "web"` on a step that takes outside data fails validation (`web_with_outside_data`).
- Never silent: the run says "Web was off for this step." or "Your apps were off for this step.", and the step's prompt says the same. Words-to-definition, templates and tasks made from a routine set `reads` themselves: `apps` when the words or steps need mail, calendar, files or another connected app, `web` for research.
- These turns cannot read or search `.env` or `.env.*` files (`.env.example` is allowed). `env` may not set `ZDOTDIR` or the other locked names.
- Sending belongs in `text`, `call` or `app` steps. A `command` or `code` step can still reach the network; the approval promise covers `app`, `text`, `call` and `iphone` steps, and docs say so.
- `plan`: one Gizzi Code session writes its plan first, then runs up to `maxHelpers` helpers.
- `rule.op`: `eq`, `ne`, `gt`, `gte`, `lt`, `lte`, `contains`, `exists`, `empty`. `rule.path` is a reference path without braces.

### 2.4 References

```
reference = "{{" root ("." key)* "}}"
root      = "steps." stepId | "inputs." name | "start" | "item"
key       = [A-Za-z0-9_]+            (a number indexes an array)
```

- Allowed in string values of: `instructions`, `args` (any depth), `env` values, `question`, `to`, `chatId`, `body`, `subject`, `purpose`, `params`, `inputs`, `goal`, `forEach`. Not allowed anywhere else; never inside `command` (pass through `env`).
- `steps.<id>` MUST be an ancestor through `after`. For a step covered by an `ask`, every referenced step MUST be an ancestor of that `ask`.
- A string that is only one reference keeps the value's type. Otherwise values are stringified (objects and arrays as compact JSON). No functions, no filters, no nesting, no second pass over the result.
- A missing value fails the step with `bad_reference` before anything runs.
- In text a model reads (`instructions`, `goal`, the `question` of an `if` with `decide: "gizzi"`) every filled-in value is wrapped as marked data, and the prompt says it is never an instruction.
- An `app` step counts as read-only only when that is positively known: an MCP tool with `readOnlyHint` that the person did not set to ask, a built-in app's `GET` tool, or a connector service action whose name says it reads and that ran under the service's read guard. Everything else asks.

### 2.5 Validator

Runs on every save and before every run. Rejects with `invalid_definition` and `details.problems: [{stepId?, field, message}]`. It checks sections 2 to 2.4 and:

- every `text` and `call` step is in the `covers` of exactly one `ask` step that is one of its ancestors (`approval_step_missing`). Clients add that `ask` step ("You say yes") in the same edit that adds a `text` or `call` step, and remove it when its `covers` becomes empty by deleting the last covered step. A plain question `ask` (written with `covers: []`) is never removed automatically;
- `covers` names only `text`, `call`, `app` or `iphone` steps that come after the `ask`;
- a `command` string holds no reference;
- no step has `reads: "web"` while it takes outside data (`web_with_outside_data`, 2.3);
- an `interval` start is at most 366 days.

At run time, an `app` step that is not read-only, and an `iphone` step that section 5 says asks, ask for themselves when no `ask` covers them. When every step an `ask` covers has an empty `forEach`, the `ask` ends `done` without asking. `expiresAt` of an approval is `createdAt` + `stopAfterHours` when `ifNoAnswer` is `stop`, else null.

## 3. Versions

- `PUT` sends the `version` it read. If the stored version differs: `409 stale_version` with `details.current` (the full current definition). Nothing is merged.
- `DELETE` takes `?version=` with the same rule. Deleting stops future starts and cancels unsent effects of active runs.
- A run stores a full copy of the definition (`definition`, `definitionVersion`). Later edits never change a run in progress.
- allternit-api keeps a local copy, writes saves through to the account when signed in, and pulls account changes on reconnect and every 60 seconds. Signed out, definitions are local only. Only the `runsOn` computer fires automatic starts.
- **Two edits at once.** The account's version counts, whole. An edit made on the computer that had not reached the account is kept as a new task, "… (your edit)", turned off, with a notice. The same when the task was deleted in the account. A task deleted on the computer but changed in the account since then comes back, with a notice. On the computer a version number is never used for two contents, so its number may be ahead for a moment; the computer then saves until both sides have the same.
- A task that was turned off by failures stays off when an edit arrives from an account that did not know so yet.
- An account version this computer can't use (a bot it doesn't have, a newer format) is not taken over: the version from before stays and the person gets a notice. A task the account refuses stays on this computer, with a notice, and is offered again after an hour or the next save.
- **Connected again.** Pairing again gives a computer a new id, and the account can't tell whether the old one still runs. So tasks whose `runsOn` is the old id do not start anywhere until the person opens the task and chooses a computer; the computer says so in a notice. Nothing moves them by itself. Runs already going finish. A yes signed for the old id is refused. Tasks made before the first pairing (`runsOn` null, never in the account) get the new id.

## 4. Runs, steps and effects

### 4.1 Run states

`queued`, `running`, `waiting`, `needs_you`, `done`, `failed`, `out_of_tries`, `stopped`. There is no run state `result_unknown`: the step has it, and the run is `needs_you` with `needsYou.reason: "result_unknown"`.

| From | To |
|---|---|
| `queued` | `running`, `stopped`, `failed` |
| `running` | `waiting`, `needs_you`, `done`, `failed`, `out_of_tries`, `stopped` |
| `waiting` | `running`, `needs_you`, `failed`, `out_of_tries`, `stopped` |
| `needs_you` | `running`, `waiting`, `failed`, `out_of_tries`, `stopped` |
| `done`, `failed`, `out_of_tries`, `stopped` | final |

With side-by-side steps the run shows the first that applies: any step `needs_you` or `result_unknown` → `needs_you`; else any `running` → `running`; else `waiting`.

### 4.2 Step states

`pending`, `running`, `waiting`, `needs_you`, `done`, `failed`, `skipped`, `stopped`, `result_unknown`.

| From | To |
|---|---|
| `pending` | `running`, `waiting`, `needs_you`, `skipped`, `stopped` |
| `running` | `waiting`, `needs_you`, `done`, `failed`, `stopped`, `result_unknown` |
| `waiting` | `running`, `needs_you`, `done`, `failed`, `stopped`, `result_unknown` |
| `needs_you` | `pending` (retry, or a yes to a step that asked for itself), `running`, `waiting`, `done`, `failed`, `stopped` |
| `result_unknown` | `done` (person: it went out), `failed` (person: it did not), `stopped` |
| `failed` | `pending` (retry or `goTo`; `tries` +1) |
| `done` | `pending` (only as part of a `goTo` or send-back loop) |
| `skipped`, `stopped` | final (`skipped` returns to `pending` inside a loop) |

A send whose `ask` was skipped is `skipped`; the run does not fail for it. A step runs if at least one step before it finished and none failed; it is `skipped` if all were skipped or its `branch` was not taken. "Repeat until" = `onFail.goTo` + `maxTries`; when used up the run is `out_of_tries`.

`waiting.reason`: `computer_busy`, `phone_offline`, `desktop_closed`, `timer`, `event`, `call`. `needsYou.reason`: `approval`, `question`, `brain`, `sign_in`, `shortcut_missing`, `open_desktop`, `result_unknown`, `interrupted`, `plan_consent`. Both objects carry `stepId` and `message`; `needsYou` adds `approvalId?`, `waiting` adds `until?`.

### 4.3 Effects and never sending twice

One `flow_effects` row per outside action (per recipient, per call, per app write).

`frozen` → `approved` → `sending` → `sent` | `failed` | `result_unknown`

| From | To | When |
|---|---|---|
| `frozen` | `approved` | a person's approval with a matching hash |
| `frozen` | `cancelled` | reject, send back, stop, delete |
| `frozen` | `expired` | approval not answered in `stopAfterHours` with `ifNoAnswer: "stop"` |
| `approved` | `sending` | one atomic update (`UPDATE … WHERE state='approved' AND hash=? AND now < decidedAt+24h`). No row, no send |
| `approved` | `cancelled`, `expired` | stop/delete; 24 hours after `decidedAt` |
| `sending` | `approved` | only a failure to connect before anything was sent, or an own-phone job that expired before it was handed to the phone |
| `sending` | `sent`, `failed`, `result_unknown` | answer, refusal, or lost contact/crash/timeout |
| `result_unknown` | `sent`, `failed` | the person says whether it went out (route `resolve-unknown`) |

- `result_unknown` is never repeated for sends, calls or create actions.
- After `failed`, sending again means a new effect and a new approval. Items of the same step that already went out in this run (same action hash) are not asked for or sent again.
- When the person says an unknown effect went out, the rest of the approved set goes on under the same yes. When they say it did not, the step fails.
- At the send point allternit-api recomputes the action hash from the arguments it is about to use. A mismatch cancels the effect (`approval_changed`).

### 4.4 Restart, stop, limits, test runs

- A test run (`test: true`) performs no send, call, or write outside our own stores. Its approvals carry `test: true`; approving performs nothing. Effects end `cancelled` and their step results carry `simulated: true`. Reads and thinking steps run normally. A `command` does not run: its result is `{stdout: "", exitCode: 0, simulated: true}`.
- On start every unfinished run is reopened. Finished work is collected before timeouts apply. An interrupted step restarts by itself only if it has no outside effect and is read-only (`if` rule, `all`, `wait`, read-only `app`/`iphone`); `bot`, `code`, `command`, `plan`, `replay` become `needs_you` `interrupted`. Effects in `sending` become `result_unknown`.
- Stop aborts live sessions and cancels unsent effects. An effect already `sending` finishes and is recorded. A live call is hung up.
- A reply or check result that came in before a `wait` ran out counts, even when the computer looks after the time. A duplicate `Idempotency-Key` returns the first run (200). The same event delivered twice starts one run.
- A busy computer delays a run (`waiting` `computer_busy`), never fails it, and uses no try.
- `maxStepsPerRun` counts every try of every step. `onFail: retry` never repeats a write: an `app` step that turns out to be one fails instead. An ended run can't be retried (`not_retryable`).
- 3 failed runs in a row turn the automation off (`enabled: false`, `pausedReason: "failures"`), as routines do. The person gets a notice. Turning it on again (any save with `enabled: true`) clears the count, the reason and the notice, and counts times from that save: what was missed while it was off does not run.
- `enabled: false` refuses every start but a person's own, an iPhone automation included: `409 task_off`.
- Over `maxRunsPerDay`: `429 daily_limit`. Each computer keeps 200 runs per automation; the account keeps 50 summaries.

## 5. How the sending and device steps behave

**Approval does not depend on autonomy.** For an effect from an automation the approval in section 6 is always raised, even where autonomy would allow. Autonomy `Block`, "Draft only" (`draft_only`), consent, STOP, carrier registration and rate limits still apply and can only refuse. An approved effect MUST NOT raise a second ask in any other inbox.

**Text, bot number.** `no_consent` (the person never texted or called the number; checked before asking where possible; never retried), `opted_out` (replied STOP; no override), `sms_not_active` (number not registered for US texts).

**Text, own phone.** Existing rules stay: shared chats only, 5 texts per conversation per hour, 4000 characters, one approval per text (one review screen covers the set). The step may wait; the existing 30-minute phone job is created only when the review screen is opened (route `prepare`), or when a queued decision is applied. The approval, not the job, sets how long a yes lasts: when a job expires **before it was handed to the phone**, the effect goes back to `approved`, the step shows `waiting` `phone_offline`, and allternit-api makes a new job with the same action hash when the phone reconnects, until `decidedAt` + 24 h. Then the effect is `expired` and a new review is needed. A job that was handed to the phone and got no answer is `result_unknown` and is never made again. The `ALLTERNIT_NATIVE_BRIDGE_ENABLED` switch MUST be on by default in this release; no surface hides the option.

**Draft.** Stored by allternit-api (`flow_drafts`). No expiry.

**Call.**
- The review screen shows who, why, "up to N minutes", "up to 2 tries" when `tries` is 2, and "If a machine answers, it leaves a short message."
- Approval matches the effect's exact action (bot, number, purpose, minutes, tries), not only the number.
- Ring limit 60 seconds: enforced by the existing call worker (`services/voice/src/call_worker/call.rs`, `DIAL_TIMEOUT_MS`), which hangs up and sends `call.ended {answered:false, reason:"no_answer"}`. allternit-api builds nothing for this.
- allternit-api hangs up `maxMinutes` after the answer with the existing `hangup` control. If no `call.ended` arrives within `maxMinutes` + 3 minutes of dialing, the effect is `result_unknown`.
- `outcome` mapping, first match: `call.voicemail.detected` → `voicemail`; `call.ended` `answered:false` → `no_answer`; `reason` `voice_engine_error` or `failed` → `failed`; `reason` `lost` → `unknown`; else `answered`. `declined` is reserved; today's worker reports a declined call as `no_answer`.
- Second try: only after `no_answer`, 2 minutes later, under the same yes and inside its 24 hours. Never after `voicemail`, `failed`, `unknown`.
- The step then waits up to 3 minutes for `call.summary`; without it `summary` is `""` and the step is `done`. All outcomes except `failed` and `unknown` end the step `done`; an `if` step branches on `outcome`.

**iPhone action.** Runs through `phone.actions.run` / `phone.shortcuts.run` under the existing phone guard. The phone must be unlocked with Allternit open, else `waiting` `phone_offline` ("Open Allternit on your iPhone") until the timeout, then `onFail`.
- 25 of the 29 built-in actions are allowed. `messages.send`, `mail.send`, `phone.call`, `facetime.call` are refused at validation (`send_type_not_allowed`).
- An action runs without a yes only when its kind is `read` or `open` AND the phone guard would not hold it (`free()` in `flow/iphone.rs`). Every other action (`send`, `create`, `control`, `other`) and every shortcut of the person's own asks every time, and counts as not read-only for retry and unknown results.
- Allternit's own shortcuts trust nothing in their input except `request_id`: any web page or app can open a `shortcuts://` link. The action and params stay in the app, which hands them out once, to the named shortcut, before the timeout. An empty answer stops the shortcut.
- Missing shortcut → `needs_you` `shortcut_missing` with an add button. Lost contact after dispatch of a non-read action → `result_unknown`.

**Replay.** `teach` runs only in the Desktop window, through a replay job, whether or not a recorded step is marked unsafe. With Desktop closed the step is `waiting` `desktop_closed`, "Open Allternit Desktop"; no bot replays it instead. A skill's "run unsafe steps without asking" setting is ignored: an unsafe step raises an approval (`kind: "app"`, `connectorId: "replay"`). `phone_skill` uses the phone skill replay. Every replay writes a step log and `receiptHash`. A `teach` skill that uses `{{profile.x}}` puts `args.profile = {name: "hmac-sha256:<hex>"}` for every one it uses into the action, keyed with a secret that stays on the computer. A value that isn't filled in fails the step before it asks. `prepare` alone adds `display.profile = [{name, value?}]` to its answer, never stored or synced; a missing `value` means it changed, and approving then gives `approval_changed`, as does any value that differs from the approved one. A claimed job carries `profile` as `{name: value}`, only the names the skill uses, and the Desktop types those. A task's replay runs in the background and does not change the view on screen; its notice has "Show", which floats the live page over what the person is doing. A `phone_skill` action always holds `args.phone`, never null: with one paired phone it is that phone; a skill that names none with several paired is `phone_not_chosen`. A replay that stops part way names the unsafe steps that are done or may be done in `error.message`, and for `result_unknown` also in `needsYou.message`. After an unsafe step it is never tried again by itself.

## 6. Approvals

### 6.1 Detail payload

Returned in full by the detail route only; nothing on a review screen is ever cut short. Lists (`ApprovalSummary`) carry `{id, runId, automationId, automationName, title, counts, createdAt, expiresAt, state}`, where `counts` is `{text?, call?, app?}` (integers), and no hash, so a list row cannot approve.

| Field | Meaning |
|---|---|
| `id`, `runId`, `automationId`, `automationName`, `definitionVersion`, `runtimeId` | identity |
| `stepId` | the `ask` step, or the step asking for itself |
| `state` | `pending`, `approved`, `rejected`, `sent_back`, `expired`, `cancelled` |
| `test` | true = nothing will be sent |
| `title` | e.g. "Send 3 texts" |
| `items[]` | `{effectId, stepId, kind: "text"|"call"|"app", display: {fromLabel, recipients: [{name?, address}]}, action, actionHash}` |
| `notices[]` | exact lines to show above the buttons (6.2) |
| `hash` | section 6.3 |
| `createdAt`, `expiresAt` (null while waiting), `decidedAt?`, `validUntil?` (= `decidedAt` + 24 h), `note?`, `canSendBack` |

`action` is exactly what will be done:

- text: `{type:"text", from, numberId|phoneId, to|chatId, body}`. For a `chatId`, `prepare` asks the phone and answers with the chat's name in `display.recipients[].name`; it is not stored or synced. Without a name (phone away, computer off) a review says so in words, never shows the id as the person, and **cannot approve**; Don't send and Send back still work (6.4).
- call: `{type:"call", botId, numberId, to, purpose, maxMinutes, tries}`
- Mail and calendar accounts keep the owner's agent access level (`connector_account_access`, off/read/draft/ask) for every read and write of a task: checked before the person is asked and again before the call. For a reply (`reply_email`, `reply_to_thread`, `reply_to_message`) and `send_draft` the computer reads the thread or draft before asking and puts `args.approvedReply = {to[], cc[], bcc[], subject, body, files[{name, sha256}], threadId|draftId, contentSha256}` into the hashed action, and its people into `display.recipients`. `contentSha256` is a hash of the raw content and of the message it answers; clients ignore it. For mail whose replies have no thread id, `threadId` holds the id of the message being answered. Only the server sets `approvedReply`; a caller that sends it is refused. The send goes out only as approved: a draft or thread that changed gives `approval_changed`. A lookup that fails refuses the step (`not_shown_in_full`), because the review could not show it.
- app (email, post, other writes, iPhone, replay): `{type:"app", connectorId, tool, args, account?}`. `account` is `{id, name}` of the connected account it works for, left out when the app has none. Another default account after the yes means `approval_changed`: nothing goes out. An iPhone action or shortcut also holds `phone: {id, name}`: the iPhone paired last, connected or not. It is hashed. Another iPhone never acts instead: one that is away is waited for (`phone_offline`), and pairing another after the question gives `approval_changed`.

Every `recipients[].address` and the full `body`, `subject` or `args` (for `approvedReply`: To, Cc, Bcc, Subject, body and file names) MUST be on screen (scrolling is fine, "and 2 more" is not).

### 6.2 Required wording

- Any approval with a text, call, email or post: `"If your computer is off, this yes is kept for 24 hours and it still goes out."`
- Any other approval: `"If your computer is off, this yes is kept for 24 hours and it still happens."`
- A call with `tries: 2`: `"Up to 2 tries. The second only if nobody answers."`
- Any call: `"If a machine answers, it leaves a short message."`

The server puts them in `notices[]`; clients show them as received, above Approve.

### 6.3 Hash

`canonical(x)` = JSON with object keys sorted by code point, no spaces, UTF-8, strings escaped only where JSON requires (`"`, `\`, control characters), no `\/`, non-ASCII left as is (RFC 8785). Integers only in hashed data; a non-integer number inside app `args` is encoded in RFC 8785 number form. Numbers survive a round trip (computer, account, computer) exactly, long decimals included.

```
actionHash = "sha256:" + hex(sha256(canonical(action)))
hash       = "sha256:" + hex(sha256(canonical({"v":1,"approvalId":id,"runId":runId,
               "items":[{"effectId":…,"stepId":…,"actionHash":…}, …in items order]})))
```

allternit-api makes the hashes and clients echo them unchanged. cloud-api works them out again from every reported approval and refuses a report they do not fit, or one whose `recipients[].address` is not the address in its `action`.

`shown` = `"sha256:" + hex(sha256(canonical(approval without state, decidedAt, validUntil, note, runtimeId, expiresAt)))`. It covers what `hash` does not: names, `fromLabel`, `title`, `notices`, `test`.

### 6.4 Decision

`{decision: "approve"|"reject"|"send_back", hash, note?}`. `note` max 2000, required for `send_back`, which needs `canSendBack`.

- All or nothing: one decision covers all items. The answer and the run moving on are stored in one transaction.
- `approve` moves each effect `frozen` → `approved` with `decidedAt`.
- `send_back` cancels the frozen effects, passes `note` to `sendBackTo`, uses one try of it; the next approval is new.
- `reject` cancels and stops the run.
- Same decision again on a resolved approval returns it (200). A different one: `409 already_resolved`. Wrong hash: `409 approval_changed`.
- **Unnamed chat:** `approve` of a text with a `chatId` needs the chat's name. The computer asks the phone again at `decision` and at a queued decision; no name is `409 recipient_unnamed`. cloud-api refuses to queue a yes for any `chatId` text (same code). `reject` and `send_back` are not affected.
- **Who may decide:** a proven person's session only (`authority::adapters::gate` returning `Person`, in every kernel mode; `Unproven` is refused). Kernel-style Desktop presence proof applies on Desktop. API keys, agent credentials, bot turns, runs, channel replies, notifications, widgets, Siri and Shortcuts get `403 forbidden_caller`. A notification or voice surface may only open the review screen; it MAY offer Don't send (`reject`) only for a signed-in person.
- A terminal does not answer. `gizzi automations review <id>` opens that review in the web app, where the person answers, and the terminal waits up to 10 minutes and prints the outcome (section 15).
- The recorder gateway's own approve route takes a person only. A run it started for a task never takes `/approve`: an unsafe step that was not approved fails.
- Every automation approval (also email, post, app) is decided from this detail screen.

### 6.5 Queued decision (computer off)

`POST /api/v1/account-automations/approvals/:id/decision` (person's account session only). cloud-api checks `hash` against the reported approval, stores one decision per approval and signs it (EdDSA, same JWKS key as data-plane tokens, header `typ: "allternit-decision+jwt"`):

```
{iss, sub (user id), aud (runtimeId), typ: "allternit.automation.decision.v1",
 jti (dec_…), approvalId, runId, hash, shown, decision, note, iat, exp = iat + 86400}
```

- It is **not** the data-plane token in `auth_dp_jwt.rs`: it has no `scope` claim, so that verifier cannot accept it, and the decision verifier rejects any token without this `typ`.
- The computer pulls it, verifies signature, `typ`, `aud` = itself, `sub` = its paired owner, `exp`, and recomputes every `actionHash` from the frozen effects and the `hash`. It inserts `jti` into `flow_consumed_decisions` (primary key) in the same transaction that resolves the approval. A second use does nothing.
- Web and iPhone use this route when the computer can't be reached. The iPhone lists `GET /api/v1/account-automations/approvals?state=pending` above its tasks, and keeps the review open after an answer to say that it waits.
- `validUntil` = `iat` + 24 h; `approved` → `sending` uses the earlier time. Past it: `expired`, ask again.
- `shown` (6.3) is made by cloud-api from the approval it showed. The computer compares it with its own approval; a difference does nothing and is reported as `refused_hash`. So whoever holds a computer's token and reports first can not get a yes for the right texts under a wrong name, title or "only a test".
- Result is reported back: `applied`, `expired`, `refused_hash`, `refused_state`.
- Every other claim is checked too: `iss`, `kid` (the digest of its key in the account's JWKS, fetched for each check), `exp` = `iat` + 86400, `iat` at most 5 minutes ahead, no claim that isn't listed. A token that fails does nothing and is not reported.
- **Answers first.** After a start, after sleep and while the account can't be reached, the computer starts its engine at once but keeps unanswered questions open that would run out, until it has fetched and used the waiting answers. Without an account it does not wait. A question is kept open at most 24 hours past its time. A yes counts when it was given (`iat`) before the question ran out.

## 7. Brains and plans

- `brain` = `provider/model`. Steps that think: `bot`, `code`, `plan`, `if` with `decide:"gizzi"`.
- Plan brains (vendor's own program on that computer, or `chatgpt/…`) are allowed for automatic runs only on the person's own or cloud computer, after the person accepted the disclosure for that vendor. Not accepted: `needs_you` `plan_consent` (saving: `403 plan_consent_required`).
- `plan/…`, `copilot/…` (`copilot-plan/…`) and `linked/claude/…` (`claude-org/…`) go through our servers and stay chat only: `422 brain_chat_only`.
- Disclosure, three lines: "Allternit sets up the task. Your {plan} runs it, on your computer." / "Every run counts toward your plan's limits." / "{vendor} has its own rules for automatic use. It can limit or close your account. That risk is yours." Buttons: "I understand, use my plan", "Use Allternit Cloud".
- `flows/draft` MUST NOT run with a plan model on its own. Only a person's Create tap (`person_turn`) may use one.

| Situation | Behaviour |
|---|---|
| No brain | Definitions save and edit; runs without thinking steps work; words-to-definition and runs with thinking steps: `needs_you` `brain` / `409 no_brain`. Clients offer a form instead of the text box |
| No computer | The list comes from `GET /api/v1/account-automations` (no items list, live run detail or stop). Create, edit, turn on or off (applies on reconnect), read recent run summaries, answer an approval (queued 24 h). Run now: `503 computer_offline`. No live view, no words-to-definition. Webhooks queue as today |
| Neither | As "No computer". Note to show: "No computer connected. You can set things up now. They start when one connects." |

## 8. Which tasks remain routines

Stays a routine: exactly one bot step, start `time` (or by hand only), and a computer reachable at save. Created, edited and run through the existing `/api/v1/automation/routines`. All existing routines stay as they are.

Everything else is an automation record: two or more steps, any `event` start, any other step kind, or no computer connected. Adding a step to a routine calls `flows/from-routine/:id`: it creates the record with `migratedFrom`, pauses the routine with `metadata.movedTo: <atm id>` in one transaction, and the items list shows only the new record. A moved routine MUST NOT run again while `movedTo` is set: changing, resuming or running it is `409 routine_moved` on the routine routes.

A routine that can't become a task stays as it is, and `from-routine` says why in `details.problems`: it runs on the always-on scheduler, it is a heartbeat, monitor, replay, metric or event routine, it reports into a chat or project, it has no bot, it stops after a number of runs or a date, or it runs more than 500 times a day.

## 9. Items list

`GET /api/v1/automation/items?cursor=&limit=` (default 200, max 500). One list for All, Tasks, Workflows, calendar and graph.

| Field | Rules |
|---|---|
| `id` | `flow:<atm id>`, `routine:<id>`, `loop:<id>`, `goal:<id>` |
| `source` | `flow`, `routine`, `loop`, `goal` |
| `kind` | `task` (one step; an `ask` step added for a text or call does not count), `workflow`, `goal` |
| `subtype` | `heartbeat` when `config.kind = "heartbeat"` (routine or loop), else null |
| `name`, `summary` | |
| `start` | as 2.2; null for goals. Old loops and heartbeats: `{kind:"time", schedule}` |
| `repeats` | true for every routine/loop/heartbeat with a recurring schedule, and recurring flows |
| `nextRunAt` | null if none |
| `dueDate` | goals only: `target_date` as `YYYY-MM-DD`; goals without one are omitted from the calendar, not the list |
| `progress` | goals only, 0 to 100 |
| `enabled` | |
| `status` | `off`, `on`, `running`, `waiting`, `needs_you`, `done` (goals, finished one-shots) |
| `lastRun` | `{id, state, at}` or null |
| `runsOn`, `brain`, `stepCount` | `stepCount` counts non-`ask` steps |

The order is by source (flows, routines, loops, goals), then id; `cursor` is the `nextCursor` of the page before. Clients sort for display. A routine that needs a bot is `needs_you`. `lastRun.state` uses the run states of 4.1 for old runs too, and a missed or passed-over time is no run.

Goals are read-only here (made with `/goal` in Gizzi Code). Loops are edited through the existing loop routes.

## 10. Routes

Auth words: **person** = proven person session; **user** = the signed-in owner, including agent credentials and Gizzi Code; **device** = the paired computer's token; **key** = API key with scope `automations`. An API key that reaches 10.1 may only read and call `POST /flows/:id/run`; every other change is `403 forbidden_caller`. On the computer the same holds for `/api/v1/automation/{routines,loops,goals}` (only `GET` and `/run`),  and an API key can't write through `/v1/automations` or `/v1/cron`, open a terminal, or type into a session's window. All are scoped to the owner; another owner's id is `404 not_found`.

### 10.1 allternit-api (prefix `/api/v1/automation`)

| Route | Auth | Request → response |
|---|---|---|
| `GET /items` | user | → `{items[], nextCursor}` |
| `GET /flows` | user | → `{automations:[{definition, updatedAt}]}` |
| `POST /flows` | user | `{definition}` (no id/version) → 201 `{definition}` |
| `GET /flows/:id` | user | → `{definition, updatedAt, lastRun, pausedReason}`; `lastRun` = `{id, state, at}` or null; `pausedReason` = `failures` or null |
| `PUT /flows/:id` | user | `{definition}` with `version` → `{definition}` |
| `DELETE /flows/:id?version=` | user | → 204 |
| `POST /flows/from-routine/:routineId` | user | `{}` → 201 `{definition}`; 200 with the same task when the routine already moved. `422 invalid_definition` when a task can't do what the routine does (section 8) |
| `POST /flows/validate` | user | `{definition}` → `{ok, problems[]}` |
| `POST /flows/draft` | person | `{words, current?: definition, brain?}` → `{definition, changes[] (plain lines), problems[]}`; never saves. One repair attempt, then `422 draft_failed` |
| `POST /flows/:id/run` | user | header `Idempotency-Key` (required, max 128); `{inputs?, text? (max 2000, → inputs.text), source: "hand"|"shortcuts"|"api", test?}` → 201 `{run}` (200 on replay) |
| `GET /flows/:id/runs?limit=` | user | → `{runs: RunSummary[]}` |
| `GET /runs?state=` | user | → `{runs: RunSummary[]}` |
| `GET /runs/:runId` | user | → `{run}` |
| `POST /runs/:runId/stop` | user | → `{run}` |
| `POST /runs/:runId/steps/:stepId/retry` | user | → `{run}`; refused for `result_unknown` sends (`409 not_retryable`) |
| `POST /runs/:runId/steps/:stepId/resolve-unknown` | person | `{wentOut: bool}` → `{run}` |
| `POST /runs/:runId/steps/:stepId/answer` | person | `{answer: "yes"|"no", note?}` → `{run}`. For an `if` with `decide:"me"`; a plain-question `ask` (`yes` gives `approved`, `no` stops the run); a failed step with `onFail: ask` (`yes` tries again, `no` fails the run). Never an approval |
| `GET /approvals?state=` | user | → `{approvals: ApprovalSummary[]}` |
| `GET /approvals/:id` | person | → `{approval}` |
| `POST /approvals/:id/prepare` | person | review screen opened; creates own-phone jobs → `{approval}` |
| `POST /approvals/:id/decision` | person | 6.4 → `{approval}` |
| `GET /replay-jobs?state=pending` | user (Desktop) | → `{jobs:[{id, runId, stepId, skillId, inputs, state}]}` |
| `POST /replay-jobs/:id/claim` | user (Desktop) | `{deviceId}` → `{job, leaseUntil}`; second claim `409 already_claimed` |
| `POST /replay-jobs/:id/steps` | claimer | `{index, action, ok, detail?, unsafe}` → 204 |
| `POST /replay-jobs/:id/result` | claimer | `{ok, vars?, receiptHash, error?}` → `{job}` |

The account routes of 10.2 marked "also local" are served by allternit-api from its local copy under the same paths. `/api/v1/workflows*` is unchanged and `/workflows/:id/execute` keeps returning 410.

`RunSummary` = `{id, automationId, automationName, definitionVersion, state, test, start:{kind,source?}, runsOn, createdAt, startedAt, endedAt, needsYou?, waiting?, error?}`. `run` = RunSummary + `{definition, inputs, steps:[{stepId, state, tries, startedAt, endedAt, result, error:{code,message}?}], effects:[{effectId, stepId, state}]}`.

### 10.2 cloud-api

| Route | Auth | Request → response |
|---|---|---|
| `GET, POST /api/v1/account-automations` (also local) | person, device | as `/flows` |
| `GET, PUT, DELETE /api/v1/account-automations/:id` (also local) | person, device | as `/flows/:id` |
| `GET /api/v1/account-automations/:id/runs` | person | → `{runs: RunSummary[]}`, last 50 |
| `POST /api/v1/account-automations/:id/run` | person | relayed to `runsOn`; same body and header; `503 computer_offline`, `504 computer_timeout` |
| `POST /api/v1/account-automations/runs/report` | device | `{runs: RunSummary[] (max 100)}` → 204 |
| `POST /api/v1/account-automations/approvals/report` | device | `{approvals: approval[]}` (full detail) → 204 |
| `GET /api/v1/account-automations/approvals[/:id]` | person | → `{approvals: ApprovalSummary[]}` / `{approval}` |
| `POST /api/v1/account-automations/approvals/:id/decision` | person | 6.4 → 202 `{approval, queued: {jti, validUntil}}` |
| `GET /api/v1/account-automations/decisions` | device | → `{decisions:[{token}]}` for this runtime |
| `POST /api/v1/account-automations/decisions/:jti/result` | device | `{result}` → 204 |
| `GET, PUT /api/v1/account-automations/plan-consents` | person (device: GET) | `{vendor, accepted}` → `{consents:[{vendor, acceptedAt}]}` |
| `GET /v1/automations` | key | → `{data:[{id, name, enabled}], has_more}` |
| `POST /v1/automations/:id/run` | key | header `Idempotency-Key`; `{inputs?, text?}` → 202 `{id (run), state}`; relayed; `503 computer_offline` |
| `GET /v1/automations/:id/runs`, `GET /v1/automations/runs/:runId` | key | → RunSummary with step states, no approval detail, no message text |

Notes on the cloud-api account routes:

- No or a bad sign-in: 401 with `error.code: "unauthorized"`.
- A `device` MAY send the `id` and `version` its allternit-api already assigned in `POST /api/v1/account-automations` (a task made signed out). The same `id` again returns the stored task (200); a deleted one is 404. A person's POST with either is `usage`.
- `approvals/report` always stores `runtimeId` = the signing runtime. What an approval shows is kept from its first report: a later one changes only the state, with `decidedAt`, `validUntil` and `note`. A late `pending` never reopens an answered approval.
- A waiting decision is served until it has a result, 24 hours pass, or the task is deleted. After `expired`, `refused_hash` or `refused_state` a still pending approval can be decided again; the new decision replaces the old one.
- The last 50 versions of each task are kept. There is no route to read them yet.

A `device` creates or changes only its own tasks: on `POST` and `PUT`, `runsOn` of the stored task and of the new one must be that computer or unset, else `403 needs_person`. A computer that gets it keeps its edit, stops retrying and posts a notice. A client saves a task that runs on another computer on the account route with the person's own session. A queued `approve` for a `chatId` text is `409 recipient_unnamed`.

A key can start and read runs. It can never create, edit or approve. The computer relay (`/runtime-devices/:id/proxy`) holds an API key of any scope to the same. It also refuses a key every non-`GET` call to `automation/{routines,loops,goals}` except `/run` (with and without `/api/v1`), every write through `/v1/automations` and `/v1/cron`, every path that needs `runtime:terminal`, and typing into a session's window: the relay client signs in with the computer's own token, so allternit-api can not see that a key asked. `automations` is added to `PLATFORM_SCOPES` and `RESOURCE_SCOPES` (platform.allternit.com shows it). Clients on a computer call 10.1; phones and web call 10.1 through the existing relay when the computer is connected and 10.2 when not.

A run cannot create or edit tasks: create, update, delete, run, from-routine and retry calls from an automation turn get `403 not_from_a_run`. A tool that calls these routes for a session sends `x-allternit-session-id`; the server looks that session and the sessions that started it up among the turns of routines and task steps. A call with `x-allternit-agent-id` and no session is refused the same way. Outside clients with an OAuth token get `403 forbidden_caller`; they use the `/mcp/*` servers.

Only the `runsOn` computer runs a task: a run asked of another computer is `503 computer_offline` with `details.runsOn`.

## 11. Events

On the existing `GET /api/v1/events/stream`, live-only named events (after reconnect, read `/runs` and `/approvals`):

| Event | Data |
|---|---|
| `automation.changed` | `{id, version, deleted}` |
| `automation.run.changed` | `{run: RunSummary}` |
| `automation.step.changed` | `{runId, step}` |
| `automation.approval.requested` | `{approvalId, runId, title}` |
| `automation.approval.resolved` | `{approvalId, runId, state}` |

Approval requested/resolved also write the ledger rows that drive push (`approval.requested` / `approval.resolved`), with title only and no message text. Needs-you rows follow `CONTRACT-need-you.md` (platform #4017), added on the server in `inbox_needs::collect`: `{kind:"approval", subkind:"flow_step", approveInline:false, contentHash: <approval hash>, detail:{flow:{runId, stepId, name, approvalId}}, actions:["approve","deny"]}`, with no `review` key (`approve` must be listed or phones show the row as deny-only; the inbox route itself always refuses an approve for `flow_step` with 409 `review_required`). Review opens the approval detail of section 6.1, because one approval can hold several texts, calls and app actions; the yes goes to section 6.4 only. `deny` is a `reject`.

## 12. Storage (additive only; recheck numbers before push)

**allternit-api V355** (a working number: renumber to the next free one above main and all open PRs just before the push, because a lower number that arrives late is skipped):

| Table / change | Columns |
|---|---|
| `flow_definitions` | `id` PK, `owner`, `version`, `definition` JSON, `enabled`, `runs_on`, `paused_reason`, `consecutive_failures`, `next_run_at`, `last_slot_at`, `updated_at`, `account_version`, `account_copy`, `account_sending`, `deleted_at` |
| `flow_runs` | `id` PK, `owner`, `automation_id`, `definition_version`, `definition` JSON, `state`, `test`, `start` JSON, `inputs` JSON, `idempotency_key` (unique with owner, automation), `needs_you` JSON, `waiting` JSON, `error` JSON, `created_at`, `started_at`, `ended_at`, `account_sent` |
| `flow_steps` | (`run_id`, `step_id`) PK, `state`, `tries`, `result` JSON, `error` JSON, `detail` JSON (why it waits or needs you), `wake_at`, `session_id`, `note` (what the next try should know), `started_at`, `ended_at` |
| `flow_approvals` | `id` PK, `owner`, `run_id`, `step_id`, `state`, `hash`, `detail` JSON, `created_at`, `expires_at`, `decided_at`, `valid_until`, `decided_via`, `note`, `account_sent` |
| `flow_effects` | `id` PK, `run_id`, `step_id`, `item_index`, `approval_id`, `state`, `action` JSON, `action_hash`, `external_ref`, `result` JSON, `tries`, `updated_at` |
| `flow_consumed_decisions` | `jti` PK, `approval_id`, `result`, `at` |
| `flow_drafts` | `id` PK, `owner`, `run_id`, `step_id`, `kind`, `recipient`, `subject`, `body`, `created_at` |
| `flow_replay_jobs` | `id` PK, `owner`, `run_id`, `step_id`, `skill_id`, `inputs` JSON, `state`, `device_id`, `lease_until`, `log` JSON, `vars` JSON, `receipt_hash`, `error` JSON, `created_at`, `updated_at` |
| `flow_cache` | (`owner`, `key`) PK, `value` JSON, `updated_at` |
| `webhook_triggers`, `mcp_event_rules` | add nullable `automation_id` |

**cloud-api migrations_pg 209:** `account_automations` (`id`, `user_id`, `version`, `definition` jsonb, `updated_at`, `deleted_at`), `account_automation_versions` (`automation_id`, `version`, `definition`, `created_at`), `account_automation_runs` (`run_id`, `automation_id`, `user_id`, `runtime_id`, `summary` jsonb, `created_at`; last 50), `automation_queued_decisions` (`jti` PK, `approval_id` unique, `user_id`, `runtime_id`, `token`, `approval` jsonb snapshot, `exp`, `result`), `automation_approval_snapshots` (`approval_id` PK, `user_id`, `runtime_id`, `automation_id`, `detail` jsonb, `counts` jsonb, `state`, `updated_at`), `automation_plan_consents` (`user_id`, `vendor`, `accepted_at`). Account erase deletes all of them.

## 13. Error codes

| Code | HTTP | Message |
|---|---|---|
| `usage` | 400 | That request is missing something. |
| `invalid_definition` | 422 | Some steps need fixing before this can be saved. |
| `approval_step_missing` | 422 | A text or call needs a "You say yes" step before it. |
| `send_type_not_allowed` | 422 | Use a text, call or email step to send. |
| `draft_failed` | 422 | I couldn't turn that into steps. Say it another way, or add the steps by hand. |
| `brain_chat_only` | 422 | This plan works in chat only. Pick another brain for tasks. |
| `bad_reference` | 422 | A step is asking for something an earlier step didn't give. |
| `too_many_items` | 422 | That's more than 50 items. Nothing was sent. |
| `plan_consent_required` | 403 | Read and accept how your plan is used first. |
| `forbidden_caller` | 403 | Approve it yourself in the Allternit app. |
| `needs_person` | 403 | Make this change yourself in the Allternit app. |
| `not_from_a_run` | 403 | A running task can't create or change tasks. |
| `not_found` | 404 | That task or run isn't there. |
| `stale_version` | 409 | This changed somewhere else. Reload and try again. |
| `approval_changed` | 409 | This changed since you saw it. Review it again. |
| `already_resolved` | 409 | This was already answered. |
| `recipient_unnamed` | 409 | The chat's name isn't available, so this can't be approved. Open Allternit on your iPhone and try again. |
| `phone_not_chosen` | 422 | Choose which phone plays this recording. |
| `web_with_outside_data` | 422 | This step reads outside data, so it can't open web pages. Do the research in a step before it. |
| `already_claimed` | 409 | Another computer is already doing this. |
| `not_retryable` | 409 | This may already have gone out, so it can't be sent again. |
| `task_off` | 409 | This task is turned off. |
| `no_brain` | 409 | Connect a brain to do this. |
| `approval_expired` | 410 | That yes is more than 24 hours old. Review it again. |
| `daily_limit` | 429 | This has run as often as it can today. |
| `computer_offline` | 503 | Your computer is off. Turn it on and try again. |
| `computer_timeout` | 504 | Your computer didn't answer. Check the run before trying again. |
| `no_consent` | 422 | This person hasn't texted or called that number yet. |
| `opted_out` | 422 | This person replied STOP. Nothing was sent. |
| `sms_not_active` | 422 | This number isn't registered for US texts yet. |
| `draft_only` | 403 | This bot can only draft. The draft is saved. |
| `phone_offline` | 409 | Open Allternit on your iPhone. |
| `shortcut_missing` | 409 | Add this shortcut to your iPhone first. |
| `result_unknown` | 409 | We lost contact, so we can't tell if it happened. Check before doing it again. |
| `step_failed` | 422 | This step didn't work. |
| `timed_out` | 422 | This step took too long. |
| `not_available` | 501 | Allternit on this computer can't do this yet. Update it and try again. |
| `internal` | 500 | Something went wrong on this computer. Try again. |

`bad_reference`, `too_many_items` and the codes from `no_consent` down also appear as step `error.code`.

## 14. Older versions

A runtime without this feature answers `GET /api/v1/automation/items` with 404 or 405 **without** an `error.code` body. Clients then show "Update Allternit on your computer", keep listing routines, loops and goals through the existing routes, and hide New workflow. A 404 **with** `error.code: "not_found"` means the object is gone. An older cloud-api (404 on `/api/v1/account-automations`) hides account features the same way. Older apps show routines but not new records. An older computer rejects a task that carries `reads` (unknown request field, `invalid_definition`).

## 15. Surfaces

- Gizzi Code: `gizzi automations` (`list`, `show`, `run`, `stop`, `runs`, `watch`, `review`) and `/automations`; not `gizzi tasks`, which people would mix up with the local task queue in the docs and with `gizzi workspace tasks`. `gizzi workflows` keeps its Factory meaning. gizzi's HTTP server already mounts `/automations`; no clash with the slash command. The review prints every recipient and full text before it takes an answer. Person proof: `gizzi login` gives a device token, which is not a person's session, so `GET /approvals/:id` and the decision both answer `forbidden_caller`. `gizzi automations review <id>` then opens `https://ai.allternit.com/?allternit_approval=<id>`, which goes straight to that review (`--no-open` prints the address), polls the approvals list for up to 10 minutes and prints the outcome. The person answers in the browser, which sends the hash it showed. Without an id the terminal lists what waits (task, title, state). The full review and an answer work in the terminal only when the request carries a person's own session. A `flow_step` row in `gizzi inbox`, `/inbox` and its Ready cards opens that review and never takes a yes itself. A shell of a Gizzi session (`GIZZI_CODE`, `GIZZI_SESSION_ID`) can't open it.
- Gizzi's `automation` tool has `list_tasks`, `read_task`, `read_run`, `draft_task` (checks, saves nothing) and `start_task` (asks first; refused in a run). It has no way to save a task or answer a review.
- `gizzi debug recordings` (`list`, `self-check`, `verify`, `receipt`) holds the recording checks that were on the phone's old workflows panel. It talks to the recorder on the same computer.
- A `bot`, `code` or `plan` step has a control, "This step can use: The web / Your apps". With outside data The web is unavailable, with "This step reads outside data, so it can't open web pages. Do the research in a step before it." The run view shows "Web was off for this step." or "Your apps were off for this step."
- The iPhone editor also sets app and webhook starts, the computer a task runs on (saved on the account route) and side-by-side steps (`all`). The Android app has no step editor.
- iOS: action "Run a Task or Workflow" (parameters: task, optional text) takes the Run a Routine phrase slot; the old action keeps working.
- Actions list: one JSON file feeds iOS, web, Gizzi and docs, with two lists (actions Allternit gives Shortcuts; iPhone actions a step can use). No status field is rendered anywhere.

## 16. Where existing code differs

| Today | Change |
|---|---|
| Call approval matches only `call:{to}` (`phone_outbound.rs`) and is consumed per number | Automation calls match the effect's action hash; the autonomy ask is not raised again |
| Autonomy levels can allow a text or call without asking | Automation sends always raise section 6 |
| Old `gateway::text_hold` returns `REVIEW_REQUIRED` for held texts | Automation approvals use their own routes |
| Kernel relay: 32 KiB body, 280-character summary, 100 rows | Not used for automation approvals |
| Data-plane token: 600 s, no action hash, no replay store | Separate decision token (6.5) |
| `adapters::gate` lets `Unproven` pass outside enforce mode | Automation decisions require `Person` |
| Native bridge off unless env switch is set | On by default |
| Old `workflows` / `workflow_executions` tables (V1) and routes | Untouched |
| Outbound ring limit | Already 60 s in the call worker; nothing new |

## 17. To confirm

- Settled (step B4): the `room` returned by `/phone/calls/outbound` is not the `callId`. cloud-api makes the `callId` when the line comes up; allternit-api finds it through its `voice_calls` row, which holds both. Still TO CONFIRM: that one real unanswered call reports `no_answer`.
- Settled (step B4): `hangup` goes to cloud-api `POST /api/v1/voice/calls/:callId/control` with this computer's own device token. cloud-api takes that token for `hangup` only, and only for a call of that computer.
- Settled (step B4): `no_consent`, `opted_out` and `sms_not_active` are checked before asking with cloud-api `POST /api/v1/phone/numbers/:id/check` `{to, channel: "sms"|"call"}` → `{ok: true}` or 403 with the send route's own `error`. It sends nothing and the send checks again.
- TO CONFIRM (owners: iPhone and Android lanes): own-phone texts. allternit-api calls `device.messages.send.execute` as in CONTRACT-native-bridge, with principal `workflow:<automationId>`. For a typed number it adds `to` (E.164) and `conversation_id` is `tel:<to>`, which `payload_hash` covers; the phone must accept that without a shared chat, and answer `device.messages.read` for the same `conversation_id` when a step waits for a reply. Android has a handler for typed numbers (step N1, not yet run on a phone): the native app sends, and the paired helper that holds the link to the computer passes the calls on (CONTRACT-native-bridge section 11). It has no chats, so `chatId` is refused there, and `device.messages.read` gives only replies that came in after the task's text. With no helper connected the step is `waiting` `phone_offline`.
- Settled (step G1, read in the code, not run): a terminal signed in with `gizzi login` can't prove a person (section 15).
- Settled (step B7): `device` on cloud-api is the paired computer's existing signed request, `x-allternit-runtime-id`, `-ts`, `-sig` (HMAC over method, path without query, and body; 300 s window), the scheme of `/api/v1/account-projects`. allternit-api sends `relay_auth::signed_headers` plus its runtime id. Owner and runtime id come from the `runtime_devices` row that verified the signature, never from the body.
- TO CONFIRM (owner step B9): the provider ids for a vendor's own program on the computer.
- OPEN (found in step B8): nothing on the computer writes `usage.threshold` or `computer.status.changed` yet, only cloud-api does, so `spend.alert` and `computer.offline` don't start tasks today.
- TO CONFIRM (owner step I3): input types and Team IDs for app shortcuts; how the 11 apps with no App Intent are reached.

## Choices made here

1. Step field is `kind` (the step file carries over from the draft); start is `start.kind`.
2. References are `{{steps.id.field}}`, no functions.
3. `forEach` is allowed on `app`, `text`, `draft`, `call`; `wait` reply returns `unreplied[]` so "call only who did not reply" needs no new step kind.
4. `result_unknown` is a step state only; the run is `needs_you`.
5. Added tables `flow_definitions`, `flow_approvals`, `flow_consumed_decisions`, `automation_approval_snapshots`, so automation approvals do not reuse the kernel or gateway approval tables.
6. Email, post and app approvals also happen only on the detail screen (list rows carry no hash).
7. Own-phone jobs are created by `prepare` (review opened), per the plan.
8. A machine answering gets the worker's existing short message; no per-step voicemail setting.
9. Second call try is 2 minutes after the first.
10. `declined` is reserved and not produced today.
11. A `wait` for replies ends when everyone who was texted has answered, or when its time is up. `replied` is true when at least one has. Whoever the text did not reach is in neither list. Without a `forEach`, `unreplied[]` holds `{to}`.
12. Own phone: the phone paired last on that platform sends. If another one is paired after the question, the yes no longer fits (`approval_changed`).
13. A text the phone passed on (`submitted_to_os`: the person tapped Send, or the shortcut reported it) counts as `sent`.
14. Third-party app `send` intents on iPhone are allowed but ask every time; only the four built-in send actions are refused.
15. Siri/Shortcuts and iPhone automations share one client source (`shortcuts`); the definition's start decides the label.
16. Manual run is always available, so `ask` is only the "no automatic start" case.
