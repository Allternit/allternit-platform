/**
 * `gizzi computers ls|start|stop` — the computers Desktop's Computers view
 * shows (allternit-api `/api/v1/computers`) plus the runtimes paired to this
 * account (cloud-api `/api/v1/runtime-devices`), which `gizzi run --on` can
 * send a session to.
 */
import type { Argv } from "yargs"
import { ComputersLoginsCommand } from "@/cli/commands/computer-logins"
import { cmd } from "@/cli/commands/cmd"
import { UI } from "@/cli/ui"
import { formatAgentsTable, listAgents, stopAgent, stopAll, type AgentsFilter } from "@/runtime/tools/computer-toolset/agents-client"
import {
  Asleep,
  bytes,
  checkErase,
  COMPUTERS_PAGE,
  formatErase,
  formatRestore,
  consoleEnabled,
  listBackups,
  formatLogLine,
  formatPorts,
  formatServices,
  formatStatus,
  formatUpdates,
  hostGet,
  NOT_AVAILABLE,
  resolveRow,
  streamLogs,
  Unavailable,
  type HostPort,
  type HostService,
  type HostSnapshot,
  type HostUpdate,
} from "@/cli/work/console"
import {
  addKey,
  checkPublicKey,
  formatKeys,
  formatRuns,
  formatSnippets,
  listKeys,
  listSnippets,
  parseList,
  parsePort,
  removeKey,
  runForward,
  runSnippet,
} from "@/cli/work/console-access"
import {
  cloudBase,
  createRestorePoint,
  listRestorePoints,
  findRuntime,
  listComputers,
  listRuntimes,
  modelRef,
  pick,
  runOnRuntime,
  startComputer,
  stopComputer,
  type Computer,
  type Runtime,
} from "@/cli/work/api"

import {
  addComputer,
  configHostTarget,
  connectConnection,
  describeResult,
  discoverHosts,
  foundHostTarget,
  getPublicKey,
  listConfigHosts,
  parseHostOrThrow,
  parseSelection,
  formatHost,
  trustNewKey,
  describeTrust,
  type AddResult,
  type ParsedHost,
} from "@/cli/work/add-computer"
import {
  controlCall,
  controlGuard,
  listControlRequests,
  parseCan,
  parseDuration,
  type ControlRequestItem,
} from "@/cli/commands/control"

const DOCS_URL = "https://docs.allternit.com/api/account-compute-status"
const HONEST_LINE = "Hosted computers run on Allternit servers. They sleep when idle."

type ComputeCredits = { price_per_hour_usd?: number; stopped_price_per_hour_usd?: number; min_start_usd?: number } | null
type ComputePaths = {
  own?: { download_url?: string }
  plan?: { plans?: { name: string; price_usd_month: number }[] }
  credits?: ComputeCredits
}
/** `computer.hours` for plan computers with included hours (Plus). */
export type ComputeHours = {
  included_hours: number
  used_hours: number
  overage_price_per_hour_usd?: number
  stopped_for_hours?: boolean
  resumes_at?: string | null
}
export type ComputeStatus = {
  managed_cloud?: boolean
  cloud?: { state: string; tier: string; instance_id: string; runtime_id: string | null } | null
  state: "none" | "paired" | "provisioning" | "hosted" | "suspended"
  online?: boolean
  gate?: boolean
  computer?: { id: string; kind: string; provider: string | null; status: string; sleeps_when_idle?: boolean; hours?: ComputeHours | null } | null
  paths?: ComputePaths
  docs_url?: string
}

const money = (n: number | undefined) => (n === undefined ? "" : `$${Number(n.toFixed(3))}`)

/** The three ways to get a computer, with costs read from the server's paths (nothing hard-coded). */
export function formatComputePaths(paths: ComputePaths | undefined, docsUrl = DOCS_URL): string {
  const download = paths?.own?.download_url ?? "https://www.allternit.com/download"
  const plans = paths?.plan?.plans ?? []
  const credits = paths?.credits
  const lines = [
    "What works without a computer",
    "  Works on any device: Allternit Cloud models (they need credits: a pack or a plan), any API key you add,",
    "  and plans you already pay for where the vendor allows it (GitHub Copilot now; Claude and others later).",
    "  Needs a computer: clicking apps, driving a browser, running coding tools (Codex CLI, Claude Code), and keeping agents",
    "  running while your own machine sleeps.",
    "",
    "Ways to get a computer",
    "",
    "  1. Link your own computer. Free. Link the Allternit Desktop app.",
    `     gizzi computers link   (download: ${download})`,
    "  2. Subscribe." +
      (plans.length
        ? ` ${plans.map((p) => `${p.name} ${money(p.price_usd_month)}`).join(", ")} a month. Includes one hosted computer.`
        : " Includes one hosted computer."),
    "     https://platform.allternit.com/billing",
  ]
  if (credits) {
    lines.push(
      `  3. Buy credits. A hosted computer billed per minute while it runs. From ${money(credits.price_per_hour_usd)} an hour.`,
      "     https://platform.allternit.com/billing",
    )
  }
  lines.push("", HONEST_LINE, `Docs: ${docsUrl}`)
  return lines.join("\n")
}

/** One plain line about this month's plan hours, or undefined when the computer has none. */
export function formatComputeHours(h: ComputeHours | null | undefined): string | undefined {
  if (!h || !(h.included_hours > 0) || !Number.isFinite(h.used_hours)) return undefined
  if (h.stopped_for_hours) {
    const at = h.resumes_at ? new Date(h.resumes_at) : undefined
    const when =
      at && !Number.isNaN(at.getTime())
        ? ` or it starts again on ${at.toLocaleDateString("en-US", { month: "short", day: "numeric", timeZone: "UTC" })}`
        : " or wait for next month"
    return `Stopped: no credits left. Add credits${when}.`
  }
  if (h.used_hours >= h.included_hours) {
    const price = h.overage_price_per_hour_usd === undefined ? "" : ` at ${money(h.overage_price_per_hour_usd)}/hour`
    return `${h.included_hours} hours used. Extra hours bill from credits${price}.`
  }
  return `${Math.floor(h.used_hours)} of ${h.included_hours} hours used this month`
}

export function formatComputeStatus(s: ComputeStatus): string {
  const c = s.computer
  const lines = [`State: ${s.state}${s.online ? " (online)" : ""}`]
  if (c) lines.push(`Computer: ${c.kind}${c.provider ? ` on ${c.provider}` : ""}, ${c.status} (${c.id})`)
  else lines.push("Computer: none")
  if (s.cloud) {
    const label = s.managed_cloud ? "Managed cloud" : "Account cloud"
    lines.push(label + ": " + s.cloud.state + " (" + s.cloud.instance_id + ")")
    if (s.cloud.runtime_id) lines.push("Runtime: " + s.cloud.runtime_id)
    if (s.cloud.state === "registration_required") lines.push("Check runtime registration and credential expiry.")
    if (s.cloud.state === "disconnected") lines.push("The instance is running. Reconnect its relay and retry.")
  } else if (s.managed_cloud) {
    lines.push("Managed computer unavailable. Ask the operator to check its assignment.")
  }
  const hoursLine = formatComputeHours(c?.hours)
  if (hoursLine) lines.push(hoursLine)
  if (s.state === "suspended" && !c?.hours?.stopped_for_hours) lines.push("Your credits ran out and the computer stopped. Add credits to start it again.")
  if (s.state === "provisioning") lines.push("Starting your computer. This takes about a minute.")
  if (c?.status === "sleeping") lines.push("Your computer is asleep. It wakes when an agent needs it.")
  if (s.state === "none" || s.state === "suspended" || s.gate) lines.push("", formatComputePaths(s.paths, s.docs_url))
  else lines.push("", `Docs: ${s.docs_url ?? DOCS_URL}`)
  return lines.join("\n")
}

/** If an error carries a 409 compute_required body, the plain message for it; else undefined. */
export function computeRequiredMessage(text: string): string | undefined {
  if (!/compute_required/.test(text)) return undefined
  const start = text.indexOf("{")
  let paths: ComputePaths | undefined
  let docs: string | undefined
  if (start >= 0) {
    try {
      const body = JSON.parse(text.slice(start))
      paths = body?.error?.paths
      docs = body?.error?.docs_url
    } catch {}
  }
  return formatComputePaths(paths && Object.keys(paths).length ? paths : undefined, docs ?? DOCS_URL)
}

/** Print a failed request as one plain line (exit 1), not a stack. */
async function guard(fn: () => Promise<void>): Promise<void> {
  try {
    await fn()
  } catch (e) {
    if (e instanceof Unavailable) {
      process.stdout.write(NOT_AVAILABLE + "\n")
      return
    }
    UI.error(computeRequiredMessage((e as Error).message) ?? (e as Error).message)
    process.exitCode = 1
  }
}

async function authHeaders(): Promise<Record<string, string>> {
  const env = process.env.ALLTERNIT_API_TOKEN?.trim()
  if (env) return { Authorization: `Bearer ${env}` }
  const { Pairing } = await import("@/runtime/services/pairing/pairing")
  const device = await Pairing.load().catch(() => undefined)
  return Pairing.tokenUsable(device) ? { Authorization: `Bearer ${device!.deviceToken!}` } : {}
}

/** GET /api/v1/account/compute-status. Throws a plain Error when it can't be read. */
export async function fetchComputeStatus(): Promise<ComputeStatus> {
  const res = await fetch(`${cloudBase()}/api/v1/account/compute-status`, {
    headers: await authHeaders(),
    signal: AbortSignal.timeout(10_000),
  })
  if (res.status === 403) throw new Error("Compute status requires account access. Check your account and token scope.")
  if (res.status === 401) throw new Error("Sign in with gizzi login to check compute status.")
  if (!res.ok) throw new Error(`compute status: ${res.status}`)
  return (await res.json()) as ComputeStatus
}

/** After login: print the status and, when there is no computer, the three paths. Never throws. */
export async function printComputeStatusAfterLogin(): Promise<void> {
  try {
    const s = await fetchComputeStatus()
    if (s.state === "none") UI.println("\n" + formatComputeStatus(s))
    else UI.println(`\nComputer: ${s.computer?.kind ?? s.state}, ${s.computer?.status ?? s.state}`)
  } catch {
    // Older servers have no compute-status route; login still succeeded.
  }
}

const ComputersStatusCommand = cmd({
  command: "status [computer]",
  describe: "show whether this account has a computer for agents; with a computer, its health",
  builder: (y: Argv) =>
    y.positional("computer", { type: "string", describe: "id or name: show CPU, memory, disk, uptime (Computers console)" }).option("json", { type: "boolean", describe: "print JSON" }),
  handler: (args) => guard(async () => {
    if (args.computer) {
      if (!consoleEnabled()) {
        process.stdout.write(NOT_AVAILABLE + "\n")
        return
      }
      const row = await resolveRow(String(args.computer))
      let snap: HostSnapshot | undefined
      let asleep = false
      try {
        snap = await hostGet<HostSnapshot>(row.id, "snapshot")
      } catch (e) {
        if (!(e instanceof Asleep)) throw e
        asleep = true
        snap = e.lastSample ?? row.lastSample
      }
      process.stdout.write((args.json ? JSON.stringify({ computer: row, asleep, snapshot: snap ?? null }, null, 2) : formatStatus(row, snap, asleep)) + "\n")
      return
    }
    const s = await fetchComputeStatus()
    process.stdout.write((args.json ? JSON.stringify(s, null, 2) : formatComputeStatus(s)) + "\n")
  }),
})

const ComputersAgentsCommand = cmd({
  command: "agents",
  describe: "list the agents driving your computers, or stop them (agents stop <run_id>)",
  builder: (y: Argv) =>
    y
      .option("json", { type: "boolean", describe: "print JSON" })
      .option("status", { type: "string", choices: ["active", "recent", "all"] as const, default: "active", describe: "which agents to list" })
      .command(
        "stop <run_id>",
        "stop one agent run",
        (z: Argv) => z.positional("run_id", { type: "string", demandOption: true }),
        (args) => guard(async () => {
          const r = await stopAgent(String(args.run_id))
          process.stdout.write(`Stopped ${r.run_id} (${r.status})\n`)
        }),
      ),
  handler: (args) => guard(async () => {
    const r = await listAgents((args.status as AgentsFilter) ?? "active")
    process.stdout.write((args.json ? JSON.stringify(r, null, 2) : formatAgentsTable(r)) + "\n")
  }),
})

const ComputersStopAllCommand = cmd({
  command: "stop-all",
  describe: "stop every agent running on your computers, at once",
  builder: (y: Argv) => y.option("reason", { type: "string", describe: "why (kept in the audit log)" }),
  handler: (args) => guard(async () => {
    const r = await stopAll(args.reason as string | undefined)
    process.stdout.write(`Stopped ${r.stopped} agent${r.stopped === 1 ? "" : "s"}\n`)
  }),
})

const ComputersLinkCommand = cmd({
  command: "link",
  describe: "steps to link the Allternit Desktop app on your own computer",
  handler: () => guard(async () => {
    process.stdout.write(
      [
        "Link your own computer (free):",
        "  1. Download the Desktop app: https://www.allternit.com/download",
        "  2. Open Allternit on that computer. It opens a page in your browser; sign in and approve the link.",
        "     If the browser does not open, type the code shown in the app at https://platform.allternit.com/pair",
        "  3. Run `gizzi computers status`. It shows paired when the link is done.",
        "",
        "Docs: https://docs.allternit.com/guides/link-your-computer",
        "",
      ].join("\n"),
    )
  }),
})

function pad(s: string, n: number): string {
  return s.length >= n ? s.slice(0, n - 1) + "…" : s.padEnd(n)
}

export function formatComputers(computers: Computer[], runtimes: Runtime[] | Error): string {
  const lines: string[] = ["Computers"]
  if (!computers.length) lines.push("  none")
  for (const c of computers) {
    lines.push(`  ${pad(c.status, 9)} ${pad(c.name, 36)} ${pad(c.kind, 14)} ${c.id}`)
  }
  lines.push("", "Paired runtimes (gizzi run --on <name or id>)")
  if (runtimes instanceof Error) lines.push(`  couldn't load: ${runtimes.message}`)
  else if (!runtimes.length) lines.push("  none")
  else
    for (const r of [...runtimes].sort((a, b) => Number(b.status === "online") - Number(a.status === "online")))
      lines.push(`  ${pad(r.status, 9)} ${pad(r.name, 36)} ${pad(r.runtimeType, 14)} ${r.id}`)
  return lines.join("\n")
}

const ComputersLsCommand = cmd({
  command: "ls",
  aliases: ["list"],
  describe: "list your computers and paired runtimes",
  builder: (y: Argv) => y.option("json", { type: "boolean", describe: "print JSON" }),
  handler: (args) => guard(async () => {
    const [computers, runtimes] = await Promise.all([
      listComputers(),
      listRuntimes().catch((e: Error) => e),
    ])
    if (args.json) {
      process.stdout.write(
        JSON.stringify({ computers, runtimes: runtimes instanceof Error ? [] : runtimes }, null, 2) + "\n",
      )
      return
    }
    process.stdout.write(formatComputers(computers, runtimes) + "\n")
  }),
})

function lifecycle(verb: "start" | "stop") {
  return cmd({
    command: `${verb} <computer>`,
    describe: `${verb} a computer (id or name from \`gizzi computers ls\`)`,
    builder: (y: Argv) => y.positional("computer", { type: "string", demandOption: true }),
    handler: (args) => guard(async () => {
      const key = String(args.computer)
      const target = pick(await listComputers(), key)
      if (!target) {
        UI.error(`No computer named or with id "${key}". Run \`gizzi computers ls\`.`)
        process.exitCode = 1
        return
      }
      const result = verb === "start" ? await startComputer(target.id) : await stopComputer(target.id)
      process.stdout.write(`${target.name}: ${result.status}\n`)
    }),
  })
}


// ── Computers console (hidden unless GIZZI_COMPUTERS_CONSOLE=1) ─────────────
// Contract: surfaces/docs/dev/computers-console-contract.mdx.

/** Console subcommands do nothing unless the `computers_console` flag (GIZZI_COMPUTERS_CONSOLE=1) is on. */
function gated(fn: () => Promise<void>): Promise<void> {
  if (!consoleEnabled()) {
    process.stdout.write(NOT_AVAILABLE + "\n")
    return Promise.resolve()
  }
  return guard(fn)
}

function hostList<T>(name: string, key: string, describe: string, format: (rows: T[]) => string) {
  return cmd({
    command: `${name} <computer>`,
    describe: consoleEnabled() ? describe : false,
    builder: (y: Argv) => y.positional("computer", { type: "string", demandOption: true }).option("json", { type: "boolean", describe: "print JSON" }),
    handler: (args) => gated(async () => {
      const row = await resolveRow(String(args.computer))
      const body = await hostGet<Record<string, T[]>>(row.id, name)
      const rows = body[key] ?? []
      process.stdout.write((args.json ? JSON.stringify(rows, null, 2) : format(rows)) + "\n")
    }),
  })
}

const ComputersLogsCommand = cmd({
  command: "logs <computer> <unit>",
  describe: consoleEnabled() ? "service logs (masked on the computer; --errors, --lines N, --follow)" : false,
  builder: (y: Argv) =>
    y
      .positional("computer", { type: "string", demandOption: true })
      .positional("unit", { type: "string", demandOption: true })
      .option("errors", { type: "boolean", describe: "only warnings and errors" })
      .option("lines", { type: "number", default: 100, describe: "how many recent lines to print" })
      .option("follow", { type: "boolean", alias: "f", describe: "keep streaming new lines" })
      .option("json", { type: "boolean", describe: "print one JSON object per line" }),
  handler: (args) => gated(async () => {
    const row = await resolveRow(String(args.computer))
    const ctl = new AbortController()
    process.once("SIGINT", () => ctl.abort())
    // Without --follow, take what the stream replays in 8 seconds, then stop.
    const timer = args.follow ? undefined : setTimeout(() => ctl.abort(), 8_000)
    const keep = (l: { level: string }) => !args.errors || l.level === "error" || l.level === "warn"
    const out = (l: Parameters<typeof formatLogLine>[0]) => process.stdout.write((args.json ? JSON.stringify(l) : formatLogLine(l)) + "\n")
    const limit = Math.max(1, Math.floor(args.lines as number))
    const tail: Parameters<typeof formatLogLine>[0][] = []
    try {
      // The stream replays recent history first, then goes live. Without --follow, stop after `lines`.
      for await (const l of streamLogs(row.id, String(args.unit), ctl.signal)) {
        if (!keep(l)) continue
        if (args.follow) out(l)
        else {
          tail.push(l)
          if (tail.length >= limit) break
        }
      }
    } catch (e) {
      if (!ctl.signal.aborted) throw e
    }
    clearTimeout(timer)
    ctl.abort()
    if (!args.follow) tail.slice(-limit).forEach(out)
  }),
})

function ask(question: string): Promise<boolean> {
  if (!process.stdin.isTTY) return Promise.resolve(false)
  return new Promise((resolve) => {
    process.stdout.write(`${question} [y/N] `)
    process.stdin.setEncoding("utf8")
    process.stdin.once("data", (d) => {
      process.stdin.pause()
      resolve(/^y(es)?$/i.test(String(d).trim()))
    })
  })
}

async function localComputer(key: string) {
  const target = pick(await listComputers(), key)
  if (!target) throw new Error(`No computer named or with id "${key}". Run \`gizzi computers ls\`.`)
  return target
}

const ComputersSleepCommand = cmd({
  command: "sleep <computer>",
  describe: consoleEnabled() ? "put a computer to sleep" : false,
  builder: (y: Argv) => y.positional("computer", { type: "string", demandOption: true }).option("yes", { type: "boolean", alias: "y", describe: "skip the question" }),
  handler: (args) => gated(async () => {
    const t = await localComputer(String(args.computer))
    if (!args.yes && !(await ask(`Put ${t.name} to sleep? Running work on it stops.`))) {
      process.stdout.write("Not put to sleep. Pass --yes to skip the question.\n")
      return
    }
    process.stdout.write(`${t.name}: ${(await stopComputer(t.id)).status}\n`)
  }),
})

/** Cloud computers wake through startComputer; everything else (a Mac, PC or server you paired) uses Wake on LAN. */
function isCloudComputer(c: { kind: string; provider: string }): boolean {
  return /cloud|hosted/i.test(`${c.kind} ${c.provider}`)
}

const ComputersWakeCommand = cmd({
  command: "wake <computer>",
  describe: consoleEnabled() ? "wake a sleeping computer (asks first; a cloud wake can use credits)" : false,
  builder: (y: Argv) =>
    y
      .positional("computer", { type: "string", demandOption: true })
      .option("yes", { type: "boolean", alias: "y", describe: "skip the question" })
      .option("via", { type: "string", describe: "wake a paired computer through this online computer on the same network (host id)" }),
  handler: (args) => gated(async () => {
    const t = await localComputer(String(args.computer))
    if (args.via || !isCloudComputer(t)) {
      const r = await controlCall<{ sent: boolean; via_host_id?: string | null }>(`/computers/${encodeURIComponent(t.id)}/wake`, "POST", {
        ...(args.via ? { via_host_id: String(args.via) } : {}),
      })
      process.stdout.write(r.sent ? `${t.name}: wake sent${r.via_host_id ? ` through ${r.via_host_id}` : ""}.\n` : `${t.name}: wake not sent.\n`)
      return
    }
    if (!args.yes && !(await ask(`Wake ${t.name}?`))) {
      process.stdout.write("Not woken. Pass --yes to wake without the question.\n")
      return
    }
    process.stdout.write(`${t.name}: ${(await startComputer(t.id)).status}\n`)
  }),
})

const ComputersAskCommand = cmd({
  command: "ask <computer>",
  describe: "ask the owner for control of a computer",
  builder: (y: Argv) =>
    y
      .positional("computer", { type: "string", demandOption: true })
      .option("why", { type: "string", demandOption: true, describe: "the reason, shown to whoever answers" })
      .option("for", { type: "string", default: "30m", describe: "how long: 15m, 30m, 1h or 2h" })
      .option("can", { type: "string", default: "input", describe: "what you need: input,files,terminal" })
      .option("shared", { type: "boolean", describe: "the owner keeps using the computer while you do" })
      .option("json", { type: "boolean", describe: "print JSON" }),
  handler: (args) => controlGuard(async () => {
    const t = await localComputer(String(args.computer))
    const can = parseCan(String(args.can))
    const h = await controlCall<{ id: string; expires_at?: string }>(`/computers/${encodeURIComponent(t.id)}/control/request`, "POST", {
      reason: String(args.why),
      duration_secs: parseDuration(String(args.for)),
      scopes: can.scopes,
      shared: Boolean(args.shared) || can.shared,
    })
    if (args.json) return void process.stdout.write(JSON.stringify(h, null, 2) + "\n")
    process.stdout.write(`Asked for ${t.name} (${h.id}). Waiting for an answer; run \`gizzi control requests\` to see it.\n`)
  }),
})

/** Find one pending request by id (or id prefix) in the caller's queue. */
async function findRequest(id: string): Promise<ControlRequestItem & { computer_id: string }> {
  const rows = await listControlRequests()
  const prefixed = rows.filter((x) => x.id.startsWith(id))
  const r = rows.find((x) => x.id === id) ?? (prefixed.length === 1 ? prefixed[0] : undefined)
  if (!r) throw new Error(`No pending request "${id}". Run \`gizzi control requests\`.`)
  if (r.kind !== "control" || !r.computer_id) throw new Error(`Request ${r.id} is a ${r.kind} request; answer it in the app.`)
  return r as ControlRequestItem & { computer_id: string }
}

function answer(verb: "accept" | "decline") {
  return cmd({
    command: `${verb === "accept" ? "allow" : "decline"} <request-id>`,
    describe: verb === "accept" ? "allow a control request" : "decline a control request",
    builder: (y: Argv) => y.positional("request-id", { type: "string", demandOption: true }).option("json", { type: "boolean", describe: "print JSON" }),
    handler: (args) => controlGuard(async () => {
      const r = await findRequest(String(args["request-id"]))
      const out = await controlCall<{ grant?: { ends_at: string } | null }>(
        `/computers/${encodeURIComponent(r.computer_id)}/control/handoffs/${encodeURIComponent(r.id)}/${verb}`,
        "POST",
      )
      if (args.json) return void process.stdout.write(JSON.stringify(out, null, 2) + "\n")
      process.stdout.write(
        verb === "accept"
          ? `Allowed ${r.requester_name ?? "request"} ${r.id}${out.grant ? ` until ${out.grant.ends_at}` : ""}.\n`
          : `Declined ${r.requester_name ?? "request"} ${r.id}.\n`,
      )
    }),
  })
}

const ComputersStopCommand = cmd({
  command: "release <computer>",
  aliases: ["end"],
  describe: "end your control grant on a computer and hand it back",
  builder: (y: Argv) =>
    y
      .positional("computer", { type: "string", demandOption: true })
      .option("grant", { type: "string", describe: "stop this grant id (owner stopping someone's grant)" })
      .option("json", { type: "boolean", describe: "print JSON" }),
  handler: (args) => controlGuard(async () => {
    const t = await localComputer(String(args.computer))
    const base = `/computers/${encodeURIComponent(t.id)}/control`
    // The contract has no call that lists grants; without --grant, hand back your own lease.
    const out = args.grant
      ? await controlCall(`${base}/grants/${encodeURIComponent(String(args.grant))}/stop`, "POST")
      : await controlCall<{ released?: boolean }>(`${base}/release`, "POST")
    if (args.json) return void process.stdout.write(JSON.stringify(out, null, 2) + "\n")
    const released = args.grant || (out as { released?: boolean }).released
    process.stdout.write(released ? `Control of ${t.name} ended.\n` : `You weren't controlling ${t.name}.\n`)
  }),
})

const ComputersSnapshotCommand = cmd({
  command: "snapshot <computer>",
  describe: consoleEnabled() ? "make a restore point (with no point id, list them)" : false,
  builder: (y: Argv) => y.positional("computer", { type: "string", demandOption: true }).option("list", { type: "boolean", describe: "list restore points instead" }).option("json", { type: "boolean", describe: "print JSON" }),
  handler: (args) => gated(async () => {
    const t = await localComputer(String(args.computer))
    if (args.list) {
      const pts = await listRestorePoints(t.id)
      process.stdout.write((args.json ? JSON.stringify(pts, null, 2) : pts.length ? pts.map((p) => `${pad(p.id, 40)} ${p.created_at ?? ""}`).join("\n") : "No restore points.") + "\n")
      return
    }
    const r = await createRestorePoint(t.id)
    process.stdout.write(args.json ? JSON.stringify(r) + "\n" : `Restore point ${r.snapshot_id} made on ${t.name}.\n`)
  }),
})

const ComputersBackupsCommand = cmd({
  command: "backups <computer>",
  describe: consoleEnabled() ? "list a cloud computer's backups (`restore` shows how to go back to one)" : false,
  builder: (y: Argv) => y.positional("computer", { type: "string", demandOption: true }).option("json", { type: "boolean", describe: "print JSON" }),
  handler: (args) => gated(async () => {
    const row = await resolveRow(String(args.computer))
    const list = await listBackups(row.id)
    if (args.json) {
      process.stdout.write(JSON.stringify(list, null, 2) + "\n")
      return
    }
    process.stdout.write((list.backups.length ? list.backups.map((b) => `${pad(b.id, 40)} ${b.createdAt}${b.sizeBytes ? `  ${bytes(b.sizeBytes)}` : ""}`).join("\n") : "No backups yet. The first one is made within a day.") + "\n")
    if (list.backups.length && !list.canRestore) process.stdout.write("Restoring from a backup isn't available for this computer right now.\n")
  }),
})

/** Erase and restore are done by the person, signed in on the web. */
async function openComputersPage(): Promise<void> {
  try {
    const { default: open } = await import("open")
    await open(COMPUTERS_PAGE)
  } catch {}
}

const ComputersRestoreCommand = cmd({
  command: "restore <computer> <backup>",
  describe: consoleEnabled() ? "what restoring a cloud computer from a backup does, and the web page where you do it" : false,
  builder: (y: Argv) => y.positional("computer", { type: "string", demandOption: true }).positional("backup", { type: "string", demandOption: true }),
  handler: (args) => gated(async () => {
    const row = await resolveRow(String(args.computer))
    process.stdout.write(formatRestore(row.name, String(args.backup), await listBackups(row.id)) + "\n")
    await openComputersPage()
  }),
})

const ComputersEraseCommand = cmd({
  command: "erase <computer>",
  describe: consoleEnabled() ? "what erasing a cloud computer does, and the web page where you do it" : false,
  builder: (y: Argv) => y.positional("computer", { type: "string", demandOption: true }),
  handler: (args) => gated(async () => {
    const row = await resolveRow(String(args.computer))
    let problem: string | undefined
    const check = await checkErase(row.id).catch((e) => {
      problem = (e as Error).message
      return undefined
    })
    process.stdout.write(formatErase(row.name, check, problem) + "\n")
    if (check) await openComputersPage()
  }),
})

const ComputersForwardCommand = cmd({
  command: "forward <computer> <remotePort> [localPort]",
  describe: consoleEnabled() ? "forward a local port to a port on a computer (default local port = remote port)" : false,
  builder: (y: Argv) =>
    y.positional("computer", { type: "string", demandOption: true }).positional("remotePort", { type: "string", demandOption: true }).positional("localPort", { type: "string" }),
  handler: (args) => gated(async () => {
    const remote = parsePort(args.remotePort, "remotePort")
    const local = args.localPort === undefined ? remote : parsePort(args.localPort, "localPort")
    const row = await resolveRow(String(args.computer))
    const ctl = new AbortController()
    process.once("SIGINT", () => ctl.abort())
    process.stdout.write(`Forwarding 127.0.0.1:${local} to port ${remote} on ${row.name}. Press Ctrl-C to stop.\n`)
    await runForward(row.id, remote, local, ctl.signal, (m) => process.stderr.write(m + "\n"))
  }),
})

const ComputersKeysCommand = cmd({
  command: "keys <action> <computer> [arg]",
  describe: consoleEnabled() ? "SSH keys on a computer: list | add <public key file> [--label] | remove <key id>" : false,
  builder: (y: Argv) =>
    y
      .positional("action", { type: "string", choices: ["list", "add", "remove"], demandOption: true })
      .positional("computer", { type: "string", demandOption: true })
      .positional("arg", { type: "string", describe: "add: path to a .pub file; remove: key id" })
      .option("label", { type: "string", describe: "name for the key (add)" })
      .option("json", { type: "boolean", describe: "print JSON" }),
  handler: (args) => gated(async () => {
    const row = await resolveRow(String(args.computer))
    if (args.action === "list") {
      const keys = await listKeys(row.id)
      process.stdout.write((args.json ? JSON.stringify(keys, null, 2) : formatKeys(keys)) + "\n")
    } else if (args.action === "add") {
      if (!args.arg) throw new Error("Give the path to a public key file: gizzi computers keys add <computer> ~/.ssh/id_ed25519.pub")
      const file = String(args.arg).replace(/^~(?=\/)/, process.env.HOME ?? "~")
      const raw = await Bun.file(file).text().catch(() => {
        throw new Error(`Cannot read ${file}.`)
      })
      const text = checkPublicKey(raw)
      const k = await addKey(row.id, args.label ? String(args.label) : (text.split(" ")[2] ?? "cli key"), text)
      process.stdout.write(`Added key ${k.id} to ${row.name}.\n`)
    } else {
      if (!args.arg) throw new Error("Give the key id: gizzi computers keys remove <computer> <key id>")
      await removeKey(row.id, String(args.arg))
      process.stdout.write(`Removed key ${args.arg} from ${row.name}.\n`)
    }
  }),
})

const ComputersSnippetCommand = cmd({
  command: "snippet <action> [snippet]",
  describe: consoleEnabled() ? "saved snippets: list | run <snippet> --on <c1,c2> (asks first)" : false,
  builder: (y: Argv) =>
    y
      .positional("action", { type: "string", choices: ["list", "run"], demandOption: true })
      .positional("snippet", { type: "string", describe: "snippet id or name (run)" })
      .option("on", { type: "string", describe: "comma-separated computers (run)" })
      .option("yes", { type: "boolean", alias: "y", describe: "skip the question (the server still issues approval ids)" })
      .option("json", { type: "boolean", describe: "print JSON" }),
  handler: (args) => gated(async () => {
    const snippets = await listSnippets()
    if (args.action === "list") {
      process.stdout.write((args.json ? JSON.stringify(snippets, null, 2) : formatSnippets(snippets)) + "\n")
      return
    }
    if (!args.snippet) throw new Error("Give the snippet: gizzi computers snippet run <snippet> --on <c1,c2>")
    const sn = pick(snippets, String(args.snippet))
    if (!sn) throw new Error(`No snippet named or with id "${args.snippet}". Run \`gizzi computers snippet list\`.`)
    const keys = parseList(args.on)
    if (!keys.length) throw new Error("Say where to run it: --on <computer1,computer2>")
    const rows = await Promise.all(keys.map((k) => resolveRow(k)))
    const names = Object.fromEntries(rows.map((r) => [r.id, r.name]))
    if (!args.yes && !(await ask(`Run "${sn.name}"${sn.command ? ` (${sn.command})` : ""} on ${rows.map((r) => r.name).join(", ")}?`))) {
      process.stdout.write("Not run. Pass --yes to skip the question.\n")
      return
    }
    const runs = await runSnippet(sn.id, rows.map((r) => r.id))
    process.stdout.write((args.json ? JSON.stringify(runs, null, 2) : formatRuns(runs, names)) + "\n")
    if (runs.some((r) => r.error)) process.exitCode = 1
  }),
})

// ── gizzi computers add ─────────────────────────────────────────────────────

function askLine(question: string): Promise<string> {
  if (!process.stdin.isTTY) return Promise.resolve("")
  return new Promise((resolve) => {
    process.stdout.write(question)
    process.stdin.setEncoding("utf8")
    process.stdin.once("data", (d) => {
      process.stdin.pause()
      resolve(String(d).trim())
    })
  })
}

/** Read a password with no echo. It is returned to the caller only: never stored or logged. */
function askSecret(question: string): Promise<string> {
  const stdin = process.stdin
  if (!stdin.isTTY || typeof stdin.setRawMode !== "function") return Promise.resolve("")
  return new Promise((resolve) => {
    process.stdout.write(question)
    let text = ""
    const done = (value: string) => {
      stdin.setRawMode(false)
      stdin.pause()
      stdin.off("data", onData)
      process.stdout.write("\n")
      resolve(value)
    }
    const onData = (chunk: Buffer | string) => {
      for (const ch of String(chunk)) {
        if (ch === "\r" || ch === "\n") return done(text)
        if (ch === "\u0003") return done("")
        if (ch === "\u007f" || ch === "\b") text = text.slice(0, -1)
        else if (ch >= " ") text += ch
      }
    }
    stdin.setRawMode(true)
    stdin.resume()
    stdin.setEncoding("utf8")
    stdin.on("data", onData)
  })
}

type AddTarget = { parsed: ParsedHost; name?: string }

async function pickMany<T>(title: string, rows: T[], label: (r: T) => string): Promise<T[]> {
  rows.forEach((r, i) => process.stdout.write(`  ${i + 1}. ${label(r)}\n`))
  if (!process.stdin.isTTY) throw new Error(`${title}: run this in a terminal to pick, or pass the host directly: gizzi computers add user@host`)
  for (;;) {
    const answer = await askLine("Pick numbers (1,3 or 2-4 or all), empty to cancel: ")
    if (!answer) return []
    try {
      return parseSelection(answer, rows.length).map((i) => rows[i])
    } catch (e) {
      process.stdout.write((e as Error).message + "\n")
    }
  }
}

async function addOne(
  t: AddTarget,
  args: { key?: string; newKey?: boolean; json?: boolean; copyPublicKey?: boolean },
): Promise<AddResult> {
  const label = formatHost(t.parsed)
  let result = await addComputer(t.parsed, { key: args.key, newKey: args.newKey }, t.name)
  const log = (line: string) => process.stdout.write(line + "\n")
  if (!args.json) describeResult(result, label).forEach(log)
  if (result.state === "auth_failed") {
    let shownKey = false
    const showKey = async () => {
      const pub = await getPublicKey(result.keyId!)
      if (args.json) return pub
      log("Add this public key to ~/.ssh/authorized_keys on the host:")
      log(pub)
      shownKey = true
      return pub
    }
    let publicKey: string | undefined
    if (args.copyPublicKey) publicKey = await showKey()
    if (!args.json && process.stdin.isTTY && result.connectionId) {
      const password = await askSecret(`One-time password for ${label} (empty to skip, never saved): `)
      if (password) {
        result = { ...(await connectConnection(result.connectionId, result.keyId, password)), keyId: result.keyId }
        describeResult(result, label).forEach(log)
      }
      if (result.state === "auth_failed" && !shownKey) await showKey()
    }
    if (args.json && publicKey) (result as AddResult & { publicKey?: string }).publicKey = publicKey
  }
  if (result.state !== "connected") process.exitCode = 1
  return result
}

const ComputersAddCommand = cmd({
  command: "add [target]",
  describe: "add a server over SSH: user@host or user@host:port (also --import-ssh-config, --discover)",
  builder: (y: Argv) =>
    y
      .positional("target", { type: "string", describe: "user@host[:port]; user defaults to root, port to 22" })
      .option("key", { type: "string", describe: "sign in with this key from your vault (id or name)" })
      .option("new-key", { type: "boolean", describe: "make a new key in your vault and use it" })
      .option("copy-public-key", { type: "boolean", describe: "print the public key to put on the host if the sign-in is refused" })
      .option("import-ssh-config", { type: "boolean", describe: "pick hosts from your ~/.ssh/config" })
      .option("discover", { type: "boolean", describe: "pick from SSH servers found on your network" })
      .option("trust-new-key", {
        type: "string",
        describe: "the host key changed and you changed it yourself: trust this new fingerprint (SHA256:...) for the saved server, then connect",
      })
      .option("json", { type: "boolean", describe: "print the result as JSON (no prompts)" }),
  handler: (args) => guard(async () => {
    if (args.trustNewKey !== undefined) {
      if (!args.target || args.importSshConfig || args.discover)
        throw new Error("Use --trust-new-key with one saved server: gizzi computers add user@host[:port] --trust-new-key SHA256:...")
      const parsed = parseHostOrThrow(String(args.target))
      const label = formatHost(parsed)
      const result = await trustNewKey(parsed, String(args.trustNewKey))
      if (args.json) process.stdout.write(JSON.stringify({ ...result, target: label }, null, 2) + "\n")
      else describeTrust(result, label).forEach((line) => process.stdout.write(line + "\n"))
      if (result.state !== "connected" || result.trustRefused) process.exitCode = 1
      return
    }
    const targets: AddTarget[] = []
    if (args.importSshConfig) {
      const cfg = await listConfigHosts()
      if (!cfg.found || !cfg.hosts.length) throw new Error("No hosts found in ~/.ssh/config.")
      if (cfg.skippedIncludes.length) process.stderr.write(`Not read (Include files): ${cfg.skippedIncludes.join(", ")}\n`)
      const picked = await pickMany("~/.ssh/config", cfg.hosts, (h) => `${h.alias}  ${formatHost({ user: h.user, host: h.hostname, port: h.port })}`)
      for (const h of picked) {
        const t = configHostTarget(h)
        targets.push({ parsed: t.parsed, name: t.name })
      }
    }
    if (args.discover) {
      const found = await discoverHosts()
      if (!found.length) throw new Error("No SSH servers found on your network.")
      const picked = await pickMany("Found on your network", found, (h) => `${h.name}  ${h.addresses?.[0] ?? h.host}:${h.port}`)
      for (const h of picked) {
        const t = foundHostTarget(h)
        targets.push({ parsed: t.parsed, name: t.name })
      }
    }
    if (args.target) targets.push({ parsed: parseHostOrThrow(String(args.target)) })
    if (!targets.length) {
      if (args.importSshConfig || args.discover) {
        process.stdout.write("Nothing picked. Nothing was added.\n")
        return
      }
      throw new Error("Give a host: gizzi computers add user@host[:port] (or --import-ssh-config, --discover).")
    }
    const results: Array<AddResult & { target: string }> = []
    for (const t of targets) {
      if (!args.json) process.stdout.write(`\n${formatHost(t.parsed)}\n`)
      try {
        results.push({ ...(await addOne(t, args)), target: formatHost(t.parsed) })
      } catch (e) {
        if (targets.length === 1) throw e
        process.exitCode = 1
        results.push({ state: "error", message: (e as Error).message, target: formatHost(t.parsed) })
        if (!args.json) UI.error((e as Error).message)
      }
    }
    if (args.json) process.stdout.write(JSON.stringify(results, null, 2) + "\n")
  }),
})

/**
 * `gizzi live`: Allternit Live (live_run.v1). With no subcommand it shows the
 * runs in progress: actors, task chips, state and what needs you.
 */
export const LiveCommand = cmd({
  command: "live [action] [target]",
  describe: "Allternit Live: status of current runs; stop [agent], approve <id>, deny <id>, here",
  builder: (y: Argv) =>
    y
      .positional("action", { type: "string", choices: ["status", "stop", "approve", "deny", "here"] as const, describe: "what to do (default: status)" })
      .positional("target", { type: "string", describe: "agent for stop, item id for approve/deny" })
      .option("json", { type: "boolean", describe: "print JSON (status only)" }),
  handler: (args) => guard(async () => {
    const live = await import("@/cli/ui/ink-app/commands/live/live-run")
    if (args.json && (!args.action || args.action === "status")) {
      process.stdout.write(JSON.stringify({ runs: await live.listActiveRuns() }, null, 2) + "\n")
      return
    }
    const argv = [args.action, args.target].filter((x): x is string => typeof x === "string")
    process.stdout.write((await live.runLiveCommand(argv)) + "\n")
  }),
})

export const ComputersCommand = cmd({
  command: "computers",
  describe: "your computers: list, start, stop (run a session on one with `gizzi run --on`)",
  builder: (yargs: Argv) =>
    yargs
      .command(ComputersLsCommand)
      .command(lifecycle("start"))
      .command(lifecycle("stop"))
      .command(ComputersStatusCommand)
      // Not behind the console flag: tightening a rule has to be reachable.
      .command(ComputersLoginsCommand)
      .command(ComputersLinkCommand)
      .command(ComputersAgentsCommand)
      .command(ComputersStopAllCommand)
      .command(hostList<HostService>("services", "services", "services on a computer", formatServices))
      .command(hostList<HostPort>("ports", "ports", "listening ports on a computer", formatPorts))
      .command(hostList<HostUpdate>("updates", "updates", "available updates on a computer", formatUpdates))
      .command(ComputersLogsCommand)
      .command(ComputersSleepCommand)
      .command(ComputersWakeCommand)
      .command(ComputersAskCommand)
      .command(answer("accept"))
      .command(answer("decline"))
      .command(ComputersStopCommand)
      .command(ComputersSnapshotCommand)
      .command(ComputersBackupsCommand)
      .command(ComputersRestoreCommand)
      .command(ComputersEraseCommand)
      .command(ComputersForwardCommand)
      .command(ComputersKeysCommand)
      .command(ComputersSnippetCommand)
      .command(ComputersAddCommand)
      .demandCommand(1, "Specify a computers command (ls, add, start, stop, status, link)"),
  handler: () => {},
})

/**
 * `gizzi run --on <computer> "…"`: start the session on another paired
 * runtime (a cloud computer, a VPS, another Mac) through the cloud relay and
 * print where to follow it. The turn runs there, in that computer's engine.
 */
export async function runOnComputer(key: string, message: string, model?: string, title?: string, guidance?: "full" | "lean" | "auto"): Promise<number> {
  if (!message.trim()) {
    UI.error("Give the message to run, e.g. gizzi run --on my-cloud \"fix the failing test\"")
    return 1
  }
  const found = await findRuntime(key)
  if ("error" in found) {
    UI.error(found.error)
    return 1
  }
  const target = found.runtime
  if (target.status !== "online") {
    process.stderr.write(`${target.name} is ${target.status}; the relay wakes a cloud computer, which can take a minute.\n`)
  }
  try {
    const run = await runOnRuntime(target.id, message, {
      title,
      guidance,
      model: modelRef(model),
    })
    process.stdout.write(`Running on ${target.name} · session ${run.sessionID}\n  web:   ${run.web}\n  phone: ${run.phone}\n`)
    return 0
  } catch (e) {
    UI.error(computeRequiredMessage((e as Error).message) ?? (e as Error).message)
    return 1
  }
}
