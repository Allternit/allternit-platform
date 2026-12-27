/**
 * Provider plan quotas — how much of a subscription's rolling windows (e.g.
 * 5-hour, weekly) a provider has used. Read-only: uses credentials the user
 * already configured (a provider CLI's stored sign-in, or the env API key
 * models.dev declares for the provider), never prompts or refreshes them.
 * Fetchers only exist for providers with a real quota source — a documented
 * quota/credits endpoint, or the limits a CLI records locally for its own
 * sessions (Codex rollout `rate_limits`, Claude Code `quotaLimits`), or the
 * plan usage endpoint a CLI's own usage view reads (Claude Code `/usage`);
 * everything else returns { status: "unsupported" } so the client can render
 * an explicit "quota n/a" — never a fabricated window.
 */

import { readFile } from "node:fs/promises"
import { createHash } from "node:crypto"
import { homedir } from "node:os"
import path from "node:path"
import { Log } from "@/shared/util/log"
import { CLOUD_URLS } from "@/shared/constants/cloudUrls"

const log = Log.create({ service: "provider.quota" })

export interface QuotaWindow {
  /** Stable id: "5h" | "7d" | "7d-opus" | "7d-sonnet" | "month" | "month-code" | …. */
  id: string
  label: string
  /** 0–1 share of the window already used. */
  usedRatio: number
  /** ISO time the window resets, when the provider says. */
  resetAt?: string
}

export interface ProviderQuota {
  providerID: string
  source: string
  /** The subscription's name as the provider calls it ("Max", "Ultra", "Plus"), when known. */
  plan?: string
  windows: QuotaWindow[]
  fetchedAt: number
  /**
   * When the numbers were true (epoch ms), which can be long before they were
   * read; undefined = not known. Codex and Claude's fallback take it from the
   * record itself.
   */
  observedAt?: number
  /** live = asked now; last_run = what the CLI recorded on its last run; page = the provider's own page. */
  origin?: "live" | "last_run" | "page"
}

/**
 * Whose usage to read. Absent = the login a plain turn uses (the CLI's own
 * variable when gizzi was started with one, else its stock folder).
 * `stock` = the stock folder even then. `home` = an added account's folder.
 */
export interface QuotaAccount {
  id: string
  home?: string
  stock?: boolean
}

/** The sign-in folder a reader looks in. `added` = not the CLI's stock one. */
function signInHome(account: QuotaAccount | undefined, variable: string, stock: string): { dir: string; added: boolean } {
  if (account?.home) return { dir: account.home, added: true }
  const inherited = account?.stock ? undefined : process.env[variable]
  return inherited ? { dir: inherited, added: true } : { dir: path.join(homedir(), stock), added: false }
}

/** One provider's one login. Readings are never shared between two of these. */
function readingKey(providerID: string, account: QuotaAccount | undefined): string {
  return JSON.stringify([providerID, account?.home ?? (account?.stock ? "stock" : (account?.id ?? ""))])
}

function titleCase(value: string) {
  return value.replace(/[_-]+/g, " ").replace(/\b\w/g, (c) => c.toUpperCase()).trim()
}

/**
 * Claude's account rate-limit tier or subscription → the plan's current name.
 * Anthropic renamed the plans on 2026-10-30: Max 5x is "Max", Max 20x is
 * "Ultra". Accounts still report the old tier ids ("default_claude_max_20x").
 */
const CLAUDE_TIER_NAMES: Record<string, string> = { "5": "Max", "20": "Ultra" }
export function claudePlanLabel(account: { organizationRateLimitTier?: unknown; userRateLimitTier?: unknown; subscriptionType?: unknown } | undefined) {
  const tier = String(account?.userRateLimitTier ?? account?.organizationRateLimitTier ?? "")
  const multiple = tier.match(/max_(\d+)x/)
  if (multiple) return CLAUDE_TIER_NAMES[multiple[1]] ?? `Max (${multiple[1]}x)`
  const kind = String(account?.subscriptionType ?? "") || (tier.match(/claude_(pro|max|team|enterprise)/)?.[1] ?? "")
  return kind ? titleCase(kind) : undefined
}

async function claudePlan(account?: QuotaAccount): Promise<string | undefined> {
  const { dir, added } = signInHome(account, "CLAUDE_CONFIG_DIR", ".claude")
  const file = added ? path.join(dir, ".claude.json") : path.join(homedir(), ".claude.json")
  try {
    return claudePlanLabel(JSON.parse(await readFile(file, "utf8"))?.oauthAccount)
  } catch {
    return undefined
  }
}

/** Codex `rate_limits.plan_type` ("plus", "pro") → "Plus". */
export function codexPlanLabel(limits: any): string | undefined {
  return typeof limits?.plan_type === "string" && limits.plan_type ? titleCase(limits.plan_type) : undefined
}

export type QuotaResult =
  | { status: "ok"; quota: ProviderQuota }
  | { status: "unsupported" }
  | { status: "signed-out" | "expired" | "error"; message: string }

type Fetcher = (account?: QuotaAccount) => Promise<QuotaResult>

const CACHE_MS = 60_000
const cache = new Map<string, { at: number; result: QuotaResult }>()

// ── Kimi For Coding (kimi-cli) ────────────────────────────────────────────
// Same endpoint and sign-in the Kimi CLI uses for its own usage view.
function kimiBaseUrl(): string {
  return (process.env.KIMI_CODE_BASE_URL ?? "https://api.kimi.com/coding/v1").replace(/\/+$/, "")
}

function ratio(value: unknown): number | undefined {
  const n = typeof value === "string" ? Number(value) : value
  return typeof n === "number" && Number.isFinite(n) ? Math.min(1, Math.max(0, n)) : undefined
}

export function parseKimiUsages(payload: any): QuotaWindow[] {
  const usages = payload?.usages ?? {}
  const entries: Array<[string, string, string]> = [
    ["limit_5h", "5h", "5-hour"],
    ["limit_7d", "7d", "Weekly"],
    ["limit_month_total", "month", "Monthly"],
  ]
  const windows: QuotaWindow[] = []
  for (const [key, id, label] of entries) {
    const entry = usages[key]
    const usedRatio = ratio(entry?.used_ratio)
    if (usedRatio === undefined) continue
    const resetAt = typeof entry?.reset_time === "string" && entry.reset_time ? entry.reset_time : undefined
    windows.push({ id, label, usedRatio, ...(resetAt ? { resetAt } : {}) })
  }
  return windows
}

const kimi: Fetcher = async (account) => {
  let token: string | undefined
  let expiresAt: number | undefined
  try {
    const raw = JSON.parse(await readFile(path.join(signInHome(account, "KIMI_CODE_HOME", ".kimi-code").dir, "credentials", "kimi-code.json"), "utf8"))
    token = typeof raw?.access_token === "string" ? raw.access_token : undefined
    expiresAt = typeof raw?.expires_at === "number" ? raw.expires_at : undefined
  } catch {
    return { status: "signed-out", message: "Sign in to Kimi CLI to see plan usage." }
  }
  if (!token) return { status: "signed-out", message: "Sign in to Kimi CLI to see plan usage." }
  // expires_at is epoch seconds; the CLI refreshes it on its next run.
  if (expiresAt && expiresAt * 1000 < Date.now()) {
    return { status: "expired", message: "Kimi sign-in expired; it refreshes the next time Kimi runs." }
  }
  const controller = new AbortController()
  const timer = setTimeout(() => controller.abort(), 8000)
  try {
    const res = await fetch(`${kimiBaseUrl()}/usages`, {
      headers: { Authorization: `Bearer ${token}`, Accept: "application/json" },
      signal: controller.signal,
    })
    if (res.status === 401) return { status: "expired", message: "Kimi sign-in expired; it refreshes the next time Kimi runs." }
    if (!res.ok) return { status: "error", message: `Kimi usage request failed (${res.status}).` }
    const payload = await res.json()
    return {
      status: "ok",
      quota: {
        providerID: "kimi-cli",
        source: "Kimi For Coding",
        windows: parseKimiUsages(payload),
        fetchedAt: Date.now(),
        observedAt: Date.now(),
        origin: "live",
      },
    }
  } catch (err) {
    log.warn("kimi quota fetch failed", { error: err instanceof Error ? err.message : String(err) })
    return { status: "error", message: "Couldn't reach Kimi to read plan usage." }
  } finally {
    clearTimeout(timer)
  }
}

// ── OpenRouter ──────────────────────────────────────────────────────────────
// Official endpoints, grounded in the OpenRouter API reference
// (openrouter.ai/docs/api-reference/get-credits and /get-api-key-info):
//   GET /api/v1/credits  → { data: { total_credits, total_usage } }
//   GET /api/v1/auth/key → { data: { usage, limit, is_free_tier, … } }
// Auth is the OPENROUTER_API_KEY the user already set for the provider
// (models.dev declares that env var for "openrouter"). Read-only; never
// prompts or provisions a key.
function openrouterBaseUrl(): string {
  return (process.env.OPENROUTER_BASE_URL ?? "https://openrouter.ai/api/v1").replace(/\/+$/, "")
}

function dollars(value: unknown): number | undefined {
  const n = typeof value === "string" ? Number(value) : value
  return typeof n === "number" && Number.isFinite(n) ? n : undefined
}

export function parseOpenRouterCredits(payload: any): QuotaWindow[] {
  const total = dollars(payload?.data?.total_credits)
  const used = dollars(payload?.data?.total_usage)
  if (total === undefined || total <= 0 || used === undefined) return []
  return [
    {
      id: "credits",
      label: "Credits",
      usedRatio: Math.min(1, Math.max(0, used / total)),
    },
  ]
}

export function parseOpenRouterKeyLimit(payload: any): QuotaWindow[] {
  const limit = dollars(payload?.data?.limit)
  const used = dollars(payload?.data?.usage)
  if (limit === undefined || limit <= 0 || used === undefined) return []
  return [
    {
      id: "key-limit",
      label: "Key credit limit",
      usedRatio: Math.min(1, Math.max(0, used / limit)),
    },
  ]
}

const openrouter: Fetcher = async () => {
  const key = process.env.OPENROUTER_API_KEY?.trim()
  if (!key) {
    return { status: "signed-out", message: "Set OPENROUTER_API_KEY to see OpenRouter credits." }
  }
  const controller = new AbortController()
  const timer = setTimeout(() => controller.abort(), 8000)
  try {
    const headers = { Authorization: `Bearer ${key}`, Accept: "application/json" }
    const res = await fetch(`${openrouterBaseUrl()}/credits`, {
      headers,
      signal: controller.signal,
    })
    if (res.status === 401 || res.status === 403) {
      return { status: "signed-out", message: "OpenRouter rejected the configured OPENROUTER_API_KEY." }
    }
    if (!res.ok) return { status: "error", message: `OpenRouter credits request failed (${res.status}).` }
    let windows = parseOpenRouterCredits(await res.json())
    if (windows.length === 0) {
      // Free-tier / no-credits keys: the key-info endpoint still carries the
      // optional per-key spend cap (limit null when none is set).
      const keyRes = await fetch(`${openrouterBaseUrl()}/auth/key`, {
        headers,
        signal: controller.signal,
      })
      if (keyRes.ok) windows = parseOpenRouterKeyLimit(await keyRes.json())
    }
    return {
      status: "ok",
      quota: {
        providerID: "openrouter",
        source: "OpenRouter",
        windows,
        fetchedAt: Date.now(),
      },
    }
  } catch (err) {
    log.warn("openrouter quota fetch failed", { error: err instanceof Error ? err.message : String(err) })
    return { status: "error", message: "Couldn't reach OpenRouter to read credits." }
  } finally {
    clearTimeout(timer)
  }
}

// ── Local CLI records (no credentials, no network) ─────────────────────────
// The files under a CLI's session directory, newest first, and a file's last `maxBytes`.
async function newestFiles(root: string, match: (name: string) => boolean, depth = 4, limit = 12): Promise<string[]> {
  const { readdir, stat } = await import("node:fs/promises")
  const found: { path: string; mtime: number }[] = []
  async function walk(dir: string, d: number) {
    let entries: import("node:fs").Dirent[]
    try {
      entries = await readdir(dir, { withFileTypes: true })
    } catch {
      return
    }
    for (const e of entries) {
      const full = path.join(dir, e.name)
      if (e.isDirectory() && d > 0) await walk(full, d - 1)
      else if (e.isFile() && match(e.name)) {
        const m = (await stat(full).catch(() => undefined))?.mtimeMs ?? 0
        found.push({ path: full, mtime: m })
      }
    }
  }
  await walk(root, depth)
  return found
    .sort((a, b) => b.mtime - a.mtime)
    .slice(0, limit)
    .map((f) => f.path)
}

async function tail(file: string, maxBytes = 512 * 1024): Promise<string> {
  const { open } = await import("node:fs/promises")
  const fh = await open(file, "r")
  try {
    const { size } = await fh.stat()
    const start = Math.max(0, size - maxBytes)
    const buf = Buffer.alloc(size - start)
    await fh.read(buf, 0, buf.length, start)
    return buf.toString("utf8")
  } finally {
    await fh.close()
  }
}

/** When the JSONL line around `index` was written, from its own `timestamp`. */
function recordTime(text: string, index: number): number | undefined {
  const end = text.indexOf("\n", index)
  try {
    const at = Date.parse(JSON.parse(text.slice(text.lastIndexOf("\n", index) + 1, end < 0 ? undefined : end))?.timestamp)
    return Number.isFinite(at) ? at : undefined
  } catch {
    return undefined
  }
}

/** The last JSON object value of `"key": {...}` in a JSONL tail that passes `accept`, and when it was recorded. */
export function lastRecord(
  text: string,
  key: string,
  accept: (value: any) => boolean = () => true,
): { value: any; at?: number } | undefined {
  const needle = `"${key}":{`
  let i = text.lastIndexOf(needle)
  while (i >= 0) {
    let depth = 0
    const from = i + needle.length - 1
    for (let j = from; j < text.length; j++) {
      if (text[j] === "{") depth++
      else if (text[j] === "}" && --depth === 0) {
        try {
          const value = JSON.parse(text.slice(from, j + 1))
          if (accept(value)) return { value, at: recordTime(text, i) }
        } catch {}
        break
      }
    }
    i = text.lastIndexOf(needle, i - 1)
  }
  return undefined
}

// Codex CLI: every turn records `rate_limits` in its rollout log —
// primary = the 5-hour window, secondary = the weekly one.
export function parseCodexRateLimits(limits: any): QuotaWindow[] {
  const out: QuotaWindow[] = []
  for (const [key, fallbackLabel] of [["primary", "5-hour"], ["secondary", "Weekly"]] as const) {
    const w = limits?.[key]
    const used = typeof w?.used_percent === "number" ? w.used_percent / 100 : undefined
    if (used === undefined) continue
    const minutes = typeof w.window_minutes === "number" ? w.window_minutes : undefined
    const label = minutes === 300 ? "5-hour" : minutes === 10080 ? "Weekly" : fallbackLabel
    const resets = typeof w.resets_at === "number" ? new Date(w.resets_at * 1000).toISOString() : undefined
    out.push({ id: label === "Weekly" ? "7d" : "5h", label, usedRatio: Math.min(1, Math.max(0, used)), ...(resets ? { resetAt: resets } : {}) })
  }
  return out
}

/**
 * A rollout records several `rate_limits` objects: the Codex plan's
 * (`limit_id: "codex"`, with windows) and others such as `premium` whose
 * windows are null. A rollout opened without a turn records none.
 */
export function hasCodexWindows(limits: any): boolean {
  return Boolean(limits?.primary || limits?.secondary)
}

const codex: Fetcher = async (account) => {
  const home = signInHome(account, "CODEX_HOME", ".codex").dir
  const files = await newestFiles(path.join(home, "sessions"), (n) => n.startsWith("rollout-") && n.endsWith(".jsonl"))
  if (files.length === 0) return { status: "signed-out", message: "Run Codex once to see its plan usage." }
  try {
    let record: ReturnType<typeof lastRecord>
    let fallback: ReturnType<typeof lastRecord>
    for (const file of files) {
      const text = await tail(file)
      record = lastRecord(text, "rate_limits", hasCodexWindows)
      if (record) break
      fallback ??= lastRecord(text, "rate_limits")
    }
    record ??= fallback
    const limits = record?.value
    return {
      status: "ok",
      quota: {
        providerID: "codex-cli",
        source: "Codex",
        plan: codexPlanLabel(limits),
        windows: limits ? parseCodexRateLimits(limits) : [],
        fetchedAt: Date.now(),
        ...(record?.at ? { observedAt: record.at } : {}),
        origin: "last_run",
      },
    }
  } catch (err) {
    log.warn("codex quota read failed", { error: err instanceof Error ? err.message : String(err) })
    return { status: "error", message: "Couldn't read Codex usage." }
  }
}

// Claude Code: transcripts carry `quotaLimits` when a limit applies —
// `allowed_warning` as it nears one, `rejected` once hit — with resetsAt.
export function parseClaudeQuotaLimits(q: any, now = Date.now()): QuotaWindow[] {
  if (!q || typeof q.resetsAt !== "number") return []
  const resetAt = new Date(q.resetsAt * 1000)
  if (resetAt.getTime() <= now) return []
  const type = String(q.rateLimitType ?? "")
  const label = /seven_day|weekly/.test(type) ? "Weekly" : /five_hour/.test(type) ? "5-hour" : "Usage"
  const usedRatio =
    typeof q.utilization === "number"
      ? Math.min(1, Math.max(0, q.utilization > 1 ? q.utilization / 100 : q.utilization))
      : q.status === "rejected"
        ? 1
        : q.status === "allowed_warning"
          ? 0.95
          : 0
  return [{ id: label === "Weekly" ? "7d" : label === "5-hour" ? "5h" : "usage", label, usedRatio, resetAt: resetAt.toISOString() }]
}

// Claude plan usage: the endpoint Claude Code's `/usage` reads, with the
// sign-in Claude Code stored (macOS Keychain, else ~/.claude/.credentials.json).
// Unknown keys in the response are internal programs, not plan windows.
const CLAUDE_USAGE_WINDOWS: [key: string, id: string, label: string][] = [
  ["five_hour", "5h", "5-hour"],
  ["seven_day", "7d", "Weekly"],
  ["seven_day_opus", "7d-opus", "Weekly Opus"],
  ["seven_day_sonnet", "7d-sonnet", "Weekly Sonnet"],
]

export function parseClaudeUsage(payload: any): QuotaWindow[] {
  const out: QuotaWindow[] = []
  for (const [key, id, label] of CLAUDE_USAGE_WINDOWS) {
    const w = payload?.[key]
    if (!w || typeof w.utilization !== "number") continue
    const resetAt = typeof w.resets_at === "string" && !Number.isNaN(Date.parse(w.resets_at)) ? new Date(w.resets_at).toISOString() : undefined
    out.push({ id, label, usedRatio: Math.min(1, Math.max(0, w.utilization / 100)), ...(resetAt ? { resetAt } : {}) })
  }
  return out
}

/**
 * The macOS Keychain entry Claude Code keeps a sign-in under: the plain name
 * for its stock folder, else that plus the first 8 hex of sha256(folder path).
 */
export function claudeKeychainService(home?: string): string {
  const base = "Claude Code-credentials"
  return home ? `${base}-${createHash("sha256").update(home).digest("hex").slice(0, 8)}` : base
}

async function claudeAccessToken(account?: QuotaAccount): Promise<string | undefined> {
  const { dir, added } = signInHome(account, "CLAUDE_CONFIG_DIR", ".claude")
  const read = (raw: string | undefined) => {
    try {
      const auth = JSON.parse(raw ?? "")?.claudeAiOauth
      if (typeof auth?.accessToken !== "string") return undefined
      if (typeof auth.expiresAt === "number" && auth.expiresAt < Date.now()) return undefined
      return auth.accessToken as string
    } catch {
      return undefined
    }
  }
  if (process.platform === "darwin") {
    const { execFile } = await import("node:child_process")
    const raw = await new Promise<string | undefined>((resolve) =>
      execFile("security", ["find-generic-password", "-s", claudeKeychainService(added ? dir : undefined), "-w"], { timeout: 3000 }, (err, stdout) =>
        resolve(err ? undefined : stdout.trim()),
      ),
    )
    const token = read(raw)
    if (token) return token
  }
  return read(await readFile(path.join(dir, ".credentials.json"), "utf8").catch(() => undefined))
}

async function claudeUsageWindows(account?: QuotaAccount): Promise<QuotaWindow[] | undefined> {
  const token = await claudeAccessToken(account)
  if (!token) return undefined
  const controller = new AbortController()
  const timer = setTimeout(() => controller.abort(), 8000)
  try {
    const res = await fetch("https://api.anthropic.com/api/oauth/usage", {
      headers: { Authorization: `Bearer ${token}`, "anthropic-beta": "oauth-2025-04-20" },
      signal: controller.signal,
    })
    if (!res.ok) return undefined
    return parseClaudeUsage(await res.json())
  } catch {
    return undefined
  } finally {
    clearTimeout(timer)
  }
}

const claude: Fetcher = async (account) => {
  const live = await claudeUsageWindows(account)
  if (live) {
    return { status: "ok", quota: { providerID: "claude-cli", source: "Claude", plan: await claudePlan(account), windows: live, fetchedAt: Date.now(), observedAt: Date.now(), origin: "live" } }
  }
  // Fallback: transcripts carry `quotaLimits` only near or at a limit.
  const root = path.join(signInHome(account, "CLAUDE_CONFIG_DIR", ".claude").dir, "projects")
  const files = await newestFiles(root, (n) => n.endsWith(".jsonl"), 1, 8)
  if (files.length === 0) return { status: "signed-out", message: "Run Claude Code once to see its plan usage." }
  try {
    let windows: QuotaWindow[] = []
    let observedAt: number | undefined
    for (const file of files) {
      const record = lastRecord(await tail(file), "quotaLimits")
      windows = parseClaudeQuotaLimits(record?.value)
      observedAt = record?.at
      if (windows.length > 0) break
    }
    return {
      status: "ok",
      quota: { providerID: "claude-cli", source: "Claude", plan: await claudePlan(account), windows, fetchedAt: Date.now(), ...(observedAt ? { observedAt } : {}), origin: "last_run" },
    }
  } catch (err) {
    log.warn("claude quota read failed", { error: err instanceof Error ? err.message : String(err) })
    return { status: "error", message: "Couldn't read Claude usage." }
  }
}

// ── Allternit Cloud ────────────────────────────────────────────────────────
// The plan meter the shell shows (`/api/v1/me/usage`: used vs the plan's
// monthly grant or free allowance). Falls back to the gateway's key budget
// (`/v1/rate-limits`) for a gateway virtual key that doesn't resolve to a
// cloud user. Allternit enforces its own wall, so sessions land at `land_at`
// before it — no overage.
function allternitOrigin(): string {
  const explicit = (process.env.ALLTERNIT_API_URL || process.env.ALLTERNIT_API_BASE_URL || "").trim()
  return (explicit || CLOUD_URLS.api).replace(/\/+$/, "")
}

function nextMonthStartUTC(now = Date.now()): string {
  const d = new Date(now)
  return new Date(Date.UTC(d.getUTCFullYear(), d.getUTCMonth() + 1, 1)).toISOString()
}

export function parseAllternitUsage(payload: any): QuotaWindow[] {
  // The fields are named weekly* but carry the monthly grant / allowance.
  const limit = dollars(payload?.weeklyLimit)
  const used = dollars(payload?.weeklyUsed)
  if (limit === undefined || limit <= 0 || used === undefined) return []
  const resetAt = typeof payload?.resetsAt === "string" && !Number.isNaN(Date.parse(payload.resetsAt)) ? new Date(payload.resetsAt).toISOString() : undefined
  return [
    {
      id: "month",
      label: payload?.plan && payload.plan !== "free" ? "Monthly" : "Free monthly",
      usedRatio: Math.min(1, Math.max(0, used / limit)),
      ...(resetAt ? { resetAt } : {}),
    },
  ]
}

export function parseGatewayRateLimits(payload: any, now = Date.now()): QuotaWindow[] {
  const limit = dollars(payload?.tokens_limit)
  const remaining = dollars(payload?.tokens_remaining)
  if (limit === undefined || limit <= 0 || remaining === undefined) return []
  // tokens_* are the key's monthly budget in cents.
  return [{ id: "month", label: "Key budget", usedRatio: Math.min(1, Math.max(0, 1 - remaining / limit)), resetAt: nextMonthStartUTC(now) }]
}

// Desktop hands gizzi two credentials: the gateway key (ALLTERNIT_API_KEY,
// accepted by /v1 inference and /v1/rate-limits) and the signed-in session
// token (ALLTERNIT_API_TOKEN, accepted by /api/v1/me/usage). Each endpoint
// takes only one of them, so try every credential on each.
export function allternitCredentials(env: Record<string, string | undefined> = process.env): string[] {
  const all = [env.ALLTERNIT_API_TOKEN, env.ALLTERNIT_API_KEY].map((v) => (v ?? "").trim()).filter(Boolean)
  return [...new Set(all)]
}

const allternit: Fetcher = async () => {
  const tokens = allternitCredentials()
  if (tokens.length === 0) return { status: "signed-out", message: "Sign in to Allternit Cloud to see plan usage." }
  const origin = allternitOrigin()
  const get = (path: string, token: string) =>
    fetch(`${origin}${path}`, {
      headers: { Authorization: `Bearer ${token}`, Accept: "application/json" },
      signal: AbortSignal.timeout(8000),
    })
  try {
    let rejected = 0
    let attempts = 0
    for (const [path, parse] of [
      ["/api/v1/me/usage", parseAllternitUsage],
      ["/v1/rate-limits", (p: any) => parseGatewayRateLimits(p)],
    ] as const) {
      for (const token of tokens) {
        attempts++
        const res = await get(path, token).catch(() => undefined)
        if (res?.status === 401 || res?.status === 403) rejected++
        if (!res?.ok) continue
        const payload = await res.json().catch(() => undefined)
        const windows = parse(payload)
        if (windows.length > 0) {
          // The server's label names the plan as sold (Free / Plus / Max / Ultra); the Max plan keeps the id `super`.
          const plan =
            typeof payload?.label === "string" && payload.label
              ? payload.label
              : typeof payload?.plan === "string" && payload.plan
                ? payload.plan === "super" ? "Max" : titleCase(payload.plan)
                : undefined
          return { status: "ok", quota: { providerID: "allternit", source: "Allternit Cloud", plan, windows, fetchedAt: Date.now() } }
        }
      }
    }
    if (rejected === attempts) return { status: "signed-out", message: "Allternit Cloud rejected the configured credentials." }
    return { status: "ok", quota: { providerID: "allternit", source: "Allternit Cloud", windows: [], fetchedAt: Date.now() } }
  } catch (err) {
    log.warn("allternit quota fetch failed", { error: err instanceof Error ? err.message : String(err) })
    return { status: "error", message: "Couldn't reach Allternit Cloud to read plan usage." }
  }
}

// ── Response headers (live, per request) ───────────────────────────────────
// Subscription-backed providers report window usage on every response:
// Anthropic's unified 5h/7d headers (Claude plans), Codex's primary /
// secondary windows (ChatGPT plans). Recorded as they arrive so a running
// turn sees its usage between steps, not a minute-old read. Per-minute
// request/token rate limits (`x-ratelimit-*`) are deliberately not windows —
// they reset in seconds and stay ordinary retries.
function epochSecondsToISO(value: string | null): string | undefined {
  const n = value === null ? NaN : Number(value)
  return Number.isFinite(n) && n > 0 ? new Date(n < 1e12 ? n * 1000 : n).toISOString() : undefined
}

function headerRatio(value: string | null, percent = false): number | undefined {
  const n = value === null ? NaN : Number(value)
  if (!Number.isFinite(n)) return
  const r = percent || n > 1 ? n / 100 : n
  return Math.min(1, Math.max(0, r))
}

export function parseLimitHeaders(headers: Headers, now = Date.now()): QuotaWindow[] {
  const out: QuotaWindow[] = []
  for (const [abbrev, id, label] of [
    ["5h", "5h", "5-hour"],
    ["7d", "7d", "Weekly"],
    ["7d_opus", "7d-opus", "Weekly Opus"],
    ["7d_sonnet", "7d-sonnet", "Weekly Sonnet"],
  ] as const) {
    const used = headerRatio(headers.get(`anthropic-ratelimit-unified-${abbrev}-utilization`))
    if (used === undefined) continue
    const resetAt = epochSecondsToISO(headers.get(`anthropic-ratelimit-unified-${abbrev}-reset`))
    out.push({ id, label, usedRatio: used, ...(resetAt ? { resetAt } : {}) })
  }
  // A rejected/warning status names the binding claim even without utilization headers.
  if (out.length === 0) {
    const status = headers.get("anthropic-ratelimit-unified-status")
    const claim = headers.get("anthropic-ratelimit-unified-representative-claim") ?? ""
    const resetAt = epochSecondsToISO(headers.get("anthropic-ratelimit-unified-reset"))
    if ((status === "rejected" || status === "allowed_warning") && resetAt) {
      const weekly = claim.startsWith("seven_day")
      const model = claim === "seven_day_opus" ? "-opus" : claim === "seven_day_sonnet" ? "-sonnet" : ""
      out.push({
        id: weekly ? `7d${model}` : "5h",
        label: weekly ? `Weekly${model === "-opus" ? " Opus" : model === "-sonnet" ? " Sonnet" : ""}` : "5-hour",
        usedRatio: status === "rejected" ? 1 : 0.95,
        resetAt,
      })
    }
  }
  for (const [key, fallback] of [["primary", "5-hour"], ["secondary", "Weekly"]] as const) {
    const used = headerRatio(headers.get(`x-codex-${key}-used-percent`), true)
    if (used === undefined) continue
    const minutes = Number(headers.get(`x-codex-${key}-window-minutes`))
    const label = minutes === 300 ? "5-hour" : minutes === 10080 ? "Weekly" : fallback
    const after = Number(headers.get(`x-codex-${key}-reset-after-seconds`))
    const resetAt =
      epochSecondsToISO(headers.get(`x-codex-${key}-reset-at`)) ??
      (Number.isFinite(after) && after > 0 ? new Date(now + after * 1000).toISOString() : undefined)
    out.push({ id: label === "Weekly" ? "7d" : "5h", label, usedRatio: used, ...(resetAt ? { resetAt } : {}) })
  }
  return out
}

const live = new Map<string, { at: number; windows: QuotaWindow[] }>()
/** Header reads older than this are dropped (the window may have rolled). */
const LIVE_MS = 6 * 60 * 60_000

/** Merge `extra` into `base` by window id; `extra` wins. */
function mergeWindows(base: QuotaWindow[], extra: QuotaWindow[]): QuotaWindow[] {
  const byId = new Map(base.map((w) => [w.id, w]))
  for (const w of extra) byId.set(w.id, w)
  return [...byId.values()]
}

function withLive(providerID: string, account: QuotaAccount | undefined, result: QuotaResult | undefined, now = Date.now()): QuotaResult | undefined {
  const hit = live.get(readingKey(providerID, account))
  const fresh = hit && now - hit.at < LIVE_MS ? hit.windows.filter((w) => !w.resetAt || Date.parse(w.resetAt) > now) : []
  if (fresh.length === 0) return result
  if (result?.status === "ok") {
    return { status: "ok", quota: { ...result.quota, windows: mergeWindows(result.quota.windows, fresh) } }
  }
  return { status: "ok", quota: { providerID, source: providerID, windows: fresh, fetchedAt: hit!.at, observedAt: hit!.at, origin: "live" } }
}

const FETCHERS: Record<string, Fetcher> = {
  "kimi-cli": kimi,
  openrouter,
  "codex-cli": codex,
  "claude-cli": claude,
  allternit,
}

const inflight = new Map<string, Promise<QuotaResult>>()

export namespace ProviderQuotas {
  /** `account` = whose usage (see QuotaAccount); absent = the login a plain turn uses. */
  export async function get(providerID: string, account?: QuotaAccount): Promise<QuotaResult> {
    const fetcher = FETCHERS[providerID]
    if (!fetcher) return withLive(providerID, account, undefined) ?? { status: "unsupported" }
    const key = readingKey(providerID, account)
    const hit = cache.get(key)
    if (hit && Date.now() - hit.at < CACHE_MS) return withLive(providerID, account, hit.result)!
    // One read per login at a time: a card and a turn asking together share it.
    let reading = inflight.get(key)
    if (!reading) {
      reading = fetcher(account).then((result) => {
        if (inflight.get(key) === reading) cache.set(key, { at: Date.now(), result })
        return result
      }).finally(() => {
        if (inflight.get(key) === reading) inflight.delete(key)
      })
      inflight.set(key, reading)
    }
    return withLive(providerID, account, await reading)!
  }

  /**
   * What is already known, without fetching: the last read plus any live
   * header windows. For a running turn that must not wait on the network.
   */
  export function peek(providerID: string, account?: QuotaAccount): QuotaResult | undefined {
    return withLive(providerID, account, cache.get(readingKey(providerID, account))?.result)
  }

  /** Record windows a provider reported on a response (see parseLimitHeaders). */
  export function record(providerID: string, windows: QuotaWindow[], now = Date.now(), account?: QuotaAccount): void {
    if (windows.length === 0) return
    const key = readingKey(providerID, account)
    const prev = live.get(key)
    live.set(key, { at: now, windows: mergeWindows(prev && now - prev.at < LIVE_MS ? prev.windows : [], windows) })
  }

  /** Record limit windows from a response's headers, if it carries any. */
  export function recordHeaders(providerID: string, headers: Headers, account?: QuotaAccount): void {
    try {
      record(providerID, parseLimitHeaders(headers), Date.now(), account)
    } catch (err) {
      log.warn("limit header parse failed", { providerID, error: err instanceof Error ? err.message : String(err) })
    }
  }

  export function supported(): string[] {
    return Object.keys(FETCHERS)
  }

  /** Test/maintenance hook: drop every cached read. */
  export function clearCache(): void {
    cache.clear()
    live.clear()
    inflight.clear()
  }
}
