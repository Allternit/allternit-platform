import { createHash } from "node:crypto"

/**
 * The model's own edits to the conversation it is sent, after Freehand
 * (github.com/microsoft/FreeHand, MIT; see THIRD-PARTY-NOTICES.md).
 *
 * The stored conversation is append-only and never changes here. An edit
 * replaces its first `covered` messages on the way to the provider; everything
 * said later is added after the edited part unchanged. When the covered part of
 * the stored conversation is no longer the one that was edited (a revert, a
 * clear, a compaction), the edit no longer applies and the stored one is sent.
 *
 * An edit carries no authority. Permissions never read the conversation.
 */
export namespace ContextEdit {
  export interface Format<T> {
    /** One message in this engine's request format. Throws on anything else. */
    parse(value: unknown): T
    role(item: T): string
    /** Every text a user message carries. */
    userTexts(item: T): string[]
    calls(item: T): string[]
    results(item: T): string[]
    /** What the message says, without reasoning or provider metadata. */
    content(item: T): unknown
    /** Undefined when nothing but reasoning was in it. */
    withoutReasoning(item: T): T | undefined
    /** Fit for another model: no reasoning, no provider metadata. */
    portable(item: T): T | undefined
  }

  export interface Edit<T> {
    items: T[]
    /** How many stored messages the edit stands for, and what they said. */
    covered: number
    hash: string
    /**
     * Stored messages before this index lose their reasoning: it was produced
     * against the conversation before the edit, and some models reject that.
     */
    strip: number
    /** Stored messages when it was made. Replies after them were to the edited context. */
    made: number
    model: string
  }

  export function digest<T>(items: T[], format: Format<T>) {
    const hash = createHash("sha256")
    for (const item of items) hash.update(JSON.stringify(format.content(item)) + "\0")
    return hash.digest("hex")
  }

  export function applies<T>(edit: Edit<T>, history: T[], format: Format<T>) {
    return history.length >= edit.covered && digest(history.slice(0, edit.covered), format) === edit.hash
  }

  /** What to send: the edited part, then everything stored since. */
  export function view<T>(edit: Edit<T> | undefined, history: T[], model: string, format: Format<T>): T[] {
    if (!edit || !applies(edit, history, format)) return history
    const items = edit.model === model ? edit.items : keep(edit.items, format.portable)
    const since = history.slice(edit.covered)
    const bound = Math.max(0, edit.strip - edit.covered)
    return [...items, ...keep(since.slice(0, bound), format.withoutReasoning), ...since.slice(bound)]
  }

  function keep<T>(items: T[], change: (item: T) => T | undefined): T[] {
    return items.map(change).filter((item): item is T => item !== undefined)
  }

  /** One message per line, so line tools work on it as well as jq. */
  export function serialize(items: unknown[]) {
    return `{"items":[\n${items.map((item) => JSON.stringify(item)).join(",\n")}\n]}\n`
  }

  /**
   * Read an edited file. The model may remove anything, shorten tool results and
   * its own messages, and add assistant notes and images. It may not put words in
   * the user's mouth, invent tool calls, or drop the request it is working on.
   */
  export function parse<T>(raw: string, input: { sent: T[]; required: string[]; format: Format<T> }): T[] {
    const { sent, required, format } = input
    let value: unknown
    try {
      value = JSON.parse(raw)
    } catch (error) {
      throw new Error(`it is not valid JSON (${error instanceof Error ? error.message : "parse error"})`)
    }
    const list = (value as { items?: unknown } | null)?.items
    if (!Array.isArray(list) || list.length === 0) throw new Error('it must be {"items": [...]} with at least one message')
    const items = list.map((entry, i) => {
      try {
        return format.parse(entry)
      } catch {
        throw new Error(`message ${i} does not have the format of the messages in the file`)
      }
    })

    const said = new Set(sent.flatMap((item) => (format.role(item) === "user" ? format.userTexts(item) : [])))
    const known = new Set(sent.flatMap(format.calls))
    const called = new Set<string>()
    const open = new Set<string>()
    const present = new Set<string>()
    if (format.role(items[0]!) !== "user") throw new Error("the first message must be a user message")
    for (const [i, item] of items.entries()) {
      const role = format.role(item)
      if (role !== "user" && role !== "assistant" && role !== "tool") throw new Error(`message ${i} has the role "${role}"`)
      if (role === "assistant" && open.size) throw new Error(`the tool call ${[...open][0]} has no result`)
      if (role === "user")
        for (const text of format.userTexts(item)) {
          if (!said.has(text))
            throw new Error(`message ${i} has user text that was not in the conversation; write your own notes as assistant messages`)
          present.add(text)
        }
      for (const id of format.calls(item)) {
        if (!known.has(id)) throw new Error(`message ${i} has the tool call ${id}, which was never made`)
        if (called.has(id)) throw new Error(`the tool call ${id} appears twice`)
        called.add(id)
        open.add(id)
      }
      for (const id of format.results(item)) {
        if (!called.has(id)) throw new Error(`message ${i} has a result for ${id}, but its tool call is gone`)
        open.delete(id)
      }
      if (role !== "assistant" && open.size) throw new Error(`the tool call ${[...open][0]} has no result`)
    }
    if (open.size) throw new Error(`the tool call ${[...open][0]} has no result`)
    if (required.some((text) => !present.has(text))) throw new Error("the user's current request must stay in it unchanged")
    return items
  }

  /**
   * Make an edit out of parsed messages. `history` is the stored conversation
   * now; `covered` of it was in the file the model edited.
   */
  export function create<T>(input: {
    items: T[]
    sent: T[]
    history: T[]
    covered: number
    model: string
    bindsReasoning: boolean
    format: Format<T>
  }): Edit<T> {
    const { items, sent, history, covered, model, bindsReasoning, format } = input
    // Reasoning before the first change still matches what came before it.
    let same = 0
    while (same < items.length && same < sent.length && JSON.stringify(items[same]) === JSON.stringify(sent[same])) same++
    return {
      items: bindsReasoning ? [...items.slice(0, same), ...keep(items.slice(same), format.withoutReasoning)] : items,
      covered,
      hash: digest(history.slice(0, covered), format),
      strip: bindsReasoning ? history.length : 0,
      made: history.length,
      model,
    }
  }
}
