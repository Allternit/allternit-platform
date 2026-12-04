/**
 * Product usage sharing (names only). Posts batches to
 * POST {cloud}/api/v1/activity as surface "gizzi" (admin-console-split CONTRACT §2).
 *
 * Rules:
 *  - Nothing is sent or queued unless signed in to Allternit Cloud.
 *  - Off with GIZZI_NO_USAGE=1, config `usage.share = false`, self-hosted, or
 *    the server pref share_usage=false (GET /api/v1/me/usage-prefs, cached 1 h).
 *  - Only fixed prop keys; a slash command is sent by NAME only, never args.
 *  - Fire-and-forget with a short timeout; flush every 60 s and on exit,
 *    and never hold exit for more than 300 ms.
 */
import fs from "fs/promises"
import path from "path"
import { GlobalPaths } from "@/runtime/context/global/paths"
import { isSelfHosted } from "@/shared/selfhost/offline"

export const USAGE_NOTICE =
  "Gizzi sends which commands you use (names only) to Allternit. Turn off: GIZZI_NO_USAGE=1 or `usage.share = false`."

const MAX_BATCH = 50
const FLUSH_MS = 60_000
const PREFS_TTL_MS = 60 * 60 * 1000
const SEND_TIMEOUT_MS = 2_000
const EXIT_BUDGET_MS = 300
const NAME_RE = /^[a-z0-9._:-]+$/

export type UsageEvent = { event: string; at: string; props?: Record<string, string | number | boolean> }

export type UsageDeps = {
  token: () => Promise<string | undefined>
  configShare: () => Promise<boolean | undefined>
  origin: () => string
  version: string
  fetch: typeof fetch
  env: () => Record<string, string | undefined>
}

let deps: UsageDeps | undefined
let queue: UsageEvent[] = []
let timer: ReturnType<typeof setInterval> | undefined
let prefs: { share: boolean; at: number } | undefined
let started = false
let exitHooked = false

export function configure(next: UsageDeps) {
  deps = next
}

export function resetForTest() {
  queue = []
  prefs = undefined
  started = false
  if (timer) clearInterval(timer)
  timer = undefined
}

/** Direct read of `usage.share`: project files override the global config. */
export async function readShareFlag(
  files: string[] = [
    path.join(GlobalPaths.config, "gizzi.json"),
    path.join(GlobalPaths.config, "gizzi.jsonc"),
    path.join(process.cwd(), "gizzi.json"),
    path.join(process.cwd(), "gizzi.jsonc"),
  ],
): Promise<boolean | undefined> {
  const { parse } = await import("jsonc-parser")
  let value: boolean | undefined
  for (const file of files) {
    try {
      const share = (parse(await fs.readFile(file, "utf8")) as any)?.usage?.share
      if (typeof share === "boolean") value = share
    } catch {}
  }
  return value
}

async function defaults(): Promise<UsageDeps> {
  if (deps) return deps
  const { cloudOrigin, cloudInferenceToken } = await import("@/runtime/providers/discovery/allternit-cloud")
  const { Config } = await import("@/runtime/context/config/config")
  const { Installation } = await import("@/shared/installation")
  deps = {
    token: cloudInferenceToken,
    configShare: async () => {
      // Inside a project Instance the merged config answers. Before one exists
      // (the first-run notice runs at startup) read the key directly from the
      // global config and the working directory's gizzi.json{,c}.
      try {
        return (await Config.get()).usage?.share
      } catch {}
      return readShareFlag()
    },
    origin: cloudOrigin,
    version: Installation.VERSION,
    fetch,
    env: () => process.env,
  }
  return deps
}

/** Sanitise a command name: lowercase id chars only, <= 64 chars. Anything else is dropped. */
export function cleanName(name: string): string | undefined {
  const n = name.trim().toLowerCase()
  return n.length > 0 && n.length <= 64 && NAME_RE.test(n) ? n : undefined
}

async function enabled(d: UsageDeps): Promise<boolean> {
  const env = d.env()
  if (["1", "true", "yes"].includes((env.GIZZI_NO_USAGE ?? "").trim().toLowerCase())) return false
  if (isSelfHosted()) return false
  if ((await d.configShare().catch(() => undefined)) === false) return false
  return true
}

async function serverAllows(d: UsageDeps, token: string): Promise<boolean> {
  if (prefs && Date.now() - prefs.at < PREFS_TTL_MS) return prefs.share
  let share = true
  try {
    const res = await d.fetch(`${d.origin()}/api/v1/me/usage-prefs`, {
      headers: { Authorization: `Bearer ${token}` },
      signal: AbortSignal.timeout(SEND_TIMEOUT_MS),
    })
    if (res.ok) share = ((await res.json()) as { share_usage?: boolean }).share_usage !== false
  } catch {}
  prefs = { share, at: Date.now() }
  return share
}

async function record(event: string, props?: UsageEvent["props"]) {
  const d = await defaults()
  if (!(await enabled(d))) return
  const token = await d.token().catch(() => undefined)
  if (!token) return // signed out: send nothing, keep nothing
  if (!(await serverAllows(d, token))) return
  if (queue.length >= MAX_BATCH * 4) queue.shift()
  queue.push({ event, at: new Date().toISOString(), ...(props ? { props } : {}) })
  hook()
}

function hook() {
  if (!timer) {
    timer = setInterval(() => void flush(), FLUSH_MS)
    timer.unref?.()
  }
  if (!exitHooked) {
    exitHooked = true
    process.once("beforeExit", () => void flush(EXIT_BUDGET_MS))
    process.once("exit", () => void flush(EXIT_BUDGET_MS))
  }
}

/** Send queued events. Never throws; gives up after `budgetMs`. */
export async function flush(budgetMs = SEND_TIMEOUT_MS): Promise<void> {
  if (queue.length === 0 || !deps) return
  const d = deps
  const token = await d.token().catch(() => undefined)
  if (!token) {
    queue = []
    return
  }
  const batch = queue.splice(0, MAX_BATCH)
  const body = JSON.stringify({ surface: "gizzi", app_version: d.version, events: batch })
  try {
    await d.fetch(`${d.origin()}/api/v1/activity`, {
      method: "POST",
      headers: { Authorization: `Bearer ${token}`, "Content-Type": "application/json" },
      body,
      signal: AbortSignal.timeout(Math.min(budgetMs, SEND_TIMEOUT_MS)),
    })
  } catch {
    // fire-and-forget: drop the batch
  }
}

/** Once per process. Fire-and-forget. */
export function sessionStarted() {
  if (started) return
  started = true
  void record("code.session_started", { harness: "gizzi" }).catch(() => {})
}

/** Slash command NAME only. Arguments are never accepted here. */
export function command(name: string) {
  const n = cleanName(name)
  if (!n) return
  void record("gizzi.command", { command: n }).catch(() => {})
}

/** Print the one-time notice after sign-in. Returns the line when it was due, else undefined. */
export async function firstRunNotice(stateDir = GlobalPaths.state): Promise<string | undefined> {
  const d = await defaults()
  if (!(await enabled(d))) return undefined
  if (!(await d.token().catch(() => undefined))) return undefined
  const flag = path.join(stateDir, "usage-notice-shown")
  try {
    await fs.access(flag)
    return undefined
  } catch {}
  await fs.mkdir(stateDir, { recursive: true }).catch(() => {})
  await fs.writeFile(flag, new Date().toISOString()).catch(() => {})
  return USAGE_NOTICE
}

export const Usage = { configure, flush, sessionStarted, command, firstRunNotice, readShareFlag, cleanName, resetForTest }
