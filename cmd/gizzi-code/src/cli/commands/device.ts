/**
 * `gizzi device`: your Macs and phones as agents see them, and the holds a Mac raises.
 *
 *   GET  /api/v1/devices/capabilities                                    list
 *   POST /api/v1/devices/:serial/capabilities/:capability/set {enabled:false}
 *   GET  /api/v1/inbox?scope=needs_you                                   holds, subkind "device_write"
 *   POST /api/v1/inbox/<id>/approve {decision, surface:"gizzi", payloadHash}
 *
 * A switch can only be turned OFF from here. Turning one on is done in Allternit
 * Desktop on that Mac; the server refuses it (403 widen_on_mac) and this client never asks.
 */
import { createInterface } from "node:readline"
import type { Argv } from "yargs"
import { cmd } from "@/cli/commands/cmd"
import { UI } from "@/cli/ui"
import { platformFetch, PlatformSignedOutError } from "@/runtime/bots/platform-api"

class DeviceError extends Error {}

type Reply = { status: number; body: any }

async function call(method: "GET" | "POST", path: string, body?: unknown): Promise<Reply> {
  let raw: Response
  try {
    raw = await platformFetch(method, path, body, { timeoutMs: 15_000 })
  } catch (e) {
    if (e instanceof PlatformSignedOutError) throw new DeviceError("You're signed out. Run `gizzi login` first.")
    throw new DeviceError("Allternit Desktop isn't reachable. Open it (or run `gizzi serve`) and try again.")
  }
  const ct = raw.headers.get("content-type") ?? ""
  const body2 = ct.includes("json") ? await raw.clone().json().catch(() => undefined) : undefined
  return { status: raw.status, body: body2 }
}

const reason = (r: Reply) => r.body?.message || r.body?.error || `HTTP ${r.status}`
const out = (s: string) => void process.stdout.write(s + "\n")

// ── devices ───────────────────────────────────────────────────────────────

export interface DeviceRow {
  serial: string
  platform?: string
  name?: string
  online?: boolean
  capabilities?: Record<string, { enabled?: boolean; available?: boolean; availability?: string }>
  updated_at?: string
}

export function capState(c: { enabled?: boolean; available?: boolean; availability?: string } | undefined): string {
  if (!c) return "off"
  if (c.available === false || (c.availability && c.availability !== "available" && c.availability !== "ok")) return "needs setup"
  return c.enabled ? "on" : "off"
}

export function formatDeviceList(rows: DeviceRow[]): string {
  if (!rows.length) return "No devices yet. Pair a Mac or phone in Allternit."
  const head = ["NAME", "PLATFORM", "ONLINE", "CAPABILITIES"]
  const lines = rows.map((d) => [
    d.name || d.serial,
    d.platform ?? "-",
    d.online ? "yes" : "no",
    Object.entries(d.capabilities ?? {})
      .map(([k, v]) => `${k} ${capState(v)}`)
      .join(", ") || "none",
  ])
  const w = head.map((h, i) => Math.max(h.length, ...lines.map((l) => l[i].length)))
  const row = (c: string[]) => c.map((x, i) => (i === c.length - 1 ? x : x.padEnd(w[i]))).join("  ")
  return [row(head), ...lines.map(row)].join("\n")
}

export function describeDevice(d: DeviceRow): string {
  return [
    `${d.name || d.serial}`,
    `  Serial:   ${d.serial}`,
    `  Platform: ${d.platform ?? "unknown"}`,
    `  Online:   ${d.online ? "yes" : "no"}`,
    `  Updated:  ${d.updated_at ?? "unknown"}`,
    "  Capabilities:",
    ...Object.entries(d.capabilities ?? {}).map(([k, v]) => `    ${k.padEnd(10)} ${capState(v)}`),
  ].join("\n")
}

async function loadDevices(): Promise<DeviceRow[]> {
  const r = await call("GET", "/api/v1/devices/capabilities")
  if (r.status === 401 || r.status === 403) throw new DeviceError("You're signed out. Run `gizzi login` first.")
  if (r.status !== 200) throw new DeviceError(`Couldn't read your devices: ${reason(r)}`)
  return (r.body?.devices ?? []) as DeviceRow[]
}

async function guard(fn: () => Promise<void>): Promise<void> {
  try {
    await fn()
  } catch (e) {
    if (e instanceof DeviceError) process.stderr.write(e.message + "\n")
    else UI.error((e as Error).message)
    process.exitCode = 1
  }
}

const ListCmd = cmd({
  command: "list",
  describe: "your devices, whether they are online, and each capability: on, off or needs setup",
  builder: (y: Argv) => y.option("json", { type: "boolean", describe: "print the raw rows" }),
  handler: (args) =>
    guard(async () => {
      const rows = await loadDevices()
      out(args.json ? JSON.stringify(rows, null, 2) : formatDeviceList(rows))
    }),
})

const DescribeCmd = cmd({
  command: "describe <serial>",
  describe: "one device's stored row as readable text (--json for the raw row)",
  builder: (y: Argv) =>
    y.positional("serial", { type: "string", demandOption: true }).option("json", { type: "boolean", describe: "print the raw row" }),
  handler: (args) =>
    guard(async () => {
      const d = (await loadDevices()).find((x) => x.serial === args.serial || x.name === args.serial)
      if (!d) throw new DeviceError("No device has that serial or name. Run `gizzi device list`.")
      out(args.json ? JSON.stringify(d, null, 2) : describeDevice(d))
    }),
})

const OffCmd = cmd({
  command: "off <serial> <capability>",
  describe: "turn one capability off for a device (agents lose access at once)",
  builder: (y: Argv) =>
    y
      .positional("serial", { type: "string", demandOption: true })
      .positional("capability", { type: "string", demandOption: true, describe: "calendar, reminders, contacts or location" }),
  handler: (args) =>
    guard(async () => {
      const path = `/api/v1/devices/${encodeURIComponent(args.serial as string)}/capabilities/${encodeURIComponent(args.capability as string)}/set`
      const r = await call("POST", path, { enabled: false })
      if (r.status === 200) return out(`Turned ${args.capability} off for ${args.serial}.`)
      if (r.status === 404) throw new DeviceError("No device or capability matches that. Run `gizzi device list`.")
      throw new DeviceError(`Couldn't turn it off: ${reason(r)}`)
    }),
})

const OnCmd = cmd({
  command: "on [serial] [capability]",
  describe: "not available here: switches are turned on in Allternit Desktop on that Mac",
  builder: (y: Argv) => y.positional("serial", { type: "string" }).positional("capability", { type: "string" }),
  handler: () => out("Turn this on in Allternit Desktop on that Mac."),
})

// ── Mac holds ─────────────────────────────────────────────────────────────

const METHOD_NAMES: Record<string, string> = {
  "device.calendar.create": "Create calendar event",
  "device.calendar.delete": "Delete calendar event",
  "device.reminders.create": "Create reminder",
  "device.reminders.update": "Update reminder",
}

export interface DeviceHold {
  id: string
  payloadHash: string
  method: string
  title: string
  params: Record<string, unknown>
  device?: string
}

export function deviceHolds(items: any[]): DeviceHold[] {
  const out: DeviceHold[] = []
  for (const it of items) {
    const w = it?.detail?.deviceWrite
    if (it?.subkind !== "device_write" || !w || typeof w.method !== "string") continue
    const hash = String(it.payloadHash ?? w.payloadHash ?? "")
    if (!hash) continue
    out.push({
      id: String(it.id),
      payloadHash: hash,
      method: w.method,
      title: METHOD_NAMES[w.method] ?? w.method,
      params: w.params && typeof w.params === "object" ? w.params : {},
      device: w.deviceName ?? w.serial,
    })
  }
  return out
}

export function describeDeviceHold(h: DeviceHold): string[] {
  const entries = Object.entries(h.params)
  return [
    `An agent wants to: ${h.title}${h.device ? ` (on ${h.device})` : ""}`,
    ...(entries.length ? entries.map(([k, v]) => `  ${k}: ${typeof v === "string" ? v : JSON.stringify(v)}`) : ["  (no details)"]),
  ]
}

const holdId = (id: string) => (id.startsWith("approval:") ? id : `approval:${id}`)

function holdFailure(r: Reply): string {
  switch (r.body?.error) {
    case "expired":
      return "This request expired. Nothing was done. Ask the agent to try again."
    case "changed":
      return "The request changed after you reviewed it, or it was already answered. Nothing was approved. Run `gizzi device holds` and review it again."
    case "review_required":
      return "This approval needs a full review screen. Review it in Allternit Desktop."
    default:
      return `Couldn't answer it: ${reason(r)}`
  }
}

async function loadDeviceHolds(): Promise<DeviceHold[]> {
  const r = await call("GET", "/api/v1/inbox?scope=needs_you")
  if (r.status === 401 || r.status === 403) throw new DeviceError("You're signed out. Run `gizzi login` first.")
  if (r.status !== 200) throw new DeviceError(`Couldn't read your approvals: ${reason(r)}`)
  return deviceHolds((r.body?.needsYou ?? []) as any[])
}

async function ask(q: string): Promise<string | undefined> {
  if (!process.stdin.isTTY || !process.stdout.isTTY) return undefined
  const rl = createInterface({ input: process.stdin, output: process.stdout })
  const a: string = await new Promise((res) => rl.question(q, res))
  rl.close()
  return a
}

const HoldsCmd = cmd({
  command: "holds",
  describe: "Mac writes (calendar, reminders) agents want to make, waiting for your OK",
  builder: (y: Argv) => y,
  handler: () =>
    guard(async () => {
      const hs = await loadDeviceHolds()
      out(
        hs.length
          ? hs.map((h) => `${h.id.replace(/^approval:/, "").padEnd(14)} ${h.title}`).join("\n") + "\nReview one with: gizzi device approve <id>"
          : "Nothing on your Mac is waiting for you.",
      )
    }),
})

const ApproveCmd = cmd({
  command: "approve <id>",
  describe: "review a held Mac write in full, then allow it or not",
  builder: (y: Argv) => y.positional("id", { type: "string", demandOption: true }),
  handler: (args) =>
    guard(async () => {
      const want = holdId(args.id as string)
      const h = (await loadDeviceHolds()).find((x) => x.id === want)
      if (!h) throw new DeviceError("No waiting Mac request has that id. It may have expired or been answered. Run `gizzi device holds`.")
      for (const l of describeDeviceHold(h)) out(l)
      const a = await ask("Allow this? [y/N] ")
      if (a === undefined) return out("No terminal to ask on, so I left it. Review it in Allternit Desktop.")
      if (!/^y(es)?$/i.test(a.trim())) return out("Not approved. It is still waiting. Deny it with: gizzi device deny <id>")
      const r = await call("POST", `/api/v1/inbox/${encodeURIComponent(h.id)}/approve`, {
        decision: "approve",
        surface: "gizzi",
        payloadHash: h.payloadHash,
      })
      if (r.status === 200) return out("Approved. It runs on the Mac when Allternit Desktop is open.")
      process.exitCode = 1
      out(r.status === 409 ? holdFailure(r) : `Couldn't answer it: ${reason(r)}`)
    }),
})

const DenyCmd = cmd({
  command: "deny <id>",
  describe: "refuse a held Mac write",
  builder: (y: Argv) => y.positional("id", { type: "string", demandOption: true }),
  handler: (args) =>
    guard(async () => {
      const r = await call("POST", `/api/v1/inbox/${encodeURIComponent(holdId(args.id as string))}/approve`, {
        decision: "deny",
        surface: "gizzi",
      })
      if (r.status === 200) return out("Denied. Nothing was done.")
      process.exitCode = 1
      out(r.body?.error === "expired" ? "That request already expired. Nothing was done." : `Couldn't deny it: ${reason(r)}`)
    }),
})

export const DeviceCommand = cmd({
  command: "device",
  describe: "your Macs and phones: see what agents can reach, turn a capability off, review Mac writes",
  builder: (y: Argv) =>
    y
      .command(ListCmd)
      .command(DescribeCmd)
      .command(OffCmd)
      .command(OnCmd)
      .command(HoldsCmd)
      .command(ApproveCmd)
      .command(DenyCmd)
      .demandCommand(1, "Specify a device command (list, describe, off, holds, approve, deny)"),
  handler: () => {},
})
