import fs from "node:fs/promises"
import path from "node:path"
import { createHash, randomUUID } from "node:crypto"
import { modelMessageSchema, type ModelMessage } from "ai"
import { Global } from "@/runtime/context/global"
import { VmSession } from "@/runtime/context/vm/vm-session"
import { ProviderTransform } from "@/runtime/providers/adapters/transform"
import type { Provider } from "@/runtime/providers/provider"
import { Log } from "@/shared/util/log"
import { ContextEdit } from "./context-edit"
import { PromptSegments } from "./prompt-segments"
import { Storage } from "./storage/storage"
import { SessionTrace } from "./trace"

/**
 * Lean's editable context: the conversation as the model will be sent it, in a
 * file its bash can change. The stored messages stay as they were; the person
 * always sees the whole conversation.
 */
export namespace GuidanceContext {
  const log = Log.create({ service: "session.guidance-context" })
  const FILE_LIMIT = 64 * 1024 * 1024

  type Edit = ContextEdit.Edit<ModelMessage>
  /** `active` is in use; `accepted` is the last one a provider took. */
  type State = { active?: Edit; accepted?: Edit; pending?: boolean }
  /** The file as gizzi last wrote it, and the stored messages behind it. */
  type Written = { sha: string; covered: number; hash: string }

  type Part = { type: string; [key: string]: unknown }
  const parts = (item: ModelMessage): Part[] =>
    typeof item.content === "string" ? [{ type: "text", text: item.content }] : (item.content as unknown as Part[])
  const REASONING = new Set(["reasoning", "redacted-reasoning"])

  function drop(item: ModelMessage, metadata: boolean): ModelMessage | undefined {
    if (typeof item.content === "string" && !metadata) return item
    const { providerOptions, ...message } = item as ModelMessage & { providerOptions?: unknown }
    const content = typeof item.content === "string" ? item.content : parts(item)
      .filter((part) => item.role !== "assistant" || !REASONING.has(part.type))
      .map((part) => {
        if (!metadata) return part
        const { providerOptions: _, ...rest } = part
        return rest
      })
    if (content.length === 0) return undefined
    return { ...message, ...(metadata || providerOptions === undefined ? {} : { providerOptions }), content } as ModelMessage
  }

  export const format: ContextEdit.Format<ModelMessage> = {
    parse(value) {
      const item = modelMessageSchema.parse(value) as ModelMessage
      // Approvals are answered by the person, never written into the conversation.
      if (item.role === "tool" && parts(item).some((part) => part.type !== "tool-result")) throw new Error("unsupported tool part")
      if (parts(item).some((part) => String(part.type).includes("approval"))) throw new Error("unsupported approval part")
      return item
    },
    role: (item) => item.role,
    userTexts: (item) => parts(item).flatMap((part) => (part.type === "text" ? [String(part.text)] : [])),
    calls: (item) => parts(item).flatMap((part) => (part.type === "tool-call" ? [String(part.toolCallId)] : [])),
    results: (item) => parts(item).flatMap((part) => (part.type === "tool-result" ? [String(part.toolCallId)] : [])),
    content: (item) => [item.role, parts(drop(item, true) ?? { ...item, content: [] } as ModelMessage)],
    withoutReasoning: (item) => drop(item, false),
    portable: (item) => drop(item, true),
  }

  const sha = (text: string) => createHash("sha256").update(text).digest("hex")
  const modelKey = (model: Provider.Model) => `${model.providerID}/${model.id}`
  /** The shape an item has once it went through the file. */
  const filed = (item: ModelMessage) => format.parse(JSON.parse(JSON.stringify(item)))

  export function directory(sessionID: string) {
    if (!/^[A-Za-z0-9_-]+$/.test(sessionID)) throw new Error("Invalid session id")
    return path.join(Global.Path.data, "guidance-context", sessionID)
  }
  export const file = (sessionID: string) => path.join(directory(sessionID), "context.json")

  /** Only where the model's bash runs on this machine and can reach the file. */
  export function available(session: { id: string; environment?: unknown }) {
    return !session.environment && process.platform !== "win32" && !VmSession.isEnabled() && !VmSession.get(session.id)
  }

  export async function load(sessionID: string) {
    const key = ["guidance_context", sessionID]
    const writtenKey = ["guidance_context_file", sessionID]
    let state = (await read<State>(key)) ?? {}
    const save = () => Storage.write(key, state)
    const record = (data: Record<string, unknown>) => SessionTrace.append({ sessionID, kind: "guidance.context", data })

    return {
      /** `history` as it goes to `model`. */
      view(history: ModelMessage[], model: Provider.Model) {
        return ContextEdit.view(state.active, history, modelKey(model), format)
      },
      /** Take up a changed file. Returns a line for the model when there was one. */
      async adopt(history: ModelMessage[], model: Provider.Model, required: string[]): Promise<string | undefined> {
        const written = await read<Written>(writtenKey)
        if (!written) return undefined
        let raw: string
        try {
          const stat = await fs.lstat(file(sessionID))
          if (!stat.isFile()) throw new Error("it is no longer a regular file")
          if (stat.size > FILE_LIMIT) throw new Error(`it is larger than ${FILE_LIMIT / 1024 / 1024} MB`)
          raw = await fs.readFile(file(sessionID), "utf8")
          if (sha(raw) === written.sha) return undefined
          const base = history.slice(0, written.covered)
          if (base.length < written.covered || ContextEdit.digest(base, format) !== written.hash)
            throw new Error("the conversation it was based on has changed since")
          const sent = ContextEdit.view(state.active, base, modelKey(model), format).map(filed)
          // A request that arrived after the file was written is not in it; it follows the edit.
          const said = new Set(base.flatMap((item) => (item.role === "user" ? format.userTexts(item) : [])))
          const items = ContextEdit.parse(raw, { sent, required: required.filter((text) => said.has(text)), format })
          state = {
            ...state,
            active: ContextEdit.create({
              items, sent, history, covered: written.covered, model: modelKey(model),
              bindsReasoning: ProviderTransform.bindsThinking(model.api.id), format,
            }),
            pending: true,
          }
          await save()
          record({ action: "edited", before: sent.length, after: items.length, bytes: Buffer.byteLength(raw) })
          return `[harness] loaded your edited context (${sent.length} -> ${items.length} messages); the current turn follows it.`
        } catch (error) {
          if ((error as NodeJS.ErrnoException).code === "ENOENT") return undefined
          const reason = error instanceof Error ? error.message : String(error)
          record({ action: "refused", reason })
          return `[harness] your context edit was not used: ${reason}. The context before it is still in effect.`
        }
      },
      /** Write the file the model may edit during this step. */
      async publish(history: ModelMessage[], model: Provider.Model, tail: string[]) {
        try {
          const stored = PromptSegments.withTail(history, tail)
          const text = ContextEdit.serialize(PromptSegments.withTail(this.view(history, model), tail))
          const dir = directory(sessionID)
          await fs.mkdir(dir, { recursive: true, mode: 0o700 })
          if ((await fs.lstat(dir)).isSymbolicLink()) throw new Error("context directory is a symbolic link")
          const temporary = path.join(dir, `.${randomUUID()}.tmp`)
          await fs.writeFile(temporary, text, { mode: 0o600 })
          // Recorded first: a stop between the two leaves the old file, which then
          // fails its own check instead of being taken for an edit of the new one.
          await Storage.write(writtenKey, { sha: sha(text), covered: stored.length, hash: ContextEdit.digest(stored, format) } satisfies Written)
          await fs.rename(temporary, file(sessionID))
        } catch (error) {
          log.warn("editable context not written", { sessionID, error })
          await Storage.remove(writtenKey).catch(() => {})
        }
      },
      /** The provider refused the request: go back to the last edit it took. */
      async reject(reason: string): Promise<string | undefined> {
        if (!state.pending) return undefined
        state = { active: state.accepted, accepted: state.accepted }
        await save()
        record({ action: "restored", reason: reason.slice(0, 1500) })
        return `[harness] the provider rejected your edited context, so the last accepted one was restored. Error: ${reason.slice(0, 1500)}`
      },
      async accept() {
        if (!state.pending) return
        state = { active: state.active, accepted: state.active }
        await save()
      },
    }
  }

  export async function remove(sessionID: string) {
    await fs.rm(directory(sessionID), { recursive: true, force: true })
    await Storage.remove(["guidance_context", sessionID]).catch(() => {})
    await Storage.remove(["guidance_context_file", sessionID]).catch(() => {})
  }

  async function read<T>(key: string[]): Promise<T | undefined> {
    return Storage.read<T>(key).catch((error) => {
      if (error instanceof Storage.NotFoundError) return undefined
      throw error
    })
  }
}
