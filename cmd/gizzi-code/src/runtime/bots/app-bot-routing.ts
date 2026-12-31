/**
 * App-bot routing client (allternit-api `cmd/allternit-api/src/bot_routing.rs`).
 *
 * Bots created in the Allternit app live in allternit-api's `agents` table,
 * not in gizzi's `~/.gizzi/bots` store, so their chats are never gizzi
 * canonical bot sessions. For those chats `message_agent` goes through the
 * API instead: it knows which bot owns the calling session (from the
 * session's metadata, never from model input), who the user's other bots
 * are, and how to start a task thread for the target bot under the caller's
 * thread.
 *
 * Credentials: the internal service token when this runtime has one (cloud
 * and the bundled MCP routes use the same), else the user's platform token
 * (`ALLTERNIT_API_TOKEN` from Desktop, or the `gizzi login` device token).
 * The API checks that the session's bot belongs to that user.
 *
 * Free of CLI/UI imports so bun tests can drive it with a stubbed fetch.
 */
import { fetchWithPlatformToken, platformApiBase } from "@/runtime/bots/platform-api"

export interface AppRosterBot {
  id: string
  name: string
  handle?: string | null
  title?: string | null
  tagline?: string | null
  description?: string | null
  /** Worker bots: kinds of tasks this bot owns; hand those to it. */
  owns?: string[]
}

export interface AppRoster {
  caller: { id: string; name: string; threadId?: string | null; projectId?: string | null; mainChat?: boolean }
  bots: AppRosterBot[]
  /** One line per teammate, ready for the model. */
  text: string
}

export interface AppRouteResult {
  status: "done" | "started" | "failed" | "delivered" | "queued" | "held" | "refused"
  threadId: string
  sessionId?: string
  resumed?: boolean
  bot: { id: string; name: string }
  reply?: string
  error?: string
  note?: string
  /** Delivery receipt: stored → delivered → read → answered, or failed. */
  receipt?: HopReceipt
  /** True when a replayed idempotency key returned the earlier result. */
  replayed?: boolean
  /** C1 delivery fields: set when the target was a live session or a terminal-bound bot. */
  state?: string
  tier?: string | null
  hopId?: string
}

export interface HopReceipt {
  state: "stored" | "delivered" | "read" | "answered" | "failed" | "held"
  hopId?: string
  reason?: string | null
}

export class AppRoutingError extends Error {
  constructor(
    readonly status: number,
    message: string,
    /** The API's machine-readable `code` (e.g. `drive_off`), when it sent one. */
    readonly code?: string,
  ) {
    super(message)
    this.name = "AppRoutingError"
  }
}

/**
 * POST to the platform as this runtime: the internal service token when set, plus the account
 * credential (with fallback past a stale ALLTERNIT_API_TOKEN). Undefined = no credential at all.
 */
async function send(url: string, headers: Record<string, string>, body: string, timeoutMs: number): Promise<Response | undefined> {
  const internal = process.env.ALLTERNIT_INTERNAL_SERVICE_TOKEN?.trim()
  const init: RequestInit = {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      Accept: "application/json",
      ...(internal ? { "x-allternit-internal-token": internal } : {}),
      ...headers,
    },
    body,
    signal: AbortSignal.timeout(timeoutMs),
  }
  const withAccount = await fetchWithPlatformToken(url, init)
  if (withAccount) return withAccount
  return internal ? fetch(url, init) : undefined
}

async function post<T>(path: string, body: unknown, timeoutMs: number, extra?: Record<string, string>): Promise<T> {
  const response = await send(`${platformApiBase()}/api/v1${path}`, extra ?? {}, JSON.stringify(body), timeoutMs)
  if (!response) throw new AppRoutingError(401, "This runtime isn't connected to your Allternit account.", "no_credential")
  const text = await response.text().catch(() => "")
  if (!response.ok) {
    let message = text
    let code: string | undefined
    try {
      const body = JSON.parse(text) as { error?: string; message?: string; code?: string }
      message = body.error ?? message
      code = typeof body.code === "string" ? body.code : undefined
    } catch {
      // plain-text body
    }
    throw new AppRoutingError(response.status, message || `HTTP ${response.status}`, code)
  }
  return JSON.parse(text) as T
}

/**
 * POST to an allternit-api `/api/v1/bot-routing/...` route with this runtime's
 * credential (internal service token or the user's platform token). Throws
 * AppRoutingError with the API's status, message and `code`. For the
 * per-feature route clients in `runtime/bots/routing/*` (Wave D: threads).
 * `path` starts after `/api/v1`, e.g. "/bot-routing/thread/recent".
 */
export function botRoutingPost<T>(path: string, body: unknown, timeoutMs: number, extra?: Record<string, string>): Promise<T> {
  return post<T>(path, body, timeoutMs, extra)
}

/**
 * The calling app bot and its teammates, or null when the session isn't an app bot's chat.
 * The API checks the account first, which can take over 3 s on a busy machine; a hand-off
 * reads this before it sends, so a tight limit here lost the job (2026-12-30).
 */
export async function fetchAppRoster(sessionID: string, timeoutMs = 15_000): Promise<AppRoster | null> {
  if (!sessionID) return null
  try {
    return await post<AppRoster>("/bot-routing/roster", { sessionId: sessionID }, timeoutMs)
  } catch (error) {
    if (error instanceof AppRoutingError && [401, 403, 404].includes(error.status)) return null
    throw error
  }
}

/** Hand `message` to `target`; waits up to `waitSeconds` for the reply. */
export async function routeToAppBot(
  sessionID: string,
  target: string,
  message: string,
  waitSeconds = 90,
  hop: { traceparent?: string; idempotencyKey?: string } = {},
): Promise<AppRouteResult> {
  return post<AppRouteResult>(
    "/bot-routing/message",
    { sessionId: sessionID, target, message, waitSeconds, idempotencyKey: hop.idempotencyKey },
    (waitSeconds + 30) * 1000,
    hop.traceparent ? { traceparent: hop.traceparent } : undefined,
  )
}

export interface AppSuggestResult {
  status: "proposed"
  threadId: string
  /** True when an open suggestion with the same title already existed. */
  existing: boolean
}

/** Suggest a task to the user; it waits in status `proposed` until they say go ahead. */
export async function suggestAppTask(
  sessionID: string,
  input: { title: string; objective: string; why?: string; schedule?: { cron: string; tz: string } },
): Promise<AppSuggestResult> {
  return post<AppSuggestResult>("/bot-routing/suggest", { sessionId: sessionID, ...input }, 15_000)
}

/* Worker bots + vendor connect. Server: allternit-api worker_bot_tools.rs. */

export interface AppCreatedBot {
  bot: { id: string; name: string; owns: string[]; brain: { provider: string; model?: string | null } | null }
}

/** Create a worker bot for the calling bot's owner (owner comes from the session, server side). */
export async function createAppBot(
  sessionID: string,
  input: { name: string; purpose?: string; owns: string[]; brain?: { provider: string; model?: string }; computer?: string },
): Promise<AppCreatedBot> {
  return post("/bot-routing/bot/create", { sessionId: sessionID, ...input }, 20_000)
}

/** The card the app renders to connect a vendor CLI. Never carries a link or a code. */
export interface VendorConnectCard {
  allternit_card: "vendor_connect"
  provider: string
  label: string
  signIn: "subscription" | "api_key" | "none"
  computer: string | null
}

export async function vendorConnectCard(sessionID: string, input: { provider: string; computer?: string }): Promise<VendorConnectCard> {
  return post("/bot-routing/vendor/connect", { sessionId: sessionID, ...input }, 10_000)
}

/* Thread tools (W3): the calling session's own thread. Server: allternit-api thread_bot_tools.rs. */

export interface AppThreadSummary {
  id: string
  botId: string
  botName?: string | null
  title: string
  goal?: string | null
  status: string
  closed: boolean
  archived: boolean
  summary?: string | null
  statusLine?: string | null
  currentSessionId?: string | null
  lastActivityAt: string
  kind: string
}

export async function updateAppThread(
  sessionID: string,
  input: { title?: string; goal?: string; needsYou?: { reason: string; urgency?: "urgent" | "normal" } },
): Promise<{ thread: { id: string; title: string; status: string } }> {
  return post("/bot-routing/thread/update", { sessionId: sessionID, ...input }, 15_000)
}

export async function closeAppThread(
  sessionID: string,
  input: { outcome: "done" | "dropped"; note?: string },
): Promise<{ thread: { id: string; title: string; status: string; archived?: boolean } }> {
  return post("/bot-routing/thread/close", { sessionId: sessionID, ...input }, 15_000)
}

export async function searchAppThreads(sessionID: string, query: string, limit = 10): Promise<AppThreadSummary[]> {
  const r = await post<{ threads: AppThreadSummary[] }>("/bot-routing/thread/search", { sessionId: sessionID, query, limit }, 15_000)
  return r.threads
}

export interface TaskGrantResult {
  grant: { id: string; threadId: string; actions: string[]; expiresAt: string }
}

/**
 * The owner's own words grant actions for this bot thread's task
 * (allternit-api `POST /task-grants/words`). `quote` is the owner's latest
 * message as stored in the session (never model text); the server refuses
 * unless the thread is clean, its latest input is the owner's, and every
 * action is named in the quote.
 */
export async function grantTaskPermission(
  sessionID: string,
  input: { actions: string[]; quote: string; messageId?: string },
): Promise<TaskGrantResult> {
  const response = await send(`${platformApiBase()}/api/v1/task-grants/words`, {}, JSON.stringify({ sessionId: sessionID, ...input }), 10_000)
  if (!response) throw new AppRoutingError(401, "This runtime isn't connected to your Allternit account.")
  const text = await response.text().catch(() => "")
  if (!response.ok) {
    let message = text
    try {
      const body = JSON.parse(text) as { error?: string; detail?: string }
      message = body.detail ?? body.error ?? message
    } catch {
      // plain-text body
    }
    throw new AppRoutingError(response.status, message || `HTTP ${response.status}`)
  }
  return JSON.parse(text) as TaskGrantResult
}

/**
 * Gating cache: tool assembly and the prompt run every turn; the answer
 * rarely changes. One roster read per session per minute answers
 * isAppBotSession, isAppBotMainChat and appBotCaller alike. "Not a bot chat"
 * and "no account" cache as "not an app bot". A read that failed (timeout, API
 * down) says nothing about the session: it keeps the last answer and is asked
 * again soon, so one slow read doesn't take a bot's tools away for a minute.
 */
const TTL_MS = 60_000
const RETRY_MS = 5_000
const cache = new Map<string, { at: number; caller: AppRoster["caller"] | null }>()

/** The calling app bot (with its thread's project and main-chat flag), or null when the session isn't an app bot's chat. Never throws. */
export async function appBotCaller(sessionID: string): Promise<AppRoster["caller"] | null> {
  if (!sessionID) return null
  const hit = cache.get(sessionID)
  if (hit && Date.now() - hit.at < TTL_MS) return hit.caller
  const roster = await fetchAppRoster(sessionID, 6_000).catch(() => undefined)
  const failed = roster === undefined
  const caller = failed ? (hit?.caller ?? null) : roster ? (roster.caller ?? { id: "", name: "" }) : null
  cache.delete(sessionID)
  cache.set(sessionID, { at: failed ? Date.now() - TTL_MS + RETRY_MS : Date.now(), caller })
  if (cache.size > 500) cache.delete(cache.keys().next().value!)
  return caller
}

export async function isAppBotSession(sessionID: string): Promise<boolean> {
  return (await appBotCaller(sessionID)) !== null
}

/** A bot's main chat (or a person's chat running as their main bot), not a task thread. */
export async function isAppBotMainChat(sessionID: string): Promise<boolean> {
  return (await appBotCaller(sessionID))?.mainChat === true
}

/*
 * The agent reaching its own user (send_user_message). Works in every session
 * the caller owns, not only bot chats. Server: allternit-api agent_user_tools.rs.
 */

export interface UserFileReceipt {
  id: string
  name: string
  size: number
}

/** Copy a local file (absolute path) into the Files drive's Agent Output folder. 409 `drive_off` when the drive is off. */
export async function sendUserFile(sessionID: string, input: { path: string; caption?: string }): Promise<UserFileReceipt> {
  return post("/bot-routing/user/files", { sessionId: sessionID, ...input }, 30_000)
}

export interface UserNotifyResult {
  /** The push was requested (not delivered). */
  pushed: boolean
  reason?: "rate_limited" | "unpaired" | "incognito"
  event?: string
}

/** Ask for a push to the user's devices. `needs_you` asks at normal urgency, never urgent. */
export async function notifyUser(
  sessionID: string,
  input: { kind: "message" | "question"; level: "normal" | "needs_you"; preview: string; ref?: string },
): Promise<UserNotifyResult> {
  return post("/bot-routing/user/notify", { sessionId: sessionID, ...input }, 10_000)
}

/*
 * Scheduled tasks (the `automation` tool). Works in every session the caller
 * owns, not only bot chats. Server: allternit-api agent_automation_tools.rs.
 * The runtime builds and checks every field (runtime/primitives/automation.ts);
 * the server checks them again, adds the owner from the session, and enforces
 * the active cap, the duplicate check and "a run can't create automations".
 */

export type AutomationKind = "message" | "heartbeat"
export type AutomationTarget = "this_thread" | "new_session"
export type AutomationInitiation = "user_request" | "own_followup"
export type AutomationStatus = "active" | "paused" | "completed"

/** `once`: an instant (RFC 3339, UTC). `cron`: 5 fields read in `timezone`. */
export type AutomationSchedule = { type: "once"; at: string } | { type: "cron"; expression: string }

/** What the model wrote, kept for display and edits ("every weekday at 9"). */
export interface AutomationScheduleInput {
  at?: string
  delayMinutes?: number
  rrule?: string
  cron?: string
}

export interface AutomationInfo {
  id: string
  title: string
  kind: AutomationKind
  target: AutomationTarget
  status: AutomationStatus
  schedule: AutomationSchedule
  timezone: string
  /** Null when nothing more is due (a one-shot that ran, a paused task). */
  nextRunAt: string | null
  lastRunAt?: string | null
  lastRunStatus?: string | null
  maxRuns?: number | null
  runCount?: number
  until?: string | null
  /** The thread a `this_thread` task posts into. */
  sessionId?: string | null
  /** "agent" for tasks this tool made, "user" for ones made in the app. */
  origin: "agent" | "user"
  initiation?: AutomationInitiation | null
  createdAt: string
}

export interface AutomationCreateRequest {
  kind: AutomationKind
  title: string
  prompt: string
  target: AutomationTarget
  initiation: AutomationInitiation
  schedule: AutomationSchedule
  timezone: string
  maxRuns?: number
  until?: string
  scheduleInput: AutomationScheduleInput
}

export interface AutomationUpdateRequest {
  id: string
  title?: string
  prompt?: string
  kind?: AutomationKind
  target?: AutomationTarget
  status?: "active" | "paused"
  /** Sent together: a new schedule always carries its zone. */
  schedule?: AutomationSchedule
  timezone?: string
  maxRuns?: number | null
  until?: string | null
  scheduleInput?: AutomationScheduleInput
}

export interface AutomationRunResult {
  id: string
  runId?: string
  /** `queued` when the target thread is busy; it runs when the turn ends. */
  status: "started" | "queued"
}

export async function createAutomation(sessionID: string, input: AutomationCreateRequest): Promise<{ automation: AutomationInfo }> {
  return post("/bot-routing/automation/create", { sessionId: sessionID, ...input }, 15_000)
}

/** Every scheduled task the session's owner has (agent-made and app-made). */
export async function listAutomations(sessionID: string): Promise<{ automations: AutomationInfo[] }> {
  return post("/bot-routing/automation/list", { sessionId: sessionID }, 10_000)
}

export async function updateAutomation(sessionID: string, input: AutomationUpdateRequest): Promise<{ automation: AutomationInfo }> {
  return post("/bot-routing/automation/update", { sessionId: sessionID, ...input }, 15_000)
}

export async function deleteAutomation(sessionID: string, input: { id: string }): Promise<{ deleted: true; id: string }> {
  return post("/bot-routing/automation/delete", { sessionId: sessionID, ...input }, 10_000)
}

export async function runAutomation(sessionID: string, input: { id: string }): Promise<AutomationRunResult> {
  return post("/bot-routing/automation/run", { sessionId: sessionID, ...input }, 15_000)
}

/* Sending work to another project. Server: allternit-api project_send_tools.rs. */

export interface AppProjectSummary {
  id: string
  title: string
  description?: string | null
  mode: string
}

export async function listAppProjects(sessionID: string): Promise<AppProjectSummary[]> {
  const r = await post<{ projects: AppProjectSummary[] }>("/bot-routing/project/list", { sessionId: sessionID }, 10_000)
  return r.projects
}

export interface AppProjectSendResult {
  project: { id: string; title: string }
  message: { text?: string }
  threads: string[]
}

/** Planning can take a model turn, so this waits longer than the other routes. */
export async function sendToAppProject(sessionID: string, projectId: string, message: string): Promise<AppProjectSendResult> {
  return post("/bot-routing/project/send", { sessionId: sessionID, projectId, message }, 180_000)
}

/** Tests only. */
export function resetAppBotSessionCache() {
  cache.clear()
}
