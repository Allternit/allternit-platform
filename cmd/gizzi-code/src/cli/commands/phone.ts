/**
 * `gizzi phone task "<goal>" [--phone]` and `gizzi phone runs [--phone]` —
 * start a task on a linked phone, follow it, and answer its approval holds
 * from the terminal. Routes (allternit-api, Desktop's gateway; contract in
 * surfaces/docs/api/phone-holds.mdx):
 *
 * - `GET  /api/v1/phones`                      linked phones + online state
 * - `POST /api/v1/phones/:serial/task`         the run (answers when it ends)
 * - `GET  /api/v1/phones/history`              runs; a run waiting on a hold
 *                                              carries `status: waiting_approval`
 *                                              and `approvalId`
 * - `GET  /api/v1/phones/holds/:id[/crop]`     the hold and its screen image
 * - `POST /api/v1/inbox/approval:<id>/approve` `{decision: approve|deny}`
 *
 * Approve is only offered after the screen image has been shown. Nothing here
 * approves on its own: with no terminal to ask, the hold is left for the app.
 */
import { spawn } from "node:child_process"
import { mkdtemp, writeFile } from "node:fs/promises"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { createInterface } from "node:readline"
import type { Argv } from "yargs"
import { cmd } from "@/cli/commands/cmd"
import { UI } from "@/cli/ui"
import chalk from "@/shared/util/chalk"
import { shouldAnimateDots } from "@/shared/util/dot-progress"
import { platformFetch, PlatformSignedOutError } from "@/runtime/bots/platform-api"

// ── transport ─────────────────────────────────────────────────────────────

export class PhoneLineError extends Error {}

type Reply = { status: number; body: any; raw: Response }

async function call(method: "GET" | "POST" | "PATCH" | "DELETE", path: string, body?: unknown, timeoutMs = 15_000): Promise<Reply> {
  let raw: Response
  try {
    raw = await platformFetch(method, path, body, { timeoutMs })
  } catch (e) {
    if (e instanceof PlatformSignedOutError) throw new PhoneLineError("You're signed out. Run `gizzi login` first.")
    throw new PhoneLineError("Allternit Desktop isn't reachable. Open it (or run `gizzi serve`) and try again.")
  }
  const ct = raw.headers.get("content-type") ?? ""
  const parsed = ct.includes("json") ? await raw.clone().json().catch(() => undefined) : undefined
  return { status: raw.status, body: parsed, raw }
}

function reason(r: Reply): string {
  return r.body?.message || r.body?.error || `HTTP ${r.status}`
}

// ── phones ────────────────────────────────────────────────────────────────

export interface Phone {
  serial: string
  name: string
  model?: string
  online: boolean
  /** App phones: "ios" or "android". */
  platform?: string
  route?: string
  /** Android app phone: taps from the live view are on. */
  canTap?: boolean
  /** Android screen-share consent: granted | needed | denied | unknown. */
  consent?: string
}

export async function listPhones(): Promise<Phone[]> {
  const r = await call("GET", "/api/v1/phones")
  if (r.status === 401 || r.status === 403) throw new PhoneLineError("You're signed out. Run `gizzi login` first.")
  if (r.status !== 200) throw new PhoneLineError(`Couldn't list your phones: ${reason(r)}`)
  return (r.body?.phones ?? []) as Phone[]
}

/** One line per phone: name, platform, and for Android app phones the screen-share state and taps. */
export function formatPhones(phones: Phone[]): string {
  if (!phones.length) return "No phone is linked."
  return phones
    .map((p) => {
      const android = p.platform === "android"
      const platform = android ? "Android" : p.platform === "ios" || p.serial.startsWith("app:") ? "iPhone" : "phone"
      const base = `${(p.name || p.model || p.serial).padEnd(18).slice(0, 18)} ${platform.padEnd(8)}`
      if (android && p.route === "android-app") {
        const screen = p.online ? "screen live" : "screen waiting for Start"
        return `${base} ${screen}  taps ${p.canTap ? "on" : "off"}`
      }
      return `${base} ${p.online ? "online" : "offline"}${p.serial.startsWith("link:") ? "  " + p.serial : ""}`
    })
    .join("\n")
}

const label = (p: Phone) => p.name || p.model || p.serial

/** Which phone a command means, or the one plain line that says why none. */
export function choosePhone(phones: Phone[], key?: string): Phone {
  if (phones.length === 0)
    throw new PhoneLineError("No phone is linked. Link one in Allternit Desktop (Phone Link) or the Allternit phone app.")
  let phone: Phone | undefined
  if (key) {
    const k = key.toLowerCase()
    phone =
      phones.find((p) => p.serial === key) ??
      phones.find((p) => p.name.toLowerCase() === k) ??
      phones.filter((p) => p.name.toLowerCase().startsWith(k) || p.serial.toLowerCase().startsWith(k))[0]
    if (!phone) throw new PhoneLineError(`No linked phone matches "${key}". You have: ${phones.map(label).join(", ")}.`)
  } else if (phones.length === 1) phone = phones[0]
  else {
    const online = phones.filter((p) => p.online)
    if (online.length !== 1)
      throw new PhoneLineError(`You have ${phones.length} phones (${phones.map(label).join(", ")}). Pick one with --phone.`)
    phone = online[0]
  }
  if (!phone!.online) throw new PhoneLineError(`${label(phone!)} is offline. Wake it or reconnect it, then try again.`)
  return phone!
}

// ── runs and holds ────────────────────────────────────────────────────────

export interface RunRow {
  run_id: string
  serial: string
  started_at: string
  ended_at: string
  steps: number
  failed: number
  source?: string | null
  status?: string
  step?: number
  step_label?: string | null
  approvalId?: string
  effect?: string
}

export async function listRuns(): Promise<RunRow[]> {
  const r = await call("GET", "/api/v1/phones/history")
  if (r.status !== 200) throw new PhoneLineError(`Couldn't read phone runs: ${reason(r)}`)
  return (r.body?.runs ?? []) as RunRow[]
}

export interface Hold {
  approvalId: string
  inboxId: string
  state: string
  effect: string
  expiresAt?: string
  phone?: { app?: string; phoneName?: string; element?: { label?: string }; intent?: string; to?: string }
}

async function getHold(id: string): Promise<Hold> {
  const r = await call("GET", `/api/v1/phones/holds/${encodeURIComponent(id)}`)
  if (r.status !== 200) throw new PhoneLineError(`Couldn't read the approval: ${reason(r)}`)
  return r.body as Hold
}

export function describeHold(h: Hold, now = Date.now()): string[] {
  const p = h.phone ?? {}
  const left = h.expiresAt ? Math.max(0, Math.round((Date.parse(h.expiresAt) - now) / 1000)) : undefined
  const el = p.element?.label || p.intent || ""
  const lines = [`Needs your OK on ${p.phoneName || "your phone"}: ${h.effect}${el ? ` · "${el}"` : ""}`]
  lines.push(`  app: ${p.app || "unknown"}${p.to ? ` · to: ${p.to}` : ""}${left === undefined ? "" : ` · expires in ${left}s`}`)
  return lines
}

// ── screen image ──────────────────────────────────────────────────────────

function openWithViewer(path: string): void {
  const [bin, ...args] =
    process.platform === "darwin" ? ["open", path] : process.platform === "win32" ? ["cmd", "/c", "start", "", path] : ["xdg-open", path]
  try {
    spawn(bin!, args, { stdio: "ignore", detached: true }).on("error", () => {}).unref()
  } catch {
    /* the path is printed anyway */
  }
}

/** Show the hold's screen image. Returns false when none could be loaded. */
async function showCrop(id: string): Promise<boolean> {
  const r = await call("GET", `/api/v1/phones/holds/${encodeURIComponent(id)}/crop`, undefined, 30_000)
  if (r.status !== 200) {
    process.stdout.write(`  The screen image didn't load (${reason(r)}). You can deny this, or approve it in the app.\n`)
    return false
  }
  const bytes = Buffer.from(await r.raw.arrayBuffer())
  const ext = (r.raw.headers.get("content-type") ?? "").includes("png") ? "png" : "jpg"
  const dir = await mkdtemp(join(tmpdir(), "gizzi-phone-"))
  const file = join(dir, `hold-${id}.${ext}`)
  await writeFile(file, bytes)
  if (process.stdout.isTTY && ["iTerm.app", "WezTerm"].includes(process.env.TERM_PROGRAM ?? "")) {
    process.stdout.write(`\x1b]1337;File=inline=1;width=40;preserveAspectRatio=1:${bytes.toString("base64")}\x07\n`)
  } else {
    openWithViewer(file)
  }
  process.stdout.write(`  Screen image: ${file}\n`)
  return true
}

// ── decision ──────────────────────────────────────────────────────────────

export type Decision = "approved" | "denied" | "left"

export interface HoldIO {
  /** Show the hold's screen image; false when it didn't load. */
  showCrop(id: string): Promise<boolean>
  /** `approve` / `deny`; 409 review_required is reported as "review_required". */
  decide(id: string, decision: "approve" | "deny"): Promise<"ok" | "review_required" | string>
  /** The owner's choice, or undefined when no terminal can ask. */
  ask(hold: Hold, state: { cropShown: boolean }): Promise<"approve" | "deny" | "open" | undefined>
  say(line: string): void
}

/**
 * One hold, from first sight to answer: show it, open the crop on request,
 * approve only once the crop has been shown (a 409 review_required opens it
 * and asks again), deny whenever asked.
 */
export async function resolveHold(hold: Hold, io: HoldIO): Promise<Decision> {
  for (const l of describeHold(hold)) io.say(l)
  let cropShown = false
  for (let turns = 0; turns < 20; turns++) {
    const choice = await io.ask(hold, { cropShown })
    if (!choice) {
      io.say("  No terminal to ask on, so I left it. Approve or deny it in the Allternit app.")
      return "left"
    }
    if (choice === "open") {
      cropShown = await io.showCrop(hold.approvalId)
      continue
    }
    if (choice === "deny") {
      const r = await io.decide(hold.inboxId, "deny")
      if (r !== "ok") {
        io.say(`  Couldn't deny it: ${r}`)
        continue
      }
      io.say("  Denied. The phone stays as it is.")
      return "denied"
    }
    if (!cropShown) {
      io.say("  Look at the screen image first.")
      cropShown = await io.showCrop(hold.approvalId)
      continue
    }
    const r = await io.decide(hold.inboxId, "approve")
    if (r === "review_required") {
      io.say("  Review first: opening the screen image.")
      cropShown = await io.showCrop(hold.approvalId)
      continue
    }
    if (r !== "ok") {
      io.say(`  Couldn't approve it: ${r}`)
      continue
    }
    io.say("  Approved. The run continues.")
    return "approved"
  }
  return "left"
}

// ── follow a run ──────────────────────────────────────────────────────────

export interface TaskReport {
  ok?: boolean
  status?: string
  result?: string
  message?: string
  reason?: string
  steps?: Array<unknown>
  run_id?: string
  /** Added by runtimes with app maps; absent on older ones. */
  map_steps?: number
  tokens_in?: number
  tokens_out?: number
  model_calls?: number
}

export interface FollowDeps {
  /** The task request: settles when the run ends. */
  task: Promise<TaskReport>
  /** Runs of this phone that started after the task did. */
  runs(): Promise<RunRow[]>
  /** Answer one hold (see resolveHold). */
  hold(approvalId: string): Promise<Decision>
  say(line: string): void
  /** Draw a step on the one-line ticker; without it each step is a `say` line. */
  tick?(row: RunRow): void
  pollMs?: number
}

/**
 * Print step progress and answer each hold once while the task request is
 * open. Holds are handled one at a time because the run is blocked on them;
 * a hold that was already answered or expired in the app is skipped by `hold`.
 */
export function formatStep(row: RunRow): string {
  const n = row.step ?? row.steps
  const label = row.step_label?.trim()
  return `  step ${n}${label ? ` · ${label}` : ""}${row.failed ? ` (${row.failed} failed)` : ""}`
}

const CLEAR_LINE = "\r\x1b[2K"

/**
 * The live one-line step ticker: "▸ step 3 · Open Settings", redrawn in
 * place and cut to the terminal width. Pure: returns the text to write.
 * `live` false (pipe, NO_COLOR, TERM=dumb, reduced motion) gives the static
 * line formatStep makes, one per step, with no escape codes.
 */
export function formatTicker(row: RunRow, live: boolean, width = 80): string {
  if (!live) return formatStep(row) + "\n"
  const n = row.step ?? row.steps
  const label = row.step_label?.trim()
  const plain = `▸ step ${n}${label ? ` · ${label}` : ""}${row.failed ? ` (${row.failed} failed)` : ""}`
  const cut = plain.length > width - 1 ? plain.slice(0, Math.max(1, width - 2)) + "…" : plain
  const head = `▸ step ${n}`
  const rest = cut.slice(head.length)
  return CLEAR_LINE + chalk.cyan(head) + (row.failed ? chalk.red(rest) : chalk.dim(rest))
}

/** Writes the ticker; a normal line first wipes the ticker so nothing is left half-drawn. */
export function makeTicker(out: { write(s: string): unknown; columns?: number }, live: boolean) {
  let on = false
  return {
    tick(row: RunRow) {
      out.write(formatTicker(row, live, out.columns || 80))
      on = live
    },
    say(line: string) {
      if (on) out.write(CLEAR_LINE)
      on = false
      out.write(line + "\n")
    },
    end() {
      if (on) out.write(CLEAR_LINE)
      on = false
    },
  }
}

export async function followTask(d: FollowDeps): Promise<TaskReport> {
  let done = false
  const finished = d.task.finally(() => {
    done = true
  })
  const seen = new Set<string>()
  let lastStep = 0
  let lastLine = ""
  const pollMs = d.pollMs ?? 1500
  while (!done) {
    await Promise.race([finished.catch(() => {}), new Promise((r) => setTimeout(r, pollMs))])
    if (done) break
    let rows: RunRow[] = []
    try {
      rows = await d.runs()
    } catch {
      continue // a missed poll only delays the next line
    }
    const row = rows[0]
    if (row && (row.step ?? row.steps) > 0) {
      const n = row.step ?? row.steps
      const line = formatStep(row)
      // Once per step, plus once more if the label changes (e.g. it starts waiting for an OK).
      if (n > lastStep || (n === lastStep && line !== lastLine && row.step_label)) {
        lastStep = n
        lastLine = line
        if (d.tick) d.tick(row)
        else d.say(line)
      }
    }
    const waiting = rows.find((r) => r.status === "waiting_approval" && r.approvalId && !seen.has(r.approvalId))
    if (waiting?.approvalId) {
      seen.add(waiting.approvalId)
      await d.hold(waiting.approvalId)
    }
  }
  return finished
}

const OUTCOME: Record<string, string> = {
  done: "Done.",
  denied: "Stopped: you denied the approval.",
  approval_timeout: "Stopped: nobody answered the approval in time.",
  phone_locked: "Stopped: the phone was locked.",
  failed: "Failed.",
}

const isNum = (v: unknown): v is number => typeof v === "number" && Number.isFinite(v)

export function formatTokens(n: number): string {
  return n >= 1000 ? `${Math.round(n / 1000)}k` : String(n)
}

/** "5 steps · 3 from the map · 41k tokens", or "" when the runtime sent none of the map fields. */
export function outcomeStats(r: TaskReport): string {
  if (!isNum(r.map_steps) && !isNum(r.tokens_in) && !isNum(r.tokens_out)) return ""
  const parts: string[] = []
  const steps = Array.isArray(r.steps) ? r.steps.length : 0
  if (steps > 0) parts.push(`${steps} step${steps === 1 ? "" : "s"}`)
  if (isNum(r.map_steps) && r.map_steps > 0) parts.push(`${r.map_steps} from the map`)
  const tokens = (isNum(r.tokens_in) ? r.tokens_in : 0) + (isNum(r.tokens_out) ? r.tokens_out : 0)
  if (tokens > 0) parts.push(`${formatTokens(tokens)} tokens`)
  return parts.join(" · ")
}

export function describeOutcome(r: TaskReport): string {
  let head = OUTCOME[r.status ?? ""] ?? (r.ok ? "Done." : `Ended: ${r.status ?? "unknown"}.`)
  const stats = outcomeStats(r)
  if (stats) head = head === "Done." ? `Done in ${stats}.` : `${head.replace(/\.$/, "")} (${stats}).`
  return r.result ? `${head} ${r.result}` : head
}

// ── terminal prompt ───────────────────────────────────────────────────────

function terminalIO(): HoldIO {
  const say = (l: string) => process.stdout.write(l + "\n")
  return {
    say,
    showCrop,
    async decide(id, decision) {
      const r = await call("POST", `/api/v1/inbox/${encodeURIComponent(id)}/approve`, { decision, surface: "gizzi" })
      if (r.status === 200) return "ok"
      if (r.status === 409 && r.body?.error === "review_required") return "review_required"
      if (r.status === 409) return "the screen or the approval changed, so nothing was approved"
      return reason(r)
    },
    async ask(_hold, { cropShown }) {
      if (!process.stdin.isTTY || !process.stdout.isTTY) return undefined
      const rl = createInterface({ input: process.stdin, output: process.stdout })
      const q = cropShown ? "  [a]pprove  [d]eny  [o]pen image again > " : "  [o]pen image  [d]eny > "
      const answer: string = await new Promise((res) => rl.question(q, res))
      rl.close()
      const c = answer.trim().toLowerCase()[0]
      if (c === "a") return "approve"
      if (c === "d") return "deny"
      return "open"
    },
  }
}

// ── commands ──────────────────────────────────────────────────────────────

async function guard(fn: () => Promise<void>): Promise<void> {
  try {
    await fn()
  } catch (e) {
    if (e instanceof PhoneLineError) process.stderr.write(e.message + "\n")
    else UI.error((e as Error).message)
    process.exitCode = 1
  }
}

const phoneOpt = (y: Argv) =>
  y.option("phone", { type: "string", describe: "phone serial or name (default: your only phone)" })

const TaskCommand = cmd({
  command: "task <goal..>",
  describe: "tell your phone what to do, and answer its approvals here",
  builder: (y: Argv) =>
    phoneOpt(y)
      .positional("goal", { type: "string", array: true, demandOption: true })
      .option("thread", { type: "string", describe: "bot thread this task belongs to (default: $GIZZI_THREAD_ID)" })
      .option("session", { type: "string", describe: "session this task belongs to (default: $GIZZI_SESSION_ID)" })
      .option("vision", {
        type: "string",
        choices: ["auto", "always"] as const,
        describe: "auto: skip the screenshot when the screen text is enough; always: send it every step",
      }),
  handler: (args) =>
    guard(async () => {
      const goal = (args.goal as string[]).join(" ").trim()
      if (!goal) throw new PhoneLineError('Say what to do, e.g. gizzi phone task "open Settings".')
      const phone = choosePhone(await listPhones(), args.phone as string | undefined)
      const thread = (args.thread as string | undefined) || process.env.GIZZI_THREAD_ID || undefined
      const session = (args.session as string | undefined) || process.env.GIZZI_SESSION_ID || undefined
      const body: Record<string, unknown> = { goal, source: thread || session ? "chat" : "api" }
      if (thread) body.thread_id = thread
      if (session) body.session_id = session
      if (args.vision) body.vision = args.vision
      const startedAt = Date.now() - 2000
      process.stdout.write(`Starting on ${label(phone)}: ${goal}\n`)
      const task = call("POST", `/api/v1/phones/${encodeURIComponent(phone.serial)}/task`, body, 6 * 60_000).then(
        (r): TaskReport => {
          if (r.status === 403 && r.body?.status === "refused") return { ...r.body, ok: false }
          if (r.status === 401 || r.status === 403) throw new PhoneLineError("You're signed out. Run `gizzi login` first.")
          if (r.status !== 200) throw new PhoneLineError(reason(r))
          return r.body as TaskReport
        },
      )
      const io = terminalIO()
      const ticker = makeTicker(process.stdout, shouldAnimateDots() && Boolean(process.stdout.isTTY))
      io.say = ticker.say
      const report = await followTask({
        task,
        say: ticker.say,
        tick: ticker.tick,
        runs: async () =>
          (await listRuns())
            .filter((r) => r.serial === phone.serial && Date.parse(r.started_at) >= startedAt)
            .sort((a, b) => Date.parse(b.started_at) - Date.parse(a.started_at)),
        hold: async (id) => {
          const hold = await getHold(id)
          if (hold.state !== "requested") {
            io.say(`  That approval is already ${hold.state}.`)
            return "left"
          }
          return resolveHold(hold, io)
        },
      })
      ticker.end()
      if (report.status === "refused") {
        process.stdout.write((report.message || "The task was refused.") + "\n")
        process.exitCode = 1
        return
      }
      process.stdout.write(describeOutcome(report) + "\n")
      if (report.status !== "done" && report.ok !== true) process.exitCode = 1
    }),
})

export function formatRuns(rows: RunRow[], phones: Phone[] = []): string {
  if (!rows.length) return "No phone runs yet."
  const name = (s: string) => phones.find((p) => p.serial === s)?.name || s
  return rows
    .map((r) => {
      const status = r.status === "waiting_approval" ? `waiting for you (${r.effect ?? "approval"})` : r.failed ? `ended, ${r.failed} failed` : "ended"
      return `${r.started_at.slice(0, 16).replace("T", " ")}  ${name(r.serial).padEnd(18).slice(0, 18)} ${String(r.steps).padStart(3)} steps  ${status}  ${r.source ?? ""}`.trimEnd()
    })
    .join("\n")
}

const RunsCommand = cmd({
  command: "runs",
  describe: "recent phone runs with their status",
  builder: (y: Argv) => phoneOpt(y).option("limit", { type: "number", default: 20 }),
  handler: (args) =>
    guard(async () => {
      const phones = await listPhones().catch(() => [] as Phone[])
      const key = args.phone as string | undefined
      let serial: string | undefined
      if (key) {
        const m = phones.find((p) => p.serial === key || p.name.toLowerCase() === key.toLowerCase())
        serial = m?.serial ?? key
      }
      const rows = (await listRuns()).filter((r) => !serial || r.serial === serial).slice(0, Number(args.limit) || 20)
      process.stdout.write(formatRuns(rows, phones) + "\n")
    }),
})

const ListCommand = cmd({
  command: "list",
  describe: "your linked phones, their platform, and screen-share state",
  builder: (y: Argv) => y,
  handler: () =>
    guard(async () => {
      process.stdout.write(formatPhones(await listPhones()) + "\n")
    }),
})

// ── app maps ──────────────────────────────────────────────────────────────

export interface MapSummary {
  app: string
  platform?: string
  name?: string
  screens: number
  edges?: number
  routable_edges?: number
  stale_edges: number
  truncated?: { reason?: string } | null
  last_seen?: string
}

export interface MapFile {
  app: string
  screens: Record<string, { id: string; name?: string }>
  edges: Array<{ from: string; to: string; routable?: boolean }>
}

export function formatMaps(rows: MapSummary[]): string {
  if (!rows.length) return "No app maps yet. Run `gizzi phone explore <app>` to make one."
  return rows
    .map((m) => {
      const upd = m.last_seen ? m.last_seen.slice(0, 16).replace("T", " ") : "never"
      const tail = m.truncated ? `  partial (${m.truncated.reason ?? "stopped"})` : ""
      return `${(m.name && m.name !== m.app ? `${m.name} (${m.app})` : m.app).padEnd(40).slice(0, 40)} ${String(m.screens).padStart(3)} screens  ${String(m.routable_edges ?? m.edges ?? 0).padStart(3)} routes  ${String(m.stale_edges).padStart(2)} stale  ${upd}${tail}`.trimEnd()
    })
    .join("\n")
}

/** Screens of one map with their hops (taps) from the start screen. */
export function formatMapScreens(map: MapFile): string {
  const ids = Object.keys(map.screens)
  if (!ids.length) return `${map.app} has no screens yet.`
  const start = map.screens["s0"] ? "s0" : (map.edges[0]?.from ?? ids[0]!)
  const hops = new Map<string, number>([[start, 0]])
  const queue = [start]
  while (queue.length) {
    const cur = queue.shift()!
    for (const e of map.edges) {
      if (e.from === cur && e.routable !== false && !hops.has(e.to)) {
        hops.set(e.to, hops.get(cur)! + 1)
        queue.push(e.to)
      }
    }
  }
  const rows = ids
    .map((id) => ({ id, name: map.screens[id]?.name || id, hop: hops.get(id) }))
    .sort((a, b) => (a.hop ?? 1e9) - (b.hop ?? 1e9))
  const lines = [`${map.app}: ${ids.length} screens, start ${map.screens[start]?.name || start}`]
  for (const r of rows) lines.push(`  ${r.name.padEnd(30).slice(0, 30)} ${r.hop === undefined ? "no route from start" : r.hop === 0 ? "start" : `${r.hop} hop${r.hop === 1 ? "" : "s"}`}`)
  return lines.join("\n")
}

const MAP_ERRORS: Record<string, string> = {
  money_app: "Explore won't touch money apps.",
  phone_busy: "The phone is busy with a task. Wait for it to finish, then try again.",
  explore_running: "An Explore is already running on that phone. Stop it first with `gizzi phone stop <run_id>`.",
  explore_android_only: "Explore works on Android phones only.",
  map_not_found: "No map for that app yet.",
  phone_not_found: "That phone isn't linked.",
  phone_unreachable: "The phone can't be reached right now.",
  invalid_args: "Those options aren't valid (minutes 1-30, max screens 1-300).",
}

export const OLD_RUNTIME = "This Allternit runtime doesn't have app maps yet. Update Allternit, then try again."

/** Plain-words message for an API error code, falling back to the server's message. */
export function mapErrorMessage(r: { status: number; body?: any }): string {
  const code = r.body?.error
  if (!code && (r.status === 404 || r.status === 405)) return OLD_RUNTIME
  if (code && MAP_ERRORS[code]) return MAP_ERRORS[code]!
  return r.body?.message || code || `HTTP ${r.status}`
}

export const EXPLORE_RULES = "Explore never taps switches, text fields, or anything that pays, sends, deletes or signs out. Money apps are refused."

const MapsCommand = cmd({
  command: "maps [app]",
  describe: "app maps your phone has learned: screens, routes, stale routes",
  builder: (y: Argv) => y.positional("app", { type: "string" }).option("json", { type: "boolean", default: false }),
  handler: (args) =>
    guard(async () => {
      const app = args.app as string | undefined
      const r = await call("GET", app ? `/api/v1/phones/maps/${encodeURIComponent(app)}` : "/api/v1/phones/maps")
      if (r.status !== 200) throw new PhoneLineError(mapErrorMessage(r))
      if (args.json) return void process.stdout.write(JSON.stringify(app ? r.body?.map : r.body?.maps ?? [], null, 2) + "\n")
      process.stdout.write((app ? formatMapScreens(r.body?.map as MapFile) : formatMaps((r.body?.maps ?? []) as MapSummary[])) + "\n")
    }),
})

async function stopRun(runId: string): Promise<void> {
  const r = await call("POST", `/api/aci/stop/${encodeURIComponent(runId)}`, {})
  if (r.status !== 200) throw new PhoneLineError(`Couldn't stop ${runId}: ${reason(r)}`)
  process.stdout.write(`Stop sent to ${runId}.\n`)
}

const ExploreCommand = cmd({
  command: "explore <app>",
  describe: "walk an Android app's screens to learn its map",
  builder: (y: Argv) =>
    y
      .positional("app", { type: "string", demandOption: true })
      .option("serial", { type: "string", describe: "phone serial or name (default: your only phone)" })
      .option("minutes", { type: "number", describe: "time budget, 1-30 (default 10)" })
      .option("max-screens", { type: "number", describe: "screen cap, 1-300 (default 60)" })
      .option("stop", { type: "string", describe: "stop this Explore run instead of starting one" }),
  handler: (args) =>
    guard(async () => {
      if (args.stop) return stopRun(args.stop as string)
      const app = args.app as string
      const phone = choosePhone(await listPhones(), args.serial as string | undefined)
      const body: Record<string, unknown> = { serial: phone.serial }
      if (args.minutes !== undefined) body.minutes = Number(args.minutes)
      if (args["max-screens"] !== undefined) body.max_screens = Number(args["max-screens"])
      const r = await call("POST", `/api/v1/phones/maps/${encodeURIComponent(app)}/explore`, body)
      if (r.status !== 202 && r.status !== 200) throw new PhoneLineError(mapErrorMessage(r))
      const id = r.body?.run_id as string
      process.stdout.write(`Exploring ${app} on ${label(phone)}. Run ${id}\n${EXPLORE_RULES}\nStop it with: gizzi phone stop ${id}\n`)
    }),
})

const StopCommand = cmd({
  command: "stop <run_id>",
  describe: "stop a running phone task or Explore",
  builder: (y: Argv) => y.positional("run_id", { type: "string", demandOption: true }),
  handler: (args) => guard(() => stopRun(args.run_id as string)),
})

export async function confirmForget(app: string, yes: boolean, ask: (q: string) => Promise<string>): Promise<boolean> {
  if (yes) return true
  const a = await ask(`Delete the map for ${app}? The next task will learn it again. [y/N] `)
  return /^y(es)?$/i.test(a.trim())
}

const ForgetMapCommand = cmd({
  command: "forget-map <app>",
  describe: "delete the learned map for an app",
  builder: (y: Argv) => y.positional("app", { type: "string", demandOption: true }).option("yes", { type: "boolean", default: false }),
  handler: (args) =>
    guard(async () => {
      const app = args.app as string
      const ok = await confirmForget(app, Boolean(args.yes), async (q) => {
        if (!process.stdin.isTTY || !process.stdout.isTTY) throw new PhoneLineError("Not a terminal, so I can't ask. Add --yes to delete.")
        const rl = createInterface({ input: process.stdin, output: process.stdout })
        const a: string = await new Promise((res) => rl.question(q, res))
        rl.close()
        return a
      })
      if (!ok) return void process.stdout.write("Kept the map.\n")
      const r = await call("DELETE", `/api/v1/phones/maps/${encodeURIComponent(app)}`)
      if (r.status !== 200) throw new PhoneLineError(mapErrorMessage(r))
      process.stdout.write(r.body?.deleted === false ? `There was no map for ${app}.\n` : `Deleted the map for ${app}.\n`)
    }),
})

// ── messages on your phone ────────────────────────────────────────────────
// Routes (contract: docs/contracts/CONTRACT-native-bridge-2026-12-04.md §5.1):
//   GET  /api/v1/phone-messages/status | grants | activity?limit=
//   POST /api/v1/phone-messages/tools/:name        { phone_id, args } -> envelope
//   POST /api/v1/phone-messages/grants/:principal/revoke
//   GET  /api/v1/inbox?scope=needs_you             held texts: subkind "text_send"
//   POST /api/v1/inbox/approval:<id>/approve       { decision, surface: "gizzi", payloadHash }
// Access only ever shrinks from here. Widening happens on the iPhone.

export const ADD_ON_IPHONE = "Add chats on your iPhone."

const MSG = "/api/v1/phone-messages"

export interface Envelope {
  ok: boolean
  data: any
  freshness?: { last_synced_at?: string; age_s?: number; stale?: boolean }
  error?: { code: string; message?: string } | null
}

const MSG_ERRORS: Record<string, string> = {
  not_enabled: "Messages on your phone isn't turned on for this account yet.",
  device_offline: "Your iPhone isn't reachable. Open the Allternit app on it and try again.",
  device_access_off: "Messages is switched off on your iPhone. Turn it on in the Allternit app.",
  stale_data: "Your iPhone hasn't synced messages recently. Open the Allternit app to sync.",
  unsupported_os: "This iPhone's iOS can't do that.",
  permission_denied: "Not allowed. Chats are shared on your iPhone, so add the chat there first.",
  widen_on_phone: "Access can only be widened on your iPhone.",
  not_found: "Nothing found with that id.",
}

/** Plain-words line for an envelope or route failure. */
export function messagesError(code: string | undefined, message?: string, status?: number): string {
  if (code && MSG_ERRORS[code]) return MSG_ERRORS[code]!
  return message || code || `HTTP ${status ?? "error"}`
}

/** The phone id the runtime knows an iPhone by: its serial without the "app:" prefix. */
export function messagesPhoneId(phones: Phone[], key?: string): string {
  const apps = phones.filter((p) => p.serial.startsWith("app:") && p.platform !== "android")
  if (!apps.length) throw new PhoneLineError("No iPhone is linked. Open the Allternit app on your iPhone and sign in.")
  return choosePhone(apps, key).serial.slice("app:".length)
}

async function msgGet(path: string): Promise<any> {
  const r = await call("GET", `${MSG}/${path}`)
  if (r.status === 401 || r.status === 403) throw new PhoneLineError("You're signed out. Run `gizzi login` first.")
  if (r.status !== 200) throw new PhoneLineError(r.status === 404 && r.body?.error === "not_enabled" ? MSG_ERRORS.not_enabled! : messagesError(r.body?.error, r.body?.message, r.status))
  return r.body
}

async function msgTool(name: string, args: Record<string, unknown>, phoneKey?: string): Promise<Envelope> {
  const phone_id = messagesPhoneId(await listPhones(), phoneKey)
  const r = await call("POST", `${MSG}/tools/phone_messages_${name}`, { phone_id, args }, 35_000)
  if (r.status === 401 || r.status === 403) throw new PhoneLineError("You're signed out. Run `gizzi login` first.")
  if (r.status === 404 && r.body?.error === "not_enabled") throw new PhoneLineError(MSG_ERRORS.not_enabled!)
  const env = r.body as Envelope | undefined
  if (!env || typeof env.ok !== "boolean") throw new PhoneLineError(messagesError(r.body?.error, r.body?.message, r.status))
  if (!env.ok) throw new PhoneLineError(messagesError(env.error?.code, env.error?.message))
  return env
}

const when = (iso?: string) => (iso ? iso.slice(0, 16).replace("T", " ") : "never")

export function formatFreshness(f?: Envelope["freshness"]): string {
  if (!f) return ""
  const age = f.age_s === undefined ? "" : ` (${f.age_s < 90 ? `${f.age_s}s` : `${Math.round(f.age_s / 60)}m`} ago)`
  return `Synced ${when(f.last_synced_at)}${age}${f.stale ? " · out of date, open the Allternit app on your iPhone" : ""}`
}

export function formatMessagesStatus(s: any, grants: any[] = []): string {
  const lines = [s?.enabled ? "Messages on your iPhone: on" : "Messages on your iPhone: off"]
  lines.push(`Send texts: asks you every time (a hold lasts ${s?.job_ttl_minutes ?? 30} min)`)
  if (s?.send_without_asking?.reason) lines.push(`Send without asking: off. ${s.send_without_asking.reason}`)
  const live = grants.filter((g) => !g.revoked)
  if (!live.length) lines.push("No agent can read your texts yet.")
  else {
    lines.push("Agents with access:")
    for (const g of live) {
      const can = [g.can_read && "read", g.can_send && "send (asks you)", g.can_attachments && "attachments"].filter(Boolean).join(", ") || "nothing"
      const n = Array.isArray(g.conversation_ids) ? g.conversation_ids.length : 0
      lines.push(`  ${String(g.principal).padEnd(24).slice(0, 24)} ${can} · ${n} chat${n === 1 ? "" : "s"}`)
    }
  }
  lines.push(ADD_ON_IPHONE)
  return lines.join("\n")
}

export function formatChats(env: Envelope): string {
  const chats: any[] = env.data?.conversations ?? []
  const head = formatFreshness(env.freshness)
  if (!chats.length) return [head, `No chats are shared with your agents. ${ADD_ON_IPHONE}`].filter(Boolean).join("\n")
  const rows = chats.map(
    (c) =>
      `${String(c.id).padEnd(14).slice(0, 14)} ${String(c.title || "(no name)").padEnd(26).slice(0, 26)} ${c.is_group ? "group" : "     "} ${String(c.service ?? "").padEnd(8)} ${String(c.message_count ?? 0).padStart(5)} msgs  ${when(c.last_message_at)}`.trimEnd(),
  )
  return [head, ...rows, ADD_ON_IPHONE].filter(Boolean).join("\n")
}

export function formatHits(env: Envelope): string {
  const hits: any[] = env.data?.hits ?? []
  if (!hits.length) return "No matches in the chats your agents can read."
  return [
    formatFreshness(env.freshness),
    ...hits.map((h) => `${when(h.date)}  ${h.conversation_id}  ${h.from_me ? "me" : h.sender || "them"}: ${h.snippet ?? ""}`),
  ]
    .filter(Boolean)
    .join("\n")
}

export function formatRead(env: Envelope): string {
  const c = env.data?.conversation ?? {}
  const msgs: any[] = env.data?.messages ?? []
  const lines = [`${c.title || c.id || "Chat"}${c.is_group ? " (group)" : ""}`, formatFreshness(env.freshness)].filter(Boolean)
  if (!msgs.length) lines.push("No messages.")
  for (const m of msgs) {
    const att = Array.isArray(m.attachments) && m.attachments.length ? ` [${m.attachments.length} attachment${m.attachments.length === 1 ? "" : "s"}]` : ""
    lines.push(`${when(m.date)}  ${m.from_me ? "me" : m.sender || "them"}: ${m.body ?? ""}${att}`)
  }
  return lines.join("\n")
}

export function formatActivity(rows: any[]): string {
  if (!rows.length) return "No activity yet."
  return rows
    .map((a) => `${when(a.at)}  ${String(a.kind).padEnd(16)} ${String(a.principal ?? "").padEnd(22).slice(0, 22)} ${a.job_id ?? ""}`.trimEnd())
    .join("\n")
}

/** Agents are named like "bot:abc"; a bare id means a bot. */
export function principalOf(agent: string): string {
  const a = agent.trim()
  return /^[a-z]+:/.test(a) ? a : `bot:${a}`
}

// ── held texts ────────────────────────────────────────────────────────────

export interface TextHold {
  id: string
  payloadHash: string
  expiresAt?: string
  principal?: string
  conversationTitle?: string
  conversationId?: string
  isGroup: boolean
  groupLabel?: string | null
  channel?: string
  text: string
}

/** The held texts in a "Needs you" list. A hold whose shown hash differs from its own hash is dropped, not approvable. */
export function textHolds(items: any[]): TextHold[] {
  const out: TextHold[] = []
  for (const it of items) {
    const t = it?.detail?.textSend
    if (it?.subkind !== "text_send" || !t || typeof t.text !== "string") continue
    const hash = String(t.payloadHash ?? "")
    if (!hash || (it.payloadHash && it.payloadHash !== hash)) continue
    out.push({
      id: String(it.id),
      payloadHash: hash,
      expiresAt: t.expiresAt,
      principal: t.principal,
      conversationTitle: t.conversationTitle,
      conversationId: t.conversationId,
      isGroup: t.isGroup !== false,
      groupLabel: t.groupLabel,
      channel: t.channel,
      text: t.text,
    })
  }
  return out
}

export function holdId(id: string): string {
  return id.startsWith("approval:") ? id : `approval:${id}`
}

export function formatPending(holds: TextHold[], now = Date.now()): string {
  if (!holds.length) return "No texts are waiting for you."
  return holds
    .map((h) => {
      const left = h.expiresAt ? Math.max(0, Math.round((Date.parse(h.expiresAt) - now) / 60_000)) : undefined
      return `${h.id.replace(/^approval:/, "").padEnd(14)} ${h.principal ?? "an agent"} → ${h.conversationTitle || "a chat"}${h.isGroup ? " (group)" : ""}${left === undefined ? "" : ` · expires in ${left} min`}`
    })
    .join("\n") + "\nReview one with: gizzi phone messages approve <id>"
}

/** The full review: exact recipient, group label, expiry and body. Nothing is trimmed. */
export function describeTextHold(h: TextHold, now = Date.now()): string[] {
  const left = h.expiresAt ? Math.max(0, Math.round((Date.parse(h.expiresAt) - now) / 1000)) : undefined
  return [
    `${h.principal ?? "An agent"} wants to send this text:`,
    `  To:      ${h.conversationTitle || "(no name)"}${h.channel ? ` · ${h.channel === "sms" ? "SMS" : "iMessage"}` : ""}`,
    ...(h.isGroup ? [`  Group:   ${h.groupLabel || "Group chat"}`] : []),
    `  Expires: ${h.expiresAt ? `${h.expiresAt}${left === undefined ? "" : ` (in ${left}s)`}` : "no expiry"}`,
    "  Text:",
    ...h.text.split("\n").map((l) => `    ${l}`),
  ]
}

export interface TextIO {
  say(line: string): void
  /** The typed answer, or undefined when no terminal can ask. */
  ask(question: string): Promise<string | undefined>
  /** POST the decision; returns the HTTP status and error code. */
  post(id: string, body: Record<string, unknown>): Promise<{ status: number; error?: string; message?: string }>
}

export type TextOutcome = "approved" | "denied" | "left" | "failed"

const decideFailure = (r: { status: number; error?: string; message?: string }): string => {
  switch (r.error) {
    case "changed":
      return "The text changed after you reviewed it, or it was already answered. Nothing was approved. Run `gizzi phone messages pending` and review it again."
    case "expired":
      return "This text expired (a hold lasts 30 minutes). Nothing was sent. Ask the agent to send it again."
    case "review_required":
      return "This approval needs a full review screen. Review it in the Allternit app on your iPhone or Desktop."
    default:
      return `Couldn't answer it: ${r.message || r.error || `HTTP ${r.status}`}`
  }
}

/** Show the whole text, ask y/N, then approve with the hash that was shown. No answer means no approval. */
export async function approveText(h: TextHold, io: TextIO, now = Date.now()): Promise<TextOutcome> {
  for (const l of describeTextHold(h, now)) io.say(l)
  const a = await io.ask("Send this text? [y/N] ")
  if (a === undefined) {
    io.say("No terminal to ask on, so I left it. Review it in the Allternit app.")
    return "left"
  }
  if (!/^y(es)?$/i.test(a.trim())) {
    io.say("Not approved. The text is still waiting. Deny it with: gizzi phone messages deny <id>")
    return "left"
  }
  const r = await io.post(h.id, { decision: "approve", surface: "gizzi", payloadHash: h.payloadHash })
  if (r.status === 200) {
    io.say("Approved. It goes out from your iPhone when the Allternit app is open.")
    return "approved"
  }
  io.say(decideFailure(r))
  return "failed"
}

/** Deny needs no prompt and no review. */
export async function denyText(id: string, io: TextIO): Promise<TextOutcome> {
  const r = await io.post(id, { decision: "deny", surface: "gizzi" })
  if (r.status === 200) {
    io.say("Denied. Nothing was sent.")
    return "denied"
  }
  io.say(r.error === "expired" ? "That text already expired. Nothing was sent." : `Couldn't deny it: ${r.message || r.error || `HTTP ${r.status}`}`)
  return "failed"
}

function terminalTextIO(): TextIO {
  return {
    say: (l) => void process.stdout.write(l + "\n"),
    async ask(q) {
      if (!process.stdin.isTTY || !process.stdout.isTTY) return undefined
      const rl = createInterface({ input: process.stdin, output: process.stdout })
      const a: string = await new Promise((res) => rl.question(q, res))
      rl.close()
      return a
    },
    async post(id, body) {
      const r = await call("POST", `/api/v1/inbox/${encodeURIComponent(id)}/approve`, body)
      return { status: r.status, error: r.body?.error, message: r.body?.message }
    },
  }
}

async function loadHolds(): Promise<TextHold[]> {
  const r = await call("GET", "/api/v1/inbox?scope=needs_you")
  if (r.status === 401 || r.status === 403) throw new PhoneLineError("You're signed out. Run `gizzi login` first.")
  if (r.status !== 200) throw new PhoneLineError(`Couldn't read your approvals: ${reason(r)}`)
  return textHolds((r.body?.needsYou ?? []) as any[])
}

const out = (s: string) => void process.stdout.write(s + "\n")

const MsgStatus = cmd({
  command: "status",
  describe: "is Messages on, and which agents can read your texts",
  builder: (y: Argv) => y,
  handler: () =>
    guard(async () => {
      const s = await msgGet("status")
      const g = await msgGet("grants").catch(() => ({ grants: [] }))
      out(formatMessagesStatus(s, g.grants ?? []))
    }),
})

const MsgChats = cmd({
  command: "chats",
  describe: "the chats your agents can read",
  builder: (y: Argv) => phoneOpt(y).option("limit", { type: "number", default: 50 }),
  handler: (args) =>
    guard(async () => out(formatChats(await msgTool("list_conversations", { limit: Math.min(200, Number(args.limit) || 50) }, args.phone as string | undefined)))),
})

const MsgSearch = cmd({
  command: "search <query..>",
  describe: "search the chats your agents can read",
  builder: (y: Argv) => phoneOpt(y).positional("query", { type: "string", array: true, demandOption: true }).option("limit", { type: "number", default: 20 }),
  handler: (args) =>
    guard(async () => {
      const query = (args.query as string[]).join(" ").trim()
      if (!query) throw new PhoneLineError("Say what to search for.")
      out(formatHits(await msgTool("search", { query, limit: Math.min(200, Number(args.limit) || 20) }, args.phone as string | undefined)))
    }),
})

const MsgRead = cmd({
  command: "read <chat>",
  describe: "read one shared chat (use an id from `chats`)",
  builder: (y: Argv) => phoneOpt(y).positional("chat", { type: "string", demandOption: true }).option("limit", { type: "number", default: 30 }),
  handler: (args) =>
    guard(async () => out(formatRead(await msgTool("read", { conversation_id: args.chat as string, limit: Math.min(200, Number(args.limit) || 30) }, args.phone as string | undefined)))),
})

const MsgActivity = cmd({
  command: "activity",
  describe: "what agents did with Messages (no text, metadata only)",
  builder: (y: Argv) => y.option("limit", { type: "number", default: 30 }),
  handler: (args) =>
    guard(async () => out(formatActivity((await msgGet(`activity?limit=${Math.min(200, Number(args.limit) || 30)}`)).activity ?? []))),
})

const MsgRevoke = cmd({
  command: "revoke <agent>",
  describe: "take an agent's Messages access away (it can only shrink here)",
  builder: (y: Argv) => y.positional("agent", { type: "string", demandOption: true }),
  handler: (args) =>
    guard(async () => {
      const principal = principalOf(args.agent as string)
      const r = await call("POST", `${MSG}/grants/${encodeURIComponent(principal)}/revoke`, {})
      if (r.status === 404 && r.body?.error === "not_enabled") throw new PhoneLineError(MSG_ERRORS.not_enabled!)
      if (r.status !== 200) throw new PhoneLineError(messagesError(r.body?.error, r.body?.message, r.status))
      const pending = ((r.body?.phones ?? []) as any[]).some((p) => p.phone === "pending")
      out(`Revoked ${principal}. It can't read or send texts now.${pending ? " Your iPhone will apply it next time the Allternit app opens." : ""}`)
      out(ADD_ON_IPHONE)
    }),
})

const MsgPending = cmd({
  command: "pending",
  describe: "texts agents want to send, waiting for your OK",
  builder: (y: Argv) => y,
  handler: () => guard(async () => out(formatPending(await loadHolds()))),
})

async function holdFor(id: string): Promise<TextHold | undefined> {
  const want = holdId(id)
  return (await loadHolds()).find((h) => h.id === want)
}

const MsgApprove = cmd({
  command: "approve <id>",
  describe: "review a held text in full, then send it or not",
  builder: (y: Argv) => y.positional("id", { type: "string", demandOption: true }),
  handler: (args) =>
    guard(async () => {
      const h = await holdFor(args.id as string)
      if (!h) throw new PhoneLineError("No waiting text has that id. It may have expired or been answered. Run `gizzi phone messages pending`.")
      const o = await approveText(h, terminalTextIO())
      if (o === "failed") process.exitCode = 1
    }),
})

const MsgDeny = cmd({
  command: "deny <id>",
  describe: "refuse a held text",
  builder: (y: Argv) => y.positional("id", { type: "string", demandOption: true }),
  handler: (args) =>
    guard(async () => {
      if ((await denyText(holdId(args.id as string), terminalTextIO())) === "failed") process.exitCode = 1
    }),
})

const MessagesCommand = cmd({
  command: "messages",
  describe: "Messages on your iPhone: see what agents can read, review texts they want to send",
  builder: (y: Argv) =>
    y
      .command(MsgStatus)
      .command(MsgChats)
      .command(MsgSearch)
      .command(MsgRead)
      .command(MsgActivity)
      .command(MsgRevoke)
      .command(MsgPending)
      .command(MsgApprove)
      .command(MsgDeny)
      .demandCommand(1, "Specify a messages command (status, chats, search, read, activity, revoke, pending, approve, deny)"),
  handler: () => {},
})

const SmsKey = cmd({
  command: "sms-key <serial>",
  describe: "print Desktop's public SMS encryption key for a linked Android phone",
  builder: (y: Argv) => y.positional("serial", {type:"string", demandOption:true}),
  handler: (args) => guard(async () => {
    const serial = String(args.serial)
    if (!serial.startsWith("link:")) throw new PhoneLineError("Use the exact link: serial from gizzi phone list.")
    const r = await call("POST", `/api/v1/phones/${encodeURIComponent(serial)}/tool`, {name:"phone.sms.key"})
    if (!r.body?.ok || !r.body.publicKey) throw new PhoneLineError(reason(r))
    out(JSON.stringify(r.body.publicKey))
  }),
})

const SmsSend = cmd({
  command: "sms-send <serial>",
  describe: "submit a sealed SDK request from stdin, with Desktop approval",
  builder: (y: Argv) => y.positional("serial", {type:"string", demandOption:true}).option("hold", {type:"string"}),
  handler: (args) => guard(async () => {
    if (process.stdin.isTTY) throw new PhoneLineError("Pipe the sealed JSON from sealPhoneSms into this command.")
    let input = ""
    for await (const chunk of process.stdin) {
      input += chunk
      if (input.length > 20000) throw new PhoneLineError("Request too large.")
    }
    let sealed: unknown
    try { sealed = JSON.parse(input)?.arguments?.sealed } catch { /* handled below */ }
    if (typeof sealed !== "string") throw new PhoneLineError("Expected a sealed SDK request.")
    const r = await call("POST", `/api/v1/phones/${encodeURIComponent(String(args.serial))}/tool`,
      {name:"phone.sms.send", arguments:{sealed, _hold:args.hold}}, 85000)
    if (r.body?.error === "approval_required") {
      out(`Waiting for approval on Desktop. Retry the same request with --hold ${r.body.approvalId}`)
      return
    }
    if (!r.body?.ok || r.body.status !== "submitted") throw new PhoneLineError(reason(r))
    out("Submitted to Android. Delivery is unconfirmed.")
  }),
})

const SmsRules = cmd({
  command: "sms-rules",
  describe: "list SMS received rules, check deliveries or pause and resume a rule",
  builder: (y: Argv) => y.option("pause", {type:"string"}).option("resume", {type:"string"})
    .option("log", {type:"string"}).conflicts("pause", ["resume","log"]).conflicts("resume","log"),
  handler: (args) => guard(async () => {
    const path = "/api/v1/webhook-triggers"
    const r = await call("GET", path)
    if (!Array.isArray(r.body?.triggers)) throw new PhoneLineError(reason(r))
    const rows = r.body.triggers.filter((t: {source:string}) => t.source === "phone-link-sms")
    const id = args.pause ?? args.resume ?? args.log
    if (id === undefined) {
      out(rows.map((t: {id:string; active:boolean; name:string}) => `${t.id}  ${t.active ? "on" : "off"}  ${JSON.stringify(t.name)}`).join("\n") || "No SMS rules. Create one in Webhooks → SMS received.")
      return
    }
    if (!rows.some((t: {id:string}) => t.id === id)) throw new PhoneLineError("Unknown SMS rule.")
    const route = path + "/" + encodeURIComponent(String(id))
    if (args.log !== undefined) {
      const log = await call("GET", route + "/deliveries")
      if (!Array.isArray(log.body?.deliveries)) throw new PhoneLineError(reason(log))
      out(log.body.deliveries.map((d: {created_at:string;status:string}) => `${d.created_at}  ${d.status}`).join("\n") || "No deliveries yet.")
      return
    }
    const changed = await call("PATCH", route, {active:args.resume !== undefined})
    if (!changed.raw.ok) throw new PhoneLineError(reason(changed))
    out(args.resume !== undefined ? "Rule resumed." : "Rule paused.")
  }),
})

export const PhoneCommand = cmd({
  command: "phone",
  describe: "run tasks on your linked phone and approve what it asks",
  builder: (y: Argv) =>
    y
      .command(ListCommand)
      .command(TaskCommand)
      .command(RunsCommand)
      .command(MapsCommand)
      .command(ExploreCommand)
      .command(StopCommand)
      .command(ForgetMapCommand)
      .command(MessagesCommand)
      .command(SmsKey)
      .command(SmsSend)
      .command(SmsRules)
      .demandCommand(1, "Specify a phone command (list, task, runs, maps, explore, stop, forget-map, messages)"),
  handler: () => {},
})
