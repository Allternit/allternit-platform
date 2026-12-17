/**
 * `gizzi control`: the Control overview and pending requests, plus the
 * helpers `gizzi computers ask|allow|decline|stop|wake` share.
 * Backed by allternit-api `/api/v1/control/*` and `/computers/{id}/control/*`
 * (contract: cmd/allternit-api/openapi/app-v1.yaml, tag Control).
 */
import type { Argv } from "yargs"
import { cmd } from "@/cli/commands/cmd"
import { UI } from "@/cli/ui"
import { authHeaders } from "@/cli/work/console"
import { cloudBase } from "@/cli/work/api"

export const CONTROL_NOT_AVAILABLE = "Control is not available on this server yet."

export type ControlScope = "input" | "terminal" | "files"
export type ControlRequestItem = {
  kind: "control" | "pairing" | "agent_approval"
  id: string
  asked_at: string
  computer_id?: string | null
  requester_name?: string
  requester_role?: string | null
  place?: string | null
  reason?: string | null
  duration_secs?: number | null
  scopes?: ControlScope[]
}
export type ControlOverview = {
  places: Array<{ id: string; name: string; counts: Record<string, number> }>
  health: number[]
  needs_attention: Array<{ kind: string; ref: string; title: string; detail: string; action: string }>
}

/** Thrown for a 404/501: the server has no Control routes. */
export class ControlUnavailable extends Error {
  constructor() {
    super(CONTROL_NOT_AVAILABLE)
  }
}

/** JSON call to an allternit-api route under /api/v1. 404/501 -> ControlUnavailable; 403 carries the server's `error`. */
export async function controlCall<T>(path: string, method: "GET" | "POST" = "GET", body?: unknown): Promise<T> {
  const res = await fetch(`${cloudBase()}/api/v1${path}`, {
    method,
    headers: { ...(await authHeaders()), ...(body === undefined ? {} : { "content-type": "application/json" }) },
    body: body === undefined ? undefined : JSON.stringify(body),
    signal: AbortSignal.timeout(15_000),
  })
  if (res.status === 404 || res.status === 501) throw new ControlUnavailable()
  if (res.status === 401) throw new Error("Not signed in. Run `gizzi login`.")
  if (!res.ok) {
    const j = (await res.json().catch(() => ({}))) as { error?: string; message?: string }
    if (res.status === 403 && j.error === "ask_required") throw new Error("You need to ask first. Run `gizzi computers ask <computer> --why <text> --for 30m --can input`.")
    if (res.status === 403) throw new Error("You don't have permission to do that on this computer.")
    throw new Error(j.message ?? j.error ?? `${path}: ${res.status}`)
  }
  return (await res.json().catch(() => ({}))) as T
}

/** Print a failed request as one plain line (exit 1), not a stack. */
export async function controlGuard(fn: () => Promise<void>): Promise<void> {
  try {
    await fn()
  } catch (e) {
    if (e instanceof ControlUnavailable) {
      process.stdout.write(CONTROL_NOT_AVAILABLE + "\n")
      return
    }
    UI.error((e as Error).message)
    process.exitCode = 1
  }
}

const DURATIONS: Record<string, number> = { "15m": 900, "30m": 1800, "1h": 3600, "2h": 7200 }

export function parseDuration(v: string): number {
  const n = DURATIONS[v.trim().toLowerCase()]
  if (!n) throw new Error(`--for must be one of ${Object.keys(DURATIONS).join(", ")} (got "${v}").`)
  return n
}

/** `--can input,files[,terminal][,shared]`: `shared` is a flag, not a scope. */
export function parseCan(v: string): { scopes: ControlScope[]; shared: boolean } {
  const parts = v.split(",").map((s) => s.trim().toLowerCase()).filter(Boolean)
  const scopes: ControlScope[] = []
  let shared = false
  for (const p of parts) {
    if (p === "shared") shared = true
    else if (p === "input" || p === "terminal" || p === "files") scopes.push(p)
    else throw new Error(`--can takes input, files, terminal (got "${p}").`)
  }
  if (!scopes.length) throw new Error("--can needs at least one of input, files, terminal.")
  return { scopes, shared }
}

export function formatDuration(secs?: number | null): string {
  if (!secs) return ""
  return secs % 3600 === 0 ? `${secs / 3600}h` : `${Math.round(secs / 60)}m`
}

export function formatRequests(rows: ControlRequestItem[]): string {
  if (!rows.length) return "No requests waiting."
  return rows
    .map((r) => {
      const who = [r.requester_name ?? "Someone", r.requester_role ? `(${r.requester_role})` : ""].filter(Boolean).join(" ")
      const what =
        r.kind === "control"
          ? `asks to control${r.place ? ` in ${r.place}` : ""} for ${formatDuration(r.duration_secs) || "a while"}${r.scopes?.length ? `, can ${r.scopes.join("+")}` : ""}`
          : r.kind === "pairing"
            ? "asks to pair a computer"
            : "needs approval for an agent"
      return `${r.id}  ${who} ${what}${r.reason ? `\n    "${r.reason}"` : ""}`
    })
    .join("\n")
}

export function formatOverview(o: ControlOverview, pending: number): string {
  const lines: string[] = []
  for (const p of o.places) {
    const counts = Object.entries(p.counts).filter(([, n]) => n > 0).map(([k, n]) => `${n} ${k}`).join(", ")
    lines.push(`${p.name}${counts ? `  ${counts}` : ""}`)
  }
  if (!lines.length) lines.push("No places yet.")
  lines.push("", `Requests waiting: ${pending}`)
  if (o.needs_attention.length) {
    lines.push("", "Needs attention")
    for (const a of o.needs_attention) lines.push(`  ${a.title}: ${a.detail}`)
  } else lines.push("Nothing needs attention.")
  return lines.join("\n")
}

export async function listControlRequests(): Promise<ControlRequestItem[]> {
  return (await controlCall<{ requests?: ControlRequestItem[] }>("/control/requests")).requests ?? []
}

const ControlRequestsCommand = cmd({
  command: "requests",
  describe: "list requests waiting for you (control asks, pairing, agent approvals)",
  builder: (y: Argv) => y.option("json", { type: "boolean", describe: "print JSON" }),
  handler: (args) =>
    controlGuard(async () => {
      const rows = await listControlRequests()
      process.stdout.write((args.json ? JSON.stringify(rows, null, 2) : formatRequests(rows)) + "\n")
    }),
})

export const ControlCommand = cmd({
  command: "control",
  describe: "your places, what needs attention, and requests waiting (`gizzi control requests`)",
  builder: (y: Argv) =>
    y.option("json", { type: "boolean", describe: "print JSON" }).command(ControlRequestsCommand),
  handler: (args) =>
    controlGuard(async () => {
      const [overview, requests] = await Promise.all([
        controlCall<ControlOverview>("/control/overview"),
        listControlRequests().catch((e) => (e instanceof ControlUnavailable ? [] : Promise.reject(e))),
      ])
      process.stdout.write(
        (args.json ? JSON.stringify({ ...overview, requests }, null, 2) : formatOverview(overview, requests.length)) + "\n",
      )
    }),
})
