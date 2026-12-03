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
  state: 'connect' | 'starting' | 'live' | 'idle' | 'failed'
  connect?: { message?: string } | null
  resumable?: boolean
  vendorSessionId?: string | null
  lastActiveAt?: string
  /** Counts anchor writes; a card part below it is an earlier anchor. */
  anchorSeq?: number
}

export interface RuntimeSessionItem {
  kind: string
  text?: string
  tool?: string
  arg?: string
  result?: string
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

/** The card block for a runtime session: header, last lines, keys. */
export function formatRuntimeCard(session: RuntimeSessionRecord, items?: RuntimeSessionItem[]): string {
  const keys = session.state === 'live' ? `/runtime open ${session.runtimeId}  open · /runtime stop ${session.id}  stop` : `/runtime open ${session.runtimeId}  open`
  const body = session.state === 'connect' ? [session.connect?.message ?? 'Not connected.'] : lastCardLines(items)
  const age = agoLabel(session.lastActiveAt)
  return [`${session.name} · MCP App · ${session.state}${age ? ` · ${age}` : ''}`, ...body.map(l => `  ${l}`), `  ${keys}`].join('\n')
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
