/**
 * What `gizzi mcp events` prints and what the TUI status row shows (M9 = A).
 * Pure functions over the watch file, so the CLI, the row and the tests share one source.
 */
import type { Watch } from "./events-listener"

export interface EventTemplate {
  id: string
  origin: "allternit" | "community" | string
  author?: string
  title: string
  description: string
  source: { kind: "connector"; connector: string } | { kind: "allternit" }
  event: string
  mode: "wake" | "watch"
}

export function needsSignIn(watch: Pick<Watch, "server">, authNeeded: ReadonlySet<string>): boolean {
  return authNeeded.has(watch.server)
}

export function ago(from: string | undefined, now: number): string | undefined {
  if (!from) return undefined
  const ms = now - Date.parse(from)
  if (!Number.isFinite(ms) || ms < 0) return undefined
  const min = Math.floor(ms / 60_000)
  if (min < 1) return "just now"
  if (min < 60) return `${min} min ago`
  const h = Math.floor(min / 60)
  return h < 24 ? `${h} h ago` : `${Math.floor(h / 24)} d ago`
}

export interface StatusRow {
  watching: number
  signIn: number
  /** Dim tail: "last: linear Issue moved to Done, 4 min ago" (absent before any event). */
  last?: string
}

/** The row under the prompt. `null` = hidden (nothing is watched). */
export function statusRow(watches: Watch[], authNeeded: ReadonlySet<string>, now: number): StatusRow | null {
  if (watches.length === 0) return null
  const signIn = watches.filter((w) => needsSignIn(w, authNeeded)).length
  const watching = watches.filter((w) => w.state === "active" && !needsSignIn(w, authNeeded)).length
  const latest = watches
    .filter((w) => w.lastEventAt)
    .sort((a, b) => Date.parse(b.lastEventAt!) - Date.parse(a.lastEventAt!))[0]
  const when = ago(latest?.lastEventAt, now)
  return { watching, signIn, last: latest && when ? `${latest.server} ${latest.event}, ${when}` : undefined }
}

export function watchStateText(w: Watch, authNeeded: ReadonlySet<string>): string {
  if (needsSignIn(w, authNeeded)) return "needs sign-in"
  if (w.state === "lapsed") return "lapsed, watch it again"
  if (w.state === "paused") return w.stateReason === "budget" ? "paused, daily limit" : "paused"
  return "active"
}

function clock(iso: string | undefined): string {
  if (!iso) return ""
  const d = new Date(iso)
  return Number.isNaN(d.getTime()) ? "" : d.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" })
}

/** One line per watch, as `gizzi mcp events list` and the ctrl+x e panel print it. */
export function watchLine(w: Watch, authNeeded: ReadonlySet<string>): { icon: string; text: string } {
  const state = watchStateText(w, authNeeded)
  const bad = state !== "active"
  const detail = w.lastEventAt ? `${w.deliveredToday} today · last ${clock(w.lastEventAt)}` : "no events yet"
  return {
    icon: bad ? "⚠" : "●",
    text: `${w.server.padEnd(8)} ${w.event}   ${bad ? state : `${state}   ${detail}`}   id ${w.id}`,
  }
}

/** Official templates first, then community, each group in file order. */
export function sortTemplates<T extends Pick<EventTemplate, "origin">>(templates: T[]): T[] {
  const official = templates.filter((t) => t.origin === "allternit")
  return [...official, ...templates.filter((t) => t.origin !== "allternit")]
}

export function templateLines(templates: EventTemplate[]): string[] {
  const sorted = sortTemplates(templates)
  const lines: string[] = []
  let group = ""
  for (const t of sorted) {
    const g = t.origin === "allternit" ? "Official" : "Community"
    if (g !== group) {
      group = g
      lines.push(`${g}`)
    }
    const app = t.source.kind === "connector" ? t.source.connector : "allternit"
    const by = t.origin === "allternit" ? "" : ` by ${t.author ?? "unknown"}`
    lines.push(`  ${app.padEnd(10)} ${t.title}${by}  (${t.mode}) → gizzi mcp events watch ${app} ${t.event}`)
  }
  return lines
}

/** C13: GET /api/v1/mcp/events/templates. `undefined` token = signed out. */
export async function fetchTemplates(opts: {
  origin: string
  token: string | undefined
  fetchImpl?: typeof fetch
}): Promise<{ status: "ok"; templates: EventTemplate[] } | { status: "signed-out" | "error"; message: string }> {
  if (!opts.token) {
    return { status: "signed-out", message: "Event templates come from Allternit. Run `gizzi login` to see them." }
  }
  const res = await (opts.fetchImpl ?? fetch)(`${opts.origin}/api/v1/mcp/events/templates`, {
    headers: { Authorization: `Bearer ${opts.token}`, Accept: "application/json" },
    signal: AbortSignal.timeout(8000),
  }).catch(() => undefined)
  if (res?.status === 401 || res?.status === 403) {
    return { status: "signed-out", message: "Allternit rejected the saved sign-in. Run `gizzi login` again." }
  }
  if (!res?.ok) return { status: "error", message: "Couldn't reach Allternit to read the event templates." }
  const body = (await res.json().catch(() => undefined)) as { templates?: EventTemplate[] } | undefined
  return { status: "ok", templates: Array.isArray(body?.templates) ? body!.templates : [] }
}
