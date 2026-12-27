import fs from "node:fs"
import os from "node:os"
import path from "node:path"
import { accountTool, cliCatalog, type CatalogTool } from "@/runtime/providers/discovery/subprocess"
import type { QuotaAccount } from "@/runtime/providers/quota"
import { privateDir, subscriptionEnv } from "./subscriptions"
import { threadBot, threadPick } from "./thread-root"

/** The chosen account can't be used. The turn fails with this; it never runs on another login. */
export class AccountUnavailableError extends Error {
  constructor(readonly accountID: string, toolName: string) {
    super(`The ${toolName} account chosen for this conversation isn't available on this computer. Sign in to it again or pick another account.`)
    this.name = "AccountUnavailableError"
  }
}

/**
 * Which signed-in account a coding CLI runs on. allternit-api keeps the rows
 * (`cli_accounts`) and writes `~/.allternit/cli-homes/accounts.json`: account
 * id → tool and folder. A folder made by allternit-api is
 * `~/.allternit/cli-homes/<id>`; an adopted one stays where the person signed
 * in (`~/.allternit/<bin>-profiles/<name>`), because Claude's macOS Keychain
 * entry is named after the exact path. The CLI is pointed at the folder with
 * the catalog's `accountHomeEnv`. The default account sets nothing: it keeps
 * the CLI's stock folder.
 *
 * Order: the thread's pick (a side thread uses its main thread's), the
 * request's account, the bot's account, the user's default. A chosen account that is unknown or unusable throws
 * AccountUnavailableError. It is never replaced by the stock login.
 */
export namespace CliAccounts {
  export interface Account {
    /** "default", an id allternit-api minted, or the folder name of a login nobody adopted yet. */
    id: string
    /** Its folder; absent = the CLI's stock one. */
    home?: string
    /** What the CLI's environment gets. "" removes the variable (mergeEnv). Absent = leave it alone. */
    env?: Record<string, string>
    source: "thread" | "request" | "bot" | "default" | "none"
    /** The thread's pick only: a new one per switch, so the CLI starts a new conversation. */
    generation?: string
  }

  export interface IndexEntry {
    tool: string
    home: string
    label: string
  }

  export function toolName(cliName: string): string {
    return accountTool(cliName)?.name ?? cliName
  }

  export function root(): string {
    return path.join(os.homedir(), ".allternit", "cli-homes")
  }

  /** An id allternit-api minted: one path segment, nothing that climbs out of the root. */
  function safe(id: string): boolean {
    return /^[A-Za-z0-9_-]{1,64}$/.test(id)
  }

  function readJson(name: string): any {
    try {
      return JSON.parse(fs.readFileSync(path.join(root(), name), "utf8"))
    } catch {
      return undefined
    }
  }

  /** accounts.json, or undefined when allternit-api has not written one. */
  export function index(): Record<string, IndexEntry> | undefined {
    const file = readJson("accounts.json")
    if (file?.v !== 1 || !file.accounts || typeof file.accounts !== "object") return undefined
    const out: Record<string, IndexEntry> = {}
    for (const [id, entry] of Object.entries<any>(file.accounts)) {
      if (!safe(id) || id === "default" || typeof entry?.tool !== "string" || typeof entry.home !== "string") continue
      out[id] = { tool: entry.tool, home: entry.home, label: typeof entry.label === "string" && entry.label ? entry.label : id }
    }
    return out
  }

  /** The user's default account for a CLI, as allternit-api last wrote it. */
  export function userDefault(toolID: string): string {
    const id = readJson("defaults.json")?.[toolID]
    return typeof id === "string" && id ? id : "default"
  }

  /** The folder as it was signed in: absolute, a real directory, the user's own, closed to everyone else. */
  function usable(dir: string): boolean {
    try {
      return path.isAbsolute(dir) && path.normalize(dir) === dir && privateDir(dir)
    } catch {
      return false
    }
  }

  /** An account id's folder for this CLI. "other" = the id is known and belongs to another CLI. */
  function locate(tool: CatalogTool, id: string): string | "other" | undefined {
    if (!safe(id)) return undefined
    const accounts = index()
    const entry = accounts && Object.hasOwn(accounts, id) ? accounts[id] : undefined
    if (entry) return entry.tool !== tool.id ? "other" : usable(entry.home) ? entry.home : undefined
    const home = path.join(root(), id)
    try {
      if (fs.readFileSync(path.join(home, ".allternit-cli-tool"), "utf8").trim() !== tool.id) return "other"
    } catch {}
    return usable(home) ? home : undefined
  }

  /** An account id → the account, or a throw. */
  export function account(tool: CatalogTool, id: string, source: Account["source"]): Account {
    if (id === "default") return { id, source }
    const home = tool.accountHomeEnv ? locate(tool, id) : undefined
    if (!home || home === "other") throw new AccountUnavailableError(id, tool.name)
    return { id, home, env: { [tool.accountHomeEnv!]: home }, source }
  }

  /** The request's account, then the bot's, then the user's default. */
  function configured(tool: CatalogTool, requested?: string, bot?: string): Account {
    for (const [id, source] of [[requested, "request"], [bot, "bot"], [userDefault(tool.id), "default"]] as const) {
      if (!id) continue
      // A bot keeps its account after its brain switched (Claude → Codex): that one is not this CLI's.
      if (id !== "default" && locate(tool, id) === "other") continue
      return account(tool, id, source)
    }
    return { id: "default", source: "none" }
  }

  /** The env for a turn without a thread pick; undefined = the stock folder. */
  export function env(cliName: string, requested?: string, bot?: string): Record<string, string> | undefined {
    const tool = accountTool(cliName)
    return tool?.accountHomeEnv ? configured(tool, requested, bot).env : undefined
  }

  /** A saved pick → its account. Picks made before accounts had ids hold a folder name; "main" was the default. */
  function fromPick(tool: CatalogTool, pick: { id?: string; name?: string; generation: string }): Account {
    const generation = pick.generation
    if (pick.id === "default" || (!pick.id && pick.name === "main")) {
      return { id: "default", env: { [tool.accountHomeEnv!]: "" }, source: "thread", generation }
    }
    if (pick.id) return { ...account(tool, pick.id, "thread"), generation }
    let env: Record<string, string>
    try {
      env = subscriptionEnv(tool.id, pick.name!)
    } catch {
      throw new AccountUnavailableError(pick.name!, tool.name)
    }
    const home = env[tool.accountHomeEnv!]
    const id = Object.entries(index() ?? {}).find(([, e]) => e.tool === tool.id && e.home === home)?.[0]
    return { id: id ?? pick.name!, home, env, source: "thread", generation }
  }

  /** The one resolver: every turn and every usage reading asks here. */
  export async function resolve(
    cliName: string,
    input: { sessionID?: string; requested?: string; bot?: string } = {},
  ): Promise<Account> {
    const tool = accountTool(cliName)
    // Without its own sign-in folder a CLI has one login; an account id can only be another CLI's.
    if (!tool?.accountHomeEnv) return { id: "default", source: "none" }
    const pick = input.sessionID ? await threadPick(input.sessionID, tool.id) : undefined
    if (pick) return fromPick(tool, pick)
    const bot = input.bot ?? (input.sessionID ? (await threadBot(input.sessionID))?.cliAccountId : undefined)
    return configured(tool, input.requested, bot)
  }

  /** How the usage reader finds this account's sign-in; undefined = the login a plain turn uses. */
  export function quotaAccount(account: Account): QuotaAccount | undefined {
    if (account.home) return { id: account.id, home: account.home }
    return account.env ? { id: "default", stock: true } : undefined
  }

  /** The accounts to choose from: the CLI's stock login, then the ones allternit-api listed. */
  export function list(tool: CatalogTool): Array<{ id: string; label: string; home?: string; usable: boolean }> {
    const rows: Array<{ id: string; label: string; home?: string; usable: boolean }> = [{ id: "default", label: "Default", usable: true }]
    if (!tool.accountHomeEnv) return rows
    for (const [id, entry] of Object.entries(index() ?? {})) {
      if (entry.tool === tool.id) rows.push({ id, label: entry.label, home: entry.home, usable: usable(entry.home) })
    }
    return rows
  }

  /** Every CLI people sign in to with a plan. */
  export function tools(): CatalogTool[] {
    return cliCatalog().map((t) => accountTool(t.id) ?? t).filter((t) => t.account && !t.custom)
  }
}
