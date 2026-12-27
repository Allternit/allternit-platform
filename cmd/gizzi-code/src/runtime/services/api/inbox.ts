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
import { isTaskApproval, REVIEW_FIRST } from "@/runtime/services/api/automation-review"
import { approvesInApp, inAppUrl, type InboxReview } from "@/runtime/services/api/inbox-review"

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
  /** `flow_step`: a task's approval. Its review opens from `detail.flow.approvalId` (CONTRACT-automation-tasks 11). */
  subkind?: string
  detail?: unknown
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
    /** The runtime's code in lower case, such as `changed`, `person_required`, `send_failed` or `send_unconfirmed`. */
    readonly code?: string,
  ) {
    super(message)
    this.name = "InboxError"
  }
}

const REFUSED: Record<string, string> = {
  review_required: "This is approved in the Allternit app, where you see the whole message.",
  changed: "This changed since you looked. Nothing was approved. Review it again.",
  expired: "This expired. Nothing was sent. Ask the bot to send it again.",
  full_text_missing: "The full message is not on file, so it can only be denied. Ask the bot to send it again.",
}

const text = (v: unknown): string | undefined => (typeof v === "string" && v ? v : undefined)
const UNCLEAR = "It isn't clear whether this went through. Look at your inbox again before you try again."

/** The sentence for a 409, and its code when the runtime sent one. */
export function conflict(json: any): { message: string; code?: string } {
  const code = (text(json?.code) ?? text(json?.error))?.toLowerCase()
  if (code === "already_decided") return { message: text(json?.message) ?? "This was already decided.", code }
  return code && Object.hasOwn(REFUSED, code) ? { message: REFUSED[code]!, code } : { message: "That item changed since you looked. List it again." }
}

/**
 * What a decision came to: null when it worked, else what to tell the person
 * (docs/contracts/CONTRACT-need-you.md). An approve counts only when the runtime says so: an older
 * one answers 200 for a message that did not go out, and no clear answer means it may have.
 */
export function decisionProblem(status: number, json: any, decision: "approve" | "deny"): InboxError | null {
  const approve = decision === "approve"
  const code = (text(json?.code) ?? text(json?.error))?.toLowerCase()
  if (status >= 200 && status < 300) {
    const state = approve ? (json?.result?.send?.state ?? json?.send?.state) : undefined
    if (state === undefined || state === null || state === "sent") return null
    return state === "unconfirmed" || state === "unknown"
      ? new InboxError(502, "This may have gone out. Check the conversation before you send it again.", "send_unconfirmed")
      : new InboxError(502, "Not sent.", "send_failed")
  }
  if (code === "send_failed" || code === "send_unconfirmed")
    return new InboxError(status, text(json?.message) ?? (code === "send_failed" ? "Not sent." : UNCLEAR), code)
  if (code === "person_required") return new InboxError(status, "Only you can approve this, signed in to an Allternit app.", code)
  if (status === 401 || status === 403)
    return new InboxError(status, text(json?.message) ?? "Allternit would not accept this request. Sign in with `gizzi login`; approving needs a person's own session.")
  if (status === 404) return new InboxError(404, "Not found: that inbox item is gone or was handled elsewhere.")
  if (status === 409) {
    const refused = conflict(json)
    return new InboxError(409, refused.message, refused.code)
  }
  // A clear refusal has a sentence. A bare server error on an approve can come after it ran.
  if (approve && (status === 408 || status >= 500) && !text(json?.message)) return new InboxError(status, UNCLEAR, "send_unconfirmed")
  return new InboxError(status, text(json?.message) ?? text(json?.error) ?? `HTTP ${status}`)
}

/** The request never left this computer, so nothing can have happened. */
const neverLeft = (e: unknown): boolean =>
  /ConnectionRefused|ECONNREFUSED|ENOTFOUND|EAI_AGAIN|FailedToOpenSocket/.test(`${(e as any)?.code ?? ""} ${(e as any)?.cause?.code ?? ""}`)

/** Sends one decision and throws unless it worked. */
export async function sendDecision(path: string, body: unknown, decision: "approve" | "deny", timeoutMs = 15_000): Promise<void> {
  const config = await getAllternitApiConfigWithDeviceToken()
  let response: Response
  try {
    response = await apiFetch(config, path, { method: "POST", body: JSON.stringify(body), signal: AbortSignal.timeout(timeoutMs) })
  } catch (e) {
    if (decision === "deny" || neverLeft(e)) throw e
    throw new InboxError(0, UNCLEAR, "send_unconfirmed")
  }
  const problem = decisionProblem(response.status, await response.json().catch(() => undefined), decision)
  if (problem) throw problem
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
 *
 * A task's approval (`flow_step`) never gets its yes here, whoever calls: only its whole review
 * takes one, with the hash that review showed. The server refuses it too.
 */
export async function resolveInbox(id: string, decision: "approve" | "deny"): Promise<void> {
  if (id.startsWith("task:")) throw new InboxError(409, "This is a reminder. Open Tasks to change the task.")
  const requestId = kernelRequestId(id)
  if (requestId) {
    await sendDecision("/api/v1/kernel/approvals/resolve", { request_id: requestId, decision }, decision)
    return
  }
  if (decision === "approve" && (await getInboxItems([id])).found.some(isTaskApproval)) throw new InboxError(409, REVIEW_FIRST)
  await sendDecision(`/api/v1/inbox/${enc(id)}/approve`, decision === "deny" ? { decision: "deny" } : {}, decision)
}

/** Approve a listed item. One that sends something is never approved from here: open it with `openInApp`. */
export async function approveItem(item: InboxItem): Promise<void> {
  if (approvesInApp(item)) throw new InboxError(403, REFUSED.review_required!, "person_required")
  if (kernelRequestId(item.id) || !item.contentHash) return resolveInbox(item.id, "approve")
  await sendDecision(`/api/v1/inbox/${enc(item.id)}/approve`, { decision: "approve", contentHash: item.contentHash }, "approve")
}

/** Opens one item in the Allternit web app, where the person approves it. Returns the line to show. */
export async function openInApp(id: string): Promise<string> {
  const url = inAppUrl(id)
  try {
    const { default: open } = await import("open")
    await open(url)
  } catch {}
  return `Nothing is approved yet. Approve it in the Allternit app: ${url}`
}

export async function triageTask(id: string, action: "clear" | "snooze"): Promise<void> {
  if (!id.startsWith("task:") || id.length <= 5) throw new InboxError(400, "Choose a task reminder from gizzi inbox.")
  if (action === "snooze") await call("POST", `/api/v1/inbox/${enc(id)}/snooze`, { minutes: 60 })
  else await call("POST", `/api/v1/inbox/${enc(id)}/dismiss`, {})
}

export function inboxLine(i: InboxItem): string {
  const what = i.action_summary ?? i.summary ?? ""
  if (i.action_class === undefined) return `${i.id}  ${i.botName ? `${i.botName}: ` : ""}${what}${i.expiresAt ? `  (expires ${i.expiresAt})` : ""}`
  return `${i.id}  [${i.urgency}] ${i.action_class}: ${what}  (due ${i.deadline})`
}
