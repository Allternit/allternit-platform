/**
 * Reflect: a short, written look back at the user's time with Gizzi
 * (Settings > Memory > Reflect). Engine side of allternit-api `/api/v1/reflect`.
 *
 * - generate: reads session titles + first user messages for the period and the
 *   user's memory lines, asks the model for {title, narrative, topics, prompts},
 *   stores it as `reflections/<period>-<date>.md` in the Memory Drive, returns it.
 * - latest: the newest stored reflection for a period, or null.
 * - remove: deletes every file under `reflections/`.
 *
 * Generating spends model tokens on the user's brain, so it runs only when
 * called (never on a timer). Zero sessions in the period: the empty shape, no
 * model call. No model reachable: NoEngineError ("no_engine").
 */
import { MemoryDrive } from "@/runtime/memory/drive/drive"

export const PERIODS = ["30d", "90d", "365d"] as const
export type Period = (typeof PERIODS)[number]

export interface ReflectTopic {
  label: string
  percent: number
  description: string
}
/** The engine contract is {period, text, topics:[{label,percent}], generated_at}; title/prompts/description are additive. */
export interface Reflection {
  period: Period
  title: string
  text: string
  topics: ReflectTopic[]
  prompts: string[]
  generated_at: string
}

export class NoEngineError extends Error {
  constructor(cause?: unknown) {
    super("no_engine")
    this.name = "NoEngineError"
    if (cause) this.cause = cause
  }
}
export class BadPeriodError extends Error {}

export interface SessionInput {
  title: string
  first_message: string
  created: number
}
export interface ReflectStore {
  list(): Promise<{ path: string; content: string }[]>
  put(path: string, content: string): Promise<void>
  remove(paths: string[]): Promise<void>
}
export interface ReflectDeps {
  sessions(sinceMs: number): Promise<SessionInput[]>
  memory(): Promise<string[]>
  model(system: string, prompt: string): Promise<string>
  store: ReflectStore
  now(): Date
}

const MAX_SESSIONS = 60
const MAX_TITLE = 100
const MAX_FIRST = 240
const MAX_MEMORY_LINES = 40
const MAX_MEMORY_LINE = 200
const DAY = 86_400_000

let depsOverride: Partial<ReflectDeps> | undefined

export namespace Reflect {
  /** Tests inject fakes. Pass undefined to restore the real ones. */
  export function setDepsForTests(d: Partial<ReflectDeps> | undefined) {
    depsOverride = d
  }

  export function parsePeriod(raw: string | undefined): Period {
    const p = raw ?? "30d"
    if (!(PERIODS as readonly string[]).includes(p)) throw new BadPeriodError(`period must be one of ${PERIODS.join(", ")}`)
    return p as Period
  }

  // ── real dependencies ──────────────────────────────────────────────────────

  async function realSessions(sinceMs: number): Promise<SessionInput[]> {
    const { Session } = await import("@/runtime/session")
    const out: SessionInput[] = []
    for (const s of Session.listGlobal({ roots: true, start: sinceMs, limit: MAX_SESSIONS })) {
      let first = ""
      try {
        const msgs = await Session.messages({ sessionID: s.id, limit: 20 })
        const user = msgs.find((m) => m.info.role === "user")
        first = (user?.parts ?? []).filter((p: any) => p.type === "text" && !p.synthetic).map((p: any) => p.text).join(" ")
      } catch {}
      out.push({ title: s.title ?? "", first_message: first, created: s.time.created })
    }
    return out
  }

  async function realMemory(): Promise<string[]> {
    const lines: string[] = []
    const { topics } = await MemoryDrive.listTopics()
    for (const t of topics) {
      const { entries } = await MemoryDrive.listEntries("personal", t.path, { limit: 200 })
      for (const e of entries) lines.push(e.text)
    }
    return lines
  }

  async function realModel(system: string, prompt: string): Promise<string> {
    const { Provider } = await import("@/runtime/providers/provider")
    const { generateText } = await import("ai")
    const def = await Provider.defaultModelConcrete()
    const language = await Provider.getLanguage(await Provider.getModel(def.providerID, def.modelID))
    const result = await generateText({ model: language as any, system, prompt, maxOutputTokens: 2048 })
    return result.text
  }

  const realStore: ReflectStore = {
    async list() {
      const drive = await MemoryDrive.open("personal")
      await drive.ensure()
      const { files } = await drive.workingFiles()
      return Object.entries(files)
        .filter(([p]) => p.startsWith("reflections/"))
        .map(([path, content]) => ({ path, content }))
    },
    async put(path, content) {
      await MemoryDrive.write([{ SetFile: { path, content } }], { message: "Save reflection" })
    },
    async remove(paths) {
      if (!paths.length) return
      await MemoryDrive.write(
        paths.map((path) => ({ DeleteFile: { path } })),
        { message: "Delete reflections" },
      )
    },
  }

  const deps = (): ReflectDeps => ({
    sessions: realSessions,
    memory: realMemory,
    model: realModel,
    store: realStore,
    now: () => new Date(),
    ...depsOverride,
  })

  // ── text helpers ───────────────────────────────────────────────────────────

  const oneLine = (s: string, max: number) => s.replace(/\s+/g, " ").trim().slice(0, max)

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

  function jsonFrom(text: string): any {
    const start = text.indexOf("{")
    const end = text.lastIndexOf("}")
    if (start < 0 || end <= start) throw new Error("The model did not return JSON.")
    return JSON.parse(text.slice(start, end + 1))
  }

  /** Whole-number percents that sum to exactly 100 (largest remainder). Empty in, empty out. */
  export function normalizePercents<T extends { percent: number }>(topics: T[]): T[] {
    const weights = topics.map((t) => (Number.isFinite(t.percent) && t.percent > 0 ? t.percent : 0))
    const total = weights.reduce((a, b) => a + b, 0)
    if (!topics.length) return []
    const raw = total > 0 ? weights.map((w) => (w / total) * 100) : topics.map(() => 100 / topics.length)
    const floor = raw.map(Math.floor)
    let left = 100 - floor.reduce((a, b) => a + b, 0)
    const order = raw.map((r, i) => ({ i, frac: r - Math.floor(r) })).sort((a, b) => b.frac - a.frac || a.i - b.i)
    for (const { i } of order) {
      if (left <= 0) break
      floor[i]!++
      left--
    }
    return topics.map((t, i) => ({ ...t, percent: floor[i]! }))
  }

  // ── stored format ──────────────────────────────────────────────────────────

  export function render(r: Reflection): string {
    const out = ["---", `period: ${r.period}`, `generated_at: ${r.generated_at}`, "---", "", `# ${clean(r.title).replace(/\n/g, " ")}`, "", clean(r.text), "", "## Topics", ""]
    for (const t of r.topics) out.push(`${clean(t.label).replace(/[|\n]/g, " ")} | ${t.percent} | ${clean(t.description).replace(/[|\n]/g, " ")}`)
    out.push("", "## Prompts", "")
    r.prompts.forEach((p, i) => out.push(`${i + 1}. ${clean(p).replace(/\n/g, " ")}`))
    out.push("")
    return out.join("\n")
  }

  export function parse(content: string): Reflection | null {
    const fm = /^---\n([\s\S]*?)\n---\n?/.exec(content)
    if (!fm) return null
    const field = (k: string) => new RegExp(`^${k}: (.*)$`, "m").exec(fm[1]!)?.[1]?.trim()
    const period = field("period")
    const generated_at = field("generated_at")
    if (!period || !generated_at || !(PERIODS as readonly string[]).includes(period)) return null
    const lines = content.slice(fm[0].length).split("\n")
    let title = ""
    const text: string[] = []
    const topics: ReflectTopic[] = []
    const prompts: string[] = []
    let mode: "text" | "topics" | "prompts" = "text"
    for (const line of lines) {
      if (/^# /.test(line) && !title) title = line.slice(2).trim()
      else if (line === "## Topics") mode = "topics"
      else if (line === "## Prompts") mode = "prompts"
      else if (mode === "text") text.push(line)
      else if (mode === "topics" && line.trim()) {
        const [label, pct, ...desc] = line.split("|").map((s) => s.trim())
        if (label && pct !== undefined && Number.isFinite(Number(pct))) topics.push({ label, percent: Number(pct), description: desc.join(" | ") })
      } else if (mode === "prompts" && line.trim()) prompts.push(line.replace(/^\d+\.\s*/, "").trim())
    }
    return { period: period as Period, title, text: text.join("\n").trim(), topics, prompts, generated_at }
  }

  // ── public API ─────────────────────────────────────────────────────────────

  export function empty(period: Period, now = new Date()): Reflection {
    return { period, title: "", text: "", topics: [], prompts: [], generated_at: now.toISOString() }
  }

  export async function latest(rawPeriod?: string): Promise<Reflection | null> {
    const period = parsePeriod(rawPeriod)
    const files = await deps().store.list()
    return (
      files
        .map((f) => parse(f.content))
        .filter((r): r is Reflection => !!r && r.period === period)
        .sort((a, b) => b.generated_at.localeCompare(a.generated_at))[0] ?? null
    )
  }

  export async function remove(): Promise<number> {
    const d = deps()
    const paths = (await d.store.list()).map((f) => f.path)
    await d.store.remove(paths)
    return paths.length
  }

  const SYSTEM =
    "You write a short, kind look back at a person's time with their AI assistant. Use ONLY the sessions, topics and memory lines you are given. Never invent events, names, numbers or feelings that are not in them. Plain words, short sentences, no hype. Reply with JSON only: " +
    '{"title": "a short title", "narrative": "2-4 short paragraphs separated by blank lines", ' +
    '"topics": [{"name": "topic", "description": "one sentence", "percent": 40}], "prompts": ["three questions the person could reflect on"]}. ' +
    "Give 3-6 topics whose percents add up to 100. Give exactly 3 prompts, each a question."

  export async function generate(body: { period?: string; stats?: unknown; series?: unknown; inputs?: unknown }): Promise<Reflection> {
    const period = parsePeriod(body.period)
    const d = deps()
    const now = d.now()
    const days = Number.parseInt(period, 10)
    const sessions = (await d.sessions(now.getTime() - days * DAY)).slice(0, MAX_SESSIONS)
    if (!sessions.length) return empty(period, now)

    const memory = (await d.memory().catch(() => [] as string[])).slice(0, MAX_MEMORY_LINES)
    const sessionLines = sessions.map((s) => {
      const date = new Date(s.created).toISOString().slice(0, 10)
      const first = oneLine(s.first_message, MAX_FIRST)
      return `${date} | ${oneLine(s.title, MAX_TITLE) || "(untitled)"}${first ? ` | first message: ${first}` : ""}`
    })
    const prompt = [
      `Period: last ${days} days.`,
      `Activity numbers from the user's own records: ${JSON.stringify(body.stats ?? {}).slice(0, 600)}`,
      `Sessions (date | title | first message):\n${sessionLines.join("\n")}`,
      memory.length ? `Memory lines:\n${memory.map((m) => oneLine(m, MAX_MEMORY_LINE)).join("\n")}` : "Memory lines: none.",
    ].join("\n\n")

    let raw: string
    try {
      raw = await d.model(SYSTEM, prompt)
    } catch (error) {
      throw new NoEngineError(error)
    }
    const out = jsonFrom(raw)
    const title = String(out.title ?? "").trim()
    const text = String(out.narrative ?? out.text ?? "").trim()
    if (!title || !text) throw new Error("The model returned no title or narrative.")
    const topics = normalizePercents<ReflectTopic>(
      (Array.isArray(out.topics) ? out.topics : [])
        .map((t: any) => ({ label: String(t?.name ?? t?.label ?? "").trim(), description: String(t?.description ?? "").trim(), percent: Number(t?.percent) }))
        .filter((t: ReflectTopic) => t.label)
        .slice(0, 6),
    )
    const prompts = (Array.isArray(out.prompts) ? out.prompts : []).map((p: unknown) => String(p).trim()).filter(Boolean).slice(0, 3)

    const reflection: Reflection = { period, title, text, topics, prompts, generated_at: now.toISOString() }
    await d.store.put(`reflections/${period}-${now.toISOString().slice(0, 10)}.md`, render(reflection))
    return reflection
  }
}
