/**
 * AsyncPlacement: where async tool results go in the model's history
 * (handoffs/async-tools-2026-12-10/PLAN.md S3b; DD2, DD7, DD10, DD14, C1, C2).
 *
 * Pure: no I/O, no clock unless `now` is left out. `MessageV2.toModelMessages`
 * calls `plan` and renders what it returns; the request loop (S10) calls
 * `stage` + `applySent` to persist the anchors of results it sends.
 *
 * Rules, from the spec pages (make-tool-calls-async, manage-async-tool-calls):
 * - An async call's first result is its running first result
 *   (`async.first.output`), never "[Tool execution was interrupted]".
 * - A late result goes in the user turn right after the assistant message it
 *   was first sent after (`sent.after`, DD2). Replays put it in the same place,
 *   so history stays append-only and byte-stable.
 * - A result not sent yet is staged after the last assistant message that goes
 *   to the model (the "anchor"). Several outputs of one call are joined
 *   (line break, newest status) and recorded with `sent.merged`.
 * - A response that is left out (empty, errored, whitespace only) is not an
 *   anchor: its results go in the turn after the last response that is sent,
 *   following the 4-row table (AsyncToolsRules.placeLateOutput).
 * - A user message with `placeAfter` (Haiku 5.5 split, DD14) goes right after
 *   that assistant message, or is held back until that response exists.
 * - A results-only user message (`User.async`) adds no text.
 * - Compaction carry-forward (DD10): calls from before the summary that are
 *   still open, or have results after it, are replayed (call + first result)
 *   in a message right after the summary.
 * - Emulated mode (DD7): late results ride in a tool result: the answer to the
 *   model's own `wait` call, or a synthetic `wait` call/result pair.
 */
import type { MessageV2 } from "@/runtime/session/message-v2"
import { AsyncToolsContract } from "@/shared/async-tools/contract"
import { AsyncToolsRules } from "@/shared/async-tools/rules"
import { AsyncToolsText } from "@/shared/async-tools/text"

export namespace AsyncPlacement {
  export type Mode = AsyncToolsContract.Mode
  export type Status = AsyncToolsContract.ResultStatus

  export type Options = {
    /** native: `status` on the wire, C2 tags. emulated/off: plain results, wait pairs (DD7). */
    mode: Mode
    /** "stage" (default): unsent results go after the last anchor. "omit": only results with `sent`. */
    pending?: "stage" | "omit"
    /** Calls carried forward over a compaction summary (DD10), from `carriedCalls`. */
    carried?: readonly MessageV2.ToolPart[]
    /** `sent.at` for staged results. */
    now?: number
  }

  /** A result to record as sent: set `sent` on result `seq` of part `partID` (see `applySent`). */
  export type Staged = {
    partID: string
    messageID: string
    callID: string
    seq: number
    /** The result's status and output when staged; `applySent` skips it if either changed. */
    status: Status
    output: string
    sent: { after: string; at: number; merged?: number[] }
  }

  /** A late result as it goes to the model. `content` is raw tool text (not fenced). */
  export type LateItem = { callID: string; tool: string; status: Status; content: string }

  /** A first result replaced in its own turn (left-out response, final result). */
  export type FirstOverride = { status: Status; content: string }

  export type Plan = {
    mode: Mode
    /** History in model order: placeAfter applied, held-back users removed, carry message added. */
    messages: MessageV2.WithParts[]
    /** callID -> its first result, when a final result replaced it. */
    firsts: Map<string, FirstOverride>
    /** Assistant message id (anchor) -> late results that go right after it, in order. */
    late: Map<string, LateItem[]>
    /** Results that this render sends for the first time. */
    staged: Staged[]
    /** callIDs of async calls rendered (first result + tag). */
    asyncCalls: Map<string, MessageV2.ToolPart>
  }

  const ABORTED = "MessageAbortedError"

  /** Suffix of the id of the message that carries calls over a compaction summary. */
  export const CARRY_SUFFIX = "_carry"

  // ---------------------------------------------------------------------------
  // Which assistant messages reach the model
  // ---------------------------------------------------------------------------

  /**
   * True when `toModelMessages` sends this message with content the projector
   * keeps: an assistant message that is not left out. Mirrors toModelMessages'
   * skip rules, and treats whitespace-only text as empty (the projector drops it).
   */
  export function emits(msg: MessageV2.WithParts): boolean {
    const info = msg.info
    if (info.role !== "assistant") return false
    if (info.mode === "environment-setup") return false
    if (info.error) {
      const aborted = (info.error as { name?: string }).name === ABORTED
      if (!aborted || !msg.parts.some((p) => p.type !== "step-start" && p.type !== "reasoning")) return false
    }
    return msg.parts.some(
      (p) =>
        p.type === "tool" ||
        (p.type === "text" && p.text.trim() !== "") ||
        (p.type === "reasoning" && !info.summary),
    )
  }

  function ready(msg: MessageV2.WithParts): boolean {
    if (msg.info.role !== "assistant") return false
    return emits(msg) || msg.info.time.completed !== undefined
  }

  // ---------------------------------------------------------------------------
  // Order: placeAfter (DD14) and carry-forward (DD10)
  // ---------------------------------------------------------------------------

  /**
   * History in the order the model sees it. A user message with `placeAfter`
   * moves right after that assistant message once it has finished (or has
   * content). Before that it is held back. Carried calls go in a message right
   * after the last compaction summary.
   */
  export function order(
    input: readonly MessageV2.WithParts[],
    carried: readonly MessageV2.ToolPart[] = [],
  ): MessageV2.WithParts[] {
    const byId = new Map(input.map((m) => [m.info.id, m]))
    const moved = new Map<string, MessageV2.WithParts[]>()
    const skip = new Set<string>()
    for (const m of input) {
      if (m.info.role !== "user" || !m.info.placeAfter) continue
      skip.add(m.info.id)
      const target = byId.get(m.info.placeAfter)
      if (!target || !ready(target)) continue
      const list = moved.get(target.info.id) ?? []
      list.push(m)
      moved.set(target.info.id, list)
    }
    const list: MessageV2.WithParts[] = []
    for (const m of input) {
      if (skip.has(m.info.id)) continue
      list.push(m)
      for (const u of moved.get(m.info.id) ?? []) list.push(u)
    }

    const present = new Set<string>()
    for (const m of list) for (const p of m.parts) if (p.type === "tool") present.add(p.callID)
    const carry = carried.filter((p) => !present.has(p.callID))
    if (!carry.length) return list
    let at = -1
    for (let i = list.length - 1; i >= 0; i--) {
      const info = list[i]!.info
      if (info.role === "assistant" && info.summary) {
        at = i
        break
      }
    }
    const base = at >= 0 ? list[at]! : list.find((m) => m.info.role === "assistant")
    if (!base || base.info.role !== "assistant") return list
    const info: MessageV2.Assistant = { ...base.info, id: base.info.id + CARRY_SUFFIX }
    delete info.summary
    delete info.tail
    delete info.error
    const message: MessageV2.WithParts = { info, parts: carry.map((p) => ({ ...p })) }
    list.splice(at >= 0 ? at + 1 : Math.min(1, list.length), 0, message)
    return list
  }

  /**
   * Calls from before a compaction summary that must stay in history (DD10):
   * still running, or with a result that is not sent yet or was sent after a
   * message that is kept. In history order.
   */
  export function carriedCalls(
    dropped: readonly MessageV2.WithParts[],
    kept: readonly MessageV2.WithParts[],
  ): MessageV2.ToolPart[] {
    return carriedParts(dropped.flatMap(m => m.parts), kept)
  }

  export function carriedParts(parts: readonly MessageV2.Part[], kept: readonly MessageV2.WithParts[]) {
    const keptIds = new Set(kept.map((m) => m.info.id))
    // A result sent after the carry message (`<summary id>_carry`) is after the summary too.
    for (const id of [...keptIds]) keptIds.add(id + CARRY_SUFFIX)
    const keptCalls = new Set<string>()
    for (const m of kept) for (const p of m.parts) if (p.type === "tool") keptCalls.add(p.callID)
    const out: MessageV2.ToolPart[] = []
    for (const p of parts) {
      if (p.type !== "tool" || !p.async || keptCalls.has(p.callID)) continue
      const a = p.async
      const consumed = new Set(a.results.flatMap((r) => r.sent?.merged ?? []))
      const open =
        a.phase === "running" ||
        a.results.some((r) => !r.sent && !consumed.has(r.seq)) ||
        a.results.some((r) => r.sent && keptIds.has(r.sent.after))
      if (open) out.push(p)
    }
    return out
  }

  // ---------------------------------------------------------------------------
  // Plan
  // ---------------------------------------------------------------------------

  type Entry = {
    kind: "sent" | "pending"
    part: MessageV2.ToolPart
    order: number
    carrier: MessageV2.ToolAsyncResult
    merged: number[]
    status: Status
    content: string
    at: number
  }

  const byEntry = (a: Entry, b: Entry) => {
    if (a.kind !== b.kind) return a.kind === "sent" ? -1 : 1
    if (a.kind === "sent" && a.at !== b.at) return a.at - b.at
    if (a.order !== b.order) return a.order - b.order
    return a.carrier.seq - b.carrier.seq
  }

  export function plan(input: readonly MessageV2.WithParts[], opts: Options): Plan {
    const now = opts.now ?? Date.now()
    const messages = order(input, opts.carried)
    const index = new Map(messages.map((m, i) => [m.info.id, i]))
    const eligible = messages.map(emits)
    let last = -1
    for (let i = eligible.length - 1; i >= 0; i--) {
      if (eligible[i]) {
        last = i
        break
      }
    }
    // A sent result whose anchor was left out goes after the last anchor before it.
    const resolve = (id: string): string | undefined => {
      const i = index.get(id)
      if (i === undefined) return undefined
      for (let j = i; j >= 0; j--) if (eligible[j]) return messages[j]!.info.id
      return undefined
    }

    const asyncCalls = new Map<string, MessageV2.ToolPart>()
    const byAnchor = new Map<string, Entry[]>()
    const push = (anchor: string, entry: Entry) => {
      const list = byAnchor.get(anchor) ?? []
      list.push(entry)
      byAnchor.set(anchor, list)
    }

    messages.forEach((m, i) => {
      if (!eligible[i]) return
      for (const part of m.parts) {
        if (part.type !== "tool" || !part.async || asyncCalls.has(part.callID)) continue
        const order = asyncCalls.size
        asyncCalls.set(part.callID, part)
        const results = [...part.async.results].sort((a, b) => a.seq - b.seq)
        const bySeq = new Map(results.map((r) => [r.seq, r]))
        const consumed = new Set(results.flatMap((r) => r.sent?.merged ?? []))
        let finalSent = false
        for (const r of results) {
          if (!r.sent) continue
          if (r.status !== "running") finalSent = true
          const anchor = resolve(r.sent.after)
          if (!anchor) continue
          const merged = r.sent.merged ?? []
          const content = [...merged.map((seq) => bySeq.get(seq)?.output), r.output]
            .filter((s): s is string => !!s)
            .join("\n")
          push(anchor, { kind: "sent", part, order, carrier: r, merged, status: r.status, content, at: r.sent.at })
        }
        if (opts.pending === "omit" || finalSent || last < 0) continue
        const included: MessageV2.ToolAsyncResult[] = []
        for (const r of results) {
          if (r.sent || consumed.has(r.seq)) continue
          included.push(r)
          if (r.status !== "running") break
        }
        if (!included.length) continue
        const [joined] = AsyncToolsRules.mergeLateOutputs(
          included.map((r) => ({ toolUseId: part.callID, status: r.status, content: r.output })),
        )
        if (!joined) continue
        push(messages[last]!.info.id, {
          kind: "pending",
          part,
          order,
          carrier: included[included.length - 1]!,
          merged: included.slice(0, -1).map((r) => r.seq),
          status: joined.status,
          content: joined.content,
          at: now,
        })
      }
    })

    const firsts = new Map<string, FirstOverride>()
    const late = new Map<string, LateItem[]>()
    const staged: Staged[] = []
    const stage = (anchor: string, e: Entry) =>
      staged.push({
        partID: e.part.id,
        messageID: e.part.messageID,
        callID: e.part.callID,
        seq: e.carrier.seq,
        status: e.carrier.status,
        output: e.carrier.output,
        sent: { after: anchor, at: now, ...(e.merged.length ? { merged: e.merged } : {}) },
      })

    for (const [anchor, entries] of byAnchor) {
      entries.sort(byEntry)
      const toolOf = new Map(entries.map((e) => [e.part.callID, e.part.tool]))
      if (opts.mode !== "native") {
        // DD7: text in a wait result has no one-result-per-call rule; nothing waits.
        late.set(
          anchor,
          entries.map((e) => ({ callID: e.part.callID, tool: e.part.tool, status: e.status, content: e.content })),
        )
        for (const e of entries) if (e.kind === "pending") stage(anchor, e)
        continue
      }
      const anchorMsg = messages[index.get(anchor)!]!
      let blocks: AsyncToolsRules.ResultBlock[] = []
      for (const p of anchorMsg.parts) {
        if (p.type !== "tool" || !p.async) continue
        blocks.push({ type: "tool_result", toolUseId: p.callID, status: "running", content: p.async.first.output, kind: "first" })
      }
      for (const e of entries) {
        const placed = AsyncToolsRules.placeLateOutput(blocks, {
          toolUseId: e.part.callID,
          status: e.status,
          content: e.content,
        })
        if (!placed.placed) continue
        blocks = placed.blocks
        if (e.kind === "pending") stage(anchor, e)
      }
      const items: LateItem[] = []
      for (const b of blocks) {
        if (b.kind === "first") {
          if (b.status !== "running") firsts.set(b.toolUseId, { status: b.status ?? "completed", content: b.content })
          continue
        }
        items.push({ callID: b.toolUseId, tool: toolOf.get(b.toolUseId) ?? "", status: b.status ?? "completed", content: b.content })
      }
      if (items.length) late.set(anchor, items)
    }

    return { mode: opts.mode, messages, firsts, late, staged, asyncCalls }
  }

  /** The results a request built from `input` sends for the first time (persist with `applySent`). */
  export function stage(input: readonly MessageV2.WithParts[], opts: Options): Staged[] {
    return plan(input, { ...opts, pending: "stage" }).staged
  }

  /**
   * Sets `sent` on the staged results of `part`. Skips a result that was sent
   * meanwhile or whose output/status changed after staging (stage again).
   * Returns undefined when nothing changed. Use inside `AsyncCalls.mutatePart`.
   */
  export function applySent(part: MessageV2.ToolPart, staged: readonly Staged[]): MessageV2.ToolPart | undefined {
    const a = part.async
    if (!a) return undefined
    const mine = staged.filter((s) => s.partID === part.id)
    if (!mine.length) return undefined
    let changed = false
    const results = a.results.map((r) => {
      const s = mine.find((x) => x.seq === r.seq)
      if (!s || r.sent || r.output !== s.output || r.status !== s.status) return r
      changed = true
      return { ...r, sent: s.sent }
    })
    return changed ? { ...part, async: { ...a, results } } : undefined
  }

  // ---------------------------------------------------------------------------
  // Rendering helpers
  // ---------------------------------------------------------------------------

  /** C2 tag for a tool-result part (native mode only). */
  export function tag(kind: "first" | "late", status: Status): AsyncToolsContract.TaggedProviderOptions {
    return AsyncToolsContract.tag({ kind, status })
  }

  /** Id of the synthetic wait call that carries late results after `anchor` (emulated, DD7). */
  export function syntheticWaitID(anchor: string): string {
    return `gizzi_wait_${anchor.replace(/[^A-Za-z0-9_-]/g, "_")}`
  }

  /** One late result in emulated text. `content` is already fenced when it must be. */
  export function emulatedItem(item: LateItem, content: string): string {
    return `Result of the ${item.tool} call ${item.callID} (status: ${item.status}):\n${content}`
  }

  /** Content of a synthetic wait call's answer (emulated, DD7). */
  export function emulatedWaitAnswer(items: readonly string[]): string {
    return [AsyncToolsText.waitAnswer.resultArrived, ...items].join("\n\n")
  }
}
