/**
 * `gizzi kernel receipts [--verify] [--json]` — the signed receipts the kernel
 * wrote for this account (allternit-api `GET /api/v1/kernel/receipts`), and
 * with `--verify` the chain check (`GET /api/v1/kernel/receipts/verify`).
 *
 * `gizzi kernel autonomy show|set <level>` (D2-16h) — the stored kernel autonomy
 * levels (`GET`/`PUT /api/v1/kernel/autonomy`). There are two: Allternit Cloud's
 * (cloud-api) and this computer's (allternit-api). Like Control Center and the
 * phones, `show` reads both and `set` writes Cloud first, then this computer. Setting it is a person's decision:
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

/** Where a level is stored. Control Center, the iPhone and Android show one level and write both. */
export type AutonomyStore = "cloud" | "computer"
export const STORE_LABELS: Record<AutonomyStore, string> = { cloud: "Cloud", computer: "This computer" }

type StoreResult = { ok: true; state: AutonomyState; writeError?: string } | { ok: false; error: string; writeError?: string }
export type AutonomyReport = Record<AutonomyStore, StoreResult>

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

/** Allternit Cloud's own stored level (cloud-api `/api/v1/kernel/autonomy`, D2-15d-cloud), with this machine's sign-in. */
async function cloudAutonomy(level?: AutonomyLevel): Promise<AutonomyState> {
  const cfg = await config()
  const res = await fetch(`${cloudBase()}/api/v1/kernel/autonomy`, {
    method: level ? "PUT" : "GET",
    headers: {
      "X-Allternit-Route": "cloud",
      ...(level ? { "content-type": "application/json" } : {}),
      ...(cfg.token ? { Authorization: `Bearer ${cfg.token}` } : {}),
    },
    body: level ? JSON.stringify({ level }) : undefined,
    signal: AbortSignal.timeout(10_000),
  }).catch(() => {
    throw new Error(`Allternit Cloud at ${cloudBase()} is not reachable.`)
  })
  const text = await res.text()
  let body: (AutonomyState & { error?: string | { code?: string; message?: string } }) | undefined
  try {
    body = JSON.parse(text)
  } catch {}
  if (!res.ok || !body?.level) {
    const err = typeof body?.error === "string" ? body.error : (body?.error?.code ?? "")
    throw new Error(`autonomy failed: ${res.status} ${err}`.trim())
  }
  return body
}

const settle = async (p: Promise<AutonomyState>): Promise<StoreResult> =>
  p.then(
    (state): StoreResult => ({ ok: true, state }),
    (e): StoreResult => ({ ok: false, error: (e as Error).message }),
  )

/** After a failed write: the store's current value, tagged with why the write failed. */
async function reread(failed: StoreResult, read: Promise<AutonomyState>): Promise<StoreResult> {
  const writeError = "error" in failed ? failed.error : "write failed"
  const r = await settle(read)
  return r.ok ? { ...r, writeError } : { ...r, writeError }
}

/** Read both stores. */
export async function getAutonomy(): Promise<AutonomyReport> {
  const [cloud, computer] = await Promise.all([settle(cloudAutonomy()), settle(computerAutonomy())])
  return { cloud, computer }
}

/** Write the cloud first, then this computer. Each write is tried even if the other failed; a failed store is re-read so both values can be shown. */
export async function setAutonomy(level: AutonomyLevel): Promise<AutonomyReport> {
  const cloud = await settle(cloudAutonomy(level))
  const computer = await settle(computerAutonomy(level))
  return {
    cloud: cloud.ok ? cloud : await reread(cloud, cloudAutonomy()),
    computer: computer.ok ? computer : await reread(computer, computerAutonomy()),
  }
}

const stores: AutonomyStore[] = ["cloud", "computer"]

/** Plain wording for one store's failure. */
function storeProblem(r: StoreResult, store: AutonomyStore): string {
  return kernelProblem("error" in r ? r.error : "", `the ${STORE_LABELS[store]} autonomy level`)
}

/**
 * One level when both stores agree; both, labelled, when they differ or one could not be read.
 * `wrote` lists stores a set just wrote; a store that failed its write is named.
 */
export function formatAutonomy(rep: AutonomyReport, changed = false, requested?: AutonomyLevel): string {
  const label = (l: AutonomyLevel) => `${l} (${AUTONOMY_LABELS[l] ?? l})`
  const ok = stores.filter((s) => rep[s].ok)
  const lines: string[] = []
  const levels = new Set(ok.map((s) => (rep[s] as { ok: true; state: AutonomyState }).state.level))
  const failed = stores.filter((s) => !rep[s].ok)
  if (ok.length === 2 && levels.size === 1 && !stores.some((s) => rep[s].writeError)) {
    const l = [...levels][0]
    lines.push(`${changed ? "Autonomy level set to" : "Autonomy level:"} ${label(l)}`)
    const st = (rep.computer as { ok: true; state: AutonomyState }).state
    lines.push(st.set_at ? `Set ${st.set_at}, consent receipt ${st.consent_receipt_id}.` : "Never changed: the default is ask_first.")
  } else {
    if (changed && requested) lines.push(`Could not set ${label(requested)} everywhere.`)
    else lines.push("The two stored levels differ.")
    for (const s of stores) {
      const r = rep[s]
      lines.push(`  ${pad(STORE_LABELS[s] + ":", 15)}${r.ok ? label(r.state.level) : `unknown (${storeProblem(r, s)})`}`)
    }
    const wf = stores.filter((s) => rep[s].writeError)
    if (changed && wf.length) lines.push(...wf.map((s) => `The write to ${STORE_LABELS[s]} failed: ${storeProblem({ ok: false, error: rep[s].writeError! }, s)}`))
    if (!changed && failed.length === 0) lines.push("Run `gizzi kernel autonomy set <level>` to write one level to both.")
  }
  lines.push(ALWAYS_ASK_LINE)
  return lines.join("\n")
}

/** JSON for --json: both stores, plus `level` when they agree. */
export function autonomyJson(rep: AutonomyReport) {
  const out: Record<string, unknown> = { always_ask: ALWAYS_ASK_LINE }
  for (const s of stores) {
    const r = rep[s]
    out[s] = {
      ...(r.ok ? { level: r.state.level, set_at: r.state.set_at, consent_receipt_id: r.state.consent_receipt_id } : { error: storeProblem(r, s) }),
      ...(r.writeError ? { write_error: storeProblem({ ok: false, error: r.writeError }, s) } : {}),
    }
  }
  const ls = stores.map((s) => (rep[s].ok ? (rep[s] as { ok: true; state: AutonomyState }).state.level : undefined))
  out.agree = ls[0] !== undefined && ls[0] === ls[1] && !stores.some((s) => rep[s].writeError)
  if (out.agree) out.level = ls[0]
  return out
}

/** Both stores unreadable for the same reason (signed out): one line, like before. */
function allFailed(rep: AutonomyReport): string | undefined {
  if (rep.cloud.ok || rep.computer.ok) return undefined
  return storeProblem(rep.computer, "computer")
}

const AutonomyShowCommand = cmd({
  command: "show",
  describe: "show the kernel autonomy level (Cloud and this computer)",
  builder: (y: Argv) => y.option("json", { type: "boolean", describe: "print JSON with both levels" }),
  handler: async (args) => {
    const rep = await getAutonomy()
    const dead = allFailed(rep)
    if (dead) {
      UI.error(dead)
      process.exitCode = 1
      return
    }
    process.stdout.write((args.json ? JSON.stringify(autonomyJson(rep), null, 2) : formatAutonomy(rep)) + "\n")
    if (!rep.cloud.ok || !rep.computer.ok) process.exitCode = 1
  },
})

const AutonomySetCommand = cmd({
  command: "set <level>",
  describe: "set the kernel autonomy level in Cloud, then on this computer (a person's decision; the model cannot)",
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
    const rep = await setAutonomy(level)
    const dead = allFailed(rep)
    if (dead) {
      UI.error(dead)
      process.exitCode = 1
      return
    }
    process.stdout.write((args.json ? JSON.stringify(autonomyJson(rep), null, 2) : formatAutonomy(rep, true, level)) + "\n")
    const wrote = stores.every((s) => rep[s].ok && (rep[s] as { ok: true; state: AutonomyState }).state.level === level)
    if (!wrote) process.exitCode = 1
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
