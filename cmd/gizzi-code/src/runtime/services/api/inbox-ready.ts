/**
 * "Ready for you" client over the runtime inbox (openui channels CONTRACT 7):
 * `GET /api/v1/inbox?scope=ready` and `POST /api/v1/inbox/ready/seen`. An older
 * runtime answers 404 or 503; every read here then returns null and callers stay silent.
 */
import type { AnswerEnvelope } from '@/runtime/integrations/artifacts/answer-contract'
import { apiFetch, getAllternitApiConfigWithDeviceToken } from '@/runtime/services/api/allternitApi'

export interface ReadyItem {
  id: string
  action_summary?: string
  readySeq?: number
  card?: AnswerEnvelope
}
export interface ReadyInbox {
  items: ReadyItem[]
  ready: { count: number; newestSeq: number; seenSeq: number }
}

async function send(method: 'GET' | 'POST', path: string, body?: unknown): Promise<Response> {
  const config = await getAllternitApiConfigWithDeviceToken()
  return apiFetch(config, path, {
    method,
    body: body === undefined ? undefined : JSON.stringify(body),
    signal: AbortSignal.timeout(8_000),
  })
}

/** The ready items and counts, or null on 404/503/any failure (silent on an older runtime). */
export async function fetchReadyInbox(): Promise<ReadyInbox | null> {
  try {
    const res = await send('GET', '/api/v1/inbox?scope=ready')
    if (!res.ok) return null
    const json: any = await res.json()
    const r = json?.ready
    if (!r || typeof r.count !== 'number') return null
    const items: ReadyItem[] = Array.isArray(json.items) ? json.items : []
    return { items, ready: { count: r.count, newestSeq: Number(r.newestSeq ?? 0), seenSeq: Number(r.seenSeq ?? 0) } }
  } catch {
    return null
  }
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
