import path from "node:path"
import { Session } from "@/runtime/session"
import { SessionPause } from "./pause"
import { MessageV2 } from "./message-v2"
import { SessionStatus } from "./status"
import { AccountUnavailableError, CliAccounts } from "../drivers/cli-accounts"
import { profilesRoot, saveSelection, signInStatus, subscriptionEnv, webAccount } from "../drivers/subscriptions"
import { threadBot, threadPick } from "../drivers/thread-root"
import { accountTool, findSubprocessSpec, resolveCliPath, type CatalogTool } from "@/runtime/providers/discovery/subprocess"
import { FABRIC_PROVIDER_PREFIX, fabricConfigured, fabricJson, isFabricProviderID, providerDisplayName } from "@/runtime/providers/fabric/client"
import { ProviderQuotas, type QuotaAccount, type QuotaResult } from "@/runtime/providers/quota"
import { Log } from "@/shared/util/log"

/**
 * The signed-in accounts a thread can run on, with each one's plan usage, and
 * switching between them. The person chooses; a switch affects one thread.
 */
const log = Log.create({ service: "session.accounts" })

export interface AccountUsage {
  state: "ok" | "unavailable" | "error"
  windows: Array<{ id: string; label: string; usedRatio: number; resetAt: string | null }>
  observedAt: string | null
  source: "live" | "last_run" | "page"
}

export interface AccountRow {
  id: string
  label: string
  identity: string | null
  authenticated: boolean
  is_default: boolean
  plan: string | null
  usage: AccountUsage
}

export type Blocked = "busy" | "remote_runtime" | "child_thread"

export interface ThreadAccounts {
  kind: "cli" | "web" | "none"
  provider: string | null
  /** Its name for people ("Claude Code", "ChatGPT"). Match on `provider`, never on this. */
  tool: string
  tier: "multi" | "single"
  can_add: boolean
  can_switch: boolean
  blocked: Blocked | null
  current: string | null
  revision: string
  paused: boolean
  approaching: boolean
  resetAt: number | null
  accounts: AccountRow[]
}

export interface AccountGroup {
  kind: "cli" | "web"
  provider: string
  /** Its name for people ("Claude Code", "ChatGPT"). Match on `provider`, never on this. */
  tool: string
  tier: "multi" | "single"
  can_add: boolean
  installed: boolean
  accounts: AccountRow[]
}

export type SwitchResult =
  | { switched: true }
  | { switched: false; reason: "stale_revision" | "busy" | "account_unavailable" | "remote_runtime" }

const USAGE_WAIT_MS = 5000
const GATEWAY_WAIT_MS = 5000
const INSTALL_TTL_MS = 5 * 60_000

function within<T>(ms: number, work: Promise<T>): Promise<T | undefined> {
  let timer: ReturnType<typeof setTimeout>
  const late = new Promise<undefined>((resolve) => { timer = setTimeout(() => resolve(undefined), ms) })
  return Promise.race([work, late]).finally(() => clearTimeout(timer))
}

const NO_USAGE: AccountUsage = { state: "unavailable", windows: [], observedAt: null, source: "live" }

/** A window that has reset since it was read says nothing about now, so it is left out. */
function usageView(windows: Array<{ id: string; label: string; usedRatio: number; resetAt?: string | null }>, observedAt: number | undefined, source: AccountUsage["source"], now = Date.now()): AccountUsage {
  const current = windows
    .filter((w) => !w.resetAt || !(Date.parse(w.resetAt) <= now))
    .map((w) => ({ id: w.id, label: w.label, usedRatio: Math.min(1, Math.max(0, w.usedRatio)), resetAt: w.resetAt ?? null }))
  if (current.length === 0) return { ...NO_USAGE, source }
  return { state: "ok", windows: current, observedAt: observedAt && Number.isFinite(observedAt) ? new Date(observedAt).toISOString() : null, source }
}

export function quotaView(result: QuotaResult | undefined): AccountUsage {
  if (!result || result.status === "error") return { ...NO_USAGE, state: "error" }
  if (result.status !== "ok") return NO_USAGE
  return usageView(result.quota.windows, result.quota.observedAt, result.quota.origin ?? "live")
}

// ── Coding CLIs ─────────────────────────────────────────────────────────────

async function cliRow(tool: CatalogTool, row: { id: string; label: string; home?: string; usable: boolean }, defaultID: string): Promise<AccountRow> {
  const base = { id: row.id, label: row.label, is_default: row.id === defaultID }
  if (!row.usable) return { ...base, identity: null, authenticated: false, plan: null, usage: NO_USAGE }
  const account: QuotaAccount = row.home ? { id: row.id, home: row.home } : { id: "default", stock: true }
  const reading = tool.account?.usage
    ? within(USAGE_WAIT_MS, ProviderQuotas.get(tool.id, account)).then((r) => r ?? ProviderQuotas.peek(tool.id, account)).catch(() => undefined)
    : undefined
  const [status, result] = await Promise.all([signInStatus(tool.id, row.home), reading])
  const usage = tool.account?.usage ? quotaView(result) : NO_USAGE
  // The check could not tell (it timed out): a usage reading proves the sign-in works.
  const authenticated = status.signedIn ?? usage.state === "ok"
  return {
    ...base,
    identity: status.identity ?? null,
    authenticated,
    plan: authenticated && result?.status === "ok" ? result.quota.plan ?? null : null,
    usage: authenticated ? usage : NO_USAGE,
  }
}

function cliRows(tool: CatalogTool): Promise<AccountRow[]> {
  const rows = CliAccounts.list(tool)
  const saved = CliAccounts.userDefault(tool.id)
  const defaultID = rows.some((r) => r.id === saved) ? saved : "default"
  return Promise.all(rows.map((row) => cliRow(tool, row, defaultID)))
}

// ── Web subscriptions (the gateway's accounts) ──────────────────────────────

interface GatewayAccount {
  account_id: string
  provider: string
  label: string
  plan?: string | null
  identity?: string | null
  enabled: boolean
  preferred?: boolean
  session_health: string
  usage?: {
    remaining_pct: number | null
    resets_at: string | null
    observed_at: string
    windows?: Array<{ id: string; label: string; remaining_pct: number | null; resets_at: string | null }>
  } | null
}

async function gatewayAccounts(): Promise<GatewayAccount[]> {
  const rows = await fabricJson<GatewayAccount[]>("GET", "/v1/accounts", { signal: AbortSignal.timeout(GATEWAY_WAIT_MS) })
  return Array.isArray(rows) ? rows : []
}

const canRun = (a: GatewayAccount) => a.enabled && (a.session_health === "ready" || a.session_health === "degraded")

export function webRow(a: GatewayAccount, isDefault = Boolean(a.preferred)): AccountRow {
  const iso = (value: string | null) => (value && !Number.isNaN(Date.parse(value)) ? new Date(value).toISOString() : null)
  const shown = a.usage?.windows?.length ? a.usage.windows : a.usage ? [{ id: "usage", label: "Usage", ...a.usage }] : []
  return {
    id: a.account_id,
    label: a.label,
    identity: a.identity ?? null,
    authenticated: canRun(a),
    is_default: isDefault,
    plan: a.plan ?? null,
    usage: usageView(
      shown.flatMap((w) => (typeof w.remaining_pct === "number"
        ? [{ id: w.id, label: w.label, usedRatio: 1 - w.remaining_pct / 100, resetAt: iso(w.resets_at) }] : [])),
      a.usage ? Date.parse(a.usage.observed_at) : undefined,
      "page",
    ),
  }
}

// ── One thread ──────────────────────────────────────────────────────────────

/** Everything about the thread except the account rows: cheap, and re-read before a switch is saved. */
async function snapshot(sessionID: string) {
  const session = await Session.get(sessionID)
  let provider = session.defaultModel?.providerID
  let turn = ""
  for await (const item of MessageV2.stream(sessionID)) {
    if (item.info.role !== "user") continue
    provider = item.info.model.providerID
    turn = item.info.id
    break
  }
  const web = Boolean(provider && isFabricProviderID(provider))
  const tool = provider && !web ? accountTool(provider) : undefined
  const kind: ThreadAccounts["kind"] = web ? "web" : tool?.account && !tool.custom ? "cli" : "none"
  const pause = session.paused
  // A pause past its time is about to resume by itself: same as running.
  const resuming = Boolean(pause && pause.until <= Date.now())
  const pausedHere = Boolean(pause && !resuming && pause.providerID === provider && ["quota", "rate_limit", "limit_hit"].includes(pause.reason))
  let remote = false
  if (kind === "cli" && tool!.accountHomeEnv) {
    const { RuntimeService } = await import("../runtime-service")
    const target = (await RuntimeService.list()).find((r) => r.agentClis.some((cli) => cli.name === tool!.id))
    remote = Boolean(target && target.transport !== "local")
  }
  let blocked: Blocked | null = session.parentID ? "child_thread" : remote ? "remote_runtime" : null
  if (!blocked && (SessionStatus.get(sessionID).type !== "idle" || resuming)) blocked = "busy"

  const pick = kind === "none" ? undefined : await threadPick(sessionID, kind === "cli" ? tool!.id : provider!)
  let current: string | undefined = "default"
  if (kind === "web") {
    const last = await webAccount(sessionID)
    current = pick?.id ?? (last?.provider === provider ? last?.account : undefined) ?? (await threadBot(sessionID))?.subsAccountId
  } else if (kind === "cli" && !remote) {
    current = await CliAccounts.resolve(tool!.id, { sessionID })
      .then((a) => a.id)
      .catch((error) => {
        if (error instanceof AccountUnavailableError) return error.accountID
        throw error
      })
  }
  const limit = session.limit
  const approaching = Boolean(!pause && limit && limit.providerID === provider && limit.state === "approaching" &&
    (!limit.resetAt || limit.resetAt > Date.now()))
  return {
    kind, provider, tool, remote, blocked, current, pick, pause, pausedHere, approaching,
    revision: [provider ?? "", turn, pause?.at ?? 0, pick?.generation ?? "initial", current ?? ""].join(":"),
    resetAt: (pausedHere ? pause!.until : approaching ? limit!.resetAt : undefined) ?? null,
  }
}

export async function threadAccounts(sessionID: string): Promise<ThreadAccounts> {
  const s = await snapshot(sessionID)
  const view = { provider: s.provider ?? null, blocked: s.blocked, revision: s.revision, paused: s.pausedHere, approaching: s.approaching, resetAt: s.resetAt }
  if (s.kind === "none") {
    return { kind: "none", tool: (s.provider && accountTool(s.provider)?.name) || s.provider || "", tier: "single", can_add: false, can_switch: false, current: null, accounts: [], ...view }
  }
  if (s.kind === "web") {
    const rows = (await gatewayAccounts()).filter((a) => a.provider === s.provider!.slice(FABRIC_PROVIDER_PREFIX.length))
    const accounts = rows.map((a) => webRow(a))
    return {
      kind: "web", tool: providerDisplayName(s.provider!.slice(FABRIC_PROVIDER_PREFIX.length)), tier: "multi", can_add: true,
      can_switch: !s.blocked && accounts.length > 1,
      current: s.current ?? accounts.find((a) => a.is_default)?.id ?? accounts[0]?.id ?? null,
      accounts, ...view,
    }
  }
  const tool = s.tool!
  const multi = Boolean(tool.accountHomeEnv)
  // Another computer runs this CLI: its sign-ins are there, not here.
  const accounts = s.remote ? [] : await cliRows(tool)
  const current = s.current ?? "default"
  if (accounts.length && !accounts.some((a) => a.id === current)) {
    // The thread runs on a login that is not in the list (picked before accounts had ids, or removed since).
    const running = await CliAccounts.resolve(tool.id, { sessionID }).catch(() => undefined)
    const home = running?.id === current ? running.home : undefined
    accounts.push(await cliRow(tool, { id: current, label: home ? path.basename(home) : "Removed account", home, usable: Boolean(home) }, ""))
  }
  return {
    kind: "cli", tool: tool.name, tier: multi ? "multi" : "single", can_add: multi,
    can_switch: multi && !s.blocked && accounts.length > 1, current, accounts, ...view,
  }
}

const switching = new Set<string>()

/**
 * Put one thread on another account. `{ name }` is the older route's way to
 * name a sign-in folder that has no account id.
 */
export async function switchAccount(sessionID: string, account: string | { name: string }, revision: string): Promise<SwitchResult> {
  const no = (reason: Extract<SwitchResult, { switched: false }>["reason"]): SwitchResult => ({ switched: false, reason })
  if (switching.has(sessionID)) return no("busy")
  switching.add(sessionID)
  try {
    const s = await snapshot(sessionID)
    if (s.blocked) return no(s.blocked === "child_thread" ? "account_unavailable" : s.blocked)
    if (s.revision !== revision) return no("stale_revision")
    const wanted = typeof account === "string" ? account : account.name
    if (s.kind === "none") return no("account_unavailable")
    if (wanted === s.current) return no("stale_revision")

    let pick: { id?: string; name?: string }
    if (s.kind === "web") {
      const target = (await gatewayAccounts()).find((a) => a.account_id === wanted && `${FABRIC_PROVIDER_PREFIX}${a.provider}` === s.provider)
      if (!target || !canRun(target)) return no("account_unavailable")
      pick = { id: wanted }
    } else {
      const tool = s.tool!
      if (!tool.accountHomeEnv) return no("account_unavailable")
      let home: string | undefined
      if (typeof account === "string") {
        const row = CliAccounts.list(tool).find((r) => r.id === wanted)
        if (!row?.usable) return no("account_unavailable")
        home = row.home
        // The older form rides along, so an older gizzi still reads the pick.
        const folder = home && path.dirname(home) === profilesRoot(tool.bin) ? path.basename(home) : undefined
        pick = { id: wanted, ...(wanted === "default" ? { name: "main" } : folder ? { name: folder } : {}) }
      } else {
        try {
          home = subscriptionEnv(tool.id, account.name)[tool.accountHomeEnv] || undefined
        } catch {
          return no("account_unavailable")
        }
        pick = { name: account.name }
      }
      if ((await signInStatus(tool.id, home, { fresh: true })).signedIn !== true) return no("account_unavailable")
    }

    // Checking the sign-in took a moment: nothing may have changed meanwhile.
    const latest = await snapshot(sessionID)
    if (latest.blocked) return no("busy")
    if (latest.revision !== revision) return no("stale_revision")
    await saveSelection(sessionID, s.kind === "web" ? s.provider! : s.tool!.id, pick)
    if (latest.pausedHere) {
      void SessionPause.resume(sessionID, { expectedPauseAt: latest.pause!.at }).catch((error) =>
        log.warn("resume after an account switch failed", { sessionID, error: error instanceof Error ? error.message : String(error) }))
    } else if (!latest.pause) {
      // The limit strip described the other account.
      const { SessionLimit } = await import("./limit")
      SessionLimit.clear(sessionID)
    }
    return { switched: true }
  } finally {
    switching.delete(sessionID)
  }
}

// ── Overview ────────────────────────────────────────────────────────────────

const installs = new Map<string, { at: number; installed: boolean }>()

async function installed(tool: CatalogTool): Promise<boolean> {
  const hit = installs.get(tool.id)
  if (hit && Date.now() - hit.at < INSTALL_TTL_MS) return hit.installed
  const spec = findSubprocessSpec(tool.id)
  const found = spec ? await within(USAGE_WAIT_MS, resolveCliPath(spec)) : null
  if (found !== undefined) installs.set(tool.id, { at: Date.now(), installed: Boolean(found) })
  return Boolean(found)
}

/** Every plan sign-in on this computer. A tool that isn't installed has no accounts to show. */
export async function accountsOverview(): Promise<{ v: 1; groups: AccountGroup[] }> {
  const [cli, web] = await Promise.all([
    Promise.all(CliAccounts.tools().map(async (tool): Promise<AccountGroup> => {
      const here = await installed(tool)
      const multi = Boolean(tool.accountHomeEnv)
      return {
        kind: "cli", provider: tool.id, tool: tool.name, tier: multi ? "multi" : "single", can_add: multi,
        installed: here, accounts: here ? await cliRows(tool) : [],
      }
    })),
    fabricConfigured()
      ? gatewayAccounts().catch((error) => {
          log.info("web subscription accounts unavailable", { error: error instanceof Error ? error.message : String(error) })
          return [] as GatewayAccount[]
        })
      : ([] as GatewayAccount[]),
  ])
  const groups = new Map<string, AccountGroup>()
  for (const a of web) {
    const provider = `${FABRIC_PROVIDER_PREFIX}${a.provider}`
    if (!groups.has(provider)) groups.set(provider, { kind: "web", provider, tool: providerDisplayName(a.provider), tier: "multi", can_add: true, installed: true, accounts: [] })
    groups.get(provider)!.accounts.push(webRow(a))
  }
  return { v: 1, groups: [...cli, ...groups.values()] }
}
