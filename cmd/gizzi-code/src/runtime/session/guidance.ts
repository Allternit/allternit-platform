import z from "zod/v4"
import { Storage } from "./storage/storage"
import { Lock } from "@/shared/util/lock"
import { SessionStatus } from "./status"
import { SessionTrace } from "./trace"

/** Durable selection; the execution profile is pinned before the first native turn. */
export namespace Guidance {
  export const Mode = z.enum(["full", "lean", "auto"])
  export type Mode = z.infer<typeof Mode>
  export const State = z.object({
    version: z.literal(1), requested: Mode, effective: z.enum(["full", "lean"]),
    status: z.enum(["active", "pending", "unsupported"]),
    revision: z.number().int().nonnegative(), reason: z.string(),
    context: z.enum(["fresh", "retained", "external"]), pending: Mode.optional(),
    nextAction: z.enum(["new_session", "wait", "native_session"]).optional(),
    actualHarness: z.string().optional(),
    evaluationID: z.string().optional(),
  }).meta({ ref: "GuidanceStateV1" })
  export type State = z.infer<typeof State>
  export const Patch = z.object({ mode: Mode, expectedRevision: z.number().int().nonnegative().optional() })
  const Record = z.object({ state: State, started: z.boolean(), profile: z.enum(["full", "lean"]), autoResolved: z.enum(["full", "lean"]).optional(), actualNative: z.boolean().optional() })
  type Record = z.infer<typeof Record>
  export class Conflict extends Error {
    constructor(readonly state: State) { super("Stale Guidance revision") }
  }
  export function initial(mode: Mode = "full"): State {
    return { version: 1, requested: mode, effective: mode === "lean" ? "lean" : "full", status: "active",
      revision: 0, reason: mode === "auto" ? "no_evaluation_evidence" : "selected", context: "fresh" }
  }
  // Auto has no implicit provider/model allowlist; only configured exact evidence can select Lean.
  export function transition(record: Record, mode: Mode, busy: boolean): Record {
    const target = mode === "auto" ? record.autoResolved ?? "full" : mode
    const changed = record.started && target !== record.profile
    const state: State = { ...initial(mode), revision: record.state.revision + 1,
      effective: record.started ? record.profile : target,
      context: record.started ? "retained" : "fresh" }
    if (mode === "auto" && target === "lean") {
      state.reason = "evaluation_evidence"
      state.evaluationID = record.state.evaluationID
    }
    if (changed || busy) {
      state.status = "pending"
      state.pending = mode
      state.reason = busy ? "turn_in_progress" : "new_session_required"
      state.nextAction = busy ? "wait" : "new_session"
    }
    return { ...record, state, profile: record.started ? record.profile : target }
  }
  async function session(id: string) {
    const { Session } = await import("./index")
    return Session.get(id)
  }
  async function read(id: string): Promise<Record> {
    try { return Record.parse(await Storage.read(["session_guidance", id])) }
    catch (error) {
      if (!(error instanceof Storage.NotFoundError)) throw error
      const { Session } = await import("./index")
      const retained = (await Session.messages({ sessionID: id })).some((m) => m.info.role === "assistant")
      return { state: { ...initial(), context: retained ? "retained" : "fresh" }, started: retained, profile: "full" }
    }
  }
  function external(info: Awaited<ReturnType<typeof session>>) {
    if (info.harness?.mode === "subprocess") return "subprocess"
    const native = new Set(["gizzi", "gizzi-code", "gizzi-cli", "gizzi-tui", "allternit"])
    if (info.sourceRef && !native.has(info.sourceRef.harness)) return info.sourceRef.harness
  }
  async function write(id: string, record: Record) {
    record = Record.parse(record)
    await Storage.write(["session_guidance", id], record)
    SessionTrace.append({ sessionID: id, kind: "guidance.updated", data: record.state })
    return record.state
  }
  function settle(record: Record): Record {
    if (record.state.status !== "pending" || record.state.reason !== "turn_in_progress") return record
    // No live-prefix codec is proven. A different profile stays explicitly pending.
    return transition(record, record.state.requested, false)
  }
  function unsupported(record: Record, harness: string): Record {
    const changed = record.state.status !== "unsupported" || record.state.actualHarness !== harness
    return { ...record, actualNative: false, state: { ...record.state, revision: record.state.revision + (changed ? 1 : 0), status: "unsupported", context: "external",
      reason: "external_harness_owns_context", actualHarness: harness, nextAction: "native_session" } }
  }
  export async function get(id: string): Promise<State> {
    using _ = await Lock.write(`guidance:${id}`)
    const info = await session(id)
    let record = await read(id)
    const harness = record.actualNative ? undefined : external(info)
    if (harness) record = unsupported(record, harness)
    else if (SessionStatus.get(id).type === "idle") record = settle(record)
    return writeIfChanged(id, record)
  }
  // Persist default/settled records too: restart cannot forget the profile pin.
  async function writeIfChanged(id: string, record: Record) {
    let previous: Record | undefined
    try { previous = Record.parse(await Storage.read(["session_guidance", id])) }
    catch (error) { if (!(error instanceof Storage.NotFoundError)) throw error }
    if (!previous || JSON.stringify(previous.state) !== JSON.stringify(record.state)) return write(id, record)
    await Storage.write(["session_guidance", id], Record.parse(record))
    return State.parse(record.state)
  }
  export async function patch(id: string, input: z.infer<typeof Patch>): Promise<State> {
    input = Patch.parse(input)
    using _ = await Lock.write(`guidance:${id}`)
    const info = await session(id)
    const previous = await read(id)
    if (input.expectedRevision !== undefined && previous.state.revision !== input.expectedRevision) throw new Conflict(previous.state)
    let next = transition(previous, input.mode, SessionStatus.get(id).type !== "idle")
    const harness = next.actualNative ? undefined : external(info)
    if (harness) next = unsupported(next, harness)
    return write(id, next)
  }
  /** Called once the turn owns its abort controller, before resolving any prompts/tools. */
  export const Evaluation = z.object({ version: z.literal(1), id: z.string().min(1),
    providerID: z.string().min(1), modelID: z.string().min(1), task: z.string().min(1),
    environment: z.string().min(1), profile: z.literal("lean") })
  export type EvaluationContext = { providerID: string; modelID: string; task: string; environment: string }
  export function resolveAuto(evidence: z.infer<typeof Evaluation>[], context?: EvaluationContext) {
    return context ? evidence.find((e) => e.version === 1 && e.providerID === context.providerID && e.modelID === context.modelID && e.task === context.task && e.environment === context.environment) : undefined
  }
  export async function begin(id: string, context?: EvaluationContext): Promise<State> {
    using _ = await Lock.write(`guidance:${id}`)
    const info = await session(id)
    let record = settle(await read(id))
    const before = JSON.stringify(record.state)
    if (record.started && record.state.requested === "auto" && record.profile === "lean" && context) {
      const { Config } = await import("@/runtime/context/config/config")
      const evidence = resolveAuto((await Config.get()).guidance?.autoEvidence ?? [], context)
      if (!evidence) {
        record.state = { ...record.state, status: "pending", pending: "auto", reason: "auto_evidence_context_changed", nextAction: "new_session", context: "retained", revision: record.state.revision + 1 }
        return write(id, record)
      }
    }
    if (!record.started && record.state.requested === "auto") {
      const { Config } = await import("@/runtime/context/config/config")
      const evidence = resolveAuto((await Config.get()).guidance?.autoEvidence ?? [], context)
      record.autoResolved = evidence ? "lean" : "full"
      record.profile = record.autoResolved
      record.state = { ...record.state, effective: record.profile,
        reason: evidence ? "evaluation_evidence" : "no_evaluation_evidence", evaluationID: evidence?.id }
    }
    if (JSON.stringify(record.state) !== before) record.state.revision += 1
    const harness = record.actualNative ? undefined : external(info)
    if (harness) record = unsupported(record, harness)
    record.started = true
    return writeIfChanged(id, record)
  }
  export async function reportExternal(id: string, harness: string) {
    using _ = await Lock.write(`guidance:${id}`)
    await session(id)
    return write(id, unsupported(await read(id), harness))
  }
  /** The resolved execution adapter, rather than stale session metadata, owns this diagnostic. */
  export async function reportNative(id: string, executingProfile: "full" | "lean" = "full") {
    using _ = await Lock.write(`guidance:${id}`)
    await session(id)
    let record = await read(id)
    if (record.state.status === "unsupported" && record.state.context === "external") {
      // This turn was already assembled before the actual adapter was known.
      // Report what it executes; do not relabel Full tools as active Lean.
      record.profile = executingProfile
      record.started = true
      record = transition(record, record.state.requested, false)
    }
    record.actualNative = true
    return writeIfChanged(id, record)
  }
  export async function initialize(id: string, mode: Mode) { return patch(id, { mode }) }
  /** A fork copies history, so it copies the executed profile and selection, never fresh claims. */
  export async function fork(from: string, to: string) {
    using _ = await Lock.write(`guidance:${from}`)
    using _target = await Lock.write(`guidance:${to}`)
    const record = await read(from)
    record.started = true
    record.state = { ...record.state, revision: 0, context: "retained" }
    await write(to, record)
  }
  export async function remove(id: string) {
    using _ = await Lock.write(`guidance:${id}`)
    await Storage.remove(["session_guidance", id])
  }
  export const leanHeader = "You are a task assistant. Use bash for shell, text and file work. Follow the user's instructions and project rules. Existing permissions, sandbox, approvals and budgets apply. Report unsupported capabilities honestly."
  export const bashDescription = "Execute shell commands and text/file tools in the session environment. Existing permissions, sandbox, approvals, cancellation and deadlines apply."
}
