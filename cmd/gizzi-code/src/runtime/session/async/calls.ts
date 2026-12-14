/**
 * AsyncCalls: the registry of async tool calls (handoffs/async-tools-2026-12-10
 * PLAN.md S5; DD1, DD4, DD5, C1, C5; Eoj's pick E-1).
 *
 * A tool call becomes async when one of the DD5 policies applies:
 * - `explicit`: the tool asks for it (`run_in_background`), through `detach`.
 * - `auto`: an eligible tool has not finished after `autoAfterSeconds`.
 * - `always`: the tool always runs async (MCP Tasks), through `detach`.
 *
 * The model then gets a short running first result that names the work
 * (`ref`, which is the id of the call's BackgroundTask row, kind `tool`) and
 * says that the work is still running. The work keeps going on its own
 * AbortController, so the chat's Stop ends the turn but not the call (E-1);
 * the call ends on its own result, its deadline, or `cancel` / `cancelAll`.
 *
 * Everything the call does after that is written to its ToolPart (C1):
 * progress as running results (only output not recorded yet, batched), and
 * one final result. `state.status` stays `running` until the final result
 * (DD1). Every change publishes `tool.async.updated` (C5) and wakes
 * `nextChange` / `onChange` listeners (the S9 wait hold, S10 loop).
 *
 * Sending results to the model (placement, `sent`, merging unsent progress)
 * is S3a's; this module only records them.
 */
import { AsyncToolsContract } from "@/shared/async-tools/contract"
import { AsyncToolsText } from "@/shared/async-tools/text"
import { MessageV2 } from "@/runtime/session/message-v2"
import { Session } from "@/runtime/session"
import { BackgroundTask } from "@/runtime/session/background-task"
import { Bus } from "@/shared/bus"
import { Database, and, eq, sql } from "@/runtime/session/storage/db"
import { PartTable } from "@/runtime/session/session.sql"
import { Identifier } from "@/shared/id/id"
import { Instance } from "@/runtime/context/project/instance"
import { Log } from "@/shared/util/log"

export namespace AsyncCalls {
  const log = Log.create({ service: "session.async-calls" })

  export type Policy = AsyncToolsContract.Policy
  export type Config = AsyncToolsContract.Config

  /** BackgroundTask kind of an async call's row (DD4). */
  export const KIND = BackgroundTask.TOOL_KIND

  /**
   * Tools that never run async (DD5). The wait tool; StructuredOutput; tools
   * that ask the user or switch modes; Anthropic-schema tools (the computer
   * and browser toolsets go native on Claude); tools whose results can carry
   * `tool_reference` blocks (tool search); and tools that are waits or the
   * status/stop tools of running work. McpScript inner calls are excluded by
   * `markInner`, not by name.
   */
  export const NEVER_ASYNC: ReadonlySet<string> = new Set([
    AsyncToolsContract.WAIT_TOOL_NAME,
    "StructuredOutput",
    "invalid",
    "question",
    "ask_user_question",
    "ask_user_later",
    "request_user_input",
    "request_user_input_async",
    "send_user_message",
    "send_user_message_async",
    "plan_enter",
    "plan_exit",
    "computer",
    "browser",
    "tool_search",
    "connector_search",
    "task_output",
    "task_stop",
    "wait_agents",
    "thread_wait",
  ])

  /** Unsent progress is recorded at most this often (spec: batch between requests). */
  export const PROGRESS_FLUSH_MS = 2_000
  /** Ended calls stay known this long, so late output is dropped, not written. */
  const ENDED_TTL_MS = 10 * 60_000

  // ---------------------------------------------------------------------------
  // Clock (tests swap in a fake one; the store stays real)
  // ---------------------------------------------------------------------------

  export interface Clock {
    now(): number
    setTimeout(fn: () => void, ms: number): unknown
    clearTimeout(handle: unknown): void
  }
  const realClock: Clock = {
    now: () => Date.now(),
    setTimeout: (fn, ms) => setTimeout(fn, ms),
    clearTimeout: (handle) => clearTimeout(handle as ReturnType<typeof setTimeout>),
  }
  let clock: Clock = realClock
  /** Use `fake` for timers and timestamps; no argument restores the real clock. */
  export function useClock(fake?: Clock): void {
    clock = fake ?? realClock
  }

  // ---------------------------------------------------------------------------
  // Registry state
  // ---------------------------------------------------------------------------

  type Stage = "foreground" | "switching" | "async" | "ended"

  /** What a tool's execute returns (Tool.ExecuteResult / the MCP wrapper's shape). */
  export type Output = {
    title?: string
    metadata?: Record<string, unknown>
    output?: unknown
    attachments?: unknown[]
    [key: string]: unknown
  }

  type Entry = {
    sessionID: string
    messageID: string
    callID: string
    tool: string
    inputKey: string
    args: Record<string, unknown>
    stage: Stage
    /** Set once the call went async. */
    switched: boolean
    policy?: Policy
    ref?: string
    partID?: string
    async?: MessageV2.ToolAsync
    startedAt: number
    asyncAt?: number
    endedAt?: number
    settling?: boolean
    deadline?: number
    timeoutMs?: number
    config: Config
    autoEligible: boolean
    asking: number
    autoDue: boolean
    controller: AbortController
    kill?: () => void | Promise<void>
    childSessionID?: string
    firstText?: string
    settleWith: "return" | "handle"
    timers: { auto?: unknown; deadline?: unknown; flush?: unknown }
    // Progress. `snapshot` sources (ctx.metadata.output) report all output so
    // far; `append` sources report new text only.
    lastSnapshot: string
    recordedSnapshot: string
    appendBuffer: string
    /** All append-mode text recorded so far (capped), so the final result repeats none of it. */
    recordedAppend: string
    rowOutput: string
    lastTitle?: string
    lastMetadata?: Record<string, unknown>
    /** Serializes this call's writes. */
    queue: Promise<void>
    /** Resolves the AI SDK execute with the running first result. */
    answerFirst?: (output: Output) => void
    /** Handle-mode settle while still in the foreground (no switch happened). */
    foregroundSettle?: { resolve: (o: Output) => void; reject: (e: unknown) => void }
  }

  const state = Instance.state(() => ({
    sessions: new Map<string, Map<string, Entry>>(),
    listeners: new Map<string, Set<(event: AsyncToolsContract.ToolAsyncUpdated) => void>>(),
    recovered: new Set<string>(),
    recovering: new Map<string, Promise<number>>(),
    writeErrors: new Map<string, Set<(error: Error) => void>>(),
  }))

  function calls(sessionID: string): Map<string, Entry> {
    const s = state().sessions
    let map = s.get(sessionID)
    if (!map) {
      map = new Map()
      s.set(sessionID, map)
    }
    return map
  }

  function entry(sessionID: string, callID: string): Entry | undefined {
    return state().sessions.get(sessionID)?.get(callID)
  }

  function prune(sessionID: string) {
    const map = state().sessions.get(sessionID)
    if (!map) return
    const now = clock.now()
    for (const [id, e] of map) if (e.stage === "ended" && e.endedAt !== undefined && now - e.endedAt > ENDED_TTL_MS) map.delete(id)
  }

  // Options objects of calls made from inside a script (McpScript Code Mode,
  // the lean guidance bridge): never async (DD5, programmatic tool calling).
  const inner = new WeakSet<object>()
  /** Marks a call's options as an inner (script) call; `run` passes it straight through. */
  export function markInner<T extends object>(options: T): T {
    inner.add(options)
    return options
  }
  export function isInner(options: object | undefined): boolean {
    return options !== undefined && inner.has(options)
  }

  // ---------------------------------------------------------------------------
  // Text
  // ---------------------------------------------------------------------------

  /** The running first result: short, names the work, says it is still running, no tool output. */
  export function firstText(ref: string, tool: string): string {
    return `Started ${ref}. The ${tool} call is still running; its result will arrive later.`
  }

  function progressText(ref: string, output: string): string {
    return `${ref} is still running. New output:\n${output}`
  }

  /** A failed result that ends a call early (manage-async-tool-calls "End a call early"). */
  export function stoppedText(ref: string, reason: string, unsent?: string): string {
    const lines = [`${ref}: ${reason}`]
    if (unsent && unsent.trim()) lines.push(unsent)
    lines.push(AsyncToolsText.stoppedUnknownOutcome)
    return lines.join("\n")
  }

  function canonical(value: unknown): string {
    if (value === undefined) return "undefined"
    if (value === null || typeof value !== "object") return JSON.stringify(value) ?? String(value)
    if (Array.isArray(value)) return `[${value.map(canonical).join(",")}]`
    return `{${Object.entries(value as Record<string, unknown>)
      .sort(([a], [b]) => a.localeCompare(b))
      .map(([k, v]) => `${JSON.stringify(k)}:${canonical(v)}`)
      .join(",")}}`
  }

  // ---------------------------------------------------------------------------
  // Part store (real store; read and write in one tick so writers don't interleave)
  // ---------------------------------------------------------------------------

  function readPart(partID: string): MessageV2.ToolPart | undefined {
    const row = Database.use((db) => db.select().from(PartTable).where(eq(PartTable.id, partID)).get())
    if (!row) return undefined
    const part = { ...row.data, id: row.id, sessionID: row.session_id, messageID: row.message_id } as MessageV2.Part
    return part.type === "tool" ? part : undefined
  }

  function findPart(messageID: string, callID: string): MessageV2.ToolPart | undefined {
    const rows = Database.use((db) => db.select().from(PartTable).where(eq(PartTable.message_id, messageID)).all())
    for (const row of rows) {
      const part = { ...row.data, id: row.id, sessionID: row.session_id, messageID: row.message_id } as MessageV2.Part
      if (part.type === "tool" && part.callID === callID) return part
    }
    return undefined
  }

  /**
   * Read the tool part, apply `change`, write it, publish PartUpdated. For
   * other writers of `async` (S3a sets `results[].sent`): use this so a
   * concurrent registry write is not lost.
   */
  export async function mutatePart(
    partID: string,
    change: (part: MessageV2.ToolPart) => MessageV2.ToolPart | undefined,
  ): Promise<MessageV2.ToolPart | undefined> {
    const current = readPart(partID)
    if (!current) return undefined
    const next = change(current)
    if (!next) return current
    const written = (await Session.updatePart(next)) as MessageV2.ToolPart
    Bus.publish(MessageV2.Event.PartUpdated, { part: written })
    return written
  }

  function enqueue(e: Entry, job: () => Promise<void>): Promise<void> {
    const next = e.queue.then(job).catch((error) => {
      log.error("async call update failed", { callID: e.callID, error })
    }).finally(() => {
      if (!e.settling) return
      // A missing part or failed write must not strand a turn waiting for an
      // event that can no longer arrive. Retry recovery on the next read.
      e.settling = false
      state().recovered.delete(e.sessionID)
      const error = new Error("Could not save background job result")
      for (const fail of [...(state().writeErrors.get(e.sessionID) ?? [])]) fail(error)
    })
    e.queue = next
    return next
  }

  function notify(event: AsyncToolsContract.ToolAsyncUpdated) {
    Bus.publish(MessageV2.Event.ToolAsyncUpdated, event)
    const set = state().listeners.get(event.sessionID)
    if (set) for (const cb of [...set]) {
      try {
        cb(event)
      } catch (error) {
        log.warn("async call listener failed", { error })
      }
    }
  }

  function publishFor(
    part: MessageV2.ToolPart,
    result?: MessageV2.ToolAsyncResult,
  ): void {
    const a = part.async
    if (!a) return
    notify({
      sessionID: part.sessionID,
      messageID: part.messageID,
      partID: part.id,
      callID: part.callID,
      tool: part.tool,
      ref: a.ref,
      phase: a.phase,
      ...(result ? { result: { seq: result.seq, status: result.status, output: result.output } } : {}),
      ...(a.phase !== "running" && a.ended ? { ended: a.ended } : {}),
    })
  }

  function nextSeq(a: MessageV2.ToolAsync): number {
    return a.results.reduce((max, r) => Math.max(max, r.seq), 0) + 1
  }

  // ---------------------------------------------------------------------------
  // Running a call
  // ---------------------------------------------------------------------------

  export type RunInput<T extends Output> = {
    sessionID: string
    messageID: string
    callID: string
    tool: string
    args: Record<string, unknown>
    /** The turn's abort signal (AI SDK options.abortSignal). */
    turnAbort?: AbortSignal
    /** Resolved C9 config for this agent. */
    config: Config
    /** False when the model's async mode is `off`. */
    enabled: boolean
    /** An inner (script) call: run as is (`markInner`). */
    inner?: boolean
    /** The tool's own time limit in ms, if any; the deadline is the earlier of this and maxCallMinutes. */
    timeoutMs?: number
    /** Runs the tool. `signal` is the call's own signal: use it for ctx.abort. */
    execute: (signal: AbortSignal) => Promise<T>
  }

  /** True when `tool` may run async at all (DD5 exclusion list). */
  export function eligible(tool: string): boolean {
    return !NEVER_ASYNC.has(tool)
  }

  /**
   * Wraps one tool execution with the DD5 policies. Returns the tool's own
   * result when it finishes in the foreground, or the running first result
   * when the call goes async (auto timer, or `detach` from inside the tool).
   * A repeat call (same tool and input) while one is running returns the
   * existing ref and does not start the work again.
   */
  export async function run<T extends Output>(input: RunInput<T>): Promise<T> {
    const turnSignal = input.turnAbort ?? new AbortController().signal
    if (input.inner || !input.enabled || !eligible(input.tool) || !input.callID) return input.execute(turnSignal)

    prune(input.sessionID)
    const inputKey = `${input.tool}\u0000${canonical(input.args)}`
    for (const other of calls(input.sessionID).values()) {
      if (other.stage !== "async" || other.inputKey !== inputKey || !other.ref) continue
      return {
        title: input.tool,
        metadata: { asyncRepeatOf: other.ref },
        output: `${other.ref} is already running this ${input.tool} call with the same input, so it was not started again. Its results will arrive on the earlier call.`,
      } as unknown as T
    }

    const controller = new AbortController()
    const e: Entry = {
      sessionID: input.sessionID,
      messageID: input.messageID,
      callID: input.callID,
      tool: input.tool,
      inputKey,
      args: input.args,
      stage: "foreground",
      switched: false,
      startedAt: clock.now(),
      timeoutMs: input.timeoutMs,
      config: input.config,
      autoEligible: true,
      asking: 0,
      autoDue: false,
      controller,
      settleWith: "return",
      timers: {},
      lastSnapshot: "",
      recordedSnapshot: "",
      appendBuffer: "",
      recordedAppend: "",
      rowOutput: "",
      queue: Promise.resolve(),
    }
    calls(input.sessionID).set(input.callID, e)

    // Before the switch the call is an ordinary call: the turn's Stop stops it.
    // After the switch it runs on its own signal (E-1).
    const onTurnAbort = () => {
      if (e.stage === "foreground") controller.abort(turnSignal.reason)
    }
    if (turnSignal.aborted) onTurnAbort()
    else turnSignal.addEventListener("abort", onTurnAbort, { once: true })

    if (e.autoEligible) {
      e.timers.auto = clock.setTimeout(() => {
        e.timers.auto = undefined
        if (e.stage !== "foreground") return
        if (e.asking > 0) e.autoDue = true
        else void beginSwitch(e, "auto")
      }, Math.max(1, input.config.autoAfterSeconds) * 1000)
    }

    return new Promise<T>((resolve, reject) => {
      let done = false
      const finishForeground = (fn: () => void) => {
        if (done) return
        done = true
        turnSignal.removeEventListener("abort", onTurnAbort)
        clearTimers(e)
        e.stage = "ended"
        e.endedAt = clock.now()
        calls(e.sessionID).delete(e.callID)
        fn()
      }
      e.answerFirst = (first) => {
        if (done) return
        done = true
        turnSignal.removeEventListener("abort", onTurnAbort)
        resolve(first as T)
      }
      e.foregroundSettle = {
        resolve: (o) => finishForeground(() => resolve(o as T)),
        reject: (err) => finishForeground(() => reject(err)),
      }
      let execution: Promise<T>
      try {
        execution = input.execute(controller.signal)
      } catch (error) {
        execution = Promise.reject(error)
      }
      execution.then(
        (result) => {
          if (e.settleWith === "handle" && e.stage !== "foreground") return
          if (e.stage === "foreground" && e.settleWith === "return") return e.foregroundSettle!.resolve(result)
          if (e.stage === "foreground") return // handle mode: the handle settles it
          void enqueue(e, () => finalize(e, { result }))
        },
        (error) => {
          if (e.stage === "foreground") return e.foregroundSettle!.reject(error)
          if (e.settleWith === "handle") return
          void enqueue(e, () => finalize(e, { error }))
        },
      )
    })
  }

  function clearTimers(e: Entry) {
    for (const key of ["auto", "deadline", "flush"] as const) {
      if (e.timers[key] !== undefined) clock.clearTimeout(e.timers[key])
      e.timers[key] = undefined
    }
  }

  function beginSwitch(e: Entry, policy: Policy): Promise<void> {
    if (e.stage !== "foreground") return e.queue
    e.stage = "switching"
    e.switched = true
    if (e.timers.auto !== undefined) clock.clearTimeout(e.timers.auto)
    e.timers.auto = undefined
    e.ref ??= Identifier.ascending("task")
    return enqueue(e, async () => {
      try {
        await doSwitch(e, policy)
      } catch (error) {
        // A failed durable switch must not strand the first answer forever.
        e.switched = false
        e.stage = "foreground"
        e.controller.abort(error)
        e.foregroundSettle?.reject(error)
        if (e.ref) await BackgroundTask.fail(e.ref, "Could not detach tool call").catch(() => undefined)
      }
    })
  }

  async function doSwitch(e: Entry, policy: Policy): Promise<void> {
    const ref = e.ref!
    // The processor writes the part when the call parses; wait briefly for it.
    let part = findPart(e.messageID, e.callID)
    for (let i = 0; !part && i < 50; i++) {
      await new Promise((r) => setImmediate(r))
      part = findPart(e.messageID, e.callID)
    }
    if (!part) {
      log.warn("async call has no tool part; it stays in the foreground", { callID: e.callID, tool: e.tool })
      e.stage = "foreground"
      e.switched = false
      return
    }
    e.partID = part.id
    e.policy = policy
    const now = clock.now()
    e.asyncAt = now
    const limit = Math.min(
      e.config.maxCallMinutes * 60_000,
      e.timeoutMs !== undefined && e.timeoutMs > 0 ? e.timeoutMs : Number.POSITIVE_INFINITY,
    )
    e.deadline = e.startedAt + limit
    const first = e.firstText ?? firstText(ref, e.tool)

    await BackgroundTask.create({
      id: ref,
      parentSessionID: e.sessionID,
      childSessionID: e.childSessionID,
      kind: KIND,
      description: describe(e, part),
    })
    BackgroundTask.onCancel(ref, (reason) => endEarly(e, "cancelled", reason ?? "Cancelled by user"))

    const state = part.state
    const input = state.status === "pending" ? e.args : state.input
    const start = state.status === "running" ? state.time.start : e.startedAt
    const asyncInfo: MessageV2.ToolAsync = {
      ref,
      policy,
      phase: "running",
      first: { output: first, at: now },
      results: [],
      deadline: e.deadline,
    }
    const written = await mutatePart(part.id, (current) => ({
      ...current,
      state: {
        status: "running",
        input,
        title: e.lastTitle ?? (current.state.status === "running" ? current.state.title : undefined),
        metadata: {
          ...(e.lastMetadata ?? (current.state.status === "running" ? current.state.metadata : undefined) ?? {}),
          asyncRef: ref,
        },
        time: { start },
      },
      async: asyncInfo,
    }))
    e.async = written?.async ?? asyncInfo
    e.stage = "async"
    if (written) publishFor(written)

    e.answerFirst?.({
      title: e.lastTitle ?? e.tool,
      metadata: { ...(e.lastMetadata ?? {}), asyncRef: ref },
      output: first,
      attachments: [],
    })

    const wait = e.deadline - clock.now()
    if (wait <= 0) {
      void endEarly(e, "deadline", deadlineReason(e))
      return
    }
    e.timers.deadline = clock.setTimeout(() => {
      e.timers.deadline = undefined
      void endEarly(e, "deadline", deadlineReason(e))
    }, wait)
    // Output that arrived before the switch has not been sent yet.
    if (unsent(e)) scheduleFlush(e)
  }

  function describe(e: Entry, part: MessageV2.ToolPart): string {
    const title = part.state.status === "running" || part.state.status === "completed" ? part.state.title : undefined
    const d = typeof e.args.description === "string" ? e.args.description : undefined
    return `${e.tool}: ${title || d || "async call"}`.slice(0, 200)
  }

  function deadlineReason(e: Entry): string {
    const ms = (e.deadline ?? e.startedAt) - e.startedAt
    const [n, unit] = ms >= 60_000 ? [Math.round(ms / 60_000), "minute"] : [Math.round(ms / 1000), "second"]
    return n >= 1 ? `The call passed its time limit of ${n} ${unit}${n === 1 ? "" : "s"}.` : "The call passed its time limit."
  }

  // ---------------------------------------------------------------------------
  // Adapters (S7 bash/task, S8 MCP Tasks / remote host)
  // ---------------------------------------------------------------------------

  export type Handle = {
    /** The work id shown to the model and the user (BackgroundTask id). */
    ref: string
    /** The call's own signal; aborted on cancel or deadline. */
    signal: AbortSignal
    /** Report output. `append`: new text only. `snapshot` (default): all output so far. */
    progress(text: string, mode?: "append" | "snapshot"): void
    /** Handle mode only: the call's final result. */
    complete(output: Output): void
    /** Handle mode only: the call failed. */
    fail(error: unknown): void
  }

  export type DetachOptions = {
    policy: "explicit" | "always"
    /** Stops the work (child processes included) on cancel or deadline; the call's signal is aborted too. */
    kill?: () => void | Promise<void>
    childSessionID?: string
    /** Replaces the default first result. Keep it short, name the ref, say it is still running, no tool output. */
    firstText?: (ref: string) => string
    /** The work's own time limit in ms (the deadline is the earlier of this and maxCallMinutes). */
    timeoutMs?: number
    /**
     * `return` (default): the tool's execute keeps running and its return value
     * (or error) is the final result. `handle`: execute may return at once; the
     * final result comes from `handle.complete` / `handle.fail`.
     */
    settle?: "return" | "handle"
  }

  /**
   * Make the current call async now (DD5 explicit / always). Call it from
   * inside a tool's execute with ctx.sessionID and ctx.callID. Returns
   * undefined when the call can't be async (not wrapped by `run`: excluded
   * tool, inner script call, async tools off); keep the old behavior then.
   */
  export function detach(sessionID: string, callID: string | undefined, opts: DetachOptions): Handle | undefined {
    if (!callID) return undefined
    const e = entry(sessionID, callID)
    if (!e || e.stage === "ended") return undefined
    if (opts.childSessionID) e.childSessionID = opts.childSessionID
    if (opts.kill) e.kill = opts.kill
    if (opts.timeoutMs !== undefined) e.timeoutMs = opts.timeoutMs
    if (opts.settle) e.settleWith = opts.settle
    e.ref ??= Identifier.ascending("task")
    if (opts.firstText) e.firstText = opts.firstText(e.ref)
    if (e.stage === "foreground") void beginSwitch(e, opts.policy)
    return {
      ref: e.ref,
      signal: e.controller.signal,
      progress: (text, mode = "snapshot") => progress(sessionID, callID, text, mode),
      complete: (output) => {
        if (e.stage === "foreground") return e.foregroundSettle?.resolve(output)
        void enqueue(e, () => finalize(e, { result: output }))
      },
      fail: (error) => {
        if (e.stage === "foreground") return e.foregroundSettle?.reject(error)
        void enqueue(e, () => finalize(e, { error }))
      },
    }
  }

  /** Pauses the auto timer while the call waits on a permission ask (wrap ctx.ask). */
  export async function whileAsking<T>(sessionID: string, callID: string | undefined, fn: () => Promise<T>): Promise<T> {
    const e = callID ? entry(sessionID, callID) : undefined
    if (!e) return fn()
    e.asking++
    try {
      return await fn()
    } finally {
      e.asking--
      if (e.asking === 0 && e.autoDue && e.stage === "foreground") {
        e.autoDue = false
        void beginSwitch(e, "auto")
      }
    }
  }

  /**
   * ctx.metadata from a wrapped call. Returns true when the call is async (or
   * ended after going async): the update is recorded as progress here and the
   * caller must not write the part. False: write the part as usual.
   */
  export function observe(
    sessionID: string,
    callID: string | undefined,
    val: { title?: string; metadata?: Record<string, unknown> },
  ): boolean {
    const e = callID ? entry(sessionID, callID) : undefined
    if (!e) return false
    if (val.title !== undefined) e.lastTitle = val.title
    if (val.metadata !== undefined) e.lastMetadata = val.metadata
    const out = val.metadata?.output
    if (typeof out === "string") e.lastSnapshot = out
    if (!e.switched) return false
    if (e.stage === "ended") return true
    if (typeof out === "string") {
      e.rowOutput = BackgroundTask.tail(out)
      if (e.stage === "async") scheduleFlush(e)
    }
    return true
  }

  /** Progress from an adapter (BackgroundTask-style): `snapshot` = all output so far, `append` = new text. */
  export function progress(sessionID: string, callID: string, text: string, mode: "append" | "snapshot" = "snapshot"): void {
    const e = entry(sessionID, callID)
    if (!e || e.stage === "ended") return
    if (mode === "append") {
      e.appendBuffer = BackgroundTask.tail(e.appendBuffer + text)
      e.rowOutput = BackgroundTask.tail(e.rowOutput + text)
    } else {
      e.lastSnapshot = text
      e.rowOutput = BackgroundTask.tail(text)
    }
    if (e.stage === "async") scheduleFlush(e)
  }

  function unsent(e: Entry): string {
    const snap = e.lastSnapshot.startsWith(e.recordedSnapshot)
      ? e.lastSnapshot.slice(e.recordedSnapshot.length)
      : e.lastSnapshot
    return [snap, e.appendBuffer].filter((s) => s.length > 0).join("\n")
  }

  /** Past this, append-mode text is no longer tracked and the final result carries the full output. */
  const RECORDED_APPEND_CAP = 1_000_000

  function takeUnsent(e: Entry): string {
    const text = unsent(e)
    e.recordedSnapshot = e.lastSnapshot
    if (e.appendBuffer && e.recordedAppend.length <= RECORDED_APPEND_CAP) e.recordedAppend += e.appendBuffer
    e.appendBuffer = ""
    return text
  }

  /** The part of a final output not recorded as progress yet. */
  function notRecorded(e: Entry, full: string): string {
    if (e.recordedSnapshot && full.startsWith(e.recordedSnapshot)) return full.slice(e.recordedSnapshot.length)
    if (e.recordedAppend && e.recordedAppend.length <= RECORDED_APPEND_CAP && full.startsWith(e.recordedAppend))
      return full.slice(e.recordedAppend.length)
    return full
  }

  function scheduleFlush(e: Entry) {
    if (e.timers.flush !== undefined || e.stage !== "async") return
    e.timers.flush = clock.setTimeout(() => {
      e.timers.flush = undefined
      void enqueue(e, () => recordProgress(e))
    }, PROGRESS_FLUSH_MS)
  }

  async function recordProgress(e: Entry): Promise<void> {
    if (e.stage !== "async" || !e.partID || !e.ref) return
    const text = takeUnsent(e)
    if (e.ref) await BackgroundTask.progress(e.ref, e.rowOutput).catch(() => undefined)
    if (!text.trim()) return
    let added: MessageV2.ToolAsyncResult | undefined
    const written = await mutatePart(e.partID, (part) => {
      const a = part.async
      if (!a || a.phase !== "running") return undefined
      const last = a.results[a.results.length - 1]
      const at = clock.now()
      let results: MessageV2.ToolAsyncResult[]
      // Join with an unsent progress result (one block per call per message).
      if (last && last.status === "running" && !last.sent) {
        added = { ...last, output: `${last.output}\n${text}`, at }
        results = [...a.results.slice(0, -1), added]
      } else {
        added = { seq: nextSeq(a), status: "running", output: progressText(e.ref!, text), at }
        results = [...a.results, added]
      }
      return { ...part, async: { ...a, results } }
    })
    if (written?.async) {
      e.async = written.async
      publishFor(written, added)
    }
  }

  /** Records pending progress of the session's calls now (before a request is built, S3a/S9). */
  export async function flush(sessionID: string): Promise<void> {
    const map = state().sessions.get(sessionID)
    if (!map) return
    const jobs: Promise<void>[] = []
    for (const e of map.values()) {
      if (e.stage !== "async") continue
      if (e.timers.flush !== undefined) clock.clearTimeout(e.timers.flush)
      e.timers.flush = undefined
      jobs.push(enqueue(e, () => recordProgress(e)))
    }
    await Promise.all(jobs)
  }

  // ---------------------------------------------------------------------------
  // Ending a call
  // ---------------------------------------------------------------------------

  async function finalize(e: Entry, outcome: { result?: Output; error?: unknown }): Promise<void> {
    // The switch fell back (no tool part): the call ends as an ordinary one.
    if (e.stage === "foreground") {
      if (outcome.error === undefined && outcome.result) e.foregroundSettle?.resolve(outcome.result)
      else e.foregroundSettle?.reject(outcome.error ?? new Error("tool call failed"))
      return
    }
    if (e.stage !== "async" || !e.partID || !e.ref) return
    e.settling = true
    e.stage = "ended"
    e.endedAt = clock.now()
    clearTimers(e)
    const ref = e.ref
    const now = clock.now()
    let added: MessageV2.ToolAsyncResult
    let written: MessageV2.ToolPart | undefined
    if (outcome.error === undefined && outcome.result) {
      const result = outcome.result
      const full = typeof result.output === "string" ? result.output : String(result.output ?? "")
      // Send only output not recorded yet; the final result supersedes unsent progress.
      const rest = notRecorded(e, full)
      const content = rest.trim() ? `${AsyncToolsText.finished(ref)}\n${rest.replace(/^\n+/, "")}` : AsyncToolsText.finished(ref)
      takeUnsent(e)
      written = await mutatePart(e.partID, (part) => {
        const a = part.async
        if (!a || a.phase !== "running") return undefined
        added = { seq: nextSeq(a), status: "completed", output: content, at: now }
        const start = part.state.status === "running" ? part.state.time.start : e.startedAt
        const input = part.state.status === "pending" ? e.args : part.state.input
        return {
          ...part,
          state: {
            status: "completed",
            input,
            output: full,
            title: result.title ?? e.lastTitle ?? "",
            metadata: { ...(result.metadata ?? {}), asyncRef: ref },
            time: { start, end: now },
            ...(Array.isArray(result.attachments) && result.attachments.length
              ? { attachments: result.attachments as MessageV2.FilePart[] }
              : {}),
          },
          async: { ...a, phase: "completed", ended: "finished", results: [...a.results, added] },
        }
      })
      await BackgroundTask.complete(ref, BackgroundTask.tail(full)).catch(() => undefined)
    } else {
      const message = outcome.error instanceof Error ? outcome.error.message : String(outcome.error ?? "failed")
      const tail = takeUnsent(e)
      const content = [`${ref} failed: ${message}`, ...(tail.trim() ? [tail] : [])].join("\n")
      written = await writeFailed(e, "error", content, message)
      await BackgroundTask.fail(ref, message, e.rowOutput || undefined).catch(() => undefined)
    }
    if (written?.async) {
      e.async = written.async
      e.settling = false
      publishFor(written, written.async.results.at(-1))
    }
  }

  async function writeFailed(
    e: Entry,
    ended: AsyncToolsContract.Ended,
    content: string,
    error: string,
  ): Promise<MessageV2.ToolPart | undefined> {
    const now = clock.now()
    return mutatePart(e.partID!, (part) => failPart(part, ended, content, error, now, e.args))
  }

  function failPart(
    part: MessageV2.ToolPart,
    ended: AsyncToolsContract.Ended,
    content: string,
    error: string,
    now: number,
    args?: Record<string, unknown>,
  ): MessageV2.ToolPart | undefined {
    const a = part.async
    if (!a || a.phase !== "running") return undefined
    const result: MessageV2.ToolAsyncResult = { seq: nextSeq(a), status: "failed", output: content, at: now }
    const start = part.state.status === "running" ? part.state.time.start : now
    const input = part.state.status === "pending" ? (args ?? {}) : part.state.input
    return {
      ...part,
      state: {
        status: "error",
        input,
        error,
        metadata: { ...(part.state.status === "running" ? part.state.metadata : {}), asyncRef: a.ref },
        time: { start, end: now },
      },
      async: { ...a, phase: "failed", ended, results: [...a.results, result] },
    }
  }

  /** Ends a running async call early: stops the work, writes the failed result, settles its row. */
  function endEarly(e: Entry, ended: "cancelled" | "deadline", reason: string, claim?: () => void): Promise<void> {
    if (e.stage === "ended") return e.queue
    return enqueue(e, async () => {
      if (e.stage !== "async" || !e.partID || !e.ref) return
      claim?.()
      e.settling = true
      e.stage = "ended"
      e.endedAt = clock.now()
      clearTimers(e)
      const ref = e.ref
      // Stop the work in code: the call's signal (tools kill their process
      // trees on it) and the adapter's own kill hook.
      e.controller.abort(new Error(reason))
      if (e.kill) await Promise.resolve().then(() => e.kill?.()).catch((error) => log.warn("async call kill failed", { ref, error }))
      const content = stoppedText(ref, reason, takeUnsent(e))
      const written = await writeFailed(e, ended, content, reason)
      if (ended === "cancelled") await BackgroundTask.recordCancellation(ref, reason, e.rowOutput || undefined).catch(() => undefined)
      else await BackgroundTask.fail(ref, reason, e.rowOutput || undefined).catch(() => undefined)
      if (written?.async) {
        e.async = written.async
        e.settling = false
        publishFor(written, written.async.results[written.async.results.length - 1])
      }
    })
  }

  export type CancelResult =
    | { ok: true; part: MessageV2.ToolPart }
    | { ok: false; error: "unknown_call" | "not_running"; part?: MessageV2.ToolPart }

  /**
   * Ends one call (S6 `POST /session/:id/tool-calls/:callID/cancel`: ok → 200
   * with the part, unknown_call → 404, not_running → 409).
   */
  export async function cancel(sessionID: string, callID: string, reason = "Cancelled by user"): Promise<CancelResult> {
    const e = entry(sessionID, callID)
    if (e && e.stage === "async") {
      let claimed = false
      await endEarly(e, "cancelled", reason, () => { claimed = true })
      const part = e.partID ? readPart(e.partID) : undefined
      if (!part) return { ok: false, error: "unknown_call" }
      if (!claimed || part.async?.ended !== "cancelled") return { ok: false, error: "not_running", part }
      return { ok: true, part }
    }
    if (e && e.stage === "switching") {
      await e.queue
      // The switch has finished (stage changed across the await).
      if ((e.stage as Stage) === "async") return cancel(sessionID, callID, reason)
    }
    if (e?.settling) await e.queue
    const part = findBySession(sessionID).find((p) => p.callID === callID)
    if (!part?.async) return { ok: false, error: "unknown_call", ...(part ? { part } : {}) }
    if (part.async.phase !== "running") return { ok: false, error: "not_running", part }
    // Running in the store but not in this process: nothing to stop here; end it.
    const ended = await endOrphan(part, "cancelled", reason)
    return { ok: true, part: ended ?? part }
  }

  /** "Stop all": ends every running call of the session. */
  export async function cancelAll(sessionID: string, reason = "Cancelled by user"): Promise<MessageV2.ToolPart[]> {
    const out: MessageV2.ToolPart[] = []
    for (const part of await list(sessionID, { status: "running" })) {
      const r = await cancel(sessionID, part.callID, reason)
      if (r.ok) out.push(r.part)
    }
    return out
  }

  async function endOrphan(
    part: MessageV2.ToolPart,
    ended: "cancelled" | "interrupted",
    reason: string,
  ): Promise<MessageV2.ToolPart | undefined> {
    const ref = part.async!.ref
    const now = clock.now()
    const written = await mutatePart(part.id, (current) =>
      failPart(current, ended, stoppedText(ref, reason), reason, now),
    )
    if (written?.async) publishFor(written, written.async.results[written.async.results.length - 1])
    const row = await BackgroundTask.get(ref)
    if (row?.status === "running") {
      if (ended === "cancelled") await BackgroundTask.recordCancellation(ref, reason).catch(() => undefined)
      else await BackgroundTask.interrupt(ref, reason).catch(() => undefined)
    }
    return written
  }

  // ---------------------------------------------------------------------------
  // Queries (S6 routes, S9 hold, S10 loop)
  // ---------------------------------------------------------------------------

  function findBySession(sessionID: string, runningOnly = false): MessageV2.ToolPart[] {
    const rows = Database.use((db) =>
      db
        .select()
        .from(PartTable)
        .where(
          runningOnly
            ? and(eq(PartTable.session_id, sessionID), sql`json_extract(${PartTable.data}, '$.async.phase') = 'running'`)
            : and(eq(PartTable.session_id, sessionID), sql`json_extract(${PartTable.data}, '$.async.ref') IS NOT NULL`),
        )
        .orderBy(PartTable.id)
        .all(),
    )
    return rows
      .map((row) => ({ ...row.data, id: row.id, sessionID: row.session_id, messageID: row.message_id }) as MessageV2.Part)
      .filter((p): p is MessageV2.ToolPart => p.type === "tool" && p.async !== undefined)
  }

  export function history(sessionID: string) {
    return findBySession(sessionID)
  }

  /** The session's async tool parts (S6 `GET /session/:id/tool-calls`). Recovers restart leftovers first. */
  export async function list(sessionID: string, opts?: { status?: "running" }): Promise<MessageV2.ToolPart[]> {
    await recover(sessionID)
    return findBySession(sessionID, opts?.status === "running")
  }

  /** Calls of the session that are async and running in this process (C5 `waitingOn`). */
  export function running(sessionID: string): AsyncToolsContract.WaitingOn[] {
    const map = state().sessions.get(sessionID)
    if (!map) return []
    const out: AsyncToolsContract.WaitingOn[] = []
    for (const e of map.values()) {
      if ((e.stage === "async" || e.settling) && e.ref) out.push({ callID: e.callID, tool: e.tool, ref: e.ref, since: e.asyncAt ?? e.startedAt })
    }
    return out
  }

  export function hasRunning(sessionID: string): boolean {
    return running(sessionID).length > 0
  }

  /**
   * True when the registry owns the call's part (it went async, ended or
   * not). The processor must not write such a part from its own copy.
   */
  export function owns(sessionID: string, callID: string): boolean {
    return entry(sessionID, callID)?.switched === true
  }

  /** The registry's latest `async` for a call, for writers holding an older copy of the part. */
  export function asyncOf(sessionID: string, callID: string): MessageV2.ToolAsync | undefined {
    const e = entry(sessionID, callID)
    return e?.switched ? e.async : undefined
  }

  /** Subscribe to the session's async call changes. Returns unsubscribe. */
  export function onChange(sessionID: string, cb: (event: AsyncToolsContract.ToolAsyncUpdated) => void): () => void {
    const listeners = state().listeners
    let set = listeners.get(sessionID)
    if (!set) {
      set = new Set()
      listeners.set(sessionID, set)
    }
    set.add(cb)
    return () => {
      set!.delete(cb)
      if (set!.size === 0) listeners.delete(sessionID)
    }
  }

  /**
   * Resolves on the session's next async call change (a progress result, a
   * final result, an early end). Undefined on timeout; rejects on abort.
   * For the S9 wait hold and the S10 held turn.
   */
  export function nextChange(
    sessionID: string,
    opts?: { timeoutMs?: number; signal?: AbortSignal },
  ): Promise<AsyncToolsContract.ToolAsyncUpdated | undefined> {
    return new Promise((resolve, reject) => {
      let timer: unknown
      const errors = state().writeErrors
      const watchers = errors.get(sessionID) ?? new Set<(error: Error) => void>()
      const fail = (error: Error) => { cleanup(); reject(error) }
      watchers.add(fail)
      errors.set(sessionID, watchers)
      const cleanup = () => {
        watchers.delete(fail)
        if (!watchers.size) errors.delete(sessionID)
        off()
        if (timer !== undefined) clock.clearTimeout(timer)
        opts?.signal?.removeEventListener("abort", onAbort)
      }
      const off = onChange(sessionID, (event) => {
        cleanup()
        resolve(event)
      })
      const onAbort = () => {
        cleanup()
        reject(opts?.signal?.reason ?? new DOMException("Aborted", "AbortError"))
      }
      if (opts?.timeoutMs !== undefined) {
        timer = clock.setTimeout(() => {
          cleanup()
          resolve(undefined)
        }, Math.max(0, opts.timeoutMs))
      }
      if (opts?.signal?.aborted) onAbort()
      else opts?.signal?.addEventListener("abort", onAbort, { once: true })
    })
  }

  // ---------------------------------------------------------------------------
  // Restart recovery
  // ---------------------------------------------------------------------------

  /** Reason in the failed result of a call that was running when Gizzi stopped. */
  export const INTERRUPTED_REASON = "Gizzi stopped while this call was running."

  /**
   * Ends the session's async calls that the store says are running but no
   * process runs any more: the row was settled `interrupted` by
   * BackgroundTask.initialize (or is gone). Each gets the failed result with
   * the stopped-unknown text. Rows still `running` belong to another live
   * process and are left alone. Runs once per session per process unless
   * `force`.
   */
  export async function recover(sessionID: string, opts?: { force?: boolean }): Promise<number> {
    const { recovered, recovering } = state()
    const active = recovering.get(sessionID)
    if (active) return active
    if (recovered.has(sessionID) && !opts?.force) return 0
    const work = recoverSession(sessionID)
    recovering.set(sessionID, work)
    try {
      const count = await work
      recovered.add(sessionID)
      return count
    } finally {
      recovering.delete(sessionID)
    }
  }

  async function recoverSession(sessionID: string) {
    await BackgroundTask.initialize()
    let count = 0
    for (const part of findBySession(sessionID, true)) {
      if (entry(sessionID, part.callID)) continue
      const row = await BackgroundTask.get(part.async!.ref)
      if (row?.status === "running") continue
      if (await endOrphan(part, "interrupted", INTERRUPTED_REASON)) count++
    }
    if (count) log.info("recovered interrupted async calls", { sessionID, count })
    return count
  }
}
