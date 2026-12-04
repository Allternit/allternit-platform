/**
 * MCP Apps in the terminal: a tool whose `_meta.ui.resourceUri` names a
 * `ui://` resource gets one line under its result, "MCP App · View in
 * browser". The line opens a local page that hosts the app the way Desktop's
 * MCP App frame does (sandboxed iframe, `ui/initialize`, then the tool's input
 * and result), so the app shows its real data. Best effort: a server that
 * can't serve the resource just gets no line.
 */
import { createHash } from 'crypto'
import { mkdir, writeFile } from 'fs/promises'
import { tmpdir } from 'os'
import { join } from 'path'
import { pathToFileURL } from 'url'
import { listRuntimes } from '@/runtime/providers/discovery/runtime-registry'

const MAX_HTML_BYTES = 2 * 1024 * 1024
const views = new Map<string, { file: string; title: string }>()

function keyOf(output: unknown): string {
  return createHash('sha1').update(JSON.stringify(output ?? null)).digest('hex')
}

/** The page that hosts the app: the same JSON-RPC handshake Desktop's frame speaks. */
export function hostPage(args: { title: string; html: string; input: unknown; result: unknown }): string {
  const json = (v: unknown) => JSON.stringify(v ?? null).replace(/</g, '\\u003c')
  return `<!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>${args.title.replace(/[<&]/g, '')} · MCP App</title>
<style>html,body{margin:0;height:100%;background:#fff;font:13px system-ui}header{padding:8px 12px;color:#555;border-bottom:1px solid #eee}iframe{border:0;width:100%;height:calc(100% - 36px)}@media(prefers-color-scheme:dark){html,body{background:#1d1d1f}header{color:#aaa;border-color:#333}}</style></head>
<body><header>${args.title.replace(/[<&]/g, '')} · MCP App from Gizzi Code</header>
<iframe id="app" sandbox="allow-scripts allow-forms allow-popups"></iframe>
<script>
const APP=${json(args.html)},INPUT=${json(args.input)},RESULT=${json(args.result)};
const f=document.getElementById('app');
const send=m=>f.contentWindow.postMessage(Object.assign({jsonrpc:'2.0'},m),'*');
const dark=matchMedia('(prefers-color-scheme: dark)').matches;
addEventListener('message',e=>{if(e.source!==f.contentWindow)return;const m=e.data||{};
 if(m.method==='ui/initialize'){send({id:m.id,result:{protocolVersion:(m.params&&m.params.protocolVersion)||'2025-06-18',hostInfo:{name:'gizzi-code',version:'1'},hostCapabilities:{openLinks:{}},hostContext:{theme:dark?'dark':'light',displayMode:'inline'}}});return}
 if(m.method==='ui/notifications/initialized'){send({method:'ui/notifications/tool-input',params:{arguments:INPUT}});send({method:'ui/notifications/tool-result',params:RESULT});return}
 if(m.method==='ui/open-link'&&m.params&&/^https?:/.test(m.params.url)){open(m.params.url,'_blank','noopener');if(m.id!=null)send({id:m.id,result:{}});return}
 if(m.id!=null&&m.method)send({id:m.id,error:{code:-32601,message:'Not available in the browser view. Open the chat in Allternit Desktop for the full app.'}});
});
f.srcdoc=APP;
</script></body></html>`
}

/**
 * Read the tool's ui:// resource and write its host page. Keyed by the
 * result content, which is what the result renderer is handed.
 */
export async function prepareAppView(args: {
  readResource: (uri: string) => Promise<{ contents?: Array<{ text?: string; blob?: string }> }>
  resourceUri: string
  title: string
  input: unknown
  result: { content?: unknown; structuredContent?: unknown; _meta?: unknown }
}): Promise<void> {
  try {
    const res = await args.readResource(args.resourceUri)
    const first = res.contents?.[0]
    const html = first?.text ?? (first?.blob ? Buffer.from(first.blob, 'base64').toString('utf8') : undefined)
    if (!html || html.length > MAX_HTML_BYTES) return
    const key = keyOf(args.result.content)
    const dir = join(tmpdir(), 'gizzi-mcp-apps')
    await mkdir(dir, { recursive: true })
    const file = join(dir, `${key.slice(0, 16)}.html`)
    await writeFile(file, hostPage({ title: args.title, html, input: args.input, result: args.result }))
    views.set(key, { file, title: args.title })
  } catch {
    // No app view; the text result still shows.
  }
}

/** The app view for a rendered result, if its tool served one. */
export function appViewFor(output: unknown): { url: string; file: string; title: string } | undefined {
  const view = views.get(keyOf(output))
  return view ? { ...view, url: pathToFileURL(view.file).href } : undefined
}

// ---------------------------------------------------------------------------
// Runtime session cards (CONTRACT-mcp-runtimes.md, sections B and C).
// A runtime session is the card an MCP host draws as "Claude Code · MCP App".
// In the terminal it is a text block, and `/runtime open` hands the terminal to
// the real CLI in that same vendor session.
// ---------------------------------------------------------------------------

export interface RuntimeSessionRecord {
  id: string
  runtimeId: string
  name: string
  state: 'connect' | 'connecting' | 'starting' | 'live' | 'needs_approval' | 'paused' | 'blocked' | 'idle' | 'failed'
  connect?: {
    reason?: string
    message?: string
    action?: { kind?: string; url?: string } | null
    launch?: { web?: string } | null
    choices?: Array<{ externalAgentId: string; name: string }>
  } | null
  resumable?: boolean
  vendorSessionId?: string | null
  lastActiveAt?: string
  /** Counts anchor writes; a card part below it is an earlier anchor. */
  anchorSeq?: number
  /** Gateway (vendor bot) sessions, contract 4b. */
  driver?: string
  pause?: { reason?: string; retryAt?: string } | null
  block?: { reason?: string; message?: string; action?: { kind?: string; url?: string } | null } | null
  window?: { available?: boolean } | null
  gateway?: { pack?: string; agentName?: string; guarantee?: string; verified?: string | null } | null
}

export interface ApprovalOption {
  id: string
  label: string
  kind?: 'approve' | 'approve_always' | 'deny' | string
}

export interface RuntimeSessionItem {
  kind: string
  text?: string
  tool?: string
  arg?: string
  result?: string
  /** approval */
  approvalId?: string
  variant?: string
  title?: string
  detail?: string
  options?: ApprovalOption[]
  action?: { kind?: string; label?: string; url?: string } | null
  status?: string
  /** handoff */
  direction?: string
  peer?: { name?: string }
  receipts?: Array<{ state?: string }>
  /** task */
  progress?: [number, number]
  when?: string | null
  /** notice */
  level?: string
  retryAt?: string | null
}

/** The `terminal` block of a catalog entry (contract A). Older catalogs have none. */
export interface RuntimeTerminal {
  argv: string[]
  resume?: string[] | null
}

/** "5 min ago" style age, from an ISO time. Empty when unknown. */
export function agoLabel(iso: string | undefined, now = Date.now()): string {
  const t = iso ? Date.parse(iso) : NaN
  if (!Number.isFinite(t)) return ''
  const s = Math.max(0, Math.round((now - t) / 1000))
  if (s < 60) return 'just now'
  if (s < 3600) return `${Math.floor(s / 60)} min ago`
  if (s < 86400) return `${Math.floor(s / 3600)} h ago`
  return `${Math.floor(s / 86400)} d ago`
}

/** The last few lines a card shows (text and steps only). */
export function lastCardLines(items: RuntimeSessionItem[] | undefined, max = 3): string[] {
  const lines: string[] = []
  for (const it of items ?? []) {
    if (it.kind === 'text' && it.text) lines.push(...it.text.split('\n').filter(l => l.trim()))
    else if (it.kind === 'step' && it.tool) lines.push(`${it.tool} ${it.arg ?? ''}${it.result ? ` · ${it.result}` : ''}`.trim())
  }
  return lines.slice(-max).map(l => (l.length > 100 ? `${l.slice(0, 99)}…` : l))
}

/** "in 4 min" until an ISO time. Empty when unknown, "now" when due. */
export function countdownLabel(iso: string | undefined | null, now = Date.now()): string {
  const t = iso ? Date.parse(iso) : NaN
  if (!Number.isFinite(t)) return ''
  const s = Math.round((t - now) / 1000)
  if (s <= 0) return 'now'
  if (s < 60) return `in ${s} s`
  if (s < 3600) return `in ${Math.ceil(s / 60)} min`
  return `in ${Math.ceil(s / 3600)} h`
}

/**
 * The label a terminal shows for an approval option. "Always allow" approves
 * once only until the standing allow lands (plan step 10), so it never says
 * "always".
 */
export function approvalOptionLabel(o: ApprovalOption): string {
  return o.kind === 'approve_always' ? 'Allow (once for now)' : o.label
}

/** Approvals still waiting on the person, with the options a key press can pick. */
export function pendingApprovals(items: RuntimeSessionItem[] | undefined): RuntimeSessionItem[] {
  return (items ?? []).filter(i => i.kind === 'approval' && i.status === 'pending' && i.approvalId && i.variant !== 'handoff')
}

/** The card's own words for the non-text items, one line each. */
function itemLine(it: RuntimeSessionItem): string | undefined {
  switch (it.kind) {
    case 'approval': {
      if (it.variant === 'handoff') return `Needs you in the app: ${it.title ?? ''}${it.action?.url ? ` ${it.action.url}` : ''}`.trim()
      if (it.status && it.status !== 'pending') return `${it.title ?? 'Approval'} · ${it.status}`
      return `Approval: ${it.title ?? ''}${it.detail ? ` · ${it.detail}` : ''}`.trim()
    }
    case 'task':
      return `Task: ${it.title ?? ''} · ${it.status ?? ''}${it.progress ? ` ${it.progress[0]}/${it.progress[1]}` : ''}${it.when ? ` · ${it.when}` : ''}`.trim()
    case 'handoff': {
      const last = it.receipts?.[it.receipts.length - 1]?.state
      return `Handoff ${it.direction === 'in' ? 'from' : 'to'} ${it.peer?.name ?? 'a bot'}${last ? ` · ${last}` : ''}`
    }
    case 'note':
      return it.text
    case 'notice':
      return `${it.level === 'error' ? 'Problem' : 'Note'}: ${it.text ?? ''}${it.retryAt ? ` (retry ${countdownLabel(it.retryAt)})` : ''}`
    case 'artifact':
      return `File: ${it.text ?? ''}`
    default:
      return undefined
  }
}

/** The card block for a runtime session: header, state lines, last lines, keys. */
export function formatRuntimeCard(session: RuntimeSessionRecord, items?: RuntimeSessionItem[], now = Date.now()): string {
  const gateway = session.driver === 'gateway'
  const keys = session.state === 'live' ? `/runtime open ${session.runtimeId}  open · /runtime stop ${session.id}  stop` : `/runtime open ${session.runtimeId}  open`
  const body: string[] = []
  if (session.state === 'connect') {
    body.push(session.connect?.message ?? 'Not connected.')
    for (const l of connectLines(session)) body.push(l)
  } else if (session.state === 'connecting') {
    body.push('Connecting…')
  } else if (session.state === 'paused') {
    const when = countdownLabel(session.pause?.retryAt, now)
    body.push(`Paused${session.pause?.reason ? ` · ${session.pause.reason.replace(/_/g, ' ')}` : ''}${when ? ` · tries again ${when}` : ''}`)
  } else if (session.state === 'blocked') {
    body.push(`Blocked${session.block?.reason ? ` · ${session.block.reason.replace(/_/g, ' ')}` : ''}`)
    if (session.block?.message) body.push(session.block.message)
    if (session.block?.action?.url) body.push(`Open: ${session.block.action.url}`)
  }
  if (session.state !== 'connect') {
    if (gateway) {
      const lines: string[] = []
      for (const it of (items ?? []).slice(-6)) {
        if (it.kind === 'text' || it.kind === 'step') lines.push(...lastCardLines([it], 1))
        else {
          const l = itemLine(it)
          if (l) lines.push(l)
        }
      }
      body.push(...lines.slice(-6).map(l => (l.length > 100 ? `${l.slice(0, 99)}…` : l)))
    } else if (session.state !== 'paused' && session.state !== 'blocked') {
      body.push(...lastCardLines(items))
    }
  }
  const pending = pendingApprovals(items)
  if (pending.length) body.push(`Answer it yourself: /runtime respond ${session.id}  (press a number, then y to confirm)`)
  if (gateway && session.window?.available) body.push(`Live window: ${runtimeCardLink(session.id)}  (opens in Allternit; not drawn here)`)
  if (gateway && session.gateway?.guarantee === 'best_effort') body.push('Best effort: read from the vendor page.')
  const age = agoLabel(session.lastActiveAt)
  return [`${session.name} · MCP App · ${session.state}${age ? ` · ${age}` : ''}`, ...body.map(l => `  ${l}`), `  ${keys}`].join('\n')
}

// ---------------------------------------------------------------------------
// allternit:// card links (plan gap 2). Printed as plain text, validated, and
// never executed: the person types the command that opens them.
// ---------------------------------------------------------------------------

const CARD_ID = /^[A-Za-z0-9_-]+$/
/** Only these first-party cards may name an allternit:// link; every other app's stays inert. */
const FIRST_PARTY_CARDS = new Set(['runtime-card', 'allternit-board'])

export function runtimeCardLink(id: string): string {
  return `allternit://runtime-card/${id}`
}

export type CardLink = { kind: 'connect'; pack: string } | { kind: 'runtime-card'; id: string }

/**
 * Parse an `allternit://connect/<pack>` or `allternit://runtime-card/<id>` link
 * from a card. `packs` is the vendor catalog's pack ids; `source` is the app
 * that drew the card. Anything else is undefined.
 */
export function parseCardLink(url: string | undefined | null, source: string, packs: readonly string[]): CardLink | undefined {
  if (!url || !FIRST_PARTY_CARDS.has(source)) return undefined
  const m = /^allternit:\/\/(connect|runtime-card)\/([^/?#]+)$/.exec(url.trim())
  if (!m) return undefined
  if (m[1] === 'connect') return packs.includes(m[2]!) ? { kind: 'connect', pack: m[2]! } : undefined
  return CARD_ID.test(m[2]!) ? { kind: 'runtime-card', id: m[2]! } : undefined
}

/** Pack ids of the vendor bots in the runtime registry (`gateway.pack`). */
export function vendorPacks(runtimes: ReadonlyArray<{ gateway?: { pack?: string } | null }>): string[] {
  return [...new Set(runtimes.map(r => r.gateway?.pack).filter((p): p is string => !!p))]
}

/** Pack ids of the vendor catalog (the registry snapshot). */
function catalogPacks(): string[] {
  try {
    return vendorPacks(listRuntimes() as ReadonlyArray<{ gateway?: { pack?: string } | null }>)
  } catch {
    return []
  }
}

/** The lines a connect state adds: the reason, the link as text, and the command to open it. */
function connectLines(session: RuntimeSessionRecord, packs: readonly string[] = catalogPacks()): string[] {
  const c = session.connect
  if (!c) return []
  const out: string[] = []
  if (c.reason) out.push(`Reason: ${c.reason.replace(/_/g, ' ')}`)
  const link = parseCardLink(c.action?.url, 'runtime-card', packs)
  if (link?.kind === 'connect') out.push(`Connect: ${c.action!.url}  ·  /runtime connect ${link.pack}`)
  else if (c.action?.kind === 'sign_in' && session.gateway?.pack) out.push(`Sign in: /runtime connect ${session.gateway.pack}`)
  if (c.action?.kind === 'relaunch_app') out.push('Reopening needs your click in Allternit (it quits the app first).')
  for (const ch of c.choices ?? []) out.push(`Bot: ${ch.name}`)
  if (c.launch?.web) out.push(`Open: ${c.launch.web}`)
  return out
}

/** An earlier anchor of the same session: one collapsed line. */
export function formatCollapsedRuntimeCard(name: string, state: string): string {
  return `${name} · MCP App · ${state} · moved below`
}

/** A `runtime_card` transcript part (contract D-g); the API merges these into the message list. */
export interface RuntimeCardPart {
  type: 'runtime_card'
  runtimeSessionId: string
  anchoredAt?: string
  anchorSeq?: number
}

export function isRuntimeCardPart(p: unknown): p is RuntimeCardPart {
  const x = p as { type?: unknown; runtimeSessionId?: unknown } | null
  return !!x && x.type === 'runtime_card' && typeof x.runtimeSessionId === 'string'
}

/**
 * The command that puts the real CLI in the card's session: the catalog's
 * `terminal.resume` with `{id}` filled when there is a vendor session id,
 * else `terminal.argv` (a new CLI session; `fresh` says so to the caller).
 */
export function runtimeOpenArgv(
  terminal: RuntimeTerminal | undefined,
  tool: string | null | undefined,
  vendorSessionId: string | null | undefined,
): { argv: string[]; fresh: boolean } | undefined {
  const base = terminal?.argv?.length ? terminal.argv : tool ? [tool] : undefined
  if (!base) return undefined
  if (vendorSessionId && terminal?.resume?.length) {
    return { argv: terminal.resume.map(a => a.replace('{id}', vendorSessionId)), fresh: false }
  }
  return { argv: base, fresh: true }
}

type ApiFetch = (path: string, init?: RequestInit) => Promise<Response | undefined>

async function defaultApiFetch(path: string, init?: RequestInit): Promise<Response | undefined> {
  const { fetchWithPlatformToken, platformApiBase } = await import('@/runtime/bots/platform-api')
  return fetchWithPlatformToken(`${platformApiBase()}/api/v1${path}`, init)
}

/** Every runtime session of the signed-in user, newest first. Empty on any failure (no computer, signed out). */
export async function listRuntimeSessions(host?: string, api: ApiFetch = defaultApiFetch): Promise<RuntimeSessionRecord[]> {
  try {
    const res = await api(`/runtime-sessions${host ? `?host=${encodeURIComponent(host)}` : ''}`)
    if (!res?.ok) return []
    const body = (await res.json()) as { sessions?: RuntimeSessionRecord[] }
    return body.sessions ?? []
  } catch {
    return []
  }
}

/** Start the runtime session, or bring back the host's. Undefined when the API cannot be reached. */
export async function startRuntimeSession(
  args: { runtimeId: string; hostSessionId: string; cwd?: string },
  api: ApiFetch = defaultApiFetch,
): Promise<RuntimeSessionRecord | undefined> {
  try {
    const res = await api('/runtime-sessions', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ runtimeId: args.runtimeId, host: { sessionId: args.hostSessionId, kind: 'code' }, cwd: args.cwd, driver: 'terminal' }),
    })
    if (!res?.ok) return undefined
    return ((await res.json()) as { session?: RuntimeSessionRecord }).session
  } catch {
    return undefined
  }
}

/** One session with its newest items, for the card after the CLI exits. */
export async function fetchRuntimeCard(id: string, api: ApiFetch = defaultApiFetch): Promise<{ session: RuntimeSessionRecord; items: RuntimeSessionItem[] } | undefined> {
  try {
    const s = await api(`/runtime-sessions/${encodeURIComponent(id)}`)
    if (!s?.ok) return undefined
    const session = ((await s.json()) as { session: RuntimeSessionRecord }).session
    const e = await api(`/runtime-sessions/${encodeURIComponent(id)}/events?after=0&wait=0`)
    const items = e?.ok ? (((await e.json()) as { items?: RuntimeSessionItem[] }).items ?? []) : []
    return { session, items }
  } catch {
    return undefined
  }
}

/** Stop the turn; the session goes idle, never away. */
export async function stopRuntimeSession(id: string, api: ApiFetch = defaultApiFetch): Promise<boolean> {
  try {
    return !!(await api(`/runtime-sessions/${encodeURIComponent(id)}/stop`, { method: 'POST' }))?.ok
  } catch {
    return false
  }
}

/**
 * Answer one approval. Human-only: the only caller is the interactive
 * `/runtime respond` key handler. It is not a tool and no model can reach it.
 */
export async function respondRuntimeApproval(sessionId: string, approvalId: string, optionId: string, api: ApiFetch = defaultApiFetch): Promise<{ ok: boolean; status?: number }> {
  try {
    const res = await api(`/runtime-sessions/${encodeURIComponent(sessionId)}/approvals/${encodeURIComponent(approvalId)}/respond`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ optionId }),
    })
    return { ok: !!res?.ok, status: res?.status }
  } catch {
    return { ok: false }
  }
}

/** Sign in (a person typed `/runtime connect <pack>`); the viewer URL is printed, never opened. */
export async function connectRuntimeSession(sessionId: string, action: 'sign_in' | 'check', api: ApiFetch = defaultApiFetch): Promise<{ session?: RuntimeSessionRecord; viewerUrl?: string } | undefined> {
  try {
    const res = await api(`/runtime-sessions/${encodeURIComponent(sessionId)}/connect`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ action }),
    })
    return res?.ok ? ((await res.json()) as { session?: RuntimeSessionRecord; viewerUrl?: string }) : undefined
  } catch {
    return undefined
  }
}

// Team board print (contract 4e).
export interface BoardPrintCard {
  nodeId: string
  title: string
  status: string
  assignee?: string | null
  needsYou?: boolean
  needsYouWhy?: { kind?: string } | null
  blocked?: { reason?: string; note?: string } | null
  column?: string
  owner?: { name?: string } | null
  chain?: { id: string; hops: number; limit: number; paused: boolean } | null
}

export function blockedLabel(b: BoardPrintCard['blocked']): string {
  if (!b) return ''
  const why = b.reason === 'hop_limit' ? 'hop limit reached' : b.reason === 'injection_hold' ? 'held: flagged payload' : b.reason === 'owner' ? 'on hold by you' : (b.reason ?? 'blocked')
  return `Blocked · ${why}${b.note ? `: ${b.note}` : ''}`
}

/** One board card line, plus its Blocked reason line when it has one. */
export function formatBoardCard(c: BoardPrintCard): string[] {
  const who = c.owner?.name ?? (c.assignee ? c.assignee.replace(/^user:/, '') : 'unassigned')
  const chain = c.chain ? ` · chain ${c.chain.hops}/${c.chain.limit}${c.chain.paused ? ' paused' : ''}` : ''
  const lines = [`  ${(c.column ?? c.status).padEnd(11)} ${c.title}  (${who}${chain})  ${c.nodeId}`]
  if (c.blocked) lines.push(`    ${blockedLabel(c.blocked)}`)
  return lines
}
