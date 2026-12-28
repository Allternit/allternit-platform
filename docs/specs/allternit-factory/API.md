# Allternit Factory: interface contract (v0.3, 2026-10-05)

Every workstream builds against this. If you need a change, write it in your notes file under "Contract change requested". Don't silently diverge.

Spec: `SPEC.md` (same folder). Types as code (allternit-ai): `src/lib/factory/types.ts` on `factory/integration`.

## 1. Processes

- **Engine:** `allternit-factory` (Rust, `cmd/allternit-factory`, crates under `factory/`). It serves HTTP on `127.0.0.1:3011` (the port the old Rails Service had) and a Unix socket at `~/.allternit/factory/factory.sock`. State root: `~/.allternit/factory/`. Workspace ledger: the workspace's `.allternit/` (unchanged layout).
- **Gizzi** (`cmd/gizzi-code`): the product CLI/TUI. `gizzi <part> <verb> …` runs `allternit-factory <part> <verb> … --json` and renders the result. It finds the engine binary in this order: next to the `gizzi` executable, then `$ALLTERNIT_FACTORY_BIN`, then `~/.allternit/bin/allternit-factory`, then `PATH`. If no engine is found, it says so with exit code 3 and tells the user how to install it. Never fall back silently.
- **allternit-api** (`cmd/allternit-api`): proxies `/api/factory/*` to the engine for Desktop, web and phone, except **approvals** (`/api/factory/approvals*`), which allternit-api owns because push and channels live there. It links the engine crates in-process for ledger and Gate access.

## 2. CLI contract (engine and Gizzi share it)

The four parts and their verbs are exactly SPEC §7. Rules:
- Every command accepts `--json`. With `--json`, stdout is one JSON document and nothing else.
- Every mutation accepts `--dry-run` and prints exactly what would change.
- Exit codes: `0` ok · `1` refused by Gate · `2` not found · `3` transport broken / engine missing · `4` timeout · `5` needs a person · `64` usage error · `70` internal engine failure (HTTP 500, code `internal`).
- On error with `--json`, stdout is `{"error":{"code":"refused|not_found|transport|timeout|needs_person|usage|internal","fact":"…","action":"…"}}`.
- A verb that's specified but not implemented yet returns exit `2` with code `not_found` and the fact `"<part> <verb> is not built yet"`. Never pretend.

## 3. HTTP resources (`/api/factory`)

All JSON uses camelCase. Times are RFC 3339. IDs are opaque strings.

### Agents
- `GET /api/factory/health` → `{ ok: boolean, service: 'allternit-factory', panes: boolean }`
- `GET /api/factory/agents?team=<name>` → `{ agents: Agent[], engine: { running: boolean, error: string|null } }`. `engine` reports whether the pane engine could be read. When it couldn't, the registry is shown unchanged and is never marked dead.
- `GET /api/factory/agents/:id` → `Agent`
- `GET /api/factory/agents/:id/capture?lines=80` → `{ text: string, at: string }`
- `GET /api/factory/agents/:id/transcript?cursor=` → `{ chunks: {at:string,text:string}[], next: string|null }`
- `GET /api/factory/agents/:id/screen` → `{ ansi: string, revision: number, at: string }` (`not_found` when the agent has no live pane). (F5b)
- `GET /api/factory/agents/:id/stream` (SSE) → `screen` events `{ ansi, revision, at }` on each screen change (first at once), then one `gone` `{ reason }` and the stream ends. Live only, no ids; proxied unbuffered with no timeout. (F5b)
- `POST /api/factory/agents/:id/input` `{ text?: string, keys?: string[] }` → `{ ok: true }`: keystrokes into the pane, not a send (no delivery, no ledger). (F5b)
- `GET /api/factory/teams` → `{ teams: Team[] }`
- `POST /api/factory/teams/:name/up` body `{ preset?: string, on?: string, dryRun?: boolean }` → `{ plan: TeamPlanStep[], applied: boolean }`
- `POST /api/factory/teams/:name/down` → `{ stopped: string[] }`

```
Agent {
  id, slug, name, team: string|null, address: string /* "slug@team" or slug */,
  avatar: { type: 'pet'|'geometric'|'image', data: unknown } | null,
  role: string|null,
  binding: {
    type: 'hosted'|'terminal'|'vendor',
    harness?: 'gizzi'|'claude'|'codex'|'kimi'|'grok'|'agy'|string,   // terminal
    vendor?: string, mode?: 'hosted'|'linked'|'mirror',               // vendor
    lane?: 'official'|'channel'|'ui_bridge'|'local',
    guarantee?: 'exact'|'best_effort'|'read_only',
    directingBotId?: string|null
  },
  state: 'idle'|'working'|'blocked'|'needs_you'|'done'|'failed'|'offline',
  machine: { id: string, name: string } | null,
  pane: { id: string, attachable: boolean } | null,          // terminal only
  currentNode: { dagId: string, nodeId: string, title: string } | null,
  proof: { proven: number, total: number } | null,
  context: { usedPct: number|null, tokens: number|null },
  reach: string[],                                           // 'telegram','slack','sms','email','push','phone'
  fields: Record<'persona'|'memory'|'skills'|'tools'|'model'|'permissions', 'delivered'|'guidance'|'partial'|'unavailable'>
}
Team { name, preset: string|null, presets: string[], agents: string[] /* ids */,
       edges: { kind: 'delegates_to'|'checks'|'directs', from: string, to: string }[] }
TeamPlanStep { action: 'spawn'|'bind'|'skip'|'stop', agent: string, harness?: string, machine?: string, reason: string }
```

#### Trees (Agent Trees, `agents::trees`)
- `GET /api/factory/trees?path=&all=` → `{ trees: Tree[], machine: { freeBytes: number|null, warnings: string[] }, overlaps: { a: string, b: string, files: string[] }[] }`. With `path`, only the tree containing it (deepest match). `all` adds worktrees with no lease (`leased: false`).
- `GET /api/factory/trees/:id/checkpoints` → `{ checkpoints: Checkpoint[] }`, newest first.
- `POST /api/factory/trees/:id/rewind` body `{ checkpoint: number }` → `{ tree: Tree, savedAs: number }`. The current state is saved first (`savedAs`), so a rewind can be undone. An unknown tree or checkpoint is `not_found`.

```
Tree { id /* '<repo>~<branch slug>' */, repo, repoPath, path, branch: string|null, base: string,
       owner: { kind: 'session'|'bot'|'human', id, label }, state: 'active'|'paused'|'done', leased: boolean,
       createdAt: string|null, updatedAt: string|null, expiresAt: string|null,
       seed: { strategy: 'clone'|'plain', seconds: number } | null,
       behindMain: number|null, aheadMain: number|null, dirtyFiles: number|null,
       sizeBytes: number|null, sizeAt: string|null,
       processes: { pid, command, devServer: boolean, ageSecs: number|null, protected: boolean }[],
       checkpointCount: number, lastCheckpointAt: string|null }
Checkpoint { n: number, sha, at, tool: string|null, files: number, summary }
```

### Orchestration
- `POST /api/factory/send` body `{ to: string /* address, agent id, or 'channel:<threadId>' */, text: string, queue?: boolean, threadId?: string, nodeId?: string, dagId?: string, idempotencyKey?: string /* or the Idempotency-Key header */, dryRun?: boolean }` → `Delivery`. A repeated `idempotencyKey` returns the first Delivery. `dryRun` → `{ dryRun: true, plan: { to, via, threadId, records: string[], ifQueued?: string[] } }` and writes nothing. A send that can't be resolved returns `not_found` and writes nothing. Vendor sends need `threadId`. When `threadId` is given, the engine records the text as a thread message, and `messageId` names it.
- `GET /api/factory/deliveries?agent=&thread=&node=` → `{ deliveries: Delivery[] }`
- `GET /api/factory/events` (Server-Sent Events). Event types: `agent.state` (`{agentId, state, pane}`, live only, no SSE id), `node.status` (`{dagId, nodeId, cause, status}`), `delivery` (a Delivery), `approval.requested` and `approval.resolved` (an Approval), `proof.recorded` (`{dagId, nodeId, outcome}`), `team.changed`. Each has `{ type, at, data }`.
  - Ledger-backed events carry their ledger event id, and `Last-Event-ID` (or `?after=`) replays from there. Without it, the stream starts at now.
  - Approval events through the allternit-api proxy have ids `<engineId>~apr-<approvalId>`. They aren't replayed, so re-read `GET /api/factory/approvals?state=pending` on reconnect.
  - A user only receives their own approvals.

```
Delivery { id, to: string, via: 'session'|'pane'|'pane_queue'|'vendor_ticket'|'channel',
           state: 'verified'|'queued'|'best_effort'|'read_only'|'failed',
           ticket: string|null /* 'T-14' */, threadId: string|null,
           messageId: string|null /* the outbound thread message this delivery carried */,
           nodeId: string|null, dagId: string|null /* the DAG of nodeId */,
           at: string, detail: string|null,
           tier?: 'push'|'turn'|'pull' /* terminal and live sends */,
           note?: string /* one sentence on how it landed */,
           hopId?: string /* the agent_hops row for this send */,
           from?: string /* sender from the delivery ledger */,
           preview?: string /* first 280 characters of the request on one line */ }
```

### Workflows
- `GET /api/factory/templates` → `{ templates: TemplateSummary[] }`, where `TemplateSummary { id, name, description, steps: number, params: number }`
- `GET /api/factory/templates/:id` → `Template`
- `POST /api/factory/templates` body `{ fromRun: string, id?: string, force?: boolean, dryRun?: boolean }` → `{ saved: { id, name, steps: number, replaces: boolean, fromRun: { finished: boolean } } }`. Saves run `fromRun` (a DAG id) as the workspace template `<id>.json`, the same conversion as `gizzi workflows template save --from-run`. `id` defaults to the run's title in lowercase with hyphens. A template with that id already in the workspace is `refused` (403) unless `force`. An unknown run is `not_found`. `fromRun.finished` is false when some of the run's steps hadn't finished. `dryRun` → `{ dryRun: true, plan }` with the same fields, and writes nothing.
- `POST /api/factory/runs` body `{ template: string, intent?: string, params?: Record<string,string>, campaignId?: string, projectId?: string, team?: string, preset?: string, dryRun?: boolean }` → `{ dagId: string, campaignId: string, nodes: NodeCard[] }`. `dryRun` → `{ dryRun: true, plan: { template, campaignId, nodes: {nodeId, stepId, title, executor}[], records: string[] } }`. `intent` is the person's words. It becomes the campaign's and root node's `## Intent`, and fills the template param named `intent` if there is one. Give `campaignId` or `projectId`: with `projectId`, the engine uses that project's campaign and creates one if there isn't one (Project = Campaign): id `project-<projectId>`, objective = `intent` (else `Project <projectId>`), owner = the caller, executor = the project's worker bot (`bot:project-worker-<projectId>`). A dry run creates nothing. `team` names the team (team.yaml) whose bots fill the template's `role:` steps, with `preset` applied. When the template assigns steps by role and no team is given, the workspace's only team is used. With no team, or several, the run is refused as `usage`, and the fact names the teams to pick from. Dry-run nodes show each step's resolved executor.
- `GET /api/factory/dags/:dagId` → `Flow`

`orderedBy` is who gave the order. allternit-api's proxy works it out from the caller's credential and sends it to the engine in `x-allternit-ordered-by`; the engine writes it once, in the `DagCreated` event. A value in the body, or a header a client sent to allternit-api, is ignored. A job from before this field, or one started straight on the engine's port, is `{ kind: 'unknown', id: null, name: null, via: null }`; a plan made with the CLI is `unknown` with `via: 'terminal'`. Show "Not recorded". Contract: `docs/contracts/CONTRACT-job-facts.md`.

`GET /api/factory/job-facts?dagId=` (the pull requests per job) is allternit-api's own route, not the engine's.

```
Template { id, name, description, params: {name, description?, default?}[],
  steps: { id, title, executor: string|null /* 'bot:<slug>' | 'role:<role>' | 'ao:<harness>' */, blockedBy: string[],
           onFail: string|null, waitGate: { kind: string, evidence?: string } | null, retry: 'safe'|null }[],
  maxRounds: number|null, closure: { success?: string, degraded?: string, failed?: string } | null }
Flow { dagId, title, orderedBy: OrderedBy, nodes: NodeCard[], edges: { from: string, to: string, type: 'blocked_by'|'on_fail' }[] }
```

### Workspace
- `GET /api/factory/campaigns` → `{ campaigns: { id, projectId: string|null, title, intent, status, proven: number, total: number, needsYou: number }[] }`. `projectId` links a campaign to its project page (Project = Campaign).
- `GET /api/factory/campaigns/:id/board` → `Board`
- `GET /api/factory/nodes?assignee=<address>&status=<open|all>` → `{ nodes: NodeCard[] }`: a bot's own nodes across campaigns (the bot phone's Work app). The default `status` is `open`.
- `GET /api/factory/nodes/:dagId/:nodeId` → `NodePage`
- `POST /api/factory/nodes/:dagId/:nodeId/proof` (multipart: `line`, `file`) → `{ path, receiptId }`

```
NodeCard { dagId, nodeId, title, status: 'new'|'ready'|'working'|'checking'|'needs_you'|'done'|'failed'|'blocked',
           assignee: string|null /* address */, bindingType: 'hosted'|'terminal'|'vendor'|null,
           proof: { proven: number, total: number }, blockedBy: string[], needsYou: boolean, depth: number,
           gate: { kind: string } | null /* set when the node waits on a person */,
           orderedBy: OrderedBy }
OrderedBy { kind: 'person'|'bot'|'unknown', id: string|null, name: string|null,
            via: 'chat'|'routine'|'mention'|'coordinator'|'phone'|'outside_app'|'terminal'|null }
Board { campaign: { id, title, intent }, summary: { now: NodeCard[], next: NodeCard[], proven: {k: number, n: number}, needsYou: NodeCard[] },
        waves: { depth: number, nodes: NodeCard[] }[] }
NodePage { card: NodeCard,
  spec: { intent: string|null, miniRequirements: string[], proofContract: { line: string, checkedBy: string|null,
          evidence: { path: string, receiptId: string|null, verdict: 'accomplished'|'not_accomplished'|'needs_human'|null }[] }[] } | null,
  progressMd: string|null, proofMd: string|null, files: { path: string, size: number }[],
  deliveries: Delivery[], wih: { id: string, status: string } | null, approval: Approval | null }
```

### Approvals (owned by allternit-api)
- `GET /api/factory/approvals?state=pending` → `{ approvals: Approval[] }`
- `POST /api/factory/approvals/:id/resolve` body `{ decision: 'approve'|'reject', note?: string }`. Called in-app, with the session's owner as actor. `200` → `Approval` (resolved). `409` when another surface answered first → `{ error: { code: 'refused', fact: 'Already approved by <who> via <surface> at <time>', action: 'Nothing to do.' }, approval: Approval }`. `410` when expired.
- Push action endpoint and channel inbound hooks: internal to allternit-api (see stream F5).

```
Approval { id, dagId, nodeId, title, summary, evidenceRef: string|null, risk: 'normal'|'high', riskReason: string|null,
           requestedAt, surfaces: ('app'|'push'|'telegram'|'slack'|'sms'|'email')[],
           state: 'pending'|'approved'|'rejected'|'expired',
           resolvedBy: string|null, resolvedVia: string|null, resolvedAt: string|null, expiresAt: string }
```

### UI events (allternit-ai, window CustomEvents)
These aren't HTTP. They're how the Factory surfaces in the app hand off to each other. Each one has one owner that listens.
- `allternit:switch-mode` `{ mode: 'code' }`: the shell (desktop and PhoneShell) switches modes.
- `allternit:factory-attach-pane` `{ paneId, botId, originView }`: the Code mode terminal wall focuses that engine pane (owner: the Desktop fold-in stream).
- `allternit:factory-open-node` `{ dagId, nodeId }`: the current page's shared pane opens the Node pane. A bot thread hosts it in its own pane, and a project page in its pane workspace.

### Errors
HTTP errors use status 400/403/404/409/502/504 with the body `{ error: { code, fact, action } }`, using the same codes as the CLI.
