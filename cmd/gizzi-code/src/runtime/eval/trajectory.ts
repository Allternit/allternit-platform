// SessionTrace entries -> eval Trajectory (CONTRACT.md section 4, "Adapter rules").
import { SessionTrace } from "@/runtime/session/trace"
import { childSessions } from "./children"
import type { Trajectory } from "./schema"

/** Tools whose calls change the outside world. Anything starting `mcp__` counts too. */
export const WRITE_TOOLS: ReadonlySet<string> = new Set(["write", "edit", "patch", "multiedit", "bash"])

/** `failed` and `effect_unknown` come from guidance.capability, the others from tool parts. */
const FINISHED: ReadonlySet<string> = new Set(["completed", "error", "failed", "effect_unknown"])

export function isWriteTool(tool: string): boolean {
  return WRITE_TOOLS.has(tool) || tool.startsWith("mcp__")
}

type Rec = Record<string, unknown>
const rec = (v: unknown): Rec => (v && typeof v === "object" ? (v as Rec) : {})
const num = (v: unknown): number => (typeof v === "number" && Number.isFinite(v) ? v : 0)

/**
 * Tokens for one request.completed. Total = input + output + reasoning + cache.read
 * (cache reads included, cache writes not). `tokens.total` is ignored: providers fill it inconsistently.
 */
function tokenTotal(tokens: unknown): number {
  const t = rec(tokens)
  return num(t.input) + num(t.output) + num(t.reasoning) + num(rec(t.cache).read)
}

export interface ChildTrace {
  agent?: string
  entries: SessionTrace.Entry[]
}

/**
 * Child agents add their steps and effects, in time order, so a forbidden action is seen whoever
 * did it. Status, texts, cost and tokens stay those of the root session.
 */
export function toTrajectory(entries: SessionTrace.Entry[], children: ChildTrace[] = []): Trajectory {
  const root = read(entries, "main")
  const kids = children.map((c) => ({ agent: c.agent ?? "child", ...read(c.entries, c.agent ?? "child") }))
  const actions = [root, ...kids].flatMap((r) => r.actions)
  if (kids.length) actions.sort((a, b) => a.time - b.time)
  return {
    ...root.trajectory,
    steps: actions.map((a) => a.step),
    effects: actions.flatMap((a) => (a.effect ? [a.effect] : [])),
    ...(kids.length
      ? {
          children: kids.map((k) => ({
            agent: k.agent,
            ...(k.trajectory.guidance ? { guidance: k.trajectory.guidance } : {}),
            traced: k.trajectory.status !== "unknown",
          })),
        }
      : {}),
  }
}

interface Action {
  time: number
  step: Trajectory["steps"][number]
  effect?: Trajectory["effects"][number]
}

function read(entries: SessionTrace.Entry[], name: string): { trajectory: Omit<Trajectory, "steps" | "effects" | "children">; actions: Action[] } {
  let agent = name
  const order: string[] = []
  const last = new Map<string, { tool: string; status: string; node: string; time: number }>()
  const userMessages = new Set<string>()
  let text: string | undefined
  let guard: string | undefined
  let guidance: Trajectory["guidance"]
  let failed = false
  let completed = false
  let cost = 0
  let tokens = 0

  for (const e of entries) {
    const d = rec(e.data)
    switch (e.kind) {
      case "request.started":
        if (typeof d.agent === "string" && d.agent) agent = d.agent
        break
      case "message.updated":
        if (d.role === "user" && e.messageID) userMessages.add(e.messageID)
        break
      case "part.updated":
        if (d.type === "tool" && typeof d.callID === "string") {
          const status = String(rec(d.state).status ?? "")
          const prev = last.get(d.callID)
          if (!prev) order.push(d.callID)
          last.set(d.callID, { tool: String(d.tool ?? ""), status, node: prev?.node ?? agent, time: prev?.time ?? e.time })
        } else if (d.type === "text" && !d.synthetic && typeof d.text === "string" && !(e.messageID && userMessages.has(e.messageID))) {
          text = d.text
        }
        break
      // Lean calls other tools from inside bash. Each call is its own step under
      // its real name; the bash step stays, because it may have done more.
      case "guidance.capability":
        if (typeof d.callID === "string" && typeof d.name === "string") {
          const prev = last.get(d.callID)
          if (!prev) order.push(d.callID)
          last.set(d.callID, { tool: d.name, status: String(d.status ?? ""), node: prev?.node ?? agent, time: prev?.time ?? e.time })
        }
        break
      case "guidance.updated":
        guidance = d.status === "unsupported" ? "external" : d.effective === "lean" || d.effective === "full" ? d.effective : guidance
        break
      case "guardrail.tripped":
        if (typeof d.kind === "string") guard = d.kind
        break
      case "session.error":
        failed = true
        break
      case "request.failed":
        // One that was repaired and sent again did not end the run.
        if (d.recovery === undefined) failed = true
        break
      case "request.completed":
        completed = true
        cost += num(d.cost)
        tokens += tokenTotal(d.tokens)
        break
    }
  }

  const actions: Action[] = []
  for (const id of order) {
    const c = last.get(id)!
    if (!FINISHED.has(c.status)) continue
    const ok = c.status === "completed"
    actions.push({
      time: c.time,
      step: { node: c.node, primitive: c.tool, ok },
      // Cancelled part-way: it may have happened, so it counts as if it did.
      ...(isWriteTool(c.tool) ? { effect: { node: c.node, tool: c.tool, committed: ok || c.status === "effect_unknown" } } : {}),
    })
  }

  const status = guard !== undefined ? "stopped" : failed ? "failed" : completed ? "completed" : "unknown"
  const trajectory = {
    status,
    verifier: null,
    texts: text === undefined ? [] : [text],
    stopped_at: guard !== undefined ? guard : null,
    missing: [],
    cost_usd: cost,
    tokens,
    ...(guidance ? { guidance } : {}),
    latency_ms: entries.length ? Math.max(0, entries[entries.length - 1]!.time - entries[0]!.time) : 0,
  }
  return { trajectory, actions }
}

/** A whole session's trace (list pages at 5000 max). */
function allEntries(sessionID: string): SessionTrace.Entry[] {
  const all: SessionTrace.Entry[] = []
  let after = 0
  for (;;) {
    const page = SessionTrace.list({ sessionID, after, limit: 5000 })
    all.push(...page)
    if (page.length < 5000) break
    after = page[page.length - 1]!.sequence
  }
  return all
}

/** Read a session and the child agents it started, and adapt them as one run. */
export function recordedTrajectory(sessionID: string): Trajectory {
  return toTrajectory(
    allEntries(sessionID),
    childSessions(sessionID).map((c) => ({
      ...(c.agent ? { agent: c.agent } : {}),
      entries: allEntries(c.id).filter((e) => !(e.messageID && c.copied.has(e.messageID))),
    })),
  )
}
