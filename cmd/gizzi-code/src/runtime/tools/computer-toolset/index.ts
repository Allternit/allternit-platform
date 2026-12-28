/**
 * The `computer`, `computer_v2` and `browser` tools: the Allternit computer
 * toolset (allternit.computer.v2's 17 pixel members + its 7 structured
 * members, allternit.browser.v1) for every model family.
 *
 * Each call goes to the one executor, allternit-api
 * `POST /api/v1/computers/:id/toolset`, which validates it against the
 * contract, checks the control lease and approvals, writes the audit row,
 * scales coordinates and dispatches. This module never scales coordinates.
 *
 * Target computer: GIZZI_COMPUTER_ID (default `this-device`).
 * See adapter.ts for which adapter each model gets.
 *
 * Agents wall (plan D8, step G2):
 * - every call carries `session_id` = the ROOT gizzi session (parentID walked
 *   up), so agents started inside Task / subtask sessions show in that chat;
 *   `run_id` stays the session that drives the calls;
 * - when one model turn has 2+ calls that may need approval, they are listed
 *   once (POST .../toolset/preflight) and the person answers ONE grouped
 *   prompt; each grouped call is then sent with `approval_grant` and the very
 *   same `input` object it was listed with (the grant is bound to its hash);
 * - `run_stopped` / `breaker_paused` end the turn's tool loop, no retry;
 *   after a stop, the person's NEXT message starts a new run generation
 *   (`<session>:g<n>`), so the chat can use the computer again while the
 *   stopped run stays refused for the rest of its turn;
 * - when the session that drove the calls goes idle, its runs are ended
 *   (POST /computer-agents/:run_id/end), best effort.
 */
import { Tool } from "@/runtime/tools/builtins/tool"
import { Log } from "@/shared/util/log"
import { CONTRACTS, type ToolsetName, type ToolsetResult } from "./contract.gen"
import { chooseAdapter, enabledMembers, enabledV2Members, mayNeedApproval, toolDescription, toolDescriptionV2, toolParameters, V2_STRUCTURED_MEMBERS, type ModelRef } from "./adapter"
import { httpExecutor, type ExecutorClient, type ExecutorReply, type ExecutorRequest, type PreflightAnswer, type PreflightReply } from "./executor-client"
import { BROWSER_STATE_CLOSE, BROWSER_STATE_OPEN } from "./anthropic-native"
import { PermissionNext } from "@/runtime/tools/guard/permission/next"
import { batchAsk, credentialAsk, credentialOf, loginApprovedInApp, watchNeedsYou, type Listener } from "./needs-you"
import { endAgentRun } from "./agents-client"
import { Bus } from "@/shared/bus"
import { SessionStatus } from "@/runtime/session/status"
import { MessageV2 } from "@/runtime/session/message-v2"

const log = Log.create({ service: "computer-toolset" })

/**
 * Permission class of an access ask (request_access, or an access_required
 * step). Always asks, in every mode: an app grant is the person's own act.
 */
export const COMPUTER_ACCESS_PERMISSION = "computer.access"
PermissionNext.ALWAYS_ASK.add(COMPUTER_ACCESS_PERMISSION)

const TIER_RANK: Record<string, number> = { read: 0, click: 1, full: 2 }

/** One app in an access ask (resolve_access entry plus the tier asked for). */
export interface AccessEntry {
  name: string
  bundle_id: string
  category?: string
  max_tier?: string
  tier: string
}

/** The `access` block the executor puts on access_required / request_access approval_required replies. */
interface AccessBlock {
  entries?: Array<Partial<AccessEntry>>
  reason?: string
  needed_tier?: string
  granted_tier?: string
  expires_in_secs?: number
}

function accessOf(body: unknown): AccessBlock | undefined {
  const access = (body as { access?: unknown } | undefined)?.access
  return access && typeof access === "object" ? (access as AccessBlock) : undefined
}

function textOf(body: ToolsetResult & { message?: string }): string {
  return (body.content ?? [])
    .filter((c) => c.type === "text")
    .map((c) => (c as { text: string }).text)
    .join("\n")
}

function accessSummary(entries: AccessEntry[]): string {
  return `Let the agent use ${entries.map((e) => `${e.name || e.bundle_id} (${e.tier})`).join(", ")}`
}

/** Model frame per session + toolset: the size of the last screenshot the model saw. */
const frames = new Map<string, { width: number; height: number }>()
/** Next call index per turn (assistant message). */
const callIndexes = new Map<string, number>()

export function targetComputer(): string {
  return process.env.GIZZI_COMPUTER_ID?.trim() || "this-device"
}

/**
 * The bot or platform agent this runtime runs as (the env the bot runner
 * sets), for the agent cursor badge. Plain gizzi sessions send neither and
 * the executor falls back to the computer's own bot.
 */
export function runningAgent(env: Record<string, string | undefined> = process.env): { agent_id?: string; agent_name?: string } {
  const agent_id = (env.ALLTERNIT_AGENT_ID || env.ALLTERNIT_BOT_ID)?.trim() || undefined
  const agent_name = (env.ALLTERNIT_AGENT_NAME || env.ALLTERNIT_BOT_NAME)?.trim().slice(0, 60) || undefined
  return { agent_id, agent_name }
}

function nextCallIndex(turn: string): number {
  const i = callIndexes.get(turn) ?? 0
  callIndexes.set(turn, i + 1)
  if (callIndexes.size > 500) callIndexes.delete(callIndexes.keys().next().value!)
  return i
}

type CallCtx = Pick<Tool.Context, "sessionID" | "messageID" | "abort" | "ask"> & Partial<Pick<Tool.Context, "messages" | "metadata">>

/**
 * The run was stopped (`run_stopped`) or agents are paused (`breaker_paused`).
 * A RejectedError, so the processor ends the turn's tool loop instead of
 * letting the model try again (the same path as a person's Deny).
 */
export class AgentHaltedError extends PermissionNext.RejectedError {
  constructor(
    readonly code: "run_stopped" | "breaker_paused",
    message: string,
  ) {
    super()
    this.message = message
  }
}

/** The plain message for a stop / pause answer, or undefined for any other reply. */
export function haltOf(status: number, body: { error?: string; message?: string; content?: Array<{ type: string; text?: string }> }): AgentHaltedError | undefined {
  if (status !== 409) return undefined
  if (body.error === "run_stopped") return new AgentHaltedError("run_stopped", "The agent was stopped.")
  if (body.error !== "breaker_paused") return undefined
  // The server text reads "Computer use is paused (<reason>). Stop now ...".
  const text = [...(body.content ?? []).map((c) => c.text ?? ""), body.message ?? ""].join(" ")
  const reason = /paused \(([^)]+)\)/.exec(text)?.[1]?.trim()
  return new AgentHaltedError(
    "breaker_paused",
    reason ? `Agents are paused: ${reason}. Resume from the Allternit app.` : "Agents are paused. Resume from the Allternit app.",
  )
}

/** Root gizzi session per session id (the parentID walk), so each call doesn't walk again. */
const roots = new Map<string, string>()

/**
 * The top session of the thread `sessionID` belongs to: agents started inside
 * a child session (Task tool, subtask) report the root, which is what the
 * chat pane filters on. Falls back to the session itself when the store
 * can't be read.
 */
export async function rootSession(sessionID: string): Promise<string> {
  const hit = roots.get(sessionID)
  if (hit) return hit
  const root = await import("@/runtime/integrations/question")
    .then(({ Question }) => Question.rootSessionID(sessionID))
    .catch(() => sessionID)
  roots.set(sessionID, root)
  if (roots.size > 500) roots.delete(roots.keys().next().value!)
  return root
}

/**
 * Run generation per session. The server refuses a stopped run_id for good,
 * so a stop moves the session to a new run on the person's next message:
 * generation 0 sends `run_id` = the session id, generation n sends
 * `<session>:g<n>`. `stoppedTurn` is the user message whose turn was stopped
 * (null while it is being looked up or can't be known: then the run stays
 * stopped). A pause never changes the generation: the run resumes as itself.
 * Not `:r<n>` or `:s<n>`: the server reads those as children of the run before
 * the colon (`computer_breaker::parent_of`) and refuses them once it is stopped.
 */
interface RunGeneration {
  gen: number
  stoppedTurn?: string | null
}
const generations = new Map<string, RunGeneration>()
const generationLoads = new Map<string, Promise<RunGeneration>>()

export function generationRunId(sessionID: string, gen: number): string {
  return gen === 0 ? sessionID : `${sessionID}:g${gen}`
}

function generationOf(sessionID: string, runId: string): number | undefined {
  if (runId === sessionID) return 0
  const rest = runId.startsWith(`${sessionID}:g`) ? runId.slice(sessionID.length + 2) : ""
  return /^\d+$/.test(rest) ? Number(rest) : undefined
}

/** The user message that started the turn this call belongs to. */
async function userTurnOf(ctx: CallCtx): Promise<string | undefined> {
  const listed = ctx.messages?.findLast((m) => m.info.role === "user")?.info.id
  if (listed) return listed
  const own = await MessageV2.get({ sessionID: ctx.sessionID, messageID: ctx.messageID }).catch(() => undefined)
  return own?.info.role === "assistant" ? own.info.parentID : undefined
}

/**
 * The first call of a session in this process: after a gizzi restart, carry
 * on from the chat's runs on the wall (highest `:g<n>`, plus one when that run
 * was stopped). Without the lookup (a fake executor) or when it fails: 0.
 */
function loadGeneration(sessionID: string, rootId: string, executor: ExecutorClient): Promise<RunGeneration> {
  const known = generations.get(sessionID)
  if (known) return Promise.resolve(known)
  let load = generationLoads.get(sessionID)
  if (!load) {
    load = (async () => {
      const rows = executor.sessionRuns ? await executor.sessionRuns(rootId).catch(() => []) : []
      let best = -1
      let status: string | undefined
      for (const r of rows) {
        const n = generationOf(sessionID, r.run_id)
        if (n !== undefined && n > best) {
          best = n
          status = r.status
        }
      }
      const g = generations.get(sessionID) ?? { gen: best < 0 ? 0 : status === "stopped" ? best + 1 : best }
      generations.set(sessionID, g)
      if (generations.size > 500) generations.delete(generations.keys().next().value!)
      generationLoads.delete(sessionID)
      return g
    })()
    generationLoads.set(sessionID, load)
  }
  return load
}

/** The run_id this call sends: a new generation once the person writes again after a stop. */
async function currentRunId(ctx: CallCtx, rootId: string, executor: ExecutorClient): Promise<string> {
  const g = await loadGeneration(ctx.sessionID, rootId, executor)
  if (g.stoppedTurn !== undefined) {
    const turn = await userTurnOf(ctx)
    // Re-read after the await: a sibling call may have moved on already.
    if (turn && g.stoppedTurn && turn !== g.stoppedTurn) {
      g.gen++
      g.stoppedTurn = undefined
    }
  }
  return generationRunId(ctx.sessionID, g.gen)
}

/** A call came back `run_stopped`: the session's current run stays stopped for the rest of this turn. */
async function noteStopped(ctx: CallCtx, runId: string | undefined) {
  const g = generations.get(ctx.sessionID)
  if (!g || !runId || generationRunId(ctx.sessionID, g.gen) !== runId || g.stoppedTurn !== undefined) return
  g.stoppedTurn = null
  const turn = await userTurnOf(ctx).catch(() => undefined)
  if (g.stoppedTurn === null && generationRunId(ctx.sessionID, g.gen) === runId) g.stoppedTurn = turn ?? null
}

/** Runs a session drove this turn: ended when that session goes idle. */
const driven = new Map<string, { runs: Set<string>; halted: Set<string>; abort: AbortSignal; off: () => void }>()

function trackRun(ctx: CallCtx, runId: string) {
  let d = driven.get(ctx.sessionID)
  if (!d) {
    let off: () => void
    try {
      off = Bus.subscribe(SessionStatus.Event.Status, (e) => {
        // After this publish finishes: unsubscribing inside Bus.publish's loop would skip the next subscriber.
        if (e.properties.sessionID === ctx.sessionID && e.properties.status.type === "idle") queueMicrotask(() => void endDrivenRuns(ctx.sessionID))
      })
    } catch {
      return // No instance (a bare test call): nothing to end.
    }
    d = { runs: new Set(), halted: new Set(), abort: ctx.abort, off }
    driven.set(ctx.sessionID, d)
  }
  d.abort = ctx.abort
  d.runs.add(runId)
}

function markHalted(sessionID: string, runId: string | undefined) {
  if (runId) driven.get(sessionID)?.halted.add(runId)
}

/**
 * The turn that drove these runs finished: mark each one done (or failed when
 * the turn was cancelled). A stopped or paused run is left as the server has
 * it. Best effort, short timeout, errors ignored.
 */
async function endDrivenRuns(sessionID: string) {
  const d = driven.get(sessionID)
  if (!d) return
  driven.delete(sessionID)
  d.off()
  const body = d.abort.aborted ? ({ status: "failed", reason: "The turn was cancelled." } as const) : ({ status: "done" } as const)
  await Promise.all(
    [...d.runs].filter((r) => !d.halted.has(r)).map((r) => endAgentRun(r, body, 3_000).catch(() => undefined)),
  )
}

/** One executor call; a stop / pause answer ends the turn (AgentHaltedError). */
async function send(deps: RunDeps, req: ExecutorRequest, ctx: CallCtx): Promise<ExecutorReply> {
  const reply = await deps.executor.run(deps.computerId, req, ctx.abort)
  const halt = haltOf(reply.status, reply.body)
  if (halt) {
    markHalted(ctx.sessionID, req.run_id)
    if (halt.code === "run_stopped") await noteStopped(ctx, req.run_id)
    log.info("toolset call halted", { member: req.member, error: halt.code })
    throw halt
  }
  return reply
}

/**
 * What a call learns from its turn's preflight:
 * - solo: send it as before (allowed, single, or no preflight happened);
 * - grant: the person approved the group; send with this `approval_grant`;
 * - refused: it would fail before any approval; its message is the result;
 * - fail: the group's prompt or approval failed (Deny, nobody to ask, stop).
 */
type GroupOutcome =
  | { kind: "solo" }
  | { kind: "grant"; approvalId: string; note?: string }
  | { kind: "refused"; error?: string; message: string }
  | { kind: "fail"; error: unknown }

interface GroupEntry {
  toolset: ToolsetName
  /** The exact request the call will send: its `input` object goes to preflight unchanged. */
  req: ExecutorRequest
  ctx: CallCtx
  settle(outcome: GroupOutcome): void
}

interface TurnGroup {
  entries: GroupEntry[]
  opened: number
  timer?: ReturnType<typeof setTimeout>
  /** Computer tool calls of this turn whose input is still streaming. */
  streaming: Set<string>
  off?: () => void
  closed: boolean
}

/** Quiet time after the last sibling joined (or finished streaming) before the group is listed. */
export const GROUP_QUIET_MS = 250
/** The longest a call waits for its siblings. */
export const GROUP_MAX_MS = 3_000
const COMPUTER_TOOLS = new Set(["computer", "computer_v2", "browser"])
const groups = new Map<string, TurnGroup>()

/**
 * Wait for this turn's sibling calls that may need approval, then list them
 * all in one preflight. The AI SDK starts each call as soon as its input has
 * streamed, so the group stays open while another computer call of the same
 * assistant message is still streaming, then for a short quiet window, capped
 * at GROUP_MAX_MS. One toolset per group, so the permission rules for that
 * toolset apply to its prompt.
 */
function joinTurnGroup(toolset: ToolsetName, req: ExecutorRequest, ctx: CallCtx, deps: RunDeps): Promise<GroupOutcome> {
  const key = [deps.computerId, req.run_id, req.turn_id, toolset].join("\n")
  let g = groups.get(key)
  if (!g || g.closed) {
    const group: TurnGroup = { entries: [], opened: Date.now(), streaming: new Set(), closed: false }
    g = group
    groups.set(key, group)
    const touch = () => !group.closed && armGroup(key, group, deps)
    const note = (part: MessageV2.Part) => {
      if (part.type !== "tool" || part.messageID !== ctx.messageID || !COMPUTER_TOOLS.has(part.tool)) return false
      if (part.state.status === "pending") group.streaming.add(part.callID)
      else group.streaming.delete(part.callID)
      return true
    }
    try {
      group.off = Bus.subscribe(MessageV2.Event.PartUpdated, (e) => note(e.properties.part) && touch())
      // A sibling that started streaming before this call got here.
      void MessageV2.parts(ctx.messageID)
        .then((parts) => parts.filter((p) => p.type === "tool" && p.state.status === "pending" && note(p)).length > 0 && touch())
        .catch(() => undefined)
    } catch {
      // No instance: the quiet window alone decides.
    }
  }
  const group = g
  return new Promise<GroupOutcome>((resolve) => {
    group.entries.push({ toolset, req, ctx, settle: resolve })
    armGroup(key, group, deps)
  })
}

function armGroup(key: string, g: TurnGroup, deps: RunDeps) {
  if (g.timer) clearTimeout(g.timer)
  const left = g.opened + GROUP_MAX_MS - Date.now()
  g.timer = setTimeout(
    () => {
      if (g.streaming.size > 0 && Date.now() < g.opened + GROUP_MAX_MS) return armGroup(key, g, deps)
      g.closed = true
      if (groups.get(key) === g) groups.delete(key)
      g.off?.()
      void settleGroup(g.entries, deps).catch((error) => g.entries.forEach((e) => e.settle({ kind: "fail", error })))
    },
    Math.max(0, Math.min(GROUP_QUIET_MS, left)),
  )
}

/** List the group (2+ calls) once, ask the person once, and tell each call what to do. */
async function settleGroup(entries: GroupEntry[], deps: RunDeps): Promise<void> {
  const solo = () => entries.forEach((e) => e.settle({ kind: "solo" }))
  if (entries.length < 2 || !deps.executor.preflight) return solo()
  const lead = entries[0]
  let reply: PreflightReply
  try {
    reply = await deps.executor.preflight(
      deps.computerId,
      {
        run_id: lead.req.run_id,
        turn_id: lead.req.turn_id,
        calls: entries.map((e) => ({
          toolset: e.req.toolset,
          member: e.req.member,
          // The same object the real call sends: no copy, no re-ordered keys.
          input: e.req.input,
          call_index: e.req.call_index,
          ...(e.req.model_frame ? { model_frame: e.req.model_frame } : {}),
          coordinate_space: e.req.coordinate_space,
        })),
      },
      lead.ctx.abort,
    )
  } catch (err) {
    log.info("preflight failed; calls ask one by one", { error: err instanceof Error ? err.message : String(err) })
    return solo()
  }
  const halt = haltOf(reply.status, reply.body)
  if (halt) {
    markHalted(lead.ctx.sessionID, lead.req.run_id)
    if (halt.code === "run_stopped") await noteStopped(lead.ctx, lead.req.run_id)
    return entries.forEach((e) => e.settle({ kind: "fail", error: halt }))
  }
  // 404: a runtime from before the route. Anything else odd: ask one by one, as before.
  if (reply.status !== 200 || !Array.isArray(reply.body.calls)) {
    if (reply.status !== 404) log.info("preflight answered oddly; calls ask one by one", { status: reply.status, error: reply.body.error })
    return solo()
  }
  const answers = new Map<number, PreflightAnswer>(reply.body.calls.map((a) => [a.index, a]))
  const grouped = entries.filter((_, i) => answers.get(i)?.status === "grouped" && answers.get(i)?.approval_id)
  const card = reply.body.approval
  const approvalId = card?.approval_id ?? answers.get(entries.indexOf(grouped[0]))?.approval_id
  let granted: { note?: string } | undefined
  let failure: unknown
  if (grouped.length && card && approvalId) {
    try {
      const { scope } = await batchAsk(
        { ...card, approval_id: approvalId },
        {
          permission: `computer_toolset.${lead.toolset}`,
          patterns: [...new Set(grouped.map((e) => `${e.toolset}.${e.req.member}`))],
          count: grouped.length,
          toolset: lead.toolset,
          computer: deps.computerId,
        },
        lead.ctx,
        deps.executor,
      )
      granted = await recordGroupApproval(approvalId, scope, grouped.length, lead.ctx, deps)
    } catch (err) {
      failure = err
    }
  }
  let noted = false
  entries.forEach((e, i) => {
    const a = answers.get(i)
    if (a?.status === "refused") {
      return e.settle({ kind: "refused", error: a.error, message: a.message || `${e.req.member} can't run (${a.error ?? "refused"}).` })
    }
    if (a?.status === "grouped" && a.approval_id) {
      if (failure !== undefined) return e.settle({ kind: "fail", error: failure })
      if (granted) {
        const note = !noted ? granted.note : undefined
        noted = true
        return e.settle({ kind: "grant", approvalId: a.approval_id, note })
      }
    }
    e.settle({ kind: "solo" })
  })
}

/**
 * Record the person's answer to a grouped prompt. "For this task" needs a
 * person's session on the server: a 403 (forbidden_caller / person_required)
 * approves the group once and says that For this task is set from the app.
 */
async function recordGroupApproval(
  approvalId: string,
  scope: "once" | "task",
  count: number,
  ctx: CallCtx,
  deps: RunDeps,
): Promise<{ note?: string }> {
  const fail = () => new Error(`The ${count} actions were approved here but the approval couldn't be recorded; they did not run.`)
  if (!deps.executor.approveWith) {
    if (!(await deps.executor.approve(approvalId, ctx.abort))) throw fail()
    return {}
  }
  let res = await deps.executor.approveWith(approvalId, scope, ctx.abort)
  let note = scope === "task" && res.ok && res.scope === "once" ? res.note : undefined
  if (!res.ok && scope === "task" && res.status === 403) {
    res = await deps.executor.approveWith(approvalId, "once", ctx.abort)
    note = `For this task can only be turned on from the Allternit app, so these ${count} actions were approved once.`
  }
  if (!res.ok) throw fail()
  return { note }
}

export interface ToolsetOutput {
  title: string
  output: string
  metadata: Record<string, unknown>
  attachments?: Array<{ type: "file"; mime: string; url: string; filename?: string }>
}

/** Turn an executor result into the tool output gizzi returns to the model. */
export function renderResult(toolset: ToolsetName, member: string, result: ToolsetResult): ToolsetOutput {
  const texts = result.content.filter((c) => c.type === "text").map((c) => (c as { text: string }).text)
  const images = result.content.filter((c) => c.type === "image") as Array<{ media_type: string; data: string }>
  if (result.browser_state) texts.push(`${BROWSER_STATE_OPEN}${JSON.stringify(result.browser_state)}${BROWSER_STATE_CLOSE}`)
  return {
    title: `${toolset} ${member}`,
    output: texts.join("\n") || (images.length ? "Screenshot taken." : "OK"),
    metadata: { toolset, member, screen: result.screen, truncated: false },
    attachments: images.map((img, i) => ({
      type: "file" as const,
      mime: img.media_type,
      url: `data:${img.media_type};base64,${img.data}`,
      filename: `${member}-${i + 1}.png`,
    })),
  }
}

export interface RunDeps {
  executor: ExecutorClient
  computerId: string
  grid: boolean
}

/**
 * One toolset call through the executor, including the approval round trips:
 * - access_required (the app in front holds a lower tier): one computer.access
 *   ask, request_access with that answer's grant, then the step once more;
 * - 409 approval_required asks the person (ctx.ask; request_access asks
 *   computer.access with its apps, tiers and reason), approves the grant and
 *   retries the same call once with it (`approval_grant`);
 * - tier_exceeded comes back as a clear error, with nothing asked.
 */
export async function runToolsetCall(
  toolset: ToolsetName,
  args: Record<string, unknown>,
  ctx: CallCtx,
  deps: RunDeps,
): Promise<ToolsetOutput> {
  // A person can be needed while the call waits inside the executor (a human
  // hand-off, a masked secret, a held block): watch this computer's events.
  // "Stop" ends the waiting call; "Re-run on my Mac" reruns it there.
  const rerouted = reroutes.get(ctx.sessionID)
  const computerId = rerouted?.computerId ?? deps.computerId
  const sessionId = await rootSession(ctx.sessionID)
  const run = rerouted
    ? { runId: rerouted.runId, sessionId, rerunOf: rerouted.rerunOf }
    : { runId: await currentRunId(ctx, sessionId, deps.executor), sessionId }
  let stop!: (err: Error) => void
  const stopped = new Promise<never>((_, reject) => (stop = reject))
  stopped.catch(() => {})
  const listener: Listener = { ctx, executor: deps.executor, botName: runningAgent().agent_name ?? "Your bot", stop, runId: run.runId }
  const release = watchNeedsYou(computerId, listener)
  try {
    let out: ToolsetOutput | undefined
    let failure: unknown
    try {
      out = await Promise.race([runToolsetCallInner(toolset, args, ctx, { ...deps, computerId }, run), stopped])
    } catch (err) {
      failure = err
    }
    if (listener.rerun) return await rerunOnTarget(toolset, args, ctx, deps, listener.rerun)
    if (failure) throw failure
    return out!
  } finally {
    release()
  }
}

/** Sessions whose run the person moved to their Mac after a block: later calls follow it. */
const reroutes = new Map<string, { computerId: string; runId: string; rerunOf: string }>()

/** "Re-run on my Mac": a new run on the target with `rerun_of` set to the blocked run. Starts fresh, no logins carried. */
async function rerunOnTarget(
  toolset: ToolsetName,
  args: Record<string, unknown>,
  ctx: CallCtx,
  deps: RunDeps,
  rerun: { computerId: string; fromRunId: string },
): Promise<ToolsetOutput> {
  const route = { computerId: rerun.computerId, runId: `${ctx.sessionID}:rerun:${Date.now().toString(36)}`, rerunOf: rerun.fromRunId }
  reroutes.set(ctx.sessionID, route)
  const run = { runId: route.runId, sessionId: await rootSession(ctx.sessionID), rerunOf: route.rerunOf }
  const out = await runToolsetCallInner(toolset, args, ctx, { ...deps, computerId: route.computerId }, run)
  return {
    ...out,
    output: `The blocked run was stopped and re-run on your Mac (${route.computerId}, run ${route.runId}); it starts fresh, with no logins carried over. Later steps go there too.\n${out.output}`,
  }
}

async function runToolsetCallInner(
  toolset: ToolsetName,
  args: Record<string, unknown>,
  ctx: CallCtx,
  deps: RunDeps,
  run: { runId: string; sessionId: string; rerunOf?: string },
): Promise<ToolsetOutput> {
  const { action, step, ...input } = args
  const member = String(action)
  for (const [k, v] of Object.entries(input)) if (v === undefined) delete input[k]
  const frameKey = `${ctx.sessionID}:${toolset}`
  const actor = runningAgent()
  const stepText = typeof step === "string" ? step.trim().slice(0, 120) : ""
  const req: ExecutorRequest = {
    toolset,
    member,
    input,
    run_id: run.runId,
    session_id: run.sessionId,
    ...(run.rerunOf ? { rerun_of: run.rerunOf } : {}),
    turn_id: ctx.messageID,
    call_index: nextCallIndex(`${ctx.messageID}:${toolset}`),
    model_frame: frames.get(frameKey),
    coordinate_space: deps.grid ? "normalized_1000" : "pixels",
    ...(actor.agent_id ? { agent_id: actor.agent_id } : {}),
    ...(actor.agent_name ? { agent_name: actor.agent_name } : {}),
    ...(stepText ? { step: stepText } : {}),
  }
  trackRun(ctx, run.runId)
  // A sibling of other approval-class calls in this turn: list them together
  // first, so the person answers one grouped prompt instead of N.
  let first = req
  let groupNote: string | undefined
  if (deps.executor.preflight && mayNeedApproval(toolset, member)) {
    const outcome = await joinTurnGroup(toolset, req, ctx, deps)
    if (outcome.kind === "fail") throw outcome.error
    if (outcome.kind === "refused") {
      return {
        title: `${toolset} ${member}`,
        output: outcome.message,
        metadata: { toolset, member, refused: true, error: outcome.error, truncated: false },
      }
    }
    if (outcome.kind === "grant") {
      // The same request object, `input` included: the grant is bound to its hash.
      first = { ...req, approval_grant: outcome.approvalId }
      groupNote = outcome.note
    }
  }
  let reply = await send(deps, first, ctx)
  // The app in front holds a lower tier than this step needs: ask the person
  // for that tier, record it with request_access, then run the step once more.
  if (reply.body.error === "access_required" && accessOf(reply.body)?.entries?.length) {
    await grantAccessFor(member, req.call_index, reply.body, stepText, ctx, deps, run)
    reply = await send(deps, first, ctx)
  }
  const cred = (reply.status === 409 || reply.status === 403) && reply.body.approval_id ? credentialOf(reply.body) : undefined
  let approveScope: "run" | undefined
  if (cred && reply.body.approval_id) {
    // A login fill: Approve / Allow for this run / Deny, then the call once more.
    const decision = await credentialAsk(cred, reply.body.approval_id, { toolset, member, computer: deps.computerId }, ctx, deps.executor)
    approveScope = decision.approved ? decision.scope : undefined
  }
  if ((reply.status === 409 || (cred && reply.status === 403)) && (reply.body.error === "approval_required" || cred) && reply.body.approval_id) {
    const access = member === "request_access" ? accessOf(reply.body) : undefined
    if (cred) {
      // Already asked above.
    } else if (access) {
      // request_access: the card shows the apps, tiers and reason.
      const entries = accessEntries(access)
      await ctx.ask({
        permission: COMPUTER_ACCESS_PERMISSION,
        patterns: entries.map((e) => `${e.bundle_id}:${e.tier}`),
        always: [],
        metadata: {
          summary: accessSummary(entries),
          toolset,
          member,
          computer: deps.computerId,
          access: { entries, reason: access.reason ?? "", expires_in_secs: access.expires_in_secs },
        },
      })
    } else {
      await ctx.ask({
        permission: `computer_toolset.${toolset}`,
        patterns: [`${toolset}.${member}`],
        always: [],
        metadata: { toolset, member, input, risk: reply.body.risk, computer: deps.computerId },
      })
    }
    const approved =
      (await deps.executor.approve(reply.body.approval_id, ctx.abort, approveScope)) ||
      (cred !== undefined && (await loginApprovedInApp(cred, reply.body.approval_id, ctx, deps.executor)))
    if (!approved && cred) {
      throw new Error(`The ${cred.name} login on ${cred.domain} was not approved in the signed-in Allternit app, so nothing was filled.`)
    }
    if (!approved) {
      throw new Error(`${member} was approved here but the approval couldn't be recorded; it did not run.`)
    }
    reply = await send(deps, { ...req, approval_grant: reply.body.approval_id }, ctx)
  }
  const body = reply.body
  if (body.screen?.frame_width && body.screen?.frame_height) {
    frames.set(frameKey, { width: body.screen.frame_width, height: body.screen.frame_height })
  }
  if (body.is_error || reply.status >= 400) {
    const message = textOf(body)
    log.info("toolset call failed", { toolset, member, status: reply.status, error: body.error })
    if (body.error === "tier_exceeded") throw new Error(tierExceeded(message))
    throw new Error(message || body.message || `${member} failed (HTTP ${reply.status})`)
  }
  const out = renderResult(toolset, member, body)
  return groupNote ? { ...out, output: `${groupNote}\n${out.output}` } : out
}

function tierExceeded(message: string): string {
  return [
    `tier_exceeded: ${message || "An app was asked for a tier above its ceiling."}`,
    "Nothing was granted and the person was not asked. Call resolve_access to see each app's max_tier and ask for that tier or less; for a step that needs more, ask the person to do it.",
  ].join(" ")
}

function accessEntries(access: AccessBlock, tier?: string): AccessEntry[] {
  return (access.entries ?? [])
    .filter((e) => typeof e.bundle_id === "string" && e.bundle_id)
    .map((e) => ({
      name: e.name || e.bundle_id!,
      bundle_id: e.bundle_id!,
      ...(e.category ? { category: e.category } : {}),
      ...(e.max_tier ? { max_tier: e.max_tier } : {}),
      tier: tier ?? e.tier ?? "read",
    }))
}

/**
 * The access round trip for a step refused with access_required: one ask
 * (computer.access, the app and the tier the step needs), then request_access
 * on the person's behalf (its own approval is recorded from that same answer)
 * so the grant exists in the executor's session. A tier above the app's
 * ceiling never asks: the step's own message says why it can't run.
 */
async function grantAccessFor(
  member: string,
  callIndex: number | undefined,
  body: ToolsetResult & { message?: string },
  stepText: string,
  ctx: CallCtx,
  deps: RunDeps,
  run: { runId: string; sessionId: string },
): Promise<void> {
  const access = accessOf(body)!
  const needed = access.needed_tier ?? "click"
  const entries = accessEntries(access, needed)
  const message = textOf(body)
  const over = entries.find((e) => e.max_tier !== undefined && (TIER_RANK[needed] ?? 2) > (TIER_RANK[e.max_tier] ?? 0))
  if (!entries.length || over) throw new Error(message || `${member} needs ${needed} access, above what this app can be granted. It did not run.`)
  const reason = (stepText || `${member} needs ${needed} access`).slice(0, 200)
  await ctx.ask({
    permission: COMPUTER_ACCESS_PERMISSION,
    patterns: entries.map((e) => `${e.bundle_id}:${e.tier}`),
    always: [],
    metadata: {
      summary: accessSummary(entries),
      toolset: "computer",
      member,
      computer: deps.computerId,
      access: { entries, reason, needed_tier: needed, granted_tier: access.granted_tier, expires_in_secs: access.expires_in_secs },
    },
  })
  const request: ExecutorRequest = {
    toolset: "computer",
    member: "request_access",
    input: { entries: entries.map((e) => ({ bundle_id: e.bundle_id, tier: e.tier })), reason },
    run_id: run.runId,
    session_id: run.sessionId,
    turn_id: ctx.messageID,
    // The step's own index: the executor halts a turn's later calls after a
    // failed one, and this request stands in for the refused step.
    call_index: callIndex,
    coordinate_space: "pixels",
  }
  let reply = await send(deps, request, ctx)
  if (reply.status === 409 && reply.body.error === "approval_required" && reply.body.approval_id) {
    if (!(await deps.executor.approve(reply.body.approval_id, ctx.abort))) {
      throw new Error(`Access was approved here but the approval couldn't be recorded; ${member} did not run.`)
    }
    reply = await send(deps, { ...request, approval_grant: reply.body.approval_id }, ctx)
  }
  if (reply.body.is_error || reply.status >= 400) {
    const why = textOf(reply.body)
    if (reply.body.error === "tier_exceeded") throw new Error(tierExceeded(why))
    throw new Error(`Access for ${member} couldn't be granted: ${why || reply.body.message || `HTTP ${reply.status}`}. It did not run.`)
  }
}

/** Members the target actually runs (executor schema), cached for 5 minutes. */
const schemaCache = new Map<string, { at: number; enabled?: Set<string> }>()
async function targetMembers(toolset: ToolsetName, computerId: string): Promise<Set<string> | undefined> {
  const key = `${computerId}:${toolset}`
  const hit = schemaCache.get(key)
  if (hit && Date.now() - hit.at < 5 * 60_000) return hit.enabled
  const schema = await httpExecutor.schema(computerId, toolset, AbortSignal.timeout(3_000)).catch(() => undefined)
  const enabled = schema?.members?.length ? new Set<string>(schema.members.filter((m) => m.enabled).map((m) => m.name as string)) : undefined
  // An empty set (target offline) falls back to the contract defaults so the
  // model still gets a clear per-call error instead of a missing tool.
  const usable = enabled && enabled.size > 0 ? enabled : undefined
  schemaCache.set(key, { at: Date.now(), enabled: usable })
  return usable
}

function defineToolset(toolset: ToolsetName) {
  return Tool.define(toolset, async (init?: Tool.InitContext) => {
    const choice = chooseAdapter(init?.model as ModelRef | undefined)
    const members = enabledMembers(toolset, await targetMembers(toolset, targetComputer()))
    const parameters = toolParameters(toolset, members)
    return {
      description: toolDescription(toolset, choice, members),
      parameters,
      async execute(args: Record<string, unknown>, ctx: Tool.Context) {
        return runToolsetCall(toolset, args, ctx, { executor: httpExecutor, computerId: targetComputer(), grid: choice.grid })
      },
    }
  })
}

/**
 * The v2 structured members as their own function tool, for every model
 * family: Claude gets this next to its native toolset (the wire hook only
 * rewrites the `computer` tool's v1 marker, so this stays a plain function
 * tool); OpenAI, Gemini and everyone else get it next to `computer`.
 */
function defineV2Toolset() {
  return Tool.define("computer_v2", async () => {
    const members = enabledV2Members(await targetMembers("computer", targetComputer()))
    return {
      description: toolDescriptionV2(members),
      parameters: toolParameters("computer", members),
      async execute(args: Record<string, unknown>, ctx: Tool.Context) {
        // The executor's contract is "computer"; v2 members are members of it.
        return runToolsetCall("computer", args, ctx, { executor: httpExecutor, computerId: targetComputer(), grid: false })
      },
    }
  })
}

/** `computer`: a computer's screen, mouse and keyboard (17 pixel members). */
export const ComputerToolsetTool = defineToolset("computer")
/** `computer_v2`: the structured driver-backed members (read_ui, act, run_batch, verify, request_human, use_credential, run_subtask). */
export const ComputerV2ToolsetTool = defineV2Toolset()
/** `browser`: a browser session (31 members; executor reports which run). */
export const BrowserToolsetTool = defineToolset("browser")

export const TOOLSET_MEMBER_COUNTS = {
  computer: CONTRACTS.computer.members.length,
  computer_v2: V2_STRUCTURED_MEMBERS.length,
  browser: CONTRACTS.browser.members.length,
}
