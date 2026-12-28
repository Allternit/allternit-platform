/**
 * `gizzi accounts`: start a coding CLI on one of your signed-in subscriptions,
 * or switch one Allternit thread to another. allternit-api owns the list; when
 * it does not answer, ~/.allternit/cli-homes/accounts.json is enough to start.
 */
import { cmd } from "./cmd"
import { platformFetch, platformRequest } from "@/runtime/bots/platform-api"
import { CliAccounts } from "@/runtime/drivers/cli-accounts"
import { checkSignIn } from "@/runtime/drivers/subscriptions"
import { accountTool, cliCatalog, findSubprocessSpec, resolveCliPath } from "@/runtime/providers/discovery/subprocess"
import * as prompts from "@clack/prompts"
import { spawn } from "node:child_process"
import fs from "node:fs"
import os from "node:os"
import path from "node:path"
import { emitKeypressEvents } from "node:readline"

export type UsageWindow = { id: string; label: string; usedRatio: number; resetAt: string | null }
export type Account = {
  id: string
  label: string
  identity: string | null
  authenticated: boolean | null
  is_default: boolean
  plan?: string | null
  usage?: { state: "ok" | "unavailable" | "error"; windows: UsageWindow[]; observedAt: string | null; source: string } | null
}
export type Group = {
  kind: string
  /** The catalog id; what the terminal matches on. */
  provider: string
  /** The name people read. */
  tool: string
  tier: "multi" | "single"
  can_add: boolean
  installed: boolean
  accounts: Account[]
}
export type ThreadAccounts = {
  kind: "cli" | "web" | "none"
  provider?: string
  tool?: string
  can_switch: boolean
  blocked?: "busy" | "remote_runtime" | "child_thread" | null
  current?: string
  revision?: string
  paused?: boolean
  accounts: Account[]
  /** The server predates /accounts; switching goes through /subscriptions. */
  legacy?: boolean
}

export const SHARE_NOTE = "Shares recent messages with that account."

type Tool = ReturnType<typeof cliCatalog>[number] & {
  accountHomeEnv?: string
  signIn?: string
  account?: { homeEnvCandidate?: string; loginFile?: string[]; clearEnv?: string[] }
}

const tools = () => cliCatalog() as Tool[]
const findTool = (name: string) => accountTool(name) as Tool | undefined
const toolName = (name: string) => findTool(name)?.name ?? name
const shortName = (tool: Tool) => (tool.aliases as string[] | undefined)?.[0] ?? tool.bin

// Each tool's stock home, login file and home variable, for what the catalog does not say.
const STOCK: Record<string, { home: string; file: string; variable?: string }> = {
  "claude-cli": { home: ".claude", file: ".credentials.json" },
  "codex-cli": { home: ".codex", file: "auth.json" },
  "kimi-cli": { home: ".kimi-code", file: "credentials/kimi-code.json", variable: "KIMI_CODE_HOME" },
  grok: { home: ".grok", file: "auth.json", variable: "GROK_HOME" },
  "qwen-cli": { home: ".qwen", file: "oauth_creds.json", variable: "QWEN_HOME" },
}

// Keys and tokens that would override the chosen login. The catalog's clearEnv adds to these.
const CLEAR: Record<string, RegExp> = {
  "claude-cli": /^(ANTHROPIC_|CLAUDE_CODE_(OAUTH_TOKEN|USE_|SESSION_ACCESS_TOKEN|API_KEY_HELPER|WEBSOCKET_AUTH_FILE_DESCRIPTOR))/,
  "codex-cli": /^(OPENAI_(API_KEY|BASE_URL|ORG_ID|PROJECT_ID)|CODEX_(API_KEY|ACCESS_TOKEN|REFRESH_TOKEN|THREAD_ID|SESSION_ID|TOOL_CALL_ID|CI))$/,
  "kimi-cli": /^KIMI_API_KEY$/,
  grok: /^(XAI_API_KEY|GROK_AUTH_PATH|GROK_CONFIG_PATH)$/,
  "qwen-cli": /^(QWEN_DIR|QWEN_RUNTIME_DIR)$/,
}

/** The caller's environment with this tool's keys and home variable removed. */
function cleanEnv(tool: Tool): NodeJS.ProcessEnv {
  const env = { ...process.env }
  const listed = new Set(tool.account?.clearEnv ?? [])
  for (const key of Object.keys(env)) if (listed.has(key) || CLEAR[tool.id]?.test(key)) delete env[key]
  const variable = tool.accountHomeEnv ?? STOCK[tool.id]?.variable
  if (variable) delete env[variable]
  return env
}

function launchEnv(tool: Tool, account: string): NodeJS.ProcessEnv {
  if (account === "default") return cleanEnv(tool)
  const home = CliAccounts.env(tool.id, account)
  // Never fall through to the default login for an account that was asked for by id.
  if (!home) throw new Error(`That ${tool.name} account is not available on this computer. Nothing was started.`)
  return { ...cleanEnv(tool), ...home }
}

async function binary(tool: Tool): Promise<string> {
  const spec = findSubprocessSpec(tool.id)
  const found = (spec && (await resolveCliPath(spec))) || Bun.which(tool.bin)
  if (!found) throw new Error(`${tool.name} is not installed on this computer.`)
  return found
}

async function start(provider: string, account: Account) {
  const tool = findTool(provider)
  if (!tool) throw new Error(`Gizzi cannot start ${provider} from the terminal.`)
  const env = launchEnv(tool, account.id)
  const executable = await binary(tool)
  const who = account.identity ?? account.label
  console.error(
    account.authenticated === false
      ? `${who} needs sign-in. ${tool.name} will ask you to sign in.`
      : `Opening ${tool.name} · ${who}`,
  )
  // Ctrl+C belongs to the tool while it runs.
  const ignore = () => {}
  process.on("SIGINT", ignore)
  try {
    process.exitCode = await new Promise<number>((resolve, reject) => {
      const child = spawn(executable, [], { stdio: "inherit", env })
      child.on("error", reject)
      child.on("exit", (code) => resolve(code ?? 1))
    })
  } finally {
    process.off("SIGINT", ignore)
  }
}

/** What accounts.json alone can say: the stock login plus each added home, for installed tools. */
function localGroups(): Group[] {
  let saved: Record<string, { tool: string; label: string }> = {}
  try {
    saved = JSON.parse(fs.readFileSync(path.join(CliAccounts.root(), "accounts.json"), "utf8")).accounts ?? {}
  } catch {}
  const unknown = (id: string, label: string): Account => ({
    id,
    label,
    identity: null,
    authenticated: null,
    is_default: id === "default",
  })
  return tools()
    .filter((t) => t.signIn === "subscription" && Bun.which(t.bin))
    .map((t) => ({
      kind: "cli",
      provider: t.id,
      tool: t.name,
      tier: t.accountHomeEnv ? "multi" : "single",
      can_add: false,
      installed: true,
      accounts: [
        unknown("default", "Default"),
        ...Object.entries(saved)
          .filter(([, row]) => row.tool === t.id)
          .map(([id, row]) => unknown(id, row.label)),
      ],
    }))
}

async function loadGroups(): Promise<{ groups: Group[]; offline?: string }> {
  try {
    const { groups } = await platformRequest<{ groups: Group[] }>("GET", "/api/v1/providers/accounts", undefined, {
      timeoutMs: 20_000,
    })
    // Web subscriptions have no terminal program to start.
    return { groups: groups.filter((g) => g.kind === "cli" && g.installed) }
  } catch (error) {
    return { groups: localGroups(), offline: error instanceof Error ? error.message : String(error) }
  }
}

const matches = (group: Group, name: string) => {
  const tool = findTool(name)
  return group.provider === name || (!!tool && findTool(group.provider)?.id === tool.id)
}
const groupTool = (group: Group) => findTool(group.provider)?.id ?? group.provider

export function findAccount(accounts: Account[], name: string): Account {
  const wanted = name.toLowerCase()
  if (wanted === "main" || wanted === "default") {
    const stock = accounts.find((a) => a.id === "default")
    if (stock) return stock
  }
  const by = (field: (a: Account) => string | null | undefined) =>
    accounts.filter((a) => field(a)?.toLowerCase() === wanted)
  const found = [by((a) => a.id), by((a) => a.label), by((a) => a.identity), by((a) => a.identity?.split("@")[0])].find(
    (list) => list.length,
  )
  if (!found) throw new Error(`No account called ${name}. Run \`gizzi accounts --list\`.`)
  if (found.length > 1) throw new Error(`${name} matches more than one account. Use an id from \`gizzi accounts --json\`.`)
  return found[0]!
}

export const accountName = (a: Account) =>
  a.identity ? (a.id === "default" || a.label === a.identity ? a.identity : `${a.identity} (${a.label})`) : a.label

export function usageText(a: Account): string {
  if (a.authenticated === false) return "Needs sign-in"
  const usage = a.usage
  const window =
    usage?.windows.find((w) => /5.?h|five.?hour/i.test(`${w.id} ${w.label}`)) ?? usage?.windows[0]
  if (!usage || usage.state !== "ok" || !window) return "Usage not available"
  const name = /5.?h|five.?hour/i.test(`${window.id} ${window.label}`) ? "5h" : window.label
  const at = usage.observedAt ? new Date(usage.observedAt) : undefined
  const stale = at && (usage.source === "last_run" || Date.now() - at.getTime() > 600_000)
  return `${name} ${Math.round(window.usedRatio * 100)}%` + (stale ? ` as of ${at.toLocaleString()}` : "")
}

const columns = (a: Account) => `${accountName(a).padEnd(28)}  ${(a.plan ?? "").padEnd(6)} ${usageText(a)}`

function printList(groups: Group[]) {
  if (!groups.length) return console.log("No subscription tools are installed on this computer.")
  console.log(
    groups
      .map((g) => [toolName(groupTool(g)), ...g.accounts.map((a) => "  " + columns(a))].join("\n"))
      .join("\n\n"),
  )
}

type Choice = { group: Group; account?: Account }

/** Arrow-key list grouped by tool. Resolves undefined on q or esc. */
function pick(groups: Group[]): Promise<Choice | undefined> {
  const choices: Choice[] = groups.flatMap((group) => [
    ...group.accounts.map((account) => ({ group, account })),
    ...(group.can_add ? [{ group }] : []),
  ])
  let at = 0
  let drawn = 0
  const draw = () => {
    const lines: string[] = []
    let row = 0
    for (const group of groups) {
      lines.push("", toolName(groupTool(group)))
      for (const choice of choices.filter((c) => c.group === group)) {
        const text = choice.account ? columns(choice.account) : "+ Add account"
        lines.push(row++ === at ? `\x1b[36m› ${text}\x1b[0m` : `  ${text}`)
      }
    }
    lines.push("", "↑↓ move   enter start   q quit")
    // One screen line per entry, so moving the cursor back up stays exact; keep the selection in view.
    const height = Math.max(3, (process.stdout.rows || 24) - 1)
    const selected = lines.findIndex((l) => l.startsWith("\x1b[36m"))
    const top = Math.max(0, Math.min(selected - height + 3, lines.length - height))
    const view = lines.slice(top, top + height)
    process.stdout.write((drawn ? `\x1b[${drawn}F\x1b[J` : "") + "\x1b[?7l" + view.join("\n") + "\n\x1b[?7h")
    drawn = view.length
  }
  return new Promise((resolve) => {
    const done = (choice?: Choice) => {
      process.stdin.off("keypress", onKey)
      process.stdin.setRawMode(false)
      process.stdin.pause()
      resolve(choice)
    }
    const onKey = (_: string, key: { name?: string; ctrl?: boolean }) => {
      if (key.name === "q" || key.name === "escape" || (key.ctrl && key.name === "c")) return done()
      if (key.name === "return") return done(choices[at])
      if (key.name === "up" || key.name === "k") at = (at + choices.length - 1) % choices.length
      else if (key.name === "down" || key.name === "j") at = (at + 1) % choices.length
      else return
      draw()
    }
    emitKeypressEvents(process.stdin)
    process.stdin.setRawMode(true)
    process.stdin.on("keypress", onKey)
    process.stdin.resume()
    draw()
  })
}

type AddStatus = {
  status: string
  account?: { id: string; label?: string; identity?: string | null }
  login?: { url?: string | null; code?: string | null; needsCode?: boolean; error?: string | null; hint?: string | null }
}

async function addAccount(toolArg: string, label?: string) {
  const { groups, offline } = await loadGroups()
  if (offline) throw new Error(`Adding an account needs Allternit. Open Allternit, then try again. (${offline})`)
  const group = groups.find((g) => matches(g, toolArg))
  if (!group) throw new Error(`${toolName(toolArg)} is not installed or has no subscription sign-in here.`)
  const name = toolName(groupTool(group))
  if (!group.can_add) throw new Error(`${name} holds one account.`)
  if (!process.stdin.isTTY || !process.stdout.isTTY) throw new Error("Open a terminal to add an account.")
  if (!label) {
    const answer = await prompts.text({ message: `Name for the new ${name} account (for example studio)` })
    if (prompts.isCancel(answer) || !answer?.trim()) return
    label = answer.trim()
  }
  const base = `/api/v1/providers/${encodeURIComponent(group.provider)}/accounts`
  const started = await platformRequest<AddStatus>("POST", base, { label, remote: false })
  if (started.status === "not_installed") throw new Error(`${name} is not installed on this computer.`)
  const id = started.account?.id
  if (!id) throw new Error("Allternit did not return the new account.")
  let shown = ""
  let sentCode = false
  let login = started.login
  const deadline = Date.now() + 10 * 60_000
  while (Date.now() < deadline) {
    const note = [login?.url, login?.code && `Code: ${login.code}`, login?.hint].filter(Boolean).join("\n")
    if (note && note !== shown) prompts.log.info((shown = note))
    if (login?.needsCode && !sentCode) {
      const code = await prompts.text({ message: "Paste the sign-in code (leave blank if the browser finished)" })
      if (prompts.isCancel(code)) return
      sentCode = true
      if (code?.trim()) await platformRequest("POST", `${base}/${id}/connect/code`, { code: code.trim() })
    }
    await new Promise((resolve) => setTimeout(resolve, 2_000))
    const next = await platformRequest<AddStatus>("GET", `${base}/${id}/status`)
    if (next.status === "success") return prompts.log.success(`Added ${label} to ${name}.`)
    if (next.status === "failed") throw new Error(next.login?.error ?? "Sign-in did not finish.")
    login = next.login
  }
  throw new Error("Sign-in timed out. The account is listed as Needs sign-in.")
}

/** Empty-home check: a new folder must read as signed out, and the stock login file must not change. */
async function checkIsolation(toolArg: string) {
  const tool = findTool(toolArg)
  if (!tool) throw new Error(`Unknown tool ${toolArg}.`)
  const stock = STOCK[tool.id]
  const variable = tool.accountHomeEnv ?? tool.account?.homeEnvCandidate ?? stock?.variable
  if (!variable) throw new Error(`${tool.name} has no variable for a separate login folder. It holds one account.`)
  // Only tools that can be asked, without contacting a model, whether a folder is signed in.
  if (!stock || !tool.accountHomeEnv) throw new Error(`${tool.name} has no status command Gizzi knows, so isolation cannot be proved here.`)
  await binary(tool)
  const files = (tool.account?.loginFile ?? [stock.file]).map((file) => path.join(os.homedir(), stock.home, file))
  // Size and mtime only; the file is never opened.
  const snapshot = () =>
    files
      .map((file) => {
        const stat = fs.statSync(file, { throwIfNoEntry: false })
        return stat ? `${stat.size}:${stat.mtimeMs}` : "absent"
      })
      .join(",")
  const before = snapshot()
  const empty = fs.mkdtempSync(path.join(os.tmpdir(), "gizzi-account-check-"))
  try {
    const stockIn = (await checkSignIn(tool.id)).signedIn
    const emptyIn = (await checkSignIn(tool.id, empty)).signedIn
    const unchanged = snapshot() === before
    const state = (v: boolean | undefined) => (v === undefined ? "could not tell" : v ? "signed in" : "signed out")
    console.log(`Your login: ${state(stockIn)}`)
    console.log(`Empty folder (${variable}): ${state(emptyIn)}`)
    console.log(`Your login file: ${unchanged ? "unchanged" : "CHANGED"}`)
    const passed = stockIn === true && emptyIn === false && unchanged
    console.log(passed ? `${tool.name}: separate logins confirmed.` : `${tool.name}: separate logins not proved.`)
    if (!passed) process.exitCode = 1
  } finally {
    fs.rmSync(empty, { recursive: true, force: true })
  }
}

const threadPath = (id: string) => `/api/v1/agent-sessions/${encodeURIComponent(id)}`

export async function threadAccounts(id: string): Promise<ThreadAccounts> {
  const response = await platformFetch("GET", `${threadPath(id)}/accounts`)
  if (response.ok) return (await response.json()) as ThreadAccounts
  if (response.status !== 404) throw new Error(`Could not read accounts (HTTP ${response.status}).`)
  const old = await platformRequest<{ accounts: string[]; tool?: string; current?: string; revision?: string; paused?: boolean }>(
    "GET",
    `${threadPath(id)}/subscriptions`,
  )
  return {
    ...old,
    kind: old.revision ? "cli" : "none",
    can_switch: !!old.revision,
    legacy: true,
    accounts: old.accounts.map((name) => ({
      id: name,
      label: name,
      identity: null,
      authenticated: true,
      is_default: name === "main",
    })),
  }
}

export function blockedText(view: ThreadAccounts): string | undefined {
  if (view.blocked === "busy") return "Wait for the reply to finish"
  if (view.blocked === "remote_runtime")
    return `Change accounts on the computer that runs ${toolName(view.tool ?? "this tool")}`
  if (view.blocked === "child_thread") return "Change accounts in the main thread."
  return undefined
}

export async function useAccount(id: string, view: ThreadAccounts, account: string) {
  const blocked = blockedText(view)
  if (blocked) throw new Error(blocked)
  if (!view.can_switch || !view.revision) throw new Error("This thread cannot switch accounts.")
  const response = await platformFetch(
    "POST",
    `${threadPath(id)}/${view.legacy ? "subscriptions" : "accounts"}`,
    { revision: view.revision, [view.legacy ? "name" : "account"]: account, shareRecentText: true },
  )
  if (response.ok) return
  const { reason } = (await response.json().catch(() => ({}))) as { reason?: string }
  if (response.status === 403)
    throw new Error(`Change accounts on the computer that runs ${toolName(view.tool ?? "this tool")}`)
  if (reason === "busy") throw new Error("Wait for the reply to finish")
  if (reason === "account_unavailable") throw new Error("That account is not available.")
  if (response.status === 409) throw new Error("The thread changed. Check the accounts again, then choose.")
  throw new Error(`Could not switch (HTTP ${response.status}).`)
}

export const AccountsCommand = cmd({
  command: "accounts [tool] [account]",
  describe: "start a coding tool on one of your subscriptions (also: add, use, check)",
  builder: (yargs) =>
    yargs
      .positional("tool", { type: "string", describe: "tool, or add / use / check" })
      .positional("account", { type: "string", describe: "account label, email or id" })
      .option("list", { type: "boolean", describe: "print accounts and usage" })
      .option("json", { type: "boolean", describe: "print accounts as JSON" })
      .option("add", { type: "string", describe: "add an account with this name to <tool>" })
      .option("add-tool", { type: "boolean", hidden: true })
      .option("session", { type: "string", describe: "Allternit session id, with `use`" })
      .example("gizzi accounts", "pick an account and start it here")
      .example("gizzi accounts claude work", "start Claude Code on the account named work")
      .example("gizzi accounts add claude", "sign in to another account")
      .example("gizzi accounts use work --session <id>", "switch one thread")
      .example("gizzi accounts check kimi", "confirm a second login stays separate"),
  async handler(args) {
    const { tool, account } = args
    if (args.addTool) {
      console.log(
        "Custom tools were removed from gizzi accounts. Their folders are still on disk in " +
          path.join(os.homedir(), ".allternit", "account-tools") +
          ".",
      )
      return
    }
    if (tool === "add") {
      if (!account) throw new Error("Name a tool: gizzi accounts add <tool>.")
      return addAccount(account)
    }
    if (args.add !== undefined) {
      if (!tool) throw new Error("Name a tool: gizzi accounts <tool> --add <name>.")
      return addAccount(tool, args.add.trim() || undefined)
    }
    if (tool === "check") {
      if (!account) throw new Error("Name a tool: gizzi accounts check <tool>.")
      return checkIsolation(account)
    }
    if (tool === "use") {
      if (!account || !args.session) throw new Error("Usage: gizzi accounts use <account> --session <id>.")
      const view = await threadAccounts(args.session)
      const chosen = findAccount(view.accounts, account)
      if (chosen.id === view.current) return console.log(`This thread already uses ${accountName(chosen)}.`)
      await useAccount(args.session, view, chosen.id)
      console.log(`This thread now uses ${accountName(chosen)}. ${SHARE_NOTE}`)
      return
    }

    const loaded = await loadGroups()
    const groups = tool ? loaded.groups.filter((g) => matches(g, tool)) : loaded.groups
    if (tool && !groups.length) throw new Error(`${toolName(tool)} is not installed or has no subscription sign-in here.`)
    if (args.json) return console.log(JSON.stringify({ groups, offline: !!loaded.offline }, null, 2))
    if (loaded.offline)
      console.error(`Allternit did not answer (${loaded.offline}). Showing saved accounts without usage.`)
    if (args.list) return printList(groups)
    if (account) return start(groupTool(groups[0]!), findAccount(groups[0]!.accounts, account))
    if (!process.stdin.isTTY || !process.stdout.isTTY) return printList(groups)
    if (tool && groups[0]!.accounts.length === 1 && !groups[0]!.can_add)
      return start(groupTool(groups[0]!), groups[0]!.accounts[0]!)
    if (!groups.length) return printList(groups)
    const choice = await pick(groups)
    if (!choice) return
    if (!choice.account) return addAccount(groupTool(choice.group))
    return start(groupTool(choice.group), choice.account)
  },
})
