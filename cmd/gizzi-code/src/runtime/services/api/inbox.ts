/**
 * Inbox client over `/api/v1/inbox`, the one runtime endpoint for every surface
 * (AllternitOS CONTRACT.md 6.4, 7.2). Shared by the `inbox` model tool (list,
 * snooze, prepare only), the TUI `/inbox` and `gizzi inbox` (a person's
 * approve and deny). Uses the existing allternitApi config and credentials.
 *
 * The model's tool never imports `resolve` below: approve and deny are for a
 * person at a terminal. The guard also blocks the model's shell from reaching
 * them (guard/permission/catastrophic.ts).
 */
import { apiFetch, getAllternitApiConfigWithDeviceToken } from "@/runtime/services/api/allternitApi"
import { needsReview, reviewBlocked, type InboxReview } from "@/runtime/services/api/inbox-review"

/**
 * InboxItemV1, copied from spec/Contracts/os/v1/schemas/inbox.schema.json (1.0.0).
 * gizzi-code's build cannot import across the repo's spec folder.
 */
export interface InboxItem {
  id: string
  kind: "approval" | "informational" | (string & {})
  action_class: string
  action_summary: string
  action_payload: Record<string, unknown>
  assignee: string
  deadline: string
  urgency: "low" | "normal" | "high" | "critical"
  run_id: string
  source_store: string
  status: string
  attention_id: string
  /**
   * The runtime's owner inbox (`inbox_needs.rs`) lists a kernel approval request as id
   * `kernel:<request_id>` with this object. `trustHost` is set when approving it can also
   * trust its host (CONTRACT 4.2a D9).
   */
  kernel?: { requestId?: string; actionClass?: string; trustHost?: string }
  // The owner list's own fields (docs/contracts/CONTRACT-need-you.md). An older runtime omits them.
  subkind?: string
  summary?: string
  botName?: string
  /** true: approve without a review. Missing means no when there is a `contentHash`. */
  approveInline?: boolean
  contentHash?: string
  expiresAt?: string
  /** Everything a held email, text or call sends. null: not on file, so it can only be denied. */
  review?: InboxReview | null
  reviewUnavailable?: { code?: string; message?: string }
}

export type InboxScope = "needs_you" | "snoozed" | "all"

export class InboxError extends Error {
  constructor(
    readonly status: number,
    message: string,
    /** The runtime's refusal: `review_required`, `changed`, `expired` or `full_text_missing`. */
    readonly code?: string,
  ) {
    super(message)
    this.name = "InboxError"
  }
}

const REFUSED: Record<string, string> = {
  review_required: "Read the whole message before you approve it: use `/inbox` in Gizzi Code or `gizzi inbox approve <id>`.",
  changed: "This changed since you looked. Nothing was approved. Review it again.",
  expired: "This expired. Nothing was sent. Ask the bot to send it again.",
  full_text_missing: "The full message is not on file, so it can only be denied. Ask the bot to send it again.",
}

/** The sentence for a 409, and its code when the runtime sent one. */
export function conflict(json: any): { message: string; code?: string } {
  const code = typeof json?.error === "string" && Object.hasOwn(REFUSED, json.error) ? json.error : undefined
  return code ? { message: REFUSED[code]!, code } : { message: "That item changed since you looked. List it again." }
}

async function call(method: "GET" | "POST", path: string, body?: unknown): Promise<any> {
  const config = await getAllternitApiConfigWithDeviceToken()
  const response = await apiFetch(config, path, {
    method,
    body: body === undefined ? undefined : JSON.stringify(body),
    signal: AbortSignal.timeout(15_000),
  })
  const text = await response.text().catch(() => "")
  let json: any
  try {
    json = text ? JSON.parse(text) : undefined
  } catch {
    json = { error: text }
  }
  if (!response.ok) {
    if (response.status === 401 || response.status === 403)
      throw new InboxError(response.status, "Allternit would not accept this request. Sign in with `gizzi login`; approving needs a person's own session.")
    if (response.status === 404) throw new InboxError(404, "Not found: that inbox item is gone or was handled elsewhere.")
    if (response.status === 409) {
      const refused = conflict(json)
      throw new InboxError(409, refused.message, refused.code)
    }
    throw new InboxError(response.status, typeof json?.error === "string" ? json.error : `HTTP ${response.status}`)
  }
  return json
}

const enc = encodeURIComponent

/** The endpoint answers `{ needsYou: [...] }` (and `snoozed`); accept a bare array too. */
function rows(json: any, scope: InboxScope): InboxItem[] {
  if (Array.isArray(json)) return json
  const needs: InboxItem[] = Array.isArray(json?.needsYou) ? json.needsYou : []
  const snoozed: InboxItem[] = Array.isArray(json?.snoozed) ? json.snoozed : []
  if (scope === "needs_you") return needs
  if (scope === "snoozed") return snoozed
  return [...needs, ...snoozed]
}

export async function listInbox(scope: InboxScope = "needs_you", limit?: number): Promise<InboxItem[]> {
  const json = await call("GET", `/api/v1/inbox?scope=${enc(scope)}`)
  const all = rows(json, scope)
  return limit ? all.slice(0, limit) : all
}

export async function getInboxItems(ids: string[]): Promise<{ found: InboxItem[]; missing: string[] }> {
  const all = await listInbox("all")
  const found = all.filter((i) => ids.includes(i.id))
  return { found, missing: ids.filter((id) => !found.some((i) => i.id === id)) }
}

export async function snoozeInbox(id: string, until: string): Promise<void> {
  const ms = Date.parse(until) - Date.now()
  if (!Number.isFinite(ms)) throw new InboxError(400, `bad_request: "${until}" is not a timestamp.`)
  await call("POST", `/api/v1/inbox/${enc(id)}/snooze`, { minutes: Math.max(1, Math.ceil(ms / 60_000)) })
}

/** Stores a draft the person reviews. Resolves nothing. */
export async function prepareInbox(id: string, draft: Record<string, unknown>): Promise<any> {
  return call("POST", `/api/v1/inbox/${enc(id)}/prepare`, { draft })
}

/** The kernel request id of a `kernel:<request_id>` inbox row; undefined for any other row. */
export function kernelRequestId(id: string): string | undefined {
  return id.startsWith("kernel:") ? id.slice("kernel:".length) || undefined : undefined
}

/**
 * A person's decision. Same wire shape as the app's inbox: deny is approve with decision "deny".
 * A kernel row answers 409 `USE_KERNEL_ROUTE` on the inbox verb, so it goes to
 * `POST /api/v1/kernel/approvals/resolve` (CONTRACT 6.2), the route the app's card uses.
 */
export async function resolveInbox(id: string, decision: "approve" | "deny"): Promise<void> {
  const requestId = kernelRequestId(id)
  if (requestId) {
    await call("POST", "/api/v1/kernel/approvals/resolve", { request_id: requestId, decision })
    return
  }
  await call("POST", `/api/v1/inbox/${enc(id)}/approve`, decision === "deny" ? { decision: "deny" } : {})
}

/**
 * Approve a listed item. `reviewed` is true only when the person was just shown every
 * line of `reviewLines(item)`; an item that needs that is refused here without it.
 */
export async function approveItem(item: InboxItem, reviewed: boolean): Promise<void> {
  if (needsReview(item)) {
    const blocked = reviewBlocked(item)
    if (blocked) throw new InboxError(409, blocked, "review_required")
    if (!reviewed) throw new InboxError(409, REFUSED.review_required!, "review_required")
    await call("POST", `/api/v1/inbox/${enc(item.id)}/approve`, { decision: "approve", surface: "gizzi", contentHash: item.contentHash })
    return
  }
  if (kernelRequestId(item.id) || !item.contentHash) return resolveInbox(item.id, "approve")
  await call("POST", `/api/v1/inbox/${enc(item.id)}/approve`, { decision: "approve", contentHash: item.contentHash })
}

export function inboxLine(i: InboxItem): string {
  const what = i.action_summary ?? i.summary ?? ""
  if (i.action_class === undefined) return `${i.id}  ${i.botName ? `${i.botName}: ` : ""}${what}${i.expiresAt ? `  (expires ${i.expiresAt})` : ""}`
  return `${i.id}  [${i.urgency}] ${i.action_class}: ${what}  (due ${i.deadline})`
}
