/**
 * Memory summary: a readable Overview + topic sections written from the
 * memory entries, kept as SUMMARY.md.
 *
 * - scope "user": SUMMARY.md in the signed-in account's memory folder, next to
 *   the Memory Drive checkout. Not inside the drive: drive files may hold only
 *   headings, entries and [[links]] (format.ts and allternit-api memory_drive.rs
 *   reject prose), and the summary is derived from the entries anyway.
 * - scope "bot:<id>": the bot's twin, `<config home>/bots/<id>/SUMMARY.md`
 *   (the bot's own memories live in allternit-api /cowork/memory).
 *
 * `regenerate` and `ask` spend model tokens on the user's brain, so they run
 * only when called (never on a timer). The prompts say: use only the entries.
 * `stale` is true when any entry's id, text or version differs from the set
 * the summary was written from (a hash stored in the SUMMARY.md header).
 */
import { createHash, randomUUID } from "crypto"
import fs from "fs/promises"
import path from "path"
import { Instance } from "@/runtime/context/project/instance"
import { MemoryDrive } from "@/runtime/memory/drive/drive"
import { MemoryService } from "@/runtime/memory/memory-service"
import { botDir } from "@/runtime/bots/bot-store"
import { accountDir } from "@/runtime/memory/drive/paths"
import { platformRequest } from "@/runtime/bots/platform-api"

export interface SummarySection {
  title: string
  body: string
}
export interface Summary {
  overview: string
  sections: SummarySection[]
  updated_at: string | null
  stale: boolean
  entry_count: number
}
export type AskOp = { op: "add" | "edit" | "forget"; id?: string; text?: string; type?: string }
export interface AskChange {
  op: "add" | "edit" | "forget"
  id: string
  text?: string
  before?: string
}

export class NoEngineError extends Error {
  constructor(cause?: unknown) {
    super("no_engine")
    this.name = "NoEngineError"
    if (cause) this.cause = cause
  }
}
export class BadScopeError extends Error {}

interface Row {
  id: string
  text: string
  version?: string
  /** user scope: the topic file the entry lives in */
  path?: string
}

type ModelFn = (system: string, prompt: string) => Promise<string>
let modelOverride: ModelFn | undefined

export namespace MemorySummary {
  /** Tests inject a fake model. Pass undefined to restore the real one. */
  export function setModelForTests(fn: ModelFn | undefined) {
    modelOverride = fn
    undoStore.clear()
  }

  // ── scope + storage ────────────────────────────────────────────────────────

  type Scope = { kind: "user" } | { kind: "bot"; id: string }

  function parseScope(raw: string | undefined): Scope {
    if (!raw || raw === "user") return { kind: "user" }
    const m = /^bot:([A-Za-z0-9._-]{1,128})$/.exec(raw)
    if (!m || m[1] === "." || m[1] === "..") throw new BadScopeError(`bad scope: ${raw}`)
    return { kind: "bot", id: m[1]! }
  }

  async function readRows(scope: Scope): Promise<Row[]> {
    if (scope.kind === "bot") {
      const { memories } = await platformRequest<{ memories?: { id: string; content: string }[] }>(
        "GET",
        `/api/v1/cowork/memory?bot=${encodeURIComponent(scope.id)}&limit=500`,
        undefined,
        { timeoutMs: 10_000 },
      )
      return (memories ?? []).map((m) => ({ id: m.id, text: m.content }))
    }
    const rows: Row[] = []
    const { topics } = await MemoryDrive.listTopics()
    for (const t of topics) {
      const { entries } = await MemoryDrive.listEntries("personal", t.path, { limit: 1000 })
      for (const e of entries) rows.push({ id: e.id, text: e.text, version: e.version, path: t.path })
    }
    return rows
  }

  function hashRows(rows: Row[]): string {
    const h = createHash("sha1")
    for (const r of [...rows].sort((a, b) => a.id.localeCompare(b.id))) h.update(`${r.id}\u0000${r.version ?? ""}\u0000${r.text}\n`)
    return h.digest("hex").slice(0, 16)
  }

  const botFile = (id: string) => path.join(botDir(id), "SUMMARY.md")
  const userFile = () => path.join(accountDir(), "SUMMARY.md")

  async function readFile(scope: Scope): Promise<string | undefined> {
    try {
      return await fs.readFile(scope.kind === "bot" ? botFile(scope.id) : userFile(), "utf8")
    } catch {
      return undefined
    }
  }

  async function writeFile(scope: Scope, content: string): Promise<void> {
    const file = scope.kind === "bot" ? botFile(scope.id) : userFile()
    await fs.mkdir(path.dirname(file), { recursive: true, mode: 0o700 })
    await fs.writeFile(file, content, { encoding: "utf8", mode: 0o600 })
  }

  // ── SUMMARY.md format ──────────────────────────────────────────────────────

  /** Drive files treat "- " lines as entries and [[x]] as links: keep both out of prose. */
  function clean(text: string): string {
    return text
      .replace(/\[\[|\]\]/g, "")
      .split("\n")
      .map((l) => (l.startsWith("- ") ? `• ${l.slice(2)}` : l))
      .join("\n")
      .replace(/[\u0000-\u0009\u000b-\u001f]/g, "")
      .trim()
  }

  export function render(s: { overview: string; sections: SummarySection[] }, meta: { updated_at: string; hash: string; count: number }): string {
    const out = ["---", `updated_at: ${meta.updated_at}`, `entries_hash: ${meta.hash}`, `entry_count: ${meta.count}`, "---", "", "# Overview", "", clean(s.overview), ""]
    for (const sec of s.sections) out.push(`## ${clean(sec.title).replace(/\n/g, " ")}`, "", clean(sec.body), "")
    return out.join("\n")
  }

  export function parse(content: string): { overview: string; sections: SummarySection[]; updated_at: string | null; hash: string | null; count: number } {
    const fm = /^---\n([\s\S]*?)\n---\n?/.exec(content)
    const field = (k: string) => new RegExp(`^${k}: (.*)$`, "m").exec(fm?.[1] ?? "")?.[1]?.trim() ?? null
    const rest = fm ? content.slice(fm[0].length) : content
    const sections: SummarySection[] = []
    let overview = ""
    let cur: { title: string; lines: string[] } | undefined
    const flush = () => {
      if (!cur) return
      const body = cur.lines.join("\n").trim()
      if (cur.title === "Overview" && !sections.length && !overview) overview = body
      else sections.push({ title: cur.title, body })
    }
    for (const line of rest.split("\n")) {
      const h = /^#{1,2} (.+)$/.exec(line)
      if (h) {
        flush()
        cur = { title: h[1]!.trim(), lines: [] }
      } else cur?.lines.push(line)
    }
    flush()
    return { overview, sections, updated_at: field("updated_at"), hash: field("entries_hash"), count: Number(field("entry_count") ?? 0) || 0 }
  }

  // ── model ──────────────────────────────────────────────────────────────────

  async function callModel(system: string, prompt: string): Promise<string> {
    try {
      if (modelOverride) return await modelOverride(system, prompt)
      const { Provider } = await import("@/runtime/providers/provider")
      const { generateText } = await import("ai")
      const def = await Provider.defaultModelConcrete()
      const language = await Provider.getLanguage(await Provider.getModel(def.providerID, def.modelID))
      const result = await generateText({ model: language as any, system, prompt, maxOutputTokens: 2048 })
      return result.text
    } catch (error) {
      throw new NoEngineError(error)
    }
  }

  function jsonFrom(text: string): any {
    const start = text.indexOf("{")
    const end = text.lastIndexOf("}")
    if (start < 0 || end <= start) throw new Error("The model did not return JSON.")
    return JSON.parse(text.slice(start, end + 1))
  }

  const listing = (rows: Row[]) => rows.map((r) => `${r.id} | ${r.text.replace(/\s+/g, " ")}`).join("\n")

  const SUMMARY_SYSTEM =
    "You write a short summary of what an assistant remembers about its user. Use ONLY the memory entries you are given. Never add, infer or guess anything that is not in them. Plain, direct sentences. Reply with JSON only: " +
    '{"overview": "2-4 sentences", "sections": [{"title": "topic name", "body": "a few sentences"}]}. Group related entries into 2-6 sections.'

  // ── public API ─────────────────────────────────────────────────────────────

  export async function get(rawScope?: string): Promise<Summary> {
    const scope = parseScope(rawScope)
    const rows = await readRows(scope)
    const file = await readFile(scope)
    const parsed = file ? parse(file) : undefined
    return {
      overview: parsed?.overview ?? "",
      sections: parsed?.sections ?? [],
      updated_at: parsed?.updated_at ?? null,
      stale: !parsed || parsed.hash !== hashRows(rows),
      entry_count: rows.length,
    }
  }

  export async function regenerate(rawScope?: string): Promise<Summary> {
    const scope = parseScope(rawScope)
    const rows = await readRows(scope)
    let overview = "Nothing is remembered yet."
    let sections: SummarySection[] = []
    if (rows.length) {
      const out = jsonFrom(await callModel(SUMMARY_SYSTEM, `Memory entries (id | text):\n${listing(rows)}`))
      overview = String(out.overview ?? "").trim()
      sections = (Array.isArray(out.sections) ? out.sections : [])
        .map((s: any) => ({ title: String(s?.title ?? "").trim(), body: String(s?.body ?? "").trim() }))
        .filter((s: SummarySection) => s.title && s.body)
      if (!overview) throw new Error("The model returned no overview.")
    }
    await writeFile(scope, render({ overview, sections }, { updated_at: new Date().toISOString(), hash: hashRows(rows), count: rows.length }))
    return get(rawScope)
  }

  // ── ask / undo ─────────────────────────────────────────────────────────────

  interface Undo {
    scope: string
    expires: number
    steps: { op: "remove" | "restore"; row: Row }[]
  }
  const undoStore = new Map<string, Undo>()
  const UNDO_MS = 15 * 60_000

  function projectDir(): string | undefined {
    try {
      return Instance.directory
    } catch {
      return undefined
    }
  }

  async function putRow(scope: Scope, row: Row & { id?: string }, type?: string): Promise<string> {
    if (scope.kind === "bot") {
      await platformRequest("POST", "/api/v1/cowork/memory", { content: row.text, type, bot: scope.id }, { timeoutMs: 10_000 })
      return row.id ?? ""
    }
    const saved = await MemoryDrive.remember({
      text: row.text,
      id: row.id || undefined, // "" = a new entry; remember() mints the id
      topic: row.path,
      type: type as any,
      projectDir: projectDir(),
    })
    return saved.entry.id
  }

  async function setText(scope: Scope, id: string, text: string, type?: string) {
    if (scope.kind === "bot") {
      await platformRequest("PATCH", `/api/v1/cowork/memory/${encodeURIComponent(id)}`, { content: text, ...(type ? { type } : {}) }, { timeoutMs: 10_000 })
      return
    }
    await MemoryService.update(id, { type: type as any }, text, { entryOnly: true })
  }

  async function dropRow(scope: Scope, id: string) {
    if (scope.kind === "bot") {
      await platformRequest("DELETE", `/api/v1/cowork/memory/${encodeURIComponent(id)}`, undefined, { timeoutMs: 10_000 })
      return
    }
    await MemoryDrive.forget(id)
  }

  export async function ask(rawScope: string | undefined, text: string): Promise<{ changes: AskChange[]; undo_token: string; summary: Summary }> {
    const scope = parseScope(rawScope)
    const scopeKey = rawScope || "user"
    const rows = await readRows(scope)
    const byId = new Map(rows.map((r) => [r.id, r]))
    const out = jsonFrom(
      await callModel(
        "You change an assistant's saved memories at the user's request. Use ONLY the entries given and the user's words. " +
          'Reply with JSON only: {"ops": [{"op": "add"|"edit"|"forget", "id": "existing id (edit/forget only)", "text": "one plain sentence (add/edit)", "type": "user|feedback|project|reference (optional)"}]}. ' +
          "edit and forget must use an id from the list. Never invent ids. If nothing should change, return {\"ops\": []}.",
        `Memory entries (id | text):\n${listing(rows)}\n\nUser request: ${text}`,
      ),
    )
    const ops: AskOp[] = (Array.isArray(out.ops) ? out.ops : []).slice(0, 20)
    const changes: AskChange[] = []
    const steps: Undo["steps"] = []
    const before = new Set(rows.map((r) => r.id))
    for (const op of ops) {
      const t = typeof op.text === "string" ? op.text.trim() : ""
      if (op.op === "add" && t) {
        const id = await putRow(scope, { id: "", text: t }, op.type)
        changes.push({ op: "add", id, text: t })
        if (id) steps.push({ op: "remove", row: { id, text: t } })
      } else if (op.op === "edit" && op.id && byId.has(op.id) && t) {
        const prior = byId.get(op.id)!
        await setText(scope, op.id, t, op.type)
        changes.push({ op: "edit", id: op.id, text: t, before: prior.text })
        steps.push({ op: "restore", row: prior })
      } else if (op.op === "forget" && op.id && byId.has(op.id)) {
        const prior = byId.get(op.id)!
        await dropRow(scope, op.id)
        changes.push({ op: "forget", id: op.id, before: prior.text })
        steps.push({ op: "restore", row: prior })
      }
    }
    if (scope.kind === "bot" && changes.some((c) => c.op === "add" && !c.id)) {
      // The cowork API does not return the new id: find it by diffing the list.
      const added = (await readRows(scope)).filter((r) => !before.has(r.id))
      for (const r of added) steps.push({ op: "remove", row: r })
    }
    const summary = changes.length ? await regenerate(rawScope) : await get(rawScope)
    const undo_token = randomUUID()
    for (const [k, v] of undoStore) if (v.expires < Date.now()) undoStore.delete(k)
    undoStore.set(undo_token, { scope: scopeKey, expires: Date.now() + UNDO_MS, steps })
    return { changes, undo_token, summary }
  }

  export async function undo(token: string): Promise<{ restored: number; summary: Summary } | null> {
    const entry = undoStore.get(token)
    if (!entry || entry.expires < Date.now()) {
      undoStore.delete(token)
      return null
    }
    undoStore.delete(token)
    const scope = parseScope(entry.scope)
    let restored = 0
    for (const step of [...entry.steps].reverse()) {
      if (step.op === "remove") await dropRow(scope, step.row.id)
      else if (scope.kind === "user") await putRow(scope, step.row)
      else {
        // A bot row that was edited still exists (PATCH back); one that was forgotten is added again.
        const exists = (await readRows(scope)).some((r) => r.id === step.row.id)
        if (exists) await setText(scope, step.row.id, step.row.text)
        else await putRow(scope, step.row)
      }
      restored++
    }
    return { restored, summary: await regenerate(entry.scope === "user" ? undefined : entry.scope) }
  }
}
