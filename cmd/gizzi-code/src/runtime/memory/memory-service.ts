/**
 * MemoryService — gizzi's memory CRUD, backed by the user's Memory Drive
 * (src/runtime/memory/drive). The drive checkout is the only store: one-line
 * spec bullets in topic files, MEMORY.md regenerated as the index, every
 * write a git commit that syncs to the server (which reindexes after push).
 *
 * The older file-per-memory shape (name/description/type/body) is kept as a
 * bridge for the runtime HTTP routes and SDK: `list()`/`get()` return one
 * MemoryEntry per drive topic file, `save()` turns a legacy memory into one
 * bullet with a stable `legacy-<name>` id (so saving the same name updates
 * it), `update()` changes one existing memory or topic file in place,
 * `remove()` forgets ONE memory (by id or legacy name), and `removeTopic()`
 * is the separate, explicit call that deletes a whole topic file.
 *
 * Legacy frontmatter memdir files are no longer read here; they come into the
 * drive once through `gizzi memory import` (dry run first).
 */
import path from "path"
import z from "zod/v4"
import { Instance } from "@/runtime/context/project/instance"
import { Log } from "@/shared/util/log"
import { Bus } from "@/shared/bus"
import { BusEvent } from "@/shared/bus/bus-event"
import { MemoryDrive, sessionSource, topicPath } from "@/runtime/memory/drive/drive"
import { collectEntries, ENTRYPOINT, isEntryLine, rustLines, type DriveFiles, type Entry } from "@/runtime/memory/drive/format"
import type { WriteResult } from "@/runtime/memory/drive/checkout"

const log = Log.create({ service: "memory-service" })

export type MemoryType = "user" | "feedback" | "project" | "reference"

export interface MemoryFrontmatter {
  name: string
  description: string
  type: MemoryType
}

export interface MemoryEntry extends MemoryFrontmatter {
  filename: string // drive-relative topic path, e.g. "preferences.md"
  filepath: string // absolute path in the checkout
  body: string
  mtime?: number
}

export interface DriveHit {
  ref: string
  path: string
  filepath: string
  line: number
  text: string
  entry?: Entry
}

// ── Bus event ────────────────────────────────────────────────────────────────

export namespace MemoryEvent {
  export const Updated = BusEvent.define(
    "memory.updated",
    z.object({ filepath: z.string(), action: z.enum(["save", "delete"]) }),
  )
}

// ── Frontmatter helpers (legacy files; used by the importer and old callers) ──

export function parseFrontmatter(content: string): { fm: Partial<MemoryFrontmatter>; body: string } {
  const lines = content.split("\n")
  if (lines[0]?.trim() !== "---") return { fm: {}, body: content }
  const closeIdx = lines.findIndex((l, i) => i > 0 && l.trim() === "---")
  if (closeIdx < 0) return { fm: {}, body: content }
  const fm: Partial<MemoryFrontmatter> = {}
  for (const line of lines.slice(1, closeIdx)) {
    const colon = line.indexOf(":")
    if (colon < 0) continue
    const key = line.slice(0, colon).trim()
    const val = line.slice(colon + 1).trim()
    if (key === "name") fm.name = val
    else if (key === "description") fm.description = val
    else if (key === "type") fm.type = val as MemoryType
  }
  return { fm, body: lines.slice(closeIdx + 1).join("\n").trimStart() }
}

export function serializeFrontmatter(fm: MemoryFrontmatter, body: string): string {
  return ["---", `name: ${fm.name}`, `description: ${fm.description}`, `type: ${fm.type}`, "---", "", body].join("\n")
}

// ── bridge helpers ───────────────────────────────────────────────────────────

function typeForPath(rel: string): MemoryType {
  if (rel.startsWith("preferences")) return "feedback"
  if (rel.startsWith("projects")) return "project"
  if (rel.startsWith("references")) return "reference"
  return "user"
}

function legacyId(name: string): string {
  const slug = name.toLowerCase().replace(/[^a-z0-9_-]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 100)
  return `legacy-${slug || "memory"}`
}

function topicEntry(dir: string, rel: string, content: string): MemoryEntry {
  const lines = rustLines(content)
  const heading = lines.find((l) => l.startsWith("# "))?.slice(2).trim()
  const count = lines.filter(isEntryLine).length
  return {
    name: rel.replace(/\.md$/, ""),
    description: `${heading ?? rel} — ${count} memor${count === 1 ? "y" : "ies"}`,
    type: typeForPath(rel),
    filename: rel,
    filepath: path.join(dir, rel),
    body: content,
  }
}

/**
 * What a route name points at: an entry (exact id, then legacy name) or a
 * topic file ("x.md", or "x" when no entry matches). MEMORY.md is never a
 * target: it is regenerated as the index.
 */
function resolve(files: DriveFiles, name: string): { kind: "entry"; id: string } | { kind: "topic"; path: string } | null {
  const topic = (rel: string) => (rel !== ENTRYPOINT && rel in files ? { kind: "topic" as const, path: rel } : null)
  if (name.endsWith(".md")) return topic(name)
  const entries = safeEntries(files)
  if (entries.has(name)) return { kind: "entry", id: name }
  const legacy = legacyId(name)
  if (entries.has(legacy)) return { kind: "entry", id: legacy }
  return topic(`${name}.md`)
}

function safeEntries(files: DriveFiles): Set<string> {
  const ids = new Set<string>()
  for (const p of Object.keys(files)) {
    try {
      for (const id of collectEntries({ [p]: files[p]! }).keys()) ids.add(id)
    } catch {
      // A malformed hand edit in one file must not hide the others.
    }
  }
  return ids
}

/** The current text of one entry, or undefined (malformed files are skipped). */
function entryText(files: DriveFiles, id: string): string | undefined {
  for (const p of Object.keys(files)) {
    try {
      const found = collectEntries({ [p]: files[p]! }).get(id)
      if (found) return found.entry.text
    } catch {
      // A malformed hand edit in one file must not hide the others.
    }
  }
  return undefined
}

// ── MemoryService ─────────────────────────────────────────────────────────────

/** The project folder when running inside one; bots and workers can run outside any instance. */
function projectDir(): string | undefined {
  try {
    return Instance.directory
  } catch {
    return undefined
  }
}

export namespace MemoryService {
  /** One entry per topic file of the personal drive (MEMORY.md excluded). */
  export async function list(): Promise<MemoryEntry[]> {
    const drive = await MemoryDrive.open("personal")
    await drive.ensure()
    const { files } = await drive.workingFiles()
    return Object.keys(files)
      .filter((p) => p !== ENTRYPOINT)
      .sort()
      .map((p) => topicEntry(drive.dir, p, files[p]!))
  }

  /** Read one topic file by its drive-relative path (".md" optional). */
  export async function get(filename: string): Promise<MemoryEntry | null> {
    const rel = filename.endsWith(".md") ? filename : `${filename}.md`
    const drive = await MemoryDrive.open("personal")
    await drive.ensure()
    try {
      return topicEntry(drive.dir, rel, await drive.readFile(rel))
    } catch {
      return null
    }
  }

  /**
   * Legacy save: one bullet, id `legacy-<name>`, in the topic for its type.
   * Prefer MemoryDrive.remember for new code.
   */
  export async function save(fm: MemoryFrontmatter, body: string, options: { sessionId?: string } = {}): Promise<MemoryEntry & { result: WriteResult }> {
    const text = [fm.description, body].map((s) => s?.replace(/\s+/g, " ").trim()).filter(Boolean).join(" — ")
    const saved = await MemoryDrive.remember({
      text: text || fm.name,
      type: fm.type,
      id: legacyId(fm.name),
      topic: topicPath(undefined, fm.type, projectDir()).replace(/\.md$/, ""),
      sessionId: options.sessionId,
      projectDir: projectDir(),
    })
    const drive = await MemoryDrive.open("personal")
    const filepath = path.join(drive.dir, saved.path)
    log.info("memory saved", { path: saved.path, id: saved.entry.id })
    await Bus.publish(MemoryEvent.Updated, { filepath, action: "save" as const }).catch(() => {})
    return { ...fm, filename: saved.path, filepath, body: saved.entry.text, result: saved.result }
  }

  /**
   * Update one existing memory in place. `name` is an entry id
   * (`legacy-…`, `entry-…`, any id), a legacy memory name, or a topic file
   * ("user.md"). An entry keeps its id and gets the new text and type (it
   * keeps its topic unless `options.topic` moves it, and keeps its text when
   * no new text is given, so a type-only change never blanks it); a topic
   * file gets `body` as its whole new content. Returns null when nothing by
   * that name exists (nothing is created), and for a topic file when
   * `options.entryOnly` is set (the memory_update tool never rewrites a file).
   * `ifVersion` / `requireVersion` are checked inside the write lock, like
   * memory_write: a stale or missing version throws EntryVersionError.
   */
  export async function update(
    name: string,
    fm: { name?: string; description?: string; type?: MemoryType },
    body: string,
    options: { sessionId?: string; topic?: string; ifVersion?: string; requireVersion?: boolean; entryOnly?: boolean } = {},
  ): Promise<(MemoryEntry & { result: WriteResult; version?: string; conflict?: string }) | null> {
    const drive = await MemoryDrive.open("personal")
    await drive.ensure()
    const { files } = await drive.workingFiles()
    const target = resolve(files, name)
    if (!target) return null
    if (target.kind === "topic") {
      if (options.entryOnly) return null
      const result = await drive.write([{ SetFile: { path: target.path, content: body } }], {
        message: `Edit memory topic ${target.path}`,
        source: sessionSource(options.sessionId),
      })
      const filepath = path.join(drive.dir, target.path)
      await Bus.publish(MemoryEvent.Updated, { filepath, action: "save" as const }).catch(() => {})
      return { ...topicEntry(drive.dir, target.path, body), result }
    }
    const text = [fm.description, body].map((s) => s?.replace(/\s+/g, " ").trim()).filter(Boolean).join(" — ")
    // No topic: remember() keeps an existing id in the file it already lives in.
    const saved = await MemoryDrive.remember({
      text: text || entryText(files, target.id) || fm.name || target.id,
      type: fm.type,
      topic: options.topic,
      id: target.id,
      sessionId: options.sessionId,
      projectDir: projectDir(),
      ifVersion: options.ifVersion,
      requireVersion: options.requireVersion,
    })
    const filepath = path.join(drive.dir, saved.path)
    log.info("memory updated", { path: saved.path, id: saved.entry.id })
    await Bus.publish(MemoryEvent.Updated, { filepath, action: "save" as const }).catch(() => {})
    return {
      name: saved.entry.id,
      description: fm.description ?? "",
      type: fm.type ?? typeForPath(saved.path),
      filename: saved.path,
      filepath,
      body: saved.entry.text,
      result: saved.result,
      version: saved.version,
      conflict: saved.conflict,
    }
  }

  /**
   * Forget ONE memory: an entry id or a legacy memory name. Never deletes a
   * topic file (that is `removeTopic`), so the other memories in the topic stay.
   */
  export async function remove(name: string): Promise<boolean> {
    const drive = await MemoryDrive.open("personal")
    await drive.ensure()
    const { files } = await drive.workingFiles()
    const target = resolve(files, name)
    if (target?.kind !== "entry") return false
    const forgotten = await MemoryDrive.forget(target.id)
    if (forgotten.found) {
      await Bus.publish(MemoryEvent.Updated, { filepath: drive.dir, action: "delete" as const }).catch(() => {})
    }
    return forgotten.found
  }

  /** Delete a whole topic file (drive-relative path) and every memory in it. */
  export async function removeTopic(filename: string): Promise<boolean> {
    const drive = await MemoryDrive.open("personal")
    await drive.ensure()
    const rel = filename.endsWith(".md") ? filename : `${filename}.md`
    const { files } = await drive.workingFiles()
    if (rel === ENTRYPOINT || !(rel in files)) return false
    await drive.write([{ DeleteFile: { path: rel } }], { message: `Delete memory topic ${rel}`, source: sessionSource() })
    await Bus.publish(MemoryEvent.Updated, { filepath: path.join(drive.dir, rel), action: "delete" as const }).catch(() => {})
    return true
  }

  /** Line-level search across every mounted drive (personal first). */
  export async function searchEntries(query: string, limit = 50): Promise<DriveHit[]> {
    const hits = await MemoryDrive.search(query, limit)
    return hits.map((h) => ({ ref: h.ref, path: h.path, filepath: path.join(h.dir, h.path), line: h.line, text: h.text, entry: h.entry }))
  }

  /** Legacy shape: one MemoryEntry per matching line. */
  export async function search(query: string): Promise<MemoryEntry[]> {
    const hits = await searchEntries(query)
    return hits.map((h) => ({
      name: h.entry?.id ?? `${h.path}:${h.line}`,
      description: h.text,
      type: typeForPath(h.path),
      filename: h.path,
      filepath: h.filepath,
      body: h.text,
    }))
  }
}
