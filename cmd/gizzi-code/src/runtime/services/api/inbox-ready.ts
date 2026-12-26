/**
 * "Ready for you" client over the runtime inbox (openui channels CONTRACT 7):
 * `GET /api/v1/inbox?scope=ready` and `POST /api/v1/inbox/ready/seen`. An older
 * runtime answers 404 or 503; every read here then returns null and callers stay silent.
 */
import type { AnswerEnvelope } from '@/runtime/integrations/artifacts/answer-contract'
import { apiFetch, getAllternitApiConfigWithDeviceToken } from '@/runtime/services/api/allternitApi'
import { isTaskApproval, REVIEW_FIRST } from '@/runtime/services/api/automation-review'
import { InboxError, sendDecision } from '@/runtime/services/api/inbox'

export interface ReadyItem {
  id: string
  action_summary?: string
  readySeq?: number
  card?: AnswerEnvelope
  /** v2 only. */
  kind?: string
  title?: string
  contentHash?: string
  threadId?: string
  readyAnswer?: ReadyAnswer
  url?: string
  /** `flow_step`: a task's approval, answered on its own review (`detail.flow.approvalId`). */
  subkind?: string
  detail?: unknown
}
export type ReadyAnswer = 'approve' | 'reply' | 'resolve' | 'open'
export interface ReadyInbox {
  items: ReadyItem[]
  ready: { count: number; newestSeq: number; seenSeq: number }
  /** True when the server answered the v2 shape (a `kinds` list). */
  v2: boolean
}

/**
 * Reads one ready response. Returns null when `ready` is missing (never derive a count with
 * seenSeq = 0). A `kinds` array marks v2; without it the answer is v1 and keeps working.
 */
export function parseReadyResponse(json: any): ReadyInbox | null {
  const r = json?.ready
  if (!r || typeof r.count !== 'number') return null
  const items: ReadyItem[] = Array.isArray(json.items) ? json.items : []
  const v2 = Array.isArray(json.kinds)
  return { items, v2, ready: { count: r.count, newestSeq: Number(r.newestSeq ?? 0), seenSeq: Number(r.seenSeq ?? 0) } }
}

/** What the person can do with an item: v2 items carry `readyAnswer`; anything else with a card is a v1 card. */
export function readyAnswerOf(item: ReadyItem): ReadyAnswer {
  const a = item.readyAnswer
  return a === 'approve' || a === 'reply' || a === 'resolve' || a === 'open' ? a : 'open'
}

/** The items the review walks: v2 keeps every item, v1 only those with a card. */
export function reviewItems(ready: ReadyInbox): ReadyItem[] {
  return ready.v2 ? ready.items : ready.items.filter(i => i.card)
}

async function send(method: 'GET' | 'POST', path: string, body?: unknown): Promise<Response> {
  const config = await getAllternitApiConfigWithDeviceToken()
  return apiFetch(config, path, {
    method,
    body: body === undefined ? undefined : JSON.stringify(body),
    signal: AbortSignal.timeout(8_000),
  })
}

/** The ready items and counts, or null on 404/503/any failure (silent on an older runtime). Asks for v2; a v1 answer works as before. */
export async function fetchReadyInbox(): Promise<ReadyInbox | null> {
  try {
    const res = await send('GET', '/api/v1/inbox?scope=ready&v=2')
    if (!res.ok) return null
    return parseReadyResponse(await res.json())
  } catch {
    return null
  }
}

async function post(path: string, body: unknown, what: string): Promise<void> {
  const res = await send('POST', path, body)
  if (res.status === 409) throw new ReadyChangedError()
  if (!res.ok) throw new Error(`Could not ${what} (HTTP ${res.status}).`)
}

/** One decision, with what became of it. A changed item is a `ReadyChangedError`. */
async function decide(path: string, body: unknown, decision: 'approve' | 'deny'): Promise<void> {
  try {
    await sendDecision(path, body, decision)
  } catch (e) {
    if (!(e instanceof InboxError) || e.status !== 409) throw e
    if (e.code === undefined || e.code === 'changed') throw new ReadyChangedError()
    // A review happens in the app, like any other send.
    throw e.code === 'review_required' ? new InboxError(403, e.message, 'person_required') : e
  }
}

/** The item changed under the person (HTTP 409). Reload it and review again. */
export class ReadyChangedError extends Error {
  constructor() {
    super('This changed. Review it again.')
    this.name = 'ReadyChangedError'
  }
}

/** approve/deny through the existing inbox route, with the item's contentHash. A task's approval takes no yes here. */
export async function answerReadyApprove(item: ReadyItem, decision: 'approve' | 'deny'): Promise<void> {
  if (decision === 'approve' && isTaskApproval(item)) throw new Error(REVIEW_FIRST)
  const body: Record<string, unknown> = decision === 'deny' ? { decision: 'deny' } : {}
  if (item.contentHash) body.contentHash = item.contentHash
  await decide(`/api/v1/inbox/${encodeURIComponent(item.id)}/approve`, body, decision)
}

/** resolve through the kernel route (id is `kernel:<request_id>`). */
export async function answerReadyResolve(item: ReadyItem, decision: 'approve' | 'deny'): Promise<void> {
  const requestId = item.id.startsWith('kernel:') ? item.id.slice('kernel:'.length) : item.id
  await decide('/api/v1/kernel/approvals/resolve', { request_id: requestId, decision }, decision)
}

/** Reply into the bot thread. */
export async function answerReadyReply(item: ReadyItem, text: string): Promise<void> {
  const id = item.threadId ?? (item.id.startsWith('thread:') ? item.id.slice('thread:'.length) : item.id)
  await post(`/api/v1/bb/threads/${encodeURIComponent(id)}/send`, { input: [{ role: 'user', content: text }] }, 'send the reply')
}

/** Moves the seen marker forward. A 404 counts as done. */
export async function markReadySeen(seq: number): Promise<void> {
  try {
    await send('POST', '/api/v1/inbox/ready/seen', { seq })
  } catch {}
}

/** Dismiss one inbox item (the card's `dismiss` role). */
export async function dismissInbox(id: string): Promise<void> {
  const res = await send('POST', `/api/v1/inbox/${encodeURIComponent(id)}/dismiss`, {})
  if (!res.ok) throw new Error(`Could not dismiss (HTTP ${res.status}).`)
}
