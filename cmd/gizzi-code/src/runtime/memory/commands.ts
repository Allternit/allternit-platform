/**
 * Memory commands shared by `/memory …` (terminal UI) and `gizzi memory …` (shell).
 *
 *   summary [--regenerate]   the memory summary (SUMMARY.md): Overview + topics
 *   ask "<text>"             the engine changes memories; prints "Changed N" + the list
 *   undo                     revert the last ask (the engine keeps the undo for 15 minutes)
 *   list                     saved memories with refs (store:id)
 *   edit <ref> "<text>"      change one memory
 *   forget <ref>             delete one memory
 *
 * Everything goes through the Allternit API (`/api/v1/memory/summary*`,
 * `/memory/saved`, `/memory/drive/entries/:id`, `/cowork/memory/:id`), so the
 * engine, drive and bot rows stay one contract. The API is injected so tests
 * run with a fake.
 */
import { mkdir, readFile, rm, writeFile } from "node:fs/promises"
import { dirname, join } from "node:path"
import { gizziConfigHome } from "@/runtime/bots/bot-store"
import { PlatformApiError, PlatformSignedOutError, platformRequest } from "@/runtime/bots/platform-api"

export interface MemoryApi {
  request<T = any>(method: "GET" | "POST" | "PATCH" | "DELETE", path: string, body?: unknown): Promise<T>
}
/** Remembers the last ask's undo token between commands (a file for the shell, a variable in a session). */
export interface UndoSlot {
  get(): Promise<string | undefined>
  set(token: string | undefined): Promise<void>
}

export const NO_ENGINE_LINE = "Memory summary needs a running computer or Allternit Cloud brain."
export const SIGNED_OUT_LINE = "Not signed in to Allternit. Run `gizzi login` first."
export const OLD_RUNTIME_LINE = "This runtime has no memory summary yet. Update Allternit."

export const MEMORY_VERBS_USAGE = [
  "  summary [--regenerate]  show the memory summary (--regenerate rewrites it)",
  '  ask "<text>"            change memories in plain words; prints what changed',
  "  undo                    revert the last ask",
  "  list                    saved memories with refs",
  '  edit <ref> "<text>"     change one memory (ref = store:id from list)',
  "  forget <ref>            delete one memory",
]

export type Store = "drive" | "twin" | "facts" | "bot"
const STORES: Store[] = ["drive", "twin", "facts", "bot"]
export interface Saved {
  ref: string
  store: string
  id: string
  text: string
  created_at?: string
}

/** Split a command line into words; "double" or 'single' quotes keep spaces. */
export function splitArgs(raw: string): string[] {
  const out: string[] = []
  const re = /"((?:[^"\\]|\\.)*)"|'([^']*)'|(\S+)/g
  let m: RegExpExecArray | null
  while ((m = re.exec(raw))) out.push(m[1] !== undefined ? m[1].replace(/\\(["\\])/g, "$1") : (m[2] ?? m[3]!))
  return out
}

export function parseRef(ref: string): { store?: Store; id: string } {
  const i = ref.indexOf(":")
  if (i > 0 && STORES.includes(ref.slice(0, i) as Store)) return { store: ref.slice(0, i) as Store, id: ref.slice(i + 1) }
  return { id: ref }
}

/** One plain line for a failure. */
export function plainError(error: unknown, what?: string): string {
  if (error instanceof PlatformSignedOutError) return SIGNED_OUT_LINE
  if (error instanceof PlatformApiError) {
    if (error.status === 401) return SIGNED_OUT_LINE
    if (error.status === 503 || /no_engine/.test(error.message)) return NO_ENGINE_LINE
    if (error.status === 404) return what ?? OLD_RUNTIME_LINE
    return error.message
  }
  const text = error instanceof Error ? `${error.message} ${(error as any).cause?.code ?? ""}` : String(error)
  if (/ECONNREFUSED|ConnectionRefused|Unable to connect|fetch failed|ENOTFOUND|timed out|TimeoutError/i.test(text))
    return "Cannot reach the Allternit runtime. Start Allternit Desktop (or the local allternit-api) and try again."
  return error instanceof Error ? error.message : String(error)
}

// ── list ──────────────────────────────────────────────────────────────────────

export async function listSaved(api: MemoryApi): Promise<Saved[]> {
  const rows: Saved[] = []
  try {
    const res = await api.request<{ entries?: any[] }>("GET", "/api/v1/memory/saved")
    for (const e of res.entries ?? []) rows.push({ ref: String(e.ref ?? `${e.store}:${e.id}`), store: String(e.store), id: String(e.id), text: String(e.text ?? ""), created_at: e.created_at ? String(e.created_at) : undefined })
  } catch (error) {
    // Older runtime without /memory/saved: facts only, same refs.
    if (!(error instanceof PlatformApiError) || error.status !== 404) throw error
    const res = await api.request<{ facts?: any[] }>("GET", "/api/v1/memory/v2/facts?limit=500")
    for (const f of res.facts ?? []) rows.push({ ref: `facts:${f.id}`, store: "facts", id: String(f.id), text: String(f.fact ?? ""), created_at: f.valid_from ? String(f.valid_from) : undefined })
  }
  try {
    const res = await api.request<{ memory?: any[] }>("GET", "/api/v1/twin/memory")
    for (const m of res.memory ?? [])
      rows.push({ ref: `twin:${m.id}`, store: "twin", id: String(m.id), text: [m.subject, m.content].filter(Boolean).join(": "), created_at: String(m.updatedAt ?? m.createdAt ?? "") || undefined })
  } catch {
    // twin memory is optional
  }
  return rows.sort((a, b) => (b.created_at ?? "").localeCompare(a.created_at ?? ""))
}

export function formatList(rows: Saved[]): string {
  if (!rows.length) return "No memories."
  const w = Math.min(44, Math.max(3, ...rows.map((r) => r.ref.length)))
  const lines = [`${"REF".padEnd(w)}  TEXT`]
  for (const r of rows) {
    const flat = r.text.replace(/\s+/g, " ").trim()
    lines.push(`${r.ref.padEnd(w)}  ${flat.length > 80 ? flat.slice(0, 79) + "…" : flat}`)
  }
  return lines.join("\n")
}

// ── summary ───────────────────────────────────────────────────────────────────

interface SummaryBody {
  overview?: string
  sections?: { title: string; body: string }[]
  updated_at?: string | null
  stale?: boolean
  entry_count?: number
}

export function formatSummary(s: SummaryBody): string {
  if (!s.overview && !(s.sections ?? []).length) return "No summary yet. Run `/memory summary --regenerate` to write one."
  const out = ["# Overview", "", s.overview ?? ""]
  for (const sec of s.sections ?? []) out.push("", `## ${sec.title}`, "", sec.body)
  const foot = [s.updated_at ? `Updated ${s.updated_at}` : undefined, s.entry_count !== undefined ? `${s.entry_count} memories` : undefined].filter(Boolean).join(" · ")
  if (foot) out.push("", foot)
  if (s.stale) out.push("Memories changed since this was written. Run `/memory summary --regenerate`.")
  return out.join("\n")
}

export async function memorySummary(api: MemoryApi, regenerate: boolean): Promise<string> {
  const s = regenerate
    ? await api.request<SummaryBody>("POST", "/api/v1/memory/summary/regenerate", {})
    : await api.request<SummaryBody>("GET", "/api/v1/memory/summary")
  return formatSummary(s)
}

// ── ask / undo ────────────────────────────────────────────────────────────────

interface AskChange {
  op: "add" | "edit" | "forget"
  id: string
  text?: string
  before?: string
}

export function formatChanges(changes: AskChange[]): string {
  const lines = [`Changed ${changes.length}`]
  for (const c of changes) {
    if (c.op === "add") lines.push(`  + ${c.text}`)
    else if (c.op === "edit") lines.push(`  ~ ${c.before ?? c.id} -> ${c.text}`)
    else lines.push(`  - ${c.before ?? c.id}`)
  }
  if (changes.length) lines.push("Undo with `/memory undo` (kept for 15 minutes).")
  return lines.join("\n")
}

export async function memoryAsk(api: MemoryApi, undo: UndoSlot, text: string): Promise<string> {
  const r = await api.request<{ changes?: AskChange[]; undo_token?: string }>("POST", "/api/v1/memory/summary/ask", { text })
  const changes = r.changes ?? []
  await undo.set(changes.length ? r.undo_token : undefined)
  return formatChanges(changes)
}

export async function memoryUndo(api: MemoryApi, undo: UndoSlot): Promise<string> {
  const token = await undo.get()
  if (!token) return "Nothing to undo. Undo works for 15 minutes after /memory ask."
  try {
    const r = await api.request<{ restored?: number }>("POST", "/api/v1/memory/summary/undo", { undo_token: token })
    await undo.set(undefined)
    return `Undone. Restored ${r.restored ?? 0}.`
  } catch (error) {
    if (error instanceof PlatformApiError && error.status === 404) {
      await undo.set(undefined)
      return "Nothing to undo. Undo works for 15 minutes after /memory ask."
    }
    throw error
  }
}

// ── edit / forget by ref ──────────────────────────────────────────────────────

const enc = encodeURIComponent
type StoreCalls = {
  edit: (id: string, text: string) => Promise<string | undefined>
  forget: (id: string) => Promise<void>
}
function calls(api: MemoryApi): Record<Store, StoreCalls> {
  return {
    drive: {
      edit: async (id, text) => void (await api.request("PATCH", `/api/v1/memory/drive/entries/${enc(id)}`, { text })),
      forget: async (id) => void (await api.request("DELETE", `/api/v1/memory/drive/entries/${enc(id)}`)),
    },
    twin: {
      edit: async (id, text) => void (await api.request("PATCH", `/api/v1/twin/memory/${enc(id)}`, { content: text })),
      forget: async (id) => void (await api.request("DELETE", `/api/v1/twin/memory/${enc(id)}`)),
    },
    facts: {
      // Editing a fact replaces it, so it gets a new id.
      edit: async (id, text) => {
        const r = await api.request<{ id?: string }>("PATCH", `/api/v1/memory/v2/facts/${enc(id)}`, { fact: text })
        return r?.id ? `facts:${r.id}` : undefined
      },
      forget: async (id) => void (await api.request("DELETE", `/api/v1/memory/v2/facts/${enc(id)}`)),
    },
    bot: {
      edit: async (id, text) => void (await api.request("PATCH", `/api/v1/cowork/memory/${enc(id)}`, { content: text })),
      forget: async (id) => void (await api.request("DELETE", `/api/v1/cowork/memory/${enc(id)}`)),
    },
  }
}

/** A ref without a store (an old bare id) is tried against each store; 404/400 means "not there". */
async function onStore<T>(api: MemoryApi, ref: string, run: (c: StoreCalls, id: string, store: Store) => Promise<T>): Promise<T> {
  const { store, id } = parseRef(ref)
  const table = calls(api)
  if (store) {
    try {
      return await run(table[store], id, store)
    } catch (error) {
      if (error instanceof PlatformApiError && error.status === 404) throw new Error(`No memory with ref ${ref}. Run /memory list for refs.`)
      throw error
    }
  }
  for (const s of ["drive", "twin", "facts"] as Store[]) {
    try {
      return await run(table[s], id, s)
    } catch (error) {
      if (!(error instanceof PlatformApiError) || (error.status !== 404 && error.status !== 400)) throw error
    }
  }
  throw new Error(`No memory with ref ${ref}. Run /memory list for refs.`)
}

export async function memoryEdit(api: MemoryApi, ref: string, text: string): Promise<string> {
  if (!text.trim()) return "Text cannot be empty."
  return onStore(api, ref, async (c, id, store) => {
    const next = await c.edit(id, text)
    return `Updated ${store}:${id}.${next && next !== `${store}:${id}` ? ` New ref: ${next}` : ""}`
  })
}

export async function memoryForget(api: MemoryApi, ref: string): Promise<string> {
  return onStore(api, ref, async (c, id, store) => {
    await c.forget(id)
    return `Forgot ${store}:${id}.`
  })
}

// ── one entry point for the slash command ─────────────────────────────────────

export const MEMORY_VERBS = ["summary", "ask", "undo", "list", "edit", "forget"]

/** Run one verb line ("ask \"I moved to Austin\""). Undefined when the first word is not one of ours. */
export async function runMemoryVerb(raw: string, api: MemoryApi, undo: UndoSlot): Promise<string | undefined> {
  const [verb = "", ...rest] = splitArgs(raw.trim())
  const v = verb.toLowerCase()
  if (!MEMORY_VERBS.includes(v)) return undefined
  try {
    switch (v) {
      case "summary":
        return await memorySummary(api, rest.includes("--regenerate") || rest.includes("regenerate"))
      case "ask": {
        const text = rest.join(" ").trim()
        if (!text) return 'Say what to change, e.g. /memory ask "I moved to Austin"'
        return await memoryAsk(api, undo, text)
      }
      case "undo":
        return await memoryUndo(api, undo)
      case "list":
        return formatList(await listSaved(api))
      case "edit": {
        const [ref, ...t] = rest
        if (!ref || !t.length) return 'Usage: /memory edit <ref> "<text>"  (ref from /memory list)'
        return await memoryEdit(api, ref, t.join(" "))
      }
      case "forget":
        if (!rest[0]) return "Usage: /memory forget <ref>  (ref from /memory list)"
        return await memoryForget(api, rest[0])
    }
  } catch (error) {
    return plainError(error)
  }
  return undefined
}

// ── real host: the Allternit API and a small file for the undo token ──────────

export const platformMemoryApi: MemoryApi = {
  request: (method, path, body) => platformRequest(method, path, body, { timeoutMs: 120_000 }),
}

/** The shell is one process per command, so the last undo token lives in a file (the engine keeps the undo itself). */
export function fileUndoSlot(file = join(gizziConfigHome(), "memory-last-undo.json")): UndoSlot {
  return {
    async get() {
      try {
        const j = JSON.parse(await readFile(file, "utf8")) as { token?: string; at?: number }
        return j.token && Date.now() - (j.at ?? 0) < 15 * 60_000 ? j.token : undefined
      } catch {
        return undefined
      }
    },
    async set(token) {
      if (!token) return void (await rm(file, { force: true }))
      await mkdir(dirname(file), { recursive: true })
      await writeFile(file, JSON.stringify({ token, at: Date.now() }), { mode: 0o600 })
    },
  }
}
