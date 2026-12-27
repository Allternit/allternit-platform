/**
 * Automation Tasks over allternit-api (docs/contracts/CONTRACT-automation-tasks.md, sections 9 and
 * 10.1): the one client for `gizzi automations`, the TUI's `/automations` and the `automation` tool.
 *
 * `reviewApproval` and `decideApproval` are for a person at a terminal. The tool never imports them,
 * the guard keeps the model's shell from them (guard/permission/catastrophic.ts), and the server
 * takes them from a proven person only.
 */
import { platformFetch } from "@/runtime/bots/platform-api"

export interface TaskItem {
  id: string
  source: "flow" | "routine" | "loop" | "goal"
  kind: "task" | "workflow" | "goal"
  name: string
  summary: string
  enabled: boolean
  status: string
  nextRunAt: string | null
  lastRun: { id: string; state: string; at: string } | null
  stepCount: number
}

export interface TaskStep {
  id: string
  kind: string
  title: string
  [field: string]: unknown
}

export interface TaskDefinition {
  id: string
  name: string
  version: number
  enabled: boolean
  brain: string | null
  start: Record<string, unknown>
  inputs: unknown[]
  steps: TaskStep[]
}

export interface RunSummary {
  id: string
  automationId: string
  automationName: string
  state: string
  test: boolean
  createdAt: string
  endedAt: string | null
  needsYou?: { reason: string; message: string; stepId?: string; approvalId?: string }
  waiting?: { reason: string; message: string; stepId?: string }
  error?: { code: string; message: string } | null
}

export interface TaskRun extends RunSummary {
  definition: TaskDefinition
  steps: Array<{ stepId: string; state: string; tries: number; result?: unknown; error?: { code: string; message: string } | null }>
}

export interface ApprovalSummary {
  id: string
  runId: string
  automationId: string
  automationName: string
  title: string
  counts: Record<string, number>
  createdAt: string
  state: string
}

export interface ApprovalItem {
  effectId: string
  stepId: string
  kind: string
  display: { fromLabel?: string; recipients?: Array<{ name?: string | null; address: string }> }
  action: Record<string, unknown>
}

export interface Approval extends Omit<ApprovalSummary, "counts"> {
  test: boolean
  items: ApprovalItem[]
  notices: string[]
  hash: string
  canSendBack: boolean
}

export interface Problem {
  stepId?: string | null
  field: string
  message: string
}

export class TasksError extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
    message: string,
  ) {
    super(message)
    this.name = "TasksError"
  }
}

export const UPDATE_COMPUTER = "Update Allternit on your computer to use tasks here."
export const FINAL_STATES = new Set(["done", "failed", "out_of_tries", "stopped"])

const BASE = "/api/v1/automation"
const enc = encodeURIComponent

interface Options {
  /**
   * The session that asks: the server looks up whether it works for a run. Only an engine session
   * (`ses…`) is named. A terminal that isn't attached to the engine has an id of its own, which the
   * lookup can't read and would refuse; no run ever works in one.
   */
  sessionID?: string
  headers?: Record<string, string>
  signal?: AbortSignal
  timeoutMs?: number
}

async function call<T>(method: "GET" | "POST", path: string, body?: unknown, options: Options = {}): Promise<T> {
  const response = await platformFetch(method, `${BASE}${path}`, body, {
    signal: options.signal,
    timeoutMs: options.timeoutMs ?? 20_000,
    headers: { ...options.headers, ...(options.sessionID?.startsWith("ses") ? { "x-allternit-session-id": options.sessionID } : {}) },
  })
  const text = await response.text()
  let json: any
  try {
    json = text ? JSON.parse(text) : undefined
  } catch {
    json = undefined
  }
  if (response.ok) return json as T
  const error = json?.error
  if (typeof error?.code === "string") {
    const problems: Problem[] = Array.isArray(error.details?.problems) ? error.details.problems : []
    throw new TasksError(response.status, error.code, [error.message, ...problems.map(problemLine)].join("\n"))
  }
  if (response.status === 404 || response.status === 405) throw new TasksError(response.status, "old_runtime", UPDATE_COMPUTER)
  if (response.status === 401) throw new TasksError(401, "signed_out", "Sign in first with `gizzi login`.")
  throw new TasksError(response.status, "unknown", `Allternit answered ${response.status}.`)
}

export function problemLine(p: Problem): string {
  return `- ${p.stepId ?? "task"}, ${p.field}: ${p.message}`
}

/** Every task, workflow, routine, loop and goal. */
export async function listTasks(options?: Options): Promise<TaskItem[]> {
  const all: TaskItem[] = []
  let cursor: string | null = null
  do {
    const page: { items: TaskItem[]; nextCursor: string | null } = await call("GET", `/items${cursor ? `?cursor=${enc(cursor)}` : ""}`, undefined, options)
    all.push(...page.items)
    cursor = page.nextCursor
  } while (cursor)
  return all
}

/** A task's own id, from `atm_…`, `flow:atm_…` or its exact name. */
export async function findTask(wanted: string, options?: Options): Promise<string> {
  const given = wanted.trim().replace(/^flow:/, "")
  if (/^atm_[a-z0-9]{8,40}$/.test(given)) return given
  const same = (await listTasks(options)).filter((t) => t.id === wanted || t.name.toLowerCase() === given.toLowerCase())
  const own = same.filter((t) => t.source === "flow")
  if (own.length > 1) throw new TasksError(400, "usage", `More than one task is called "${given}". Use its id: ${own.map((t) => shortId(t)).join(", ")}`)
  if (own[0]) return shortId(own[0])
  if (same[0]) throw new TasksError(400, "usage", `"${same[0].name}" was made another way. Open it in the Allternit app.`)
  throw new TasksError(404, "not_found", `No task is called "${given}".`)
}

export function shortId(task: TaskItem): string {
  return task.source === "flow" ? task.id.replace(/^flow:/, "") : task.id
}

export async function readTask(id: string, options?: Options): Promise<{ definition: TaskDefinition; pausedReason: string | null; lastRun: TaskItem["lastRun"] }> {
  return call("GET", `/flows/${enc(id)}`, undefined, options)
}

export async function runsOf(id: string | undefined, options?: Options): Promise<RunSummary[]> {
  return (await call<{ runs: RunSummary[] }>("GET", id ? `/flows/${enc(id)}/runs` : "/runs", undefined, options)).runs
}

export async function readRun(id: string, options?: Options): Promise<TaskRun> {
  return (await call<{ run: TaskRun }>("GET", `/runs/${enc(id)}`, undefined, options)).run
}

export interface StartInput {
  /** The same key never starts a second run. */
  key: string
  text?: string
  inputs?: Record<string, unknown>
  test?: boolean
}

export async function startTask(id: string, input: StartInput, options: Options = {}): Promise<TaskRun> {
  const { key, ...rest } = input
  const headers = { ...options.headers, "Idempotency-Key": key }
  return (await call<{ run: TaskRun }>("POST", `/flows/${enc(id)}/run`, { ...rest, source: "hand" }, { ...options, headers })).run
}

export async function stopRun(id: string, options?: Options): Promise<TaskRun> {
  return (await call<{ run: TaskRun }>("POST", `/runs/${enc(id)}/stop`, {}, options)).run
}

/** Checks a definition and saves nothing. */
export async function checkTask(definition: Record<string, unknown>, options?: Options): Promise<{ ok: boolean; problems: Problem[] }> {
  return call("POST", "/flows/validate", { definition }, options)
}

export async function waitingApprovals(options?: Options): Promise<ApprovalSummary[]> {
  return (await call<{ approvals: ApprovalSummary[] }>("GET", "/approvals?state=pending", undefined, options)).approvals
}

/** Opens the review: everything it would send. A terminal that can't prove a person gets `forbidden_caller`. */
export async function reviewApproval(id: string): Promise<Approval> {
  return (await call<{ approval: Approval }>("POST", `/approvals/${enc(id)}/prepare`, {})).approval
}

/** A person's answer to exactly what `reviewApproval` returned. */
export async function decideApproval(
  approval: Approval,
  decision: "approve" | "reject" | "send_back",
  note?: string,
): Promise<{ state: string }> {
  const body = { decision, hash: approval.hash, ...(note ? { note } : {}) }
  return (await call<{ approval: { state: string } }>("POST", `/approvals/${enc(approval.id)}/decision`, body)).approval
}
