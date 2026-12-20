/**
 * Client + formatting for Allternit Live runs (`live_run.v1`, see
 * spec/Contracts/live/v1 and CONTRACT.md section 3). Used by `gizzi live`,
 * the /live slash command and the TUI status line. Never approves anything
 * itself: `answer` resolves through the run's own approval store.
 */
import { platformFetch, PlatformSignedOutError } from '@/runtime/bots/platform-api'

export type LiveState = 'listening' | 'working' | 'away' | 'needs_you' | 'done' | 'stopped' | 'error'

export interface LiveActor {
  actorId: string
  name: string
  display: 'here' | 'own'
  task?: string
  status: 'working' | 'waiting' | 'idle' | 'done' | 'stopped'
}

export interface LiveNeedsYou {
  id: string
  actorId: string
  kind: string
  title: string
  detail?: string
  actions: string[]
  app?: { name: string }
}

export interface LiveRun {
  v: 1
  runId: string
  state: LiveState
  actors: LiveActor[]
  needsYou: LiveNeedsYou[]
  summary?: string
  error?: { code: string; message: string }
}

export class LiveApiError extends Error {
  constructor(readonly status: number, message: string) {
    super(message)
    this.name = 'LiveApiError'
  }
}

const BASE = '/api/v1/live/runs'
const enc = encodeURIComponent

export const isTerminal = (r: Pick<LiveRun, 'state'>): boolean =>
  r.state === 'done' || r.state === 'stopped' || r.state === 'error'

async function call<T>(method: 'GET' | 'POST', path: string, body?: unknown, timeoutMs = 10_000): Promise<T> {
  let res: Response
  try {
    res = await platformFetch(method, path, body, { timeoutMs })
  } catch (e) {
    if (e instanceof PlatformSignedOutError) throw new LiveApiError(401, 'Sign in with gizzi login')
    throw new LiveApiError(0, 'Could not reach the Allternit API. Check your connection and try again.')
  }
  if (res.status === 401) throw new LiveApiError(401, 'Sign in with gizzi login')
  if (!res.ok) {
    const text = await res.text().catch(() => '')
    let message = text
    try {
      const p = JSON.parse(text) as { message?: string; error?: string }
      message = p.message || p.error || text
    } catch {
      // plain-text body
    }
    if (res.status === 404) message = message || 'No such run or item'
    if (res.status === 409) message = message || 'That run has already ended or the item was already answered'
    throw new LiveApiError(res.status, message || `HTTP ${res.status}`)
  }
  return (await res.json()) as T
}

/** Runs that have not ended, newest first. */
export async function listActiveRuns(timeoutMs?: number): Promise<LiveRun[]> {
  const r = await call<{ runs: LiveRun[] }>('GET', `${BASE}?active=1`, undefined, timeoutMs)
  return (r.runs ?? []).filter((x) => !isTerminal(x))
}

function command(runId: string, body: Record<string, unknown>): Promise<LiveRun> {
  return call('POST', `${BASE}/${enc(runId)}/commands`, body)
}

export const stopRun = (runId: string, actorId?: string) =>
  command(runId, { command: 'stop', runId, ...(actorId ? { actorId } : {}) })

export const bringHere = (runId: string, actorId?: string) =>
  command(runId, { command: 'set_display', runId, mode: 'here', ...(actorId ? { actorId } : {}) })

export const answerNeedsYou = (runId: string, needsYouId: string, action: 'approve' | 'not_yet') =>
  command(runId, { command: 'answer', runId, needsYouId, action })

/** Find the open needs-you item by id across active runs. */
export function findNeedsYou(runs: LiveRun[], id: string): { run: LiveRun; item: LiveNeedsYou } | undefined {
  for (const run of runs) {
    const item = run.needsYou.find((n) => n.id === id)
    if (item) return { run, item }
  }
}

/** Resolve a stop target: an actor id or (case-insensitive) name inside one run. */
export function findActor(runs: LiveRun[], key: string): { run: LiveRun; actor: LiveActor } | undefined {
  const k = key.toLowerCase()
  for (const run of runs) {
    const actor = run.actors.find((a) => a.actorId === key || a.name.toLowerCase() === k)
    if (actor) return { run, actor }
  }
}

const STATE_LABEL: Record<LiveState, string> = {
  listening: 'Listening',
  working: 'Working',
  away: 'On their own computer',
  needs_you: 'Needs you',
  done: 'Done',
  stopped: 'Stopped',
  error: 'Something went wrong',
}

/** One compact line for the TUI status line, e.g. "Live: Gizzi working" or "Live: Mail needs you". */
export function liveStatusLine(runs: LiveRun[]): string | undefined {
  if (!runs.length) return undefined
  const asks = runs.flatMap((r) => r.needsYou)
  if (asks.length) {
    const a = asks[0]!
    const extra = asks.length > 1 ? ` (+${asks.length - 1})` : ''
    return `Live: ${a.app?.name ? `${a.app.name} needs you` : a.title}${extra}`
  }
  const actors = runs.flatMap((r) => r.actors.filter((a) => a.status === 'working'))
  if (runs.every((r) => r.state === 'listening')) return 'Live: Listening'
  if (actors.length === 1) return `Live: ${actors[0]!.name} working`
  if (actors.length > 1) return `Live: ${actors.length} working`
  return `Live: ${STATE_LABEL[runs[0]!.state]}`
}

export function formatRuns(runs: LiveRun[]): string {
  if (!runs.length) return 'No Allternit Live run is active. Start one from the Island hotkey in the Allternit app.'
  const lines: string[] = []
  for (const run of runs) {
    lines.push(`${STATE_LABEL[run.state]}  ${run.runId}`)
    if (!run.actors.length) lines.push('  no agent has started yet')
    for (const a of run.actors) {
      const where = a.display === 'own' ? 'own screen' : 'here'
      lines.push(`  ${a.name.padEnd(14)} ${a.status.padEnd(8)} ${where.padEnd(11)} ${a.task ?? ''}`.trimEnd())
    }
    for (const n of run.needsYou) {
      lines.push(`  needs you [${n.id}] ${n.title}`)
      if (n.detail) lines.push(`    ${n.detail}`)
      lines.push(`    gizzi live approve ${n.id}   |   gizzi live deny ${n.id}`)
    }
    if (run.error) lines.push(`  error: ${run.error.message}`)
  }
  return lines.join('\n')
}

/** Shared by the yargs command and the /live slash command. Returns text to print. */
export async function runLiveCommand(argv: string[]): Promise<string> {
  const [sub, a] = argv
  if (!sub || sub === 'status') return formatRuns(await listActiveRuns())

  const runs = await listActiveRuns()
  if (sub === 'stop') {
    if (!runs.length) return 'No Allternit Live run is active.'
    if (a) {
      const hit = findActor(runs, a)
      if (!hit) return `No agent "${a}" in an active run.`
      await stopRun(hit.run.runId, hit.actor.actorId)
      return `Stopped ${hit.actor.name}.`
    }
    await Promise.all(runs.map((r) => stopRun(r.runId)))
    return `Stopped ${runs.length} run${runs.length === 1 ? '' : 's'}.`
  }
  if (sub === 'approve' || sub === 'deny') {
    if (!a) return `Give the item id: gizzi live ${sub} <id> (gizzi live lists them).`
    const hit = findNeedsYou(runs, a)
    if (!hit) return `No open ask "${a}". Run gizzi live to see what needs you.`
    await answerNeedsYou(hit.run.runId, hit.item.id, sub === 'approve' ? 'approve' : 'not_yet')
    return sub === 'approve'
      ? `Approved: ${hit.item.title}${hit.item.kind === 'send' || hit.item.kind === 'delete' ? ' (runs after a short pause; run gizzi live deny to cancel)' : ''}`
      : `Not yet: ${hit.item.title}`
  }
  if (sub === 'here') {
    if (!runs.length) return 'No Allternit Live run is active.'
    await Promise.all(runs.map((r) => bringHere(r.runId)))
    return 'Brought it here. The agents now work on this screen.'
  }
  return 'Usage: gizzi live [status] | stop [agent] | approve <id> | deny <id> | here'
}

export function liveErrorText(e: unknown): string {
  return e instanceof LiveApiError ? e.message : (e as Error).message
}
