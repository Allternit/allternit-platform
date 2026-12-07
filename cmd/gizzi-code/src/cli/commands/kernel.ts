/**
 * `gizzi kernel receipts [--verify] [--json]` — the signed receipts the kernel
 * wrote for this account (allternit-api `GET /api/v1/kernel/receipts`), and
 * with `--verify` the chain check (`GET /api/v1/kernel/receipts/verify`).
 *
 * `gizzi kernel autonomy show|set <level>` (D2-16h) — the stored kernel autonomy
 * levels (`GET`/`PUT /api/v1/kernel/autonomy`). There are two: Allternit Cloud's
 * (cloud-api) and this computer's (allternit-api). `show` reads both. `set`
 * writes this computer only: Cloud's PUT takes a person's Clerk session, which the terminal's device
 * token is not (403 person_required), so Cloud's level changes in Control Center or the phone app. Setting it is a person's decision:
 * the runtime answers 403 `person_required` to a run token, an agent or the model
 * shell, and the catastrophic floor (tools/guard/permission/catastrophic.ts)
 * refuses `gizzi kernel autonomy set` from the model's shell before it runs, the
 * same way it refuses `gizzi inbox approve`.
 */
import type { Argv } from "yargs"
import { cmd } from "@/cli/commands/cmd"
import { UI } from "@/cli/ui"
import { cloudBase, config, gateway } from "@/cli/work/api"

/** One row of `body.receipts` (authority/audit.rs `list`). `payload` is the stored JSON, any shape. */
export type KernelReceipt = {
  receipt_id: string
  run_id?: string | null
  idx: number
  kind: string
  decision: string
  schema_id?: string
  payload?: unknown
  payload_hash: string
  prev_hash: string
  hash: string
  signature: string
  key_id: string
  created_at: string
}

/** `body` of the verify route (authority/audit.rs `ChainReport`). The check covers the whole chain. */
export type KernelChainReport = {
  ok: boolean
  rows: number
  first_bad: { receipt_id: string; idx: number; reason: string } | null
  signed_by_previous_key: number
  previous_key_ids: string[]
}

type Envelope<T> = { ok: boolean; body?: T; error?: { code?: string; message?: string } }

/** Turn a gateway failure into one plain line. Exported for the test of its wording. */
export function kernelProblem(message: string, feature = "the kernel receipt log"): string {
  if (/is not reachable/.test(message)) return message
  if (/person_required/.test(message))
    return "Only a person's own session can change the autonomy level. Run `gizzi login` at your own terminal, then try again."
  if (/failed: 40[13]\b/.test(message) || /forbidden_caller|only a person's session/.test(message))
    return "Not signed in as a person on this machine. Run `gizzi login`, then try again."
  if (/failed: 404\b/.test(message)) return `This Allternit runtime does not have ${feature} yet. Update Allternit Desktop.`
  return message
}

export async function listReceipts(limit: number): Promise<KernelReceipt[]> {
  const res = await gateway<Envelope<{ receipts: KernelReceipt[] }>>(`/api/v1/kernel/receipts?limit=${limit}`)
  if (!res.ok) throw new Error(res.error?.message ?? "kernel refused the receipt list")
  return res.body?.receipts ?? []
}

export async function verifyReceipts(): Promise<KernelChainReport> {
  const res = await gateway<Envelope<KernelChainReport>>("/api/v1/kernel/receipts/verify")
  if (!res.ok || !res.body) throw new Error(res.error?.message ?? "kernel refused the receipt check")
  return res.body
}

const pad = (s: string, n: number) => (s.length >= n ? s : s + " ".repeat(n - s.length))

/** Plain table, newest first. With a report, a CHECK column says ok / BAD (first failing row and after) / old key. */
export function formatReceipts(rows: KernelReceipt[], report?: KernelChainReport): string {
  if (!rows.length) return "No kernel receipts yet."
  const oldKey = new Set(report?.previous_key_ids ?? [])
  const bad = report?.first_bad?.idx
  const check = (r: KernelReceipt) => {
    if (!report) return undefined
    if (bad !== undefined && r.idx === bad) return `BAD (${report.first_bad!.reason})`
    if (bad !== undefined && r.idx > bad) return "unchecked"
    return oldKey.has(r.receipt_id) ? "ok (previous key)" : "ok"
  }
  const head = ["IDX", "TIME", "KIND", "DECISION", "RECEIPT", ...(report ? ["CHECK"] : [])]
  const lines = rows.map((r) => [String(r.idx), r.created_at, r.kind, r.decision, r.receipt_id, ...(report ? [check(r)!] : [])])
  const w = head.map((h, i) => Math.max(h.length, ...lines.map((l) => l[i].length)))
  const fmt = (l: string[]) => l.map((c, i) => (i === l.length - 1 ? c : pad(c, w[i]))).join("  ")
  const out = [fmt(head), ...lines.map(fmt)]
  if (report) out.push("", formatReport(report))
  return out.join("\n")
}

export function formatReport(r: KernelChainReport): string {
  if (!r.ok && r.first_bad)
    return `Chain check FAILED at receipt ${r.first_bad.receipt_id} (idx ${r.first_bad.idx}): ${r.first_bad.reason}. ${r.rows} rows read.`
  const prev = r.signed_by_previous_key ? ` ${r.signed_by_previous_key} signed by a previous kernel key (not tampering).` : ""
  return `Chain check ok: ${r.rows} receipts, hashes, links and signatures verified.${prev}`
}

// ── autonomy ─────────────────────────────────────────────────────────────

/** The route's level keys (authority/autonomy.rs `level_str`). */
export type AutonomyLevel = "ask_first" | "ask_risky" | "full"

/** `GET`/`PUT /api/v1/kernel/autonomy`: flat JSON. `set_at` and `consent_receipt_id` are null until a person sets a level. */
export type AutonomyState = {
  ok: boolean
  level: AutonomyLevel
  set_at: string | null
  consent_receipt_id: string | null
}

/** The names Control Center shows for each level. */
export const AUTONOMY_LABELS: Record<AutonomyLevel, string> = {
  ask_first: "ask-first",
  ask_risky: "balanced",
  full: "hands-off",
}

/** The classes no level touches (authority/autonomy.rs `human_only_classes`, CONTRACT 4.2). */
export const ALWAYS_ASK_LINE =
  "Deploys, payments, client messages, secrets for a new host and irreversible actions always ask, at every level."

/** A level key or a Control Center label (ask-first, balanced, hands-off) to the route's key; undefined if neither. */
export function parseAutonomyLevel(input: string): AutonomyLevel | undefined {
  const k = input.trim().toLowerCase().replace(/[-\s]+/g, "_")
  if (k === "ask_first") return "ask_first"
  if (k === "ask_risky" || k === "balanced") return "ask_risky"
  if (k === "full" || k === "hands_off") return "full"
  return undefined
}

/** Where a level is stored. Control Center and the phones write both; the terminal can only write this computer. */
export type AutonomyStore = "cloud" | "computer"
export const STORE_LABELS: Record<AutonomyStore, string> = { cloud: "Cloud", computer: "This computer" }

/** The computer's level is always known (a failure throws). The cloud's is `undefined` when the terminal cannot read it. */
export type AutonomyReport = { computer: AutonomyState; cloud?: AutonomyState }

async function computerAutonomy(level?: AutonomyLevel): Promise<AutonomyState> {
  const res = await gateway<AutonomyState & { error?: string }>(
    "/api/v1/kernel/autonomy",
    level
      ? { method: "PUT", headers: { "content-type": "application/json" }, body: JSON.stringify({ level }) }
      : {},
  )
  if (!res.ok) throw new Error(res.error ?? "kernel refused the autonomy level")
  return res
}

/**
 * Allternit Cloud's stored level (cloud-api `GET /api/v1/kernel/autonomy`, D2-15d-cloud), read with this
 * machine's device token. Cloud accepts a Clerk session or an `allternit_*` API key for the read, and
 * only a person's Clerk session for a change, so the terminal never writes it (PUT answers 403
 * `person_required`). Any failure here is "can't be read from the terminal", never an error exit.
 */
async function cloudAutonomy(): Promise<AutonomyState | undefined> {
  try {
    const cfg = await config()
    const res = await fetch(`${cloudBase()}/api/v1/kernel/autonomy`, {
      headers: {
        "X-Allternit-Route": "cloud",
        ...(cfg.token ? { Authorization: `Bearer ${cfg.token}` } : {}),
      },
      signal: AbortSignal.timeout(10_000),
    })
    if (!res.ok) return undefined
    const body = (await res.json()) as AutonomyState
    return body?.level ? body : undefined
  } catch {
    return undefined
  }
}

/** Read this computer's level and, if the terminal can, Cloud's. Throws when this computer's cannot be read. */
export async function getAutonomy(): Promise<AutonomyReport> {
  const [computer, cloud] = await Promise.all([computerAutonomy(), cloudAutonomy()])
  return { computer, cloud }
}

/** Write this computer's level only, then read Cloud's for the comparison. Throws when the write fails. */
export async function setAutonomy(level: AutonomyLevel): Promise<AutonomyReport> {
  const computer = await computerAutonomy(level)
  return { computer, cloud: await cloudAutonomy() }
}

const label = (l: AutonomyLevel) => `${l} (${AUTONOMY_LABELS[l] ?? l})`

/** One level when Cloud agrees; both, labelled, when they differ; this computer plus a note when Cloud cannot be read. */
export function formatAutonomy(rep: AutonomyReport, changed = false): string {
  const c = rep.computer
  const since = c.set_at ? `Set ${c.set_at}, consent receipt ${c.consent_receipt_id}.` : "Never changed: the default is ask_first."
  const lines: string[] = []
  if (!rep.cloud) {
    lines.push(`${changed ? "Autonomy level set to" : "Autonomy level:"} ${label(c.level)}`, since, "Cloud level: can't be read from the terminal.")
  } else if (rep.cloud.level === c.level) {
    lines.push(`${changed ? "Autonomy level set to" : "Autonomy level:"} ${label(c.level)}`, since)
  } else {
    lines.push(
      changed ? `Autonomy level on this computer set to ${label(c.level)}` : "The two stored levels differ.",
      `  ${pad("Cloud:", 15)}${label(rep.cloud.level)}`,
      `  ${pad("This computer:", 15)}${label(c.level)}`,
      since,
      `Allternit Cloud is still ${rep.cloud.level}. Change it in Control Center or the phone app.`,
    )
  }
  lines.push(ALWAYS_ASK_LINE)
  return lines.join("\n")
}

/** JSON for --json: this computer, Cloud (or `null` when the terminal cannot read it), `agree`, and `level` when they agree. */
export function autonomyJson(rep: AutonomyReport) {
  const pick = (s?: AutonomyState) => (s ? { level: s.level, set_at: s.set_at, consent_receipt_id: s.consent_receipt_id } : null)
  const agree = !!rep.cloud && rep.cloud.level === rep.computer.level
  return {
    computer: pick(rep.computer),
    cloud: pick(rep.cloud),
    cloud_readable: !!rep.cloud,
    agree,
    ...(agree ? { level: rep.computer.level } : {}),
    ...(!rep.cloud ? { cloud_note: "Cloud level can't be read from the terminal." } : {}),
    ...(rep.cloud && !agree ? { cloud_note: `Allternit Cloud is still ${rep.cloud.level}. Change it in Control Center or the phone app.` } : {}),
    always_ask: ALWAYS_ASK_LINE,
  }
}

const AutonomyShowCommand = cmd({
  command: "show",
  describe: "show the kernel autonomy level (this computer, and Cloud when the terminal can read it)",
  builder: (y: Argv) => y.option("json", { type: "boolean", describe: "print JSON with both levels" }),
  handler: async (args) => {
    try {
      const rep = await getAutonomy()
      process.stdout.write((args.json ? JSON.stringify(autonomyJson(rep), null, 2) : formatAutonomy(rep)) + "\n")
    } catch (e) {
      UI.error(kernelProblem((e as Error).message, "the kernel autonomy level"))
      process.exitCode = 1
    }
  },
})

const AutonomySetCommand = cmd({
  command: "set <level>",
  describe: "set this computer's kernel autonomy level (a person's decision; the model cannot). Cloud's is changed in Control Center or the phone app",
  builder: (y: Argv) =>
    y
      .positional("level", { type: "string", describe: "ask_first | ask_risky | full (or ask-first | balanced | hands-off)" })
      .option("json", { type: "boolean", describe: "print JSON with both levels" }),
  handler: async (args) => {
    const level = parseAutonomyLevel(String(args.level ?? ""))
    if (!level) {
      UI.error(`Unknown level "${args.level}". Use ask_first, ask_risky or full (or ask-first, balanced, hands-off).`)
      process.exitCode = 1
      return
    }
    try {
      const rep = await setAutonomy(level)
      process.stdout.write((args.json ? JSON.stringify(autonomyJson(rep), null, 2) : formatAutonomy(rep, true)) + "\n")
    } catch (e) {
      UI.error(kernelProblem((e as Error).message, "the kernel autonomy level"))
      process.exitCode = 1
    }
  },
})

const AutonomyCommand = cmd({
  command: "autonomy",
  describe: "show or set how much the kernel lets agents do without asking",
  builder: (y: Argv) =>
    y.command(AutonomyShowCommand).command(AutonomySetCommand).demandCommand(1, "Specify an autonomy command (show, set)"),
  handler: () => {},
})

const ReceiptsCommand = cmd({
  command: "receipts",
  describe: "list your kernel receipts (--verify checks the signed chain)",
  builder: (y: Argv) =>
    y
      .option("verify", { type: "boolean", describe: "recompute every hash, link and signature of the chain" })
      .option("limit", { type: "number", default: 50, describe: "newest receipts to show (max 500)" })
      .option("json", { type: "boolean", describe: "print JSON" }),
  handler: async (args) => {
    try {
      const limit = Math.min(500, Math.max(1, Math.floor(Number(args.limit) || 50)))
      const receipts = await listReceipts(limit)
      const report = args.verify ? await verifyReceipts() : undefined
      if (args.json) {
        process.stdout.write(JSON.stringify(report ? { receipts, verify: report } : { receipts }, null, 2) + "\n")
      } else {
        process.stdout.write(formatReceipts(receipts, report) + "\n")
      }
      if (report && !report.ok) process.exitCode = 2
    } catch (e) {
      UI.error(kernelProblem((e as Error).message))
      process.exitCode = 1
    }
  },
})

export const KernelCommand = cmd({
  command: "kernel",
  describe: "the Allternit kernel: receipts of what it allowed or refused, and its autonomy level",
  builder: (yargs: Argv) =>
    yargs.command(ReceiptsCommand).command(AutonomyCommand).demandCommand(1, "Specify a kernel command (receipts, autonomy)"),
  handler: () => {},
})
