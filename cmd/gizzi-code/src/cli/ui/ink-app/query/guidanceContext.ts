import { createHash, randomUUID } from 'crypto'
import { lstat, mkdir, readFile, rename, rm, writeFile } from 'fs/promises'
import { dirname } from 'path'
import { z } from 'zod/v4'
import { ContextEdit } from '@/runtime/session/context-edit'
import { ProviderTransform } from '@/runtime/providers/adapters/transform'
import type { Tools } from '../Tool'
import type { AssistantMessage, Message, UserMessage } from '../types/message'
import { leanContextFile, leanContextStateFile } from '../utils/guidanceContextPath'
import { createAssistantMessage, createUserMessage, normalizeMessagesForAPI } from '../utils/messages'

/** Lean's editable context for Ink. The transcript is never rewritten: an edit
 * only changes what is sent. Rules and limits live in runtime/session/context-edit.ts. */
const FILE_LIMIT = 64 * 1024 * 1024
type Block = { type: string; [key: string]: unknown }
type Item = { role: 'user' | 'assistant'; content: Block[] }
type Edit = ContextEdit.Edit<Item>
type State = {
  active?: Edit
  accepted?: Edit
  pending?: boolean
  file?: { sha: string; covered: number; hash: string }
}

const REASONING = new Set(['thinking', 'redacted_thinking'])
const itemSchema = z.object({
  role: z.enum(['user', 'assistant']),
  content: z.union([z.string(), z.array(z.object({ type: z.string() }).passthrough())]),
}).strict()
const USER_BLOCKS = new Set(['text', 'image', 'document', 'tool_result'])

function withoutReasoning(item: Item): Item | undefined {
  if (item.role !== 'assistant') return item
  const content = item.content.filter(block => !REASONING.has(block.type))
  return content.length ? { ...item, content } : undefined
}

export const inkContextFormat: ContextEdit.Format<Item> = {
  parse(value) {
    const item = itemSchema.parse(value)
    const content = (typeof item.content === 'string' ? [{ type: 'text', text: item.content }] : item.content) as Block[]
    if (!content.length) throw new Error('empty message')
    for (const block of content) {
      if (item.role === 'user' && !USER_BLOCKS.has(block.type)) throw new Error('unsupported user block')
      if (block.type === 'text' && typeof block.text !== 'string') throw new Error('invalid text block')
      if (block.type === 'tool_use' && (typeof block.id !== 'string' || typeof block.name !== 'string')) throw new Error('invalid tool call')
      if (block.type === 'tool_result' && typeof block.tool_use_id !== 'string') throw new Error('invalid tool result')
    }
    return { role: item.role, content }
  },
  role: item => item.role,
  userTexts: item => item.content.flatMap(b => (b.type === 'text' ? [String(b.text)] : [])),
  calls: item => item.content.flatMap(b => (b.type === 'tool_use' ? [String(b.id)] : [])),
  results: item => item.content.flatMap(b => (b.type === 'tool_result' ? [String(b.tool_use_id)] : [])),
  content: item => [item.role, withoutReasoning(item)?.content ?? []],
  withoutReasoning,
  portable: withoutReasoning,
}
const format = inkContextFormat
const sha = (text: string) => createHash('sha256').update(text).digest('hex')

/** The request as the provider client will build it from these messages. */
const toItems = (messages: (UserMessage | AssistantMessage)[]): Item[] =>
  messages.map(m => format.parse(JSON.parse(JSON.stringify({ role: m.message.role, content: m.message.content }))))
const requestItems = (messages: Message[], tools: Tools) => toItems(normalizeMessagesForAPI(messages, tools))

function toMessages(items: Item[]): (UserMessage | AssistantMessage)[] {
  return items.map(item =>
    item.role === 'user'
      ? createUserMessage({ content: item.content as never, isMeta: true })
      : createAssistantMessage({ content: item.content as never }))
}

export async function loadInkContext(model: string, tools: Tools) {
  // Frozen here: a turn stays on the transcript it started with.
  const file = leanContextFile()
  const statePath = leanContextStateFile()
  let state: State = await readFile(statePath, 'utf8').then(
    text => JSON.parse(text) as State,
    error => {
      if ((error as NodeJS.ErrnoException).code === 'ENOENT') return {}
      throw error
    },
  )
  const save = async () => {
    await mkdir(dirname(statePath), { recursive: true })
    const temporary = `${statePath}.${randomUUID()}.tmp`
    await writeFile(temporary, JSON.stringify(state), { mode: 0o600 })
    await rename(temporary, statePath)
  }
  const edited = (items: Item[]) => state.active !== undefined && ContextEdit.applies(state.active, items, format)

  return {
    file,
    get pending() {
      return state.pending === true
    },
    /** What to send. The same messages when no edit is in effect. */
    view(messages: Message[]): Message[] {
      if (!state.active) return messages
      const stored = normalizeMessagesForAPI(messages, tools)
      const items = toItems(stored)
      if (!edited(items)) return messages
      // Messages since the edit go out unchanged. Kept as they are, their usage
      // still measures the context for the status line and the auto-summary.
      const since = stored.slice(Math.max(state.active.covered, state.active.made))
      const sent = ContextEdit.view(state.active, items, model, format)
      return [...toMessages(sent.slice(0, sent.length - since.length)), ...since]
    },
    /** Take up a changed file. Returns a line for the model when there was one. */
    async adopt(messages: Message[]): Promise<string | undefined> {
      const written = state.file
      if (!written) return undefined
      try {
        const stat = await lstat(file)
        if (!stat.isFile()) throw new Error('it is no longer a regular file')
        if (stat.size > FILE_LIMIT) throw new Error(`it is larger than ${FILE_LIMIT / 1024 / 1024} MB`)
        const raw = await readFile(file, 'utf8')
        if (sha(raw) === written.sha) return undefined
        const history = requestItems(messages, tools)
        const base = history.slice(0, written.covered)
        if (base.length < written.covered || ContextEdit.digest(base, format) !== written.hash)
          throw new Error('the conversation it was based on has changed since')
        const sent = ContextEdit.view(state.active, base, model, format)
        // The request being worked on: the last thing the person typed.
        const typed = messages.findLast(m => m.type === 'user' && !m.isMeta && !m.toolUseResult &&
          !(Array.isArray(m.message.content) && m.message.content.some(b => b.type === 'tool_result')))
        const own = typed ? requestItems([typed], tools).flatMap(format.userTexts).map(t => t.trim()) : []
        const required = base.flatMap(item => (item.role === 'user' ? format.userTexts(item) : [])).filter(t => own.includes(t.trim()))
        const items = ContextEdit.parse(raw, { sent, required, format })
        state = { ...state, pending: true, active: ContextEdit.create({
          items, sent, history, covered: written.covered, model, bindsReasoning: ProviderTransform.bindsThinking(model), format,
        }) }
        await save()
        return `[harness] loaded your edited context (${sent.length} -> ${items.length} messages); the current turn follows it.`
      } catch (error) {
        if ((error as NodeJS.ErrnoException).code === 'ENOENT') return undefined
        const reason = error instanceof Error ? error.message : 'it could not be read'
        return `[harness] your context edit was not used: ${reason}. The context before it is still in effect.`
      }
    },
    /** Write the file the model may edit during this turn. */
    async publish(messages: Message[]) {
      const stored = requestItems(messages, tools)
      const text = ContextEdit.serialize(ContextEdit.view(state.active, stored, model, format))
      const directory = dirname(file)
      await mkdir(directory, { recursive: true, mode: 0o700 })
      if ((await lstat(directory)).isSymbolicLink()) throw new Error('Lean context directory is a symbolic link')
      // State first: a stop in between leaves an old file, which then fails its check.
      state = { ...state, file: { sha: sha(text), covered: stored.length, hash: ContextEdit.digest(stored, format) } }
      await save()
      const temporary = `${file}.${randomUUID()}.tmp`
      try {
        await writeFile(temporary, text, { mode: 0o600 })
        await rename(temporary, file)
      } finally {
        await rm(temporary, { force: true })
      }
    },
    /** The provider refused the request: go back to the last edit it took. */
    async reject(reason: string) {
      state = { active: state.accepted, accepted: state.accepted, file: state.file }
      await save()
      return `[harness] the provider rejected your edited context, so the last accepted one was restored. Error: ${reason.slice(0, 1500)}`
    },
    async accept() {
      if (!state.pending) return
      state = { active: state.active, accepted: state.active, file: state.file }
      await save()
    },
  }
}
