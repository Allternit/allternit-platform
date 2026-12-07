/**
 * `gizzi kernel receipts [--verify] [--json]` — the signed receipts the kernel
 * wrote for this account (allternit-api `GET /api/v1/kernel/receipts`), and
 * with `--verify` the chain check (`GET /api/v1/kernel/receipts/verify`).
 *
 * `kernel` is one command group: `gizzi kernel autonomy` (D2-16h) joins it as
 * another `.command(...)` below.
 */
import type { Argv } from "yargs"
import { cmd } from "@/cli/commands/cmd"
import { UI } from "@/cli/ui"
import { gateway } from "@/cli/work/api"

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
export function kernelProblem(message: string): string {
  if (/is not reachable/.test(message)) return message
  if (/failed: 40[13]\b/.test(message) || /forbidden_caller|only a person's session/.test(message))
    return "Not signed in as a person on this machine. Run `gizzi login`, then try again."
  if (/failed: 404\b/.test(message)) return "This Allternit runtime does not have the kernel receipt log yet. Update Allternit Desktop."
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
  describe: "the Allternit kernel: receipts of what it allowed or refused",
  builder: (yargs: Argv) =>
    yargs.command(ReceiptsCommand).demandCommand(1, "Specify a kernel command (receipts)"),
  handler: () => {},
})
