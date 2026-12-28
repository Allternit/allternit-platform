import fs from "node:fs"
import path from "node:path"
import os from "node:os"
import { execFile } from "node:child_process"
import { promisify } from "node:util"
import { CLI_CATALOG, accountTool, findSubprocessSpec, resolveCliPath } from "@/runtime/providers/discovery/subprocess"
import { cliSignedIn } from "@/runtime/providers/discovery/sign-in"
import { Storage } from "@/runtime/session/storage/storage"

const run = promisify(execFile)

/** A thread's pick. `id` is the account; `name` is the older form (a folder name, "main" = default). */
export type Selection = { id?: string; name?: string; generation: string }
const valid = /^[a-z][a-z0-9_-]{0,30}$/

/** Whether this CLI can run on more than one sign-in. */
export function supported(id: string): boolean {
  return Boolean(accountTool(id)?.accountHomeEnv)
}

/** `~/.allternit/<bin>-profiles`: sign-in folders people made before Settings had accounts. */
export function profilesRoot(bin: string) {
  return path.join(os.homedir(), ".allternit", bin + "-profiles")
}

export function privateDir(dir: string) {
  const stat = fs.lstatSync(dir)
  return stat.isDirectory() && (process.platform === "win32" ||
    (stat.uid === process.getuid?.() && (stat.mode & 0o077) === 0))
}

export function subscriptionEnv(id: string, name: string): Record<string, string> {
  const tool = accountTool(id)
  if (!tool?.accountHomeEnv || !valid.test(name)) throw new Error("Unknown subscription")
  // Claude's stock Keychain entry requires the variable to be absent.
  if (name === "main") return { [tool.accountHomeEnv]: "" }
  const root = profilesRoot(tool.bin)
  const dir = path.join(root, name)
  if (!privateDir(root) || !privateDir(dir)) throw new Error("Subscription unavailable")
  return { [tool.accountHomeEnv]: dir }
}

/** Families of variables too open-ended to list in the catalog's `clearEnv`. */
const CLEAR_FAMILIES: Record<string, RegExp> = {
  CLAUDE_CONFIG_DIR: /^(ANTHROPIC_|CLAUDE_CODE_(OAUTH_TOKEN|USE_|SESSION_ACCESS_TOKEN|API_KEY_HELPER))/,
}

/** Point `env` at one sign-in folder ("" = the stock one) and drop every inherited credential that would win over it. */
export function isolate(env: NodeJS.ProcessEnv, variable: string, value: string) {
  const tool = CLI_CATALOG.find((t) => t.accountHomeEnv === variable)
  const clear = new Set(tool?.account?.clearEnv ?? [])
  for (const key of Object.keys(env)) {
    if (clear.has(key) || CLEAR_FAMILIES[variable]?.test(key)) delete env[key]
  }
  if (value) env[variable] = value
  else delete env[variable]
}

/** Apply `isolate` for each account variable `extra` sets. */
export function isolateAccounts(env: NodeJS.ProcessEnv, extra: Record<string, string>) {
  for (const { accountHomeEnv } of CLI_CATALOG) {
    if (accountHomeEnv && extra[accountHomeEnv] !== undefined) isolate(env, accountHomeEnv, extra[accountHomeEnv])
  }
}

export interface SignInStatus {
  /** undefined = could not tell (timed out, or no known check for this CLI). */
  signedIn: boolean | undefined
  /** The email the CLI itself reports. */
  identity?: string
}

const STATUS_TTL_MS = 30_000
const STATUS_TIMEOUT_MS = 5000
const statuses = new Map<string, { at: number; value: Promise<SignInStatus> }>()

/** Whether a sign-in folder (absent = the stock one) is signed in. Cached 30 s unless `fresh`. */
export function signInStatus(id: string, home?: string, opts: { fresh?: boolean } = {}): Promise<SignInStatus> {
  const key = `${id}\0${home ?? ""}`
  const hit = statuses.get(key)
  if (!opts.fresh && hit && Date.now() - hit.at < STATUS_TTL_MS) return hit.value
  const value = checkSignIn(id, home)
  statuses.set(key, { at: Date.now(), value })
  return value
}

/**
 * Ask the CLI itself, now, whether a sign-in folder (absent = the stock one)
 * is signed in to a plan. It only runs the CLI's own status or configuration
 * command: no model is contacted and nothing is spent. For claude-cli,
 * codex-cli and kimi-cli `false` always comes from the program's own answer,
 * so an empty folder reading `false` shows the program honours the folder.
 */
export function checkSignIn(id: string, home?: string): Promise<SignInStatus> {
  return readStatus(id, home).catch((): SignInStatus => ({ signedIn: undefined }))
}

async function readStatus(id: string, home?: string): Promise<SignInStatus> {
  const tool = accountTool(id)
  const spec = tool && findSubprocessSpec(tool.id)
  const executable = spec && await resolveCliPath(spec)
  if (!tool || !executable) return { signedIn: false }
  if (!tool.accountHomeEnv) return { signedIn: await cliSignedIn(spec, executable) }
  const env = { ...process.env }
  isolate(env, tool.accountHomeEnv, home ?? "")
  // A signed-out CLI may exit non-zero and still say so; undefined = no answer (timed out, could not start).
  const ask = async (args: string[]): Promise<{ stdout: string; stderr: string } | undefined> => {
    try {
      return await run(executable, args, { env, cwd: os.homedir(), timeout: STATUS_TIMEOUT_MS, maxBuffer: 1024 * 1024 })
    } catch (error) {
      const failed = error as { killed?: boolean; stdout?: string; stderr?: string }
      return failed.killed ? undefined : { stdout: failed.stdout ?? "", stderr: failed.stderr ?? "" }
    }
  }
  if (tool.id === "claude-cli") {
    const out = await ask(["auth", "status", "--json"])
    const info = JSON.parse(out?.stdout ?? "")
    if (info.loggedIn === false) return { signedIn: false }
    // It answered for some other folder: that says nothing about this one.
    if (info.loggedIn !== true || info.configDirectory !== (home || path.join(os.homedir(), ".claude"))) return { signedIn: undefined }
    if (info.authMethod !== "claude.ai") return { signedIn: false }
    return { signedIn: true, ...(typeof info.email === "string" && info.email ? { identity: info.email } : {}) }
  }
  if (tool.id === "codex-cli") {
    const out = await ask(["login", "status"])
    const lines = out ? (out.stdout + "\n" + out.stderr).split(/\r?\n/) : []
    if (lines.includes("Logged in using ChatGPT")) return { signedIn: true }
    return { signedIn: lines.some((l) => /^(Not logged in|Logged in using )/.test(l)) ? false : undefined }
  }
  if (tool.id === "kimi-cli") {
    // Kimi has no status command. Its provider list is read from the folder's own
    // config, and signing in adds the provider backed by an OAuth login. The
    // output can hold keys: it is parsed here and never logged or returned.
    const out = await ask(["provider", "list", "--json"])
    const providers = JSON.parse(out?.stdout ?? "")?.providers
    if (!providers || typeof providers !== "object") return { signedIn: undefined }
    const oauth = Object.values<any>(providers).find((p) => p?.oauth)?.oauth
    if (!oauth) return { signedIn: false }
    // Signed out later: the provider stays configured and the login file goes.
    if (oauth.storage !== "file") return { signedIn: undefined }
    const dir = home ?? path.join(os.homedir(), ".kimi-code")
    return { signedIn: (tool.account?.loginFile ?? []).some((file) => {
      const stat = fs.statSync(path.join(dir, file), { throwIfNoEntry: false })
      return Boolean(stat?.isFile() && stat.size > 0)
    }) }
  }
  return { signedIn: undefined }
}

/** The folder names under `<bin>-profiles` that are safe to use, "main" first. For a gizzi with no accounts.json. */
export function profileNames(id: string): string[] {
  const tool = accountTool(id)
  if (!tool?.accountHomeEnv) return []
  const dir = profilesRoot(tool.bin)
  try {
    if (!privateDir(dir)) return []
    return ["main", ...fs.readdirSync(dir).filter((n) => valid.test(n) && n !== "main" && privateDir(path.join(dir, n))).sort()]
  } catch { return [] }
}

export async function listSubscriptions(id: string) {
  const names = profileNames(id)
  const variable = accountTool(id)?.accountHomeEnv
  const ready = await Promise.all(names.map(async (name) =>
    (await signInStatus(id, subscriptionEnv(id, name)[variable!] || undefined)).signedIn === true))
  return names.filter((_, i) => ready[i])
}

function key(session: string, id: string) {
  if (!/^[a-zA-Z0-9_-]+$/.test(id) || !/^[a-zA-Z0-9_-]+$/.test(session)) throw new Error("Invalid subscription scope")
  return ["thread_subscription", session, id]
}

async function stored<T>(at: string[]): Promise<T | undefined> {
  try {
    return await Storage.read<T>(at)
  } catch (error) {
    if (error instanceof Storage.NotFoundError) return undefined
    throw error
  }
}

/** The thread's pick for a provider: a CLI's catalog id, or a web subscription's `subs-…` id. */
export async function selection(session: string, id: string): Promise<Selection | undefined> {
  if (!session.startsWith("ses_")) return
  const value = await stored<Selection>(key(session, id))
  if (!value) return
  const okID = typeof value.id === "string" && /^[A-Za-z0-9_.:-]{1,128}$/.test(value.id)
  const okName = value.id === undefined && typeof value.name === "string" && valid.test(value.name)
  if ((!okID && !okName) || !/^[a-f0-9-]{36}$/.test(value.generation)) throw new Error("Invalid subscription selection")
  return value
}

export function saveSelection(session: string, id: string, pick: { id?: string; name?: string }) {
  if (!pick.id && !pick.name) throw new Error("Unknown subscription")
  return Storage.write(key(session, id), { ...pick, generation: crypto.randomUUID() })
}

/** The web account the thread's provider conversation lives on, after the last finished turn. */
export type WebAccount = { provider: string; account: string; generation?: string }
export async function webAccount(session: string): Promise<WebAccount | undefined> {
  return session.startsWith("ses_") ? stored<WebAccount>(key(session, "web-account")) : undefined
}
export function saveWebAccount(session: string, value: WebAccount) {
  return Storage.write(key(session, "web-account"), value)
}

export async function forgetSubscriptions(session: string) {
  const keys = await Storage.list(["thread_subscription", session])
  await Promise.all(keys.map((k) => Storage.remove(k)))
}

// Never reuse the old provider's thread ID. Transfer only recent visible text.
export function recentText(prompt: { role: string; content: unknown }[]) {
  const text = prompt.slice(0, -1).flatMap(({ role, content }) => {
    if (role !== "user" && role !== "assistant") return []
    const body = typeof content === "string" ? content : Array.isArray(content)
      ? content.filter(part => part?.type === "text").map(part => part.text).join("\n") : ""
    return body ? [role + ": " + body] : []
  }).join("\n").slice(-12000)
  return text ? "Recent conversation for context only. Check existing work before continuing.\n" + text + "\n\nCurrent request:\n" : ""
}
