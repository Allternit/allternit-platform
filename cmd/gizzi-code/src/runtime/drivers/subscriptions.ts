import fs from "node:fs"
import path from "node:path"
import os from "node:os"
import { execFile } from "node:child_process"
import { promisify } from "node:util"
import { Storage } from "@/runtime/session/storage/storage"

const run = promisify(execFile)
export const providers = {
  "claude-cli": { bin: "claude", variable: "CLAUDE_CONFIG_DIR", args: ["auth", "status", "--json"] },
  "codex-cli": { bin: "codex", variable: "CODEX_HOME", args: ["login", "status"] },
}
export function supported(id: string): id is keyof typeof providers {
  return Object.hasOwn(providers, id)
}
export type Selection = { name: string; generation: string }
const valid = /^[a-z][a-z0-9_-]{0,30}$/
function root(bin: string) {
  return path.join(os.homedir(), ".allternit", bin + "-profiles")
}
function privateDir(dir: string) {
  const stat = fs.lstatSync(dir)
  return stat.isDirectory() && (process.platform === "win32" ||
    (stat.uid === process.getuid?.() && (stat.mode & 0o077) === 0))
}

export function subscriptionEnv(id: string, name: string) {
  if (!supported(id) || !valid.test(name)) throw new Error("Unknown subscription")
  const { bin, variable } = providers[id]
  // Claude's stock Keychain entry requires the variable to be absent.
  if (name === "main") return { [variable]: "" }
  const dir = path.join(root(bin), name)
  if (!privateDir(root(bin)) || !privateDir(dir)) throw new Error("Subscription unavailable")
  return { [variable]: dir }
}

export function isolate(env: NodeJS.ProcessEnv, variable: string, value: string) {
  for (const key of Object.keys(env)) {
    if (variable === "CLAUDE_CONFIG_DIR" ? /^(ANTHROPIC_|CLAUDE_CODE_(OAUTH_TOKEN|USE_|SESSION_ACCESS_TOKEN|API_KEY_HELPER))/.test(key)
      : /^(OPENAI_(API_KEY|BASE_URL|ORG_ID|PROJECT_ID)|CODEX_(API_KEY|ACCESS_TOKEN|REFRESH_TOKEN|THREAD_ID|SESSION_ID|TOOL_CALL_ID))$/.test(key)) delete env[key]
  }
  if (value) env[variable] = value
  else delete env[variable]
}

export async function signedIn(id: string, name: string) {
  if (!supported(id)) return false
  try {
    const { bin, variable, args } = providers[id]
    const env = { ...process.env }
    const dir = subscriptionEnv(id, name)[variable]
    isolate(env, variable, dir)
    const { findSubprocessSpec, resolveCliPath } = await import("../providers/discovery/subprocess")
    const spec = findSubprocessSpec(id)
    const executable = spec && await resolveCliPath(spec)
    if (!executable) return false
    const { stdout, stderr } = await run(executable, args, { env, cwd: os.homedir(), timeout: 5000, maxBuffer: 65536 })
    if (bin === "codex") return (stdout + "\n" + stderr).split(/\r?\n/).includes("Logged in using ChatGPT")
    const status = JSON.parse(stdout)
    return status.loggedIn === true && status.authMethod === "claude.ai" &&
      status.configDirectory === (dir || path.join(os.homedir(), ".claude"))
  } catch { return false }
}

export async function listSubscriptions(id: string) {
  if (!supported(id)) return []
  const dir = root(providers[id].bin)
  if (!fs.existsSync(dir) || !privateDir(dir)) return []
  const names = ["main", ...fs.readdirSync(dir).filter(n => valid.test(n) && n !== "main").sort()]
  const ready: string[] = []
  for (let i = 0; i < names.length; i += 4) {
    const batch = names.slice(i, i + 4)
    const results = await Promise.all(batch.map(name => signedIn(id, name)))
    ready.push(...batch.filter((_, index) => results[index]))
  }
  return ready
}

function key(session: string, id: string) {
  if (!supported(id) || !/^[a-zA-Z0-9_-]+$/.test(session)) throw new Error("Invalid subscription scope")
  return ["thread_subscription", session, id]
}
export async function selection(session: string, id: string): Promise<Selection | undefined> {
  if (!supported(id) || !session.startsWith("ses_")) return
  try {
    const value = await Storage.read<Selection>(key(session, id))
    if (typeof value.name !== "string" || !valid.test(value.name) || !/^[a-f0-9-]{36}$/.test(value.generation)) throw new Error("Invalid subscription selection")
    return value
  } catch (error) {
    if (error instanceof Storage.NotFoundError) return
    throw error
  }
}
export async function forgetSubscriptions(session: string) {
  await Promise.all(Object.keys(providers).map(id => Storage.remove(key(session, id))))
}
export function saveSelection(session: string, id: string, name: string) {
  subscriptionEnv(id, name)
  return Storage.write(key(session, id), { name, generation: crypto.randomUUID() })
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
