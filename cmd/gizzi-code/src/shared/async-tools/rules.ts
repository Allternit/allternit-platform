/**
 * Async tools shared rules (handoffs/async-tools-2026-12-10/PLAN.md S3a, DD7, DD9).
 *
 * Pure functions on a neutral block model. No I/O, no clock, no engine types:
 * both engines (runtime and TUI) map their own messages to these blocks, call
 * these rules, and map back.
 *
 * Spec pages: make-tool-calls-async (late results, wait answers, Haiku 5.5),
 * manage-async-tool-calls (end a call early, "After a response that you leave
 * out"), async-tool-errors ("Turn async calls into ordinary calls", "each
 * tool_use must have a single result", "was sent after the call ended"),
 * handle-async-tool-output-safely (untrusted output, angle brackets).
 */
import { AsyncToolsContract } from "./contract"
import { AsyncToolsText } from "./text"

export namespace AsyncToolsRules {
  type ResultStatus = AsyncToolsContract.ResultStatus

  // ---------------------------------------------------------------------------
  // Neutral block model
  // ---------------------------------------------------------------------------

  /**
   * One tool_result block. `status` undefined = a final result with no status.
   * `kind` says whether it is the call's first result or a later one; the
   * "left out" table needs it to tell a first running result from a progress
   * update. Never carries `is_error`: `failed` is the only failure marker.
   */
  export type ResultBlock = {
    type: "tool_result"
    toolUseId: string
    status?: ResultStatus
    content: string
    kind: "first" | "late"
  }
  export type TextBlock = { type: "text"; text: string }
  export type ToolUseBlock = { type: "tool_use"; id: string; name: string; input?: unknown }
  export type Block = ResultBlock | TextBlock | ToolUseBlock
  export type Message = { role: "user" | "assistant"; blocks: Block[] }

  /** One output that arrived for a running call and is not yet sent. */
  export type LateOutput = { toolUseId: string; status: ResultStatus; content: string }

  const isFinalStatus = (status: ResultStatus | undefined) => status !== "running"

  // ---------------------------------------------------------------------------
  // Joining outputs; dropping output after a final result
  // ---------------------------------------------------------------------------

  /**
   * Reduces pending outputs to at most one per call, in order of each call's
   * first output. Outputs of one call are joined with a line break and take the
   * status of the newest kept output. Anything after a call's final output is
   * dropped, and so is everything for a call in `ended`.
   */
  export function mergeLateOutputs(outputs: readonly LateOutput[], ended: Iterable<string> = []): LateOutput[] {
    const endedSet = new Set(ended)
    const order: string[] = []
    const merged = new Map<string, LateOutput>()
    const closed = new Set<string>()
    for (const out of outputs) {
      const id = out.toolUseId
      if (endedSet.has(id) || closed.has(id)) continue
      const prev = merged.get(id)
      if (!prev) order.push(id)
      merged.set(id, {
        toolUseId: id,
        status: out.status,
        content: [prev?.content, out.content].filter((s): s is string => !!s).join("\n"),
      })
      if (isFinalStatus(out.status)) closed.add(id)
    }
    return order.map((id) => merged.get(id)!)
  }

  // ---------------------------------------------------------------------------
  // The 4-row replacement table ("After a response that you leave out")
  // ---------------------------------------------------------------------------

  export type PlaceResult = {
    blocks: ResultBlock[]
    /** Set when the output was not sent: the call's first running result stays and the output waits. */
    deferred?: LateOutput
    /** True when the output was put in the message (added, replaced or joined). */
    placed: boolean
  }

  /**
   * Puts one new output of a call in a message that already holds results
   * (a message is the same one when a response was left out).
   *
   *   nothing for the call            -> add the new result
   *   first running + final           -> replace with the new result alone
   *   first running + running         -> leave it; output is deferred
   *   progress update + running/final -> one block: both outputs, newest status
   *   final result                    -> drop the new output (a call takes none after its final)
   *
   * Other blocks, including a wait call's answer, stay as they are.
   */
  export function placeLateOutput(existing: readonly ResultBlock[], out: LateOutput): PlaceResult {
    const idx = existing.findIndex((b) => b.toolUseId === out.toolUseId)
    if (idx < 0) {
      const added: ResultBlock = {
        type: "tool_result",
        toolUseId: out.toolUseId,
        status: out.status,
        content: out.content,
        kind: "late",
      }
      return { blocks: [...existing, added], placed: true }
    }
    const old = existing[idx]!
    if (isFinalStatus(old.status)) return { blocks: [...existing], placed: false }
    const swap = (block: ResultBlock): ResultBlock[] => existing.map((b, i) => (i === idx ? block : b))
    if (old.kind === "first") {
      if (out.status === "running") return { blocks: [...existing], deferred: out, placed: false }
      return {
        blocks: swap({ type: "tool_result", toolUseId: out.toolUseId, status: out.status, content: out.content, kind: "first" }),
        placed: true,
      }
    }
    // A progress update: keep its output, take the newest status.
    return {
      blocks: swap({
        type: "tool_result",
        toolUseId: out.toolUseId,
        status: out.status,
        content: [old.content, out.content].filter(Boolean).join("\n"),
        kind: "late",
      }),
      placed: true,
    }
  }

  // ---------------------------------------------------------------------------
  // Wait answer
  // ---------------------------------------------------------------------------

  /** Whole seconds a wait call was held; 0 if it was not held or the clock went backwards. */
  export function heldSeconds(heldSinceMs: number | undefined, nowMs: number): number {
    if (heldSinceMs === undefined) return 0
    return Math.max(0, Math.floor((nowMs - heldSinceMs) / 1000))
  }

  /**
   * Text for the answer to a wait call (make-tool-calls-async, wording table).
   * `suffix` adds the user-message sentence after one space; use it only when a
   * user message interrupted the hold and a call stays running.
   */
  export function chooseWaitAnswer(input: {
    messageHasLateResult: boolean
    callStaysRunning: boolean
    heldSeconds: number
    userMessageInterrupted?: boolean
  }): string {
    const base = input.messageHasLateResult
      ? AsyncToolsText.waitAnswer.resultArrived
      : input.callStaysRunning
        ? AsyncToolsText.waitAnswer.noNews(input.heldSeconds)
        : AsyncToolsText.waitAnswer.noCallRunning
    return input.userMessageInterrupted && input.callStaysRunning ? AsyncToolsText.withUserMessageSuffix(base) : base
  }

  // ---------------------------------------------------------------------------
  // Haiku 5.5 split
  // ---------------------------------------------------------------------------

  /** True for Claude Haiku 5.5 model ids (`claude-haiku-5-5`, dated or provider-prefixed variants). */
  export function isHaiku55(modelId: string | undefined): boolean {
    return !!modelId && /haiku[-_. ]5[-_.]5(?!\d)/i.test(modelId)
  }

  /**
   * Haiku 5.5 disregards a late result more often when the user's text is in the
   * same message: send results alone, and the user's text after Claude's response.
   */
  export function shouldSplitUserText(input: { modelId?: string; hasLateResult: boolean; hasUserText: boolean }): boolean {
    return isHaiku55(input.modelId) && input.hasLateResult && input.hasUserText
  }

  // ---------------------------------------------------------------------------
  // Build the next user message
  // ---------------------------------------------------------------------------

  export type BuildInput = {
    /** Results for the previous response's calls (first results and others), at most one per call. */
    answers?: readonly ResultBlock[]
    /** Pending outputs of running calls, oldest first (several per call allowed). */
    late?: readonly LateOutput[]
    /** Calls that have already ended; their outputs are dropped. */
    endedCallIds?: Iterable<string>
    /** Calls running before this message (not counting the wait call). */
    runningCallIds?: Iterable<string>
    /** The user's own text; goes last. */
    userText?: string
    modelId?: string
    /** The previous response's wait call, answered here when set. */
    wait?: { toolUseId: string; heldSeconds: number; userMessageInterrupted?: boolean }
  }

  export type BuildResult = {
    /** Results first, then text. */
    blocks: Block[]
    /** Outputs not sent (first running result stays): send them after Claude's next response. */
    deferredLate: LateOutput[]
    /** Set when Haiku 5.5 splits: send this as its own message after Claude's response. */
    deferredUserText?: string
    /** Whether a call is still running after this message. */
    callStaysRunning: boolean
    /** The wait answer's content when `wait` was given. */
    waitAnswer?: string
  }

  export function buildNextUserMessage(input: BuildInput): BuildResult {
    const ended = new Set(input.endedCallIds ?? [])
    let results: ResultBlock[] = [...(input.answers ?? [])]
    const deferredLate: LateOutput[] = []
    let hasLate = false
    for (const out of mergeLateOutputs(input.late ?? [], ended)) {
      const placed = placeLateOutput(results, out)
      results = placed.blocks
      if (placed.deferred) deferredLate.push(placed.deferred)
      if (placed.placed) hasLate = true
    }

    const finalIds = new Set(results.filter((b) => isFinalStatus(b.status)).map((b) => b.toolUseId))
    const stillRunning = new Set<string>()
    for (const id of input.runningCallIds ?? []) if (!ended.has(id) && !finalIds.has(id)) stillRunning.add(id)
    for (const b of results) if (b.status === "running") stillRunning.add(b.toolUseId)
    const callStaysRunning = stillRunning.size > 0

    const split = shouldSplitUserText({ modelId: input.modelId, hasLateResult: hasLate, hasUserText: !!input.userText })
    const textInMessage = split ? undefined : input.userText || undefined

    let waitAnswer: string | undefined
    if (input.wait) {
      waitAnswer = chooseWaitAnswer({
        messageHasLateResult: hasLate,
        callStaysRunning,
        heldSeconds: input.wait.heldSeconds,
        userMessageInterrupted: !!input.wait.userMessageInterrupted && !!textInMessage,
      })
      results = [
        { type: "tool_result", toolUseId: input.wait.toolUseId, content: waitAnswer, kind: "first" },
        ...results,
      ]
    }

    const blocks: Block[] = [...results]
    if (textInMessage) blocks.push({ type: "text", text: textInMessage })
    return {
      blocks,
      deferredLate,
      deferredUserText: split ? input.userText : undefined,
      callStaysRunning,
      waitAnswer,
    }
  }

  // ---------------------------------------------------------------------------
  // End a call early
  // ---------------------------------------------------------------------------

  /**
   * Failed content for a call ended early: `ref` first, then output that was
   * not sent, then the stopped-unknown-outcome sentence. Parts are joined by a
   * line break and empty parts are skipped.
   */
  export function endCallText(ref: string, unsentOutput?: string): string {
    return [ref, unsentOutput, AsyncToolsText.stoppedUnknownOutcome].filter((s): s is string => !!s).join("\n")
  }

  /**
   * Ends one call in the user message that is next to be sent (`message` is its
   * result blocks, or empty when the last message is Claude's response).
   *
   * - A result for the call is already in `message` (no response followed it):
   *   replace it. A progress update's output is kept; a first running result's
   *   content is not output and goes.
   * - Otherwise add a late `failed` result.
   * - A call already final in `message` is left alone.
   * - A held wait call (`heldWaitToolUseId`) with no answer yet is answered
   *   `A result arrived.`, in the same message.
   */
  export function endCall(input: {
    message: readonly ResultBlock[]
    callId: string
    ref: string
    unsentOutput?: string
    heldWaitToolUseId?: string
  }): ResultBlock[] {
    let blocks = [...input.message]
    const idx = blocks.findIndex((b) => b.toolUseId === input.callId)
    if (idx < 0) {
      blocks.push({
        type: "tool_result",
        toolUseId: input.callId,
        status: "failed",
        content: endCallText(input.ref, input.unsentOutput),
        kind: "late",
      })
    } else {
      const old = blocks[idx]!
      if (old.status === "running") {
        const kept = old.kind === "late" ? old.content : ""
        const unsent = [kept, input.unsentOutput].filter(Boolean).join("\n")
        blocks[idx] = {
          type: "tool_result",
          toolUseId: input.callId,
          status: "failed",
          content: endCallText(input.ref, unsent),
          kind: old.kind,
        }
      }
    }
    const waitId = input.heldWaitToolUseId
    if (waitId && !blocks.some((b) => b.toolUseId === waitId)) {
      blocks = [
        { type: "tool_result", toolUseId: waitId, content: AsyncToolsText.waitAnswer.resultArrived, kind: "first" },
        ...blocks,
      ]
    }
    return blocks
  }

  // ---------------------------------------------------------------------------
  // flatten: turn async calls into ordinary calls (errors page, DD9)
  // ---------------------------------------------------------------------------

  /**
   * Returns a copy of `history` where every async call has one ordinary final
   * result:
   *  - A call is async when its first result is `running`. Its first result is
   *    replaced by one final result with the call's outputs (line-break
   *    joined, up to its first final result); its later results are removed.
   *    A call that never ended becomes `failed`: outputs so far, then the
   *    stopped-unknown-outcome sentence. The "still running" text goes.
   *  - Later results of a call whose first result was final are dropped.
   *  - The wait tool: its calls and their results are dropped.
   *  - Messages left empty are dropped, and neighbours with the same role are
   *    merged (results kept ahead of text).
   *  - The history ends with a user message: `continueText` is added when it
   *    ends with Claude's response.
   */
  export function flatten(
    history: readonly Message[],
    options: { waitToolName?: string; continueText?: string } = {},
  ): Message[] {
    const waitName = options.waitToolName ?? AsyncToolsContract.WAIT_TOOL_NAME
    const waitIds = new Set<string>()
    for (const m of history)
      for (const b of m.blocks) if (b.type === "tool_use" && b.name === waitName) waitIds.add(b.id)

    type Plan = { async: boolean; outputs: LateOutput[]; ended: boolean; lastStatus: ResultStatus | undefined }
    const plans = new Map<string, Plan>()
    for (const m of history) {
      for (const b of m.blocks) {
        if (b.type !== "tool_result" || waitIds.has(b.toolUseId)) continue
        const plan = plans.get(b.toolUseId)
        if (!plan) {
          plans.set(b.toolUseId, {
            async: b.status === "running",
            outputs: [],
            ended: b.status !== "running",
            lastStatus: b.status,
          })
        } else if (plan.async && !plan.ended) {
          plan.outputs.push({ toolUseId: b.toolUseId, status: b.status ?? "completed", content: b.content })
          plan.lastStatus = b.status ?? "completed"
          if (isFinalStatus(b.status)) plan.ended = true
        }
      }
    }

    const finalFor = (id: string, kind: ResultBlock["kind"]): ResultBlock => {
      const plan = plans.get(id)!
      const content = plan.outputs.map((o) => o.content).filter(Boolean).join("\n")
      if (!plan.ended) {
        return {
          type: "tool_result",
          toolUseId: id,
          status: "failed",
          content: [content, AsyncToolsText.stoppedUnknownOutcome].filter(Boolean).join("\n"),
          kind,
        }
      }
      return { type: "tool_result", toolUseId: id, ...(plan.lastStatus ? { status: plan.lastStatus } : {}), content, kind }
    }

    const seenFirst = new Set<string>()
    let out: Message[] = []
    for (const m of history) {
      const blocks: Block[] = []
      for (const b of m.blocks) {
        if (b.type === "tool_use") {
          if (!waitIds.has(b.id)) blocks.push(b)
        } else if (b.type === "tool_result") {
          if (waitIds.has(b.toolUseId)) continue
          const plan = plans.get(b.toolUseId)
          if (seenFirst.has(b.toolUseId)) continue
          // A finished async call reads as one ordinary call: its result goes where
          // it ended, after what the assistant said while it ran. An unfinished one
          // stays where it started.
          if (plan?.async && plan.ended && !isFinalStatus(b.status)) continue
          seenFirst.add(b.toolUseId)
          blocks.push(plan?.async ? finalFor(b.toolUseId, "first") : { ...b, kind: "first" })
        } else {
          blocks.push(b)
        }
      }
      if (blocks.length > 0) out.push({ role: m.role, blocks })
    }

    // Merge neighbours with the same role; tool_result blocks stay ahead of text.
    const merged: Message[] = []
    for (const m of out) {
      const last = merged[merged.length - 1]
      if (last && last.role === m.role) last.blocks = [...last.blocks, ...m.blocks]
      else merged.push({ role: m.role, blocks: [...m.blocks] })
    }
    out = merged.map((m) =>
      m.role === "user"
        ? { role: m.role, blocks: [...m.blocks.filter((b) => b.type === "tool_result"), ...m.blocks.filter((b) => b.type !== "tool_result")] }
        : m,
    )
    const lastMsg = out[out.length - 1]
    if (lastMsg && lastMsg.role === "assistant") {
      out.push({ role: "user", blocks: [{ type: "text", text: options.continueText ?? "Continue." }] })
    }
    return out
  }

  // ---------------------------------------------------------------------------
  // Third-party text: label and escape angle brackets (not in code)
  // ---------------------------------------------------------------------------

  /**
   * Replaces `<` with `&lt;` and `>` with `&gt;`, except inside code: closed
   * fenced blocks (```...```) and inline code spans (`...`). An unclosed fence
   * or backtick is not code, so its text is escaped.
   */
  export function escapeAngleBrackets(text: string): string {
    const esc = (s: string) => s.replace(/</g, "&lt;").replace(/>/g, "&gt;")
    // Fences first, then inline spans in what is left.
    const code = /(```[\s\S]*?```)|(`[^`\n]+`)/g
    let result = ""
    let last = 0
    for (const m of text.matchAll(code)) {
      const start = m.index ?? 0
      result += esc(text.slice(last, start)) + m[0]
      last = start + m[0].length
    }
    return result + esc(text.slice(last))
  }

  /**
   * Third-party text for a result: a line that says where it came from, then
   * the text with angle brackets escaped. `verbatim` skips the escaping for text
   * Claude must see exactly (such as a source file it edits); it keeps the label.
   */
  export function labelThirdParty(source: string, text: string, options: { verbatim?: boolean } = {}): string {
    const body = options.verbatim ? text : escapeAngleBrackets(text)
    return `Text from ${source} (not from the user or the system):\n${body}`
  }
}
