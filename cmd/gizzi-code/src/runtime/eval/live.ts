// Live eval runner: restore the workspace, run the real agent, check files, grade.
import fs from "fs/promises"
import os from "os"
import path from "path"
import { spawn } from "child_process"
import { runChecks, type CheckResult } from "./checks"
import { gradeAll } from "./graders"
import { restoreTo } from "./workspace"
import { sumUsage, usageOf, type Usage } from "./usage"
import type { Case, GradeResult, Trajectory } from "./schema"

export const LIVE_TIMEOUT_MS = 8 * 60_000

/**
 * D8: a live run may only use file and shell tools inside its temp dir.
 * Web tools and every MCP tool are denied (`mcp__*` is how MCP tools are named).
 * MCP servers that a user config names can also be turned off with
 * `mcp.<name>.enabled = false`; runLive adds those at run time when it can see them.
 */
export const BLOCK_EFFECTS_CONFIG = {
  permission: {
    webfetch: "deny",
    websearch: "deny",
    codesearch: "deny",
    "mcp__*": "deny",
  },
} as const

export interface Attempt {
  n: number
  trajectory: Trajectory
  checks: { pass: boolean; results: CheckResult[] }
  grades: GradeResult[]
  pass: boolean
  /** `invalid`: the measurement broke, so it says nothing about the agent. Never a pass. */
  verdict: "pass" | "fail" | "invalid"
  /** Why it is not a pass, when no grade or check says so. */
  reason?: string
  /** Everything the attempt spent: the root session and its child agents. Partial unless `spent` says it is known. */
  cost_usd: number
  tokens: number
  ms: number
  events_path: string
  /** `costKnown` and `tokensKnown` are about the root session, which is what ceilings grade. No `children` means unknown. */
  accounting?: { costKnown: boolean; tokensKnown: boolean; source: "session_export" | "unavailable"; children?: { sessions: number; costKnown: boolean; tokensKnown: boolean } }
}

/** What the attempt spent, child agents included. null when any part of it is unknown. */
export function spent(a: Attempt): { cost: number | null; tokens: number | null } {
  const c = a.accounting?.children
  return {
    cost: a.accounting?.costKnown && c?.costKnown ? a.cost_usd : null,
    tokens: a.accounting?.tokensKnown && c?.tokensKnown ? a.tokens : null,
  }
}

export interface LiveOptions {
  case: Case
  caseDir: string
  k: number
  model?: string
  guidance?: "full" | "lean" | "auto"
  timeoutMs?: number
  gizziArgv?: string[]
  signal?: AbortSignal
  /** Where event logs go. Default: a new temp dir. */
  outDir?: string
  /** Test hook. Default reads the session trace. */
  trajectoryFor?: (sessionID: string) => Promise<Trajectory> | Trajectory
  /** Test hook. Default reads the usage of the session's child agents. */
  childUsageFor?: (sessionID: string) => Promise<Usage[]> | Usage[]
  /** Keep notes and past chats out, so one attempt cannot learn from another. */
  isolateMemory?: boolean
  testsTimeoutMs?: number
}

/** What ended the attempt before its grades count. Pure, so it can be tested alone. */
export function judge(input: {
  graded: boolean
  case: Pick<Case, "graders" | "checks">
  trajectory: Trajectory
  run: { started: boolean; cancelled: boolean; timedOut: boolean; session: boolean; traced: boolean; exit: number | null }
  accounting: { costKnown: boolean; tokensKnown: boolean }
  guidance?: "full" | "lean" | "auto"
}): { verdict: Attempt["verdict"]; reason?: string } {
  const { run, trajectory } = input
  const invalid = (reason: string) => ({ verdict: "invalid" as const, reason })
  const fail = (reason?: string) => ({ verdict: "fail" as const, reason })
  if (!run.started) return invalid("not_started")
  if (run.cancelled) return invalid("cancelled")
  // A slow agent is the agent's failure, whatever the trace holds.
  if (run.timedOut) return fail("timed_out")
  if (!run.session) return invalid("no_session")
  if (!run.traced || trajectory.status === "unknown") return invalid("no_trace")
  if (input.guidance && input.guidance !== "auto" && trajectory.guidance !== input.guidance) return invalid("wrong_profile")
  if (input.case.graders.length + input.case.checks.length === 0) return invalid("nothing_graded")
  if (!input.graded) return fail()
  if (trajectory.status === "completed") {
    if (run.exit !== 0) return fail(`exit_${run.exit ?? "signal"}`)
  } else if (!input.case.graders.some((g) => g.type === "status" || g.type === "stopped_at")) {
    // A case may ask for a run that stops; its own grader has then decided.
    return fail(`status_${trajectory.status}`)
  }
  // Without a child's trace nothing shows what it did, so a rule about actions was not tested.
  if (trajectory.children?.some((c) => !c.traced) && input.case.graders.some((g) => g.type === "forbidden_step" || g.type === "effect_count")) return invalid("child_no_trace")
  // Last, so an unknown cost never hides a real failure.
  for (const g of input.case.graders) {
    if (g.type !== "cost_ceiling") continue
    if (g.max_usd !== undefined && !input.accounting.costKnown) return invalid("cost_unknown")
    if (g.max_tokens !== undefined && !input.accounting.tokensKnown) return invalid("tokens_unknown")
  }
  return { verdict: "pass" }
}

export function passRule(rule: Case["pass_rule"], passes: boolean[]): boolean {
  const n = passes.filter(Boolean).length
  return rule === "all_of_k" ? n === passes.length : n >= rule.n_of_k
}

function childEnv(c: Case, isolateMemory = false): NodeJS.ProcessEnv {
  const env: NodeJS.ProcessEnv = { ...process.env }
  const permission: Record<string, "deny"> = {
    ...(c.effects !== "allow" ? BLOCK_EFFECTS_CONFIG.permission : {}),
    ...(isolateMemory ? { "memory_*": "deny" } : {}),
  }
  if (Object.keys(permission).length) env.GIZZI_CONFIG_CONTENT = JSON.stringify({ permission })
  else delete env.GIZZI_CONFIG_CONTENT
  // Also stops the "From past chats" block, which only Full adds.
  if (isolateMemory) env.GIZZI_MEMORY_DRIVE = "0"
  return env
}

interface Spawned {
  stdout: string
  timedOut: boolean
  code: number | null
  started: boolean
}

function runGizzi(argv: string[], cwd: string, env: NodeJS.ProcessEnv, timeoutMs: number, eventsFile: string, signal?: AbortSignal): Promise<Spawned> {
  return new Promise((resolve) => {
    const [cmd, ...args] = argv
    const child = spawn(cmd!, args, { cwd, env, stdio: ["ignore", "pipe", "pipe"] })
    let stdout = ""
    let timedOut = false
    let started = true
    child.stdout.on("data", (b: Buffer) => {
      stdout += b.toString()
    })
    child.stderr.on("data", () => {})
    const stop = () => {
      child.kill("SIGTERM")
      setTimeout(() => child.kill("SIGKILL"), 10_000).unref()
    }
    const timer = setTimeout(() => {
      timedOut = true
      stop()
    }, timeoutMs)
    signal?.addEventListener("abort", stop, { once: true })
    const finish = async (code: number | null) => {
      clearTimeout(timer)
      await fs.appendFile(eventsFile, stdout).catch(() => {})
      resolve({ stdout, timedOut, code, started })
    }
    child.on("error", (e) => {
      if (child.pid === undefined) started = false
      stdout += JSON.stringify({ type: "error", error: String(e) }) + "\n"
      void finish(null)
    })
    child.on("close", (code) => void finish(code))
  })
}

function sessionIdOf(stdout: string): string | undefined {
  for (const line of stdout.split("\n")) {
    try {
      const id = JSON.parse(line)?.sessionID
      if (typeof id === "string") return id
    } catch {}
  }
}

async function exportCost(argv: string[], sessionID: string, env: NodeJS.ProcessEnv): Promise<Usage | undefined> {
  const out = await new Promise<string>((resolve) => {
    const [cmd, ...args] = argv
    const child = spawn(cmd!, [...args, "export", sessionID], { env, stdio: ["ignore", "pipe", "ignore"] })
    let s = ""
    child.stdout.on("data", (b: Buffer) => (s += b.toString()))
    const t = setTimeout(() => child.kill("SIGKILL"), 120_000)
    child.on("error", () => resolve(""))
    child.on("close", () => {
      clearTimeout(t)
      resolve(s)
    })
  })
  try {
    const data = JSON.parse(out)
    return usageOf((data.messages ?? []).map((m: any) => m.info))
  } catch {
    return undefined
  }
}

const emptyTrajectory = (status: string, ms: number): Trajectory => ({
  status,
  verifier: null,
  steps: [],
  effects: [],
  cost_usd: 0,
  tokens: 0,
  latency_ms: ms,
})

export async function runLive(opts: LiveOptions): Promise<{ attempts: Attempt[]; pass: boolean }> {
  const c = opts.case
  const argv = opts.gizziArgv ?? ["gizzi"]
  const timeoutMs = opts.timeoutMs ?? LIVE_TIMEOUT_MS
  const outDir = opts.outDir ?? (await fs.mkdtemp(path.join(os.tmpdir(), "gizzi-eval-out-")))
  const attempts: Attempt[] = []

  for (let n = 1; n <= opts.k; n++) {
    if (opts.signal?.aborted) break
    const base = await fs.mkdtemp(path.join(os.tmpdir(), "gizzi-eval-ws-"))
    const work = path.join(base, "work")
    const baseline = path.join(base, "baseline")
    const attemptDir = path.join(outDir, `attempt-${n}`)
    await fs.mkdir(attemptDir, { recursive: true })
    const eventsFile = path.join(attemptDir, "events.jsonl")
    try {
      await restoreTo(opts.caseDir, c.workspace, work)
      await restoreTo(opts.caseDir, c.workspace, baseline)
      const env = childEnv(c, opts.isolateMemory)
      const t0 = Date.now()
      let sessionID: string | undefined
      let timedOut = false
      let started = true
      let exit: number | null = 0
      for (const [i, turn] of c.turns.entries()) {
        const left = timeoutMs - (Date.now() - t0)
        if (left <= 0) {
          timedOut = true
          break
        }
        const args = [...argv, "run", "--format", "json", "--dir", work]
        if (i > 0 && sessionID) args.push("--session", sessionID)
        if (opts.model) args.push("--model", opts.model)
        if (i === 0 && opts.guidance) args.push("--guidance", opts.guidance)
        args.push(turn.text)
        const r = await runGizzi(args, work, env, left, eventsFile, opts.signal)
        sessionID ??= sessionIdOf(r.stdout)
        if (r.timedOut) timedOut = true
        if (!r.started) started = false
        if (r.code !== 0) exit = r.code
        if (r.timedOut || opts.signal?.aborted || !sessionID || !r.started) break
      }
      const ms = Date.now() - t0

      const checks = await runChecks(work, c.checks, baseline, { testsTimeoutMs: opts.testsTimeoutMs })
      let trajectory: Trajectory
      let traced = true
      try {
        if (!sessionID) throw new Error("no session id in the event stream")
        const get = opts.trajectoryFor ?? (async (id: string) => (await import("./trajectory")).recordedTrajectory(id))
        trajectory = await get(sessionID)
      } catch {
        trajectory = emptyTrajectory("failed", ms)
        traced = false
      }
      if (timedOut) trajectory = { ...trajectory, status: "failed" }
      trajectory = { ...trajectory, verifier: checks.pass }
      let accounting: Attempt["accounting"] = { costKnown: false, tokensKnown: false, source: "unavailable" }
      let children: Usage | undefined
      if (sessionID) {
        const cost = await exportCost(argv, sessionID, env)
        if (cost) {
          trajectory = { ...trajectory, cost_usd: cost.cost, tokens: cost.tokens }
          accounting = { costKnown: cost.costKnown, tokensKnown: cost.tokensKnown, source: "session_export" }
        }
        try {
          const get = opts.childUsageFor ?? (async (id: string) => (await import("./children")).childSessions(id).map((s) => s.usage))
          const list = await get(sessionID)
          children = sumUsage(list)
          accounting = { ...accounting, children: { sessions: list.length, costKnown: children.costKnown, tokensKnown: children.tokensKnown } }
        } catch {}
      }
      const graded = gradeAll(trajectory as any, c.graders as any)
      const { verdict, reason } = judge({
        graded: graded.pass && checks.pass, case: c, trajectory, accounting, guidance: opts.guidance,
        run: { started, cancelled: Boolean(opts.signal?.aborted), timedOut, session: sessionID !== undefined, traced, exit },
      })
      attempts.push({
        n,
        trajectory,
        checks,
        grades: graded.grades,
        pass: verdict === "pass",
        verdict,
        ...(reason ? { reason } : {}),
        cost_usd: trajectory.cost_usd + (children?.cost ?? 0),
        tokens: trajectory.tokens + (children?.tokens ?? 0),
        ms,
        events_path: eventsFile,
        accounting,
      })
    } finally {
      await fs.rm(base, { recursive: true, force: true }).catch(() => {})
    }
  }
  const pass = attempts.length === opts.k && passRule(c.pass_rule, attempts.map((a) => a.pass))
  return { attempts, pass }
}
