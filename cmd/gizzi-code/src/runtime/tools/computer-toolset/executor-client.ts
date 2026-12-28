/**
 * Client for the toolset executor in allternit-api, with the user's
 * credentials (ALLTERNIT_API_TOKEN or the `gizzi login` device token, via
 * platformFetch).
 *
 * Where the executor runs decides where a `browser` toolset session runs: the
 * executor drives the ACU gateway next to it (allternit-api `build_target`,
 * `acu_url`, 127.0.0.1:8760 by default, spawned by Desktop). So a browser
 * session is on the user's own machine only when the executor is: the API on
 * this Mac, or on the user's own cloud computer when gizzi runs there. Both
 * reach it over loopback. `executorIsLocal` is that check; features that must
 * never run a browser on a company host (`browser_tasks`) require it.
 */
import { platformApiBase, platformFetch } from "@/runtime/bots/platform-api"
import type { ToolsetRequest, ToolsetResult } from "./contract.gen"
import { sessionRuns } from "./agents-client"

export interface ExecutorReply {
  status: number
  body: ToolsetResult & {
    error?: string
    approval_id?: string
    action_hash?: string
    risk?: string
    message?: string
    /** 409/403 credential approval (contract #3112): which login the step would fill. */
    kind?: "action" | "credential" | string
    credential?: { name?: string; domain?: string } | null
  }
}

/**
 * A toolset request as gizzi sends it: the contract body plus `session_id`
 * (the root gizzi session, so the Agents wall chat pane can find the run)
 * and `rerun_of` (a run the person moved after a block).
 */
export type ExecutorRequest = ToolsetRequest & { session_id?: string; rerun_of?: string }

/** One call in POST /computers/:id/toolset/preflight: the fields of the real call, with the same `input` object. */
export interface PreflightCall {
  toolset: ToolsetRequest["toolset"]
  member: string
  input: Record<string, unknown>
  call_index?: number
  model_frame?: { width: number; height: number }
  coordinate_space?: ToolsetRequest["coordinate_space"]
}

/** The answer for one listed call, by its position (`index`) in `calls`. */
export interface PreflightAnswer {
  index: number
  call_index?: number
  member: string
  status: "allowed" | "grouped" | "single" | "refused"
  approval_id?: string
  action_hash?: string
  task_grant_id?: string
  error?: string
  message?: string
}

/** The grouped approval card (same fields as the `computer.confirmation_required` `kind: "batch"` event). Server text only. */
export interface ApprovalCard {
  approval_id?: string
  kind?: string
  count?: number
  title?: string
  message?: string
  items?: Array<{ label: string; action_hash?: string; label_source?: string }>
  action_class?: string | null
  task_grant_offered?: boolean
}

export interface PreflightReply {
  status: number
  body: { calls?: PreflightAnswer[]; approval?: ApprovalCard | null; error?: string; message?: string }
}

/** POST /aci/handoff/:id/approve with a scope: what took effect (a `task` ask can come back `once` with a `note`). */
export interface ApproveReply {
  ok: boolean
  status: number
  scope?: string
  note?: string
  error?: string
}

/** One frame of GET /computers/:id/toolset/events (event name `computer.action`; read `type`). */
export interface ComputerEvent {
  type: string
  ts?: string
  data: Record<string, any>
}

/** The person's answer to a held block (POST /computers/:id/block-resolve). */
export interface BlockResolveReply {
  ok: boolean
  run_id?: string
  rerun_target?: string | null
}

/**
 * What POST /computers/:id/human-done did. `closed`: 409, the ask was already
 * answered. `machine_caller`: 403, this credential can't answer for a person.
 * `failed`: any other refusal.
 */
export type HumanDoneResult = "ok" | "closed" | "machine_caller" | "failed"

/** GET /computers/:id/toolset/schema: what the target runs right now. */
export interface ToolsetSchema {
  members: Array<{ name: string; enabled: boolean; reason?: string | null }>
  /** False when the target is down (for `browser`: the ACU gateway isn't running). */
  available?: boolean
  /** this_device, guest_linux, browser_gateway, …; null when no target could be built. */
  target?: string | null
  message?: string
}

export interface ExecutorClient {
  run(computerId: string, req: ExecutorRequest, signal?: AbortSignal): Promise<ExecutorReply>
  schema(computerId: string, toolset: "computer" | "browser", signal?: AbortSignal): Promise<ToolsetSchema | undefined>
  /** `scope: "run"` = allow this credential name + domain for this run only. */
  approve(approvalId: string, signal?: AbortSignal, scope?: "run"): Promise<boolean>
  /** GET /aci/approvals/:id: `pending`, `approved`, `denied`, `expired` or `consumed`; undefined when it can't be read. */
  approvalStatus?(approvalId: string, signal?: AbortSignal): Promise<string | undefined>
  // The calls below are optional so a scripted fake can leave them out; the
  // needs-you watcher (needs-you.ts) does nothing without `events`.
  /**
   * List a turn's sibling calls before sending them (plan D8); nothing runs.
   * Without it (or on a 404 from a runtime that predates the route) each call
   * asks on its own, as before.
   */
  preflight?(
    computerId: string,
    body: { run_id?: string; turn_id?: string; calls: PreflightCall[] },
    signal?: AbortSignal,
  ): Promise<PreflightReply>
  /**
   * The runs linked to a chat (GET /computer-agents?status=all&session_id=),
   * read once per session after a restart to find its run generation.
   */
  sessionRuns?(rootSessionId: string): Promise<Array<{ run_id: string; status: string }>>
  /** Approve with an explicit scope: `once`, or `task` ("For this task", only when the card offered it). */
  approveWith?(approvalId: string, scope: "once" | "task", signal?: AbortSignal): Promise<ApproveReply>
  deny?(approvalId: string, signal?: AbortSignal): Promise<boolean>
  events?(computerId: string, signal: AbortSignal): AsyncIterable<ComputerEvent>
  /** `askId` completes only that ask; without it, the oldest open one. Throws when the request never got an answer. */
  humanDone?(computerId: string, signal?: AbortSignal, askId?: string): Promise<HumanDoneResult>
  /** The masked secret box: `{ text }` or `{ cancel: true }`. Never logs the value. */
  supplySecret?(computerId: string, body: { text: string } | { cancel: true }, signal?: AbortSignal): Promise<boolean>
  blockResolve?(
    computerId: string,
    body: { action: "continue" | "stop" | "rerun"; rerun_target?: string },
    signal?: AbortSignal,
  ): Promise<BlockResolveReply | undefined>
}

const LOOPBACK_HOSTS = new Set(["localhost", "127.0.0.1", "::1", "[::1]"])

/**
 * Whether the executor (and so any `browser` toolset session it opens) runs on
 * this machine: the API base is a loopback address. A remote base (a company
 * API) is never "local", even when this process runs on a cloud computer: the
 * browser would then run wherever that API runs.
 */
export function executorIsLocal(base: string = platformApiBase()): boolean {
  let host: string
  try {
    host = new URL(base).hostname.toLowerCase()
  } catch {
    return false
  }
  return LOOPBACK_HOSTS.has(host) || /^127(?:\.\d{1,3}){3}$/.test(host)
}

const enc = encodeURIComponent

export const httpExecutor: ExecutorClient = {
  async run(computerId, req, signal) {
    const res = await platformFetch("POST", `/api/v1/computers/${enc(computerId)}/toolset`, req, { signal, timeoutMs: 120_000 })
    const text = await res.text()
    let body: any
    try {
      body = JSON.parse(text)
    } catch {
      body = { is_error: true, content: [{ type: "text", text: text || `HTTP ${res.status}` }], screen: { width: 0, height: 0, scale: 1 } }
    }
    return { status: res.status, body }
  },
  async schema(computerId, toolset, signal) {
    const res = await platformFetch("GET", `/api/v1/computers/${enc(computerId)}/toolset/schema?toolset=${toolset}`, undefined, {
      signal,
      timeoutMs: 10_000,
    })
    if (!res.ok) return undefined
    return (await res.json()) as ToolsetSchema
  },
  async approve(approvalId, signal, scope) {
    const res = await platformFetch("POST", `/api/aci/handoff/${enc(approvalId)}/approve`, scope ? { scope } : {}, { signal, timeoutMs: 10_000 })
    return res.ok
  },
  async approvalStatus(approvalId, signal) {
    const res = await platformFetch("GET", `/api/aci/approvals/${enc(approvalId)}`, undefined, { signal, timeoutMs: 10_000 })
    if (!res.ok) return undefined
    return ((await res.json().catch(() => ({}))) as { status?: string }).status
  },
  async preflight(computerId, body, signal) {
    const res = await platformFetch("POST", `/api/v1/computers/${enc(computerId)}/toolset/preflight`, body, { signal, timeoutMs: 30_000 })
    const text = await res.text()
    let parsed: PreflightReply["body"] = {}
    try {
      parsed = JSON.parse(text)
    } catch {
      parsed = { message: text }
    }
    return { status: res.status, body: parsed }
  },
  async sessionRuns(rootSessionId) {
    return sessionRuns(rootSessionId, 2_000)
  },
  async approveWith(approvalId, scope, signal) {
    const res = await platformFetch("POST", `/api/aci/handoff/${enc(approvalId)}/approve`, { scope }, { signal, timeoutMs: 10_000 })
    const body = (await res.json().catch(() => ({}))) as { scope?: string; note?: string; error?: string }
    return { ok: res.ok, status: res.status, scope: body.scope, note: body.note, error: body.error }
  },
  async deny(approvalId, signal) {
    const res = await platformFetch("POST", `/api/aci/handoff/${enc(approvalId)}/deny`, {}, { signal, timeoutMs: 10_000 })
    return res.ok
  },
  async *events(computerId, signal) {
    const res = await platformFetch("GET", `/api/v1/computers/${enc(computerId)}/toolset/events`, undefined, {
      signal,
      accept: "text/event-stream",
    })
    if (!res.ok || !res.body) return
    const reader = res.body.getReader()
    const decoder = new TextDecoder()
    let buf = ""
    try {
      for (;;) {
        const { done, value } = await reader.read()
        if (done) return
        buf += decoder.decode(value, { stream: true })
        let at: number
        while ((at = buf.search(/\r?\n\r?\n/)) >= 0) {
          const frame = buf.slice(0, at)
          buf = buf.slice(at).replace(/^\r?\n\r?\n/, "")
          const data = frame
            .split(/\r?\n/)
            .filter((l) => l.startsWith("data:"))
            .map((l) => l.slice(5).trimStart())
            .join("\n")
          if (!data) continue
          try {
            const ev = JSON.parse(data)
            if (ev && typeof ev.type === "string") yield { type: ev.type, ts: ev.ts, data: ev.data ?? {} }
          } catch {}
        }
      }
    } finally {
      reader.cancel().catch(() => {})
    }
  },
  async humanDone(computerId, signal, askId) {
    const res = await platformFetch("POST", `/api/v1/computers/${enc(computerId)}/human-done`, askId ? { ask_id: askId } : {}, { signal, timeoutMs: 10_000 })
    if (res.ok) return "ok"
    if (res.status === 409) return "closed"
    const body = (await res.json().catch(() => ({}))) as { error?: string }
    return res.status === 403 && body.error === "machine_caller" ? "machine_caller" : "failed"
  },
  async supplySecret(computerId, body, signal) {
    const res = await platformFetch("POST", `/api/v1/computers/${enc(computerId)}/secret`, body, { signal, timeoutMs: 30_000 })
    return res.ok
  },
  async blockResolve(computerId, body, signal) {
    const res = await platformFetch("POST", `/api/v1/computers/${enc(computerId)}/block-resolve`, body, { signal, timeoutMs: 10_000 })
    if (!res.ok) return undefined
    return (await res.json()) as BlockResolveReply
  },
}
