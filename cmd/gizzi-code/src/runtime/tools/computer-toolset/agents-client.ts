/**
 * Client for the Agents wall routes in allternit-api (`/api/v1/computer-agents`):
 * list, live events, stop one, stop all, run end, breaker read and resume. Every path
 * lives here so a route rename is a one-line fix. Uses the same credentials
 * and API base as the executor client (platformFetch).
 */
import { parseSSE } from "@/runtime/bots/bot-chat-view"
import { platformFetch, PlatformSignedOutError } from "@/runtime/bots/platform-api"

export type AgentStatus = "working" | "needs_you" | "paused" | "stopped" | "done" | "failed"

export interface ComputerAgent {
  run_id: string
  computer_id?: string | null
  computer_name?: string | null
  target?: string | null
  bot_id?: string | null
  agent_name?: string | null
  session_id?: string | null
  thread_id?: string | null
  project_id?: string | null
  parent_run_id?: string | null
  app?: string | null
  status: AgentStatus
  stop_reason?: string | null
  step_count?: number | null
  step?: string | null
  frame_step_id?: string | null
  started_at?: string | null
  updated_at?: string | null
  ended_at?: string | null
}

export interface Breaker {
  state: "closed" | "paused" | "tripped"
  reason?: string | null
  since?: string | null
  scopes?: Array<{ scope: string; kind: string; id?: string | null; state: string; reason?: string | null; since?: string | null }>
  epoch?: number
  settings?: Record<string, unknown>
}

export interface AgentsReply {
  agents: ComputerAgent[]
  breaker: Breaker
  counts: { active: number; working: number; needs_you: number; paused: number; ended_recent: number }
}

export type AgentsFilter = "active" | "recent" | "all"

/** A message safe to print: what the user should do, not a stack. */
export class AgentsApiError extends Error {
  constructor(
    readonly status: number,
    message: string,
  ) {
    super(message)
    this.name = "AgentsApiError"
  }
}

const enc = encodeURIComponent
const BASE = "/api/v1/computer-agents"

async function call<T>(method: "GET" | "POST", path: string, body?: unknown, timeoutMs = 15_000): Promise<T> {
  let res: Response
  try {
    res = await platformFetch(method, path, body, { timeoutMs })
  } catch (e) {
    if (e instanceof PlatformSignedOutError) throw new AgentsApiError(401, "Sign in with gizzi login")
    throw new AgentsApiError(0, "Could not reach the Allternit API. Check your connection and try again.")
  }
  if (res.status === 401) throw new AgentsApiError(401, "Sign in with gizzi login")
  if (res.status === 403 && path.includes("/breaker/resume")) throw new AgentsApiError(403, "Resume from the Allternit app")
  if (res.status === 404 && path.endsWith("/stop")) throw new AgentsApiError(404, "No such agent run")
  if (!res.ok) {
    const text = await res.text().catch(() => "")
    let message = text
    try {
      const parsed = JSON.parse(text) as { message?: string; error?: string }
      message = parsed.message || parsed.error || text
    } catch {
      // plain-text body
    }
    throw new AgentsApiError(res.status, message || `HTTP ${res.status}`)
  }
  return (await res.json()) as T
}

export function listAgents(status: AgentsFilter = "active"): Promise<AgentsReply> {
  return call("GET", `${BASE}?status=${enc(status)}`)
}

/** Every run linked to one chat (root session), newest state per run; short timeout. */
export async function sessionRuns(rootSessionId: string, timeoutMs = 2_000): Promise<ComputerAgent[]> {
  const r = await call<AgentsReply>("GET", `${BASE}?status=all&session_id=${enc(rootSessionId)}`, undefined, timeoutMs)
  return r.agents ?? []
}

export function stopAgent(runId: string, reason?: string): Promise<{ run_id: string; status: string }> {
  return call("POST", `${BASE}/${enc(runId)}/stop`, reason ? { reason } : {})
}

export function stopAll(reason?: string): Promise<{ stopped: number; run_ids: string[]; epoch?: number }> {
  return call("POST", `${BASE}/stop-all`, { reason: reason ?? "Stopped from gizzi", source: "cli" })
}

/**
 * The driving client marks its run finished (`done` or `failed`). Best effort:
 * callers pass a short timeout and ignore errors; the server ends idle runs on
 * its own too.
 */
export function endAgentRun(
  runId: string,
  body: { status?: "done" | "failed"; reason?: string } = {},
  timeoutMs = 3_000,
): Promise<unknown> {
  return call("POST", `${BASE}/${enc(runId)}/end`, body, timeoutMs)
}

export function getBreaker(): Promise<Breaker> {
  return call("GET", `${BASE}/breaker`)
}

export function resumeBreaker(scope: { computer_id?: string; run_id?: string } = {}): Promise<Breaker> {
  return call("POST", `${BASE}/breaker/resume`, scope)
}

export interface AgentEvent {
  type: string
  ts?: string
  data?: any
}

/** Follow /computer-agents/events until aborted. Throws when the stream cannot open (caller falls back to polling). */
export async function followAgentEvents(onEvent: (e: AgentEvent) => void, signal: AbortSignal): Promise<void> {
  const res = await platformFetch("GET", `${BASE}/events`, undefined, { accept: "text/event-stream", signal })
  if (!res.ok || !res.body) throw new AgentsApiError(res.status, `HTTP ${res.status}`)
  for await (const { data } of parseSSE(res.body)) onEvent(data as unknown as AgentEvent)
}

/** Apply one stream event to a list (pure; used by the TUI). */
export function applyAgentEvent(agents: ComputerAgent[], e: AgentEvent): ComputerAgent[] {
  const d = e.data ?? {}
  if (e.type === "agent.upserted" && d.agent?.run_id) {
    const next = d.agent as ComputerAgent
    const i = agents.findIndex((a) => a.run_id === next.run_id)
    return i < 0 ? [next, ...agents] : agents.map((a, n) => (n === i ? { ...a, ...next } : a))
  }
  if (e.type === "agent.step" && d.run_id) {
    return agents.map((a) => (a.run_id === d.run_id ? { ...a, step_count: (a.step_count ?? 0) + 1, step: d.step ?? a.step } : a))
  }
  if (e.type === "agent.ended" && d.run_id) {
    return agents.map((a) => (a.run_id === d.run_id ? { ...a, status: d.status ?? "done", stop_reason: d.stop_reason ?? a.stop_reason } : a))
  }
  return agents
}

/** One plain table line per agent: bot, app · computer, status, step. */
export function agentLine(a: ComputerAgent): string {
  const who = a.agent_name || a.bot_id || "agent"
  const where = [a.app, a.computer_name].filter(Boolean).join(" · ") || "computer"
  const status = a.status.replace("_", " ")
  const step = a.step_count ? `step ${a.step_count}${a.step ? ` ${a.step}` : ""}` : (a.step ?? "")
  return `${who} · ${where} · ${status}${step ? ` · ${step}` : ""}`
}

export function formatAgentsTable(r: AgentsReply): string {
  const lines: string[] = []
  if (r.breaker.state !== "closed") lines.push(`Paused · ${r.breaker.reason ?? r.breaker.state}`, "")
  if (r.agents.length === 0) lines.push("No agents running.")
  for (const a of r.agents) lines.push(`${a.run_id.slice(0, 8).padEnd(9)}${agentLine(a)}`)
  return lines.join("\n")
}
