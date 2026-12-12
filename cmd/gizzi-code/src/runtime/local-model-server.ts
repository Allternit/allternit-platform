/**
 * Local model server manager.
 *
 * Owns the lifecycle of per-model local inference servers (mlx_lm.server,
 * or any OpenAI-compatible server binary) for config-defined local providers
 * (e.g. `local-mlx`). A model opts in by setting `options.modelPath` on its
 * entry in `~/.config/gizzi-code/gizzi.json`:
 *
 *     "local-mlx": {
 *       "options": { "baseURL": "http://localhost:8081/v1" },
 *       "models": {
 *         "gemma-3-4b-it-4bit": {
 *           "options": { "modelPath": "/Users/joe/models/gemma-3-4b-it-4bit" }
 *         }
 *       }
 *     }
 *
 * Contract (owner requirement: no daemons outlive the session):
 * - First request for a managed model spawns the server and waits for it.
 * - Switching to a different managed model on the same provider kills the
 *   previous server before starting the new one.
 * - Clean exit reaps live children and identity-verified adopted processes.
 * - Abrupt termination (SIGKILL, power loss): the child survives the parent,
 *   so a state file under GlobalPaths.state records what we started. The
 *   next ensure() either adopts the orphan (same model — avoids a long
 *   reload) or kills it (different model), only with recorded OS start identity
 *   and command proof. A server on the provider's port
 *   that we did not start is never adopted or killed. Persisted ownership
 *   requires unchanged process identity at every cleanup boundary; adoption
 *   additionally requires a matching listener and exact served model.
 */

import { spawn, execFileSync, type ChildProcess } from "node:child_process"
import { openSync, closeSync, readFileSync, rm as fsRm } from "node:fs"
import path from "node:path"
import { Log } from "@/shared/util/log"
import { Filesystem } from "@/shared/util/filesystem"
import { GlobalPaths } from "@/runtime/context/global/paths"
import { createHash } from "node:crypto"
import { registerCleanup } from "@/shared/utils/cleanupRegistry"
import { killProcessTree } from "@/runtime/process-registry"

const log = Log.create({ service: "local-model-server" })

export type LocalServerRef = {
  providerID: string
  modelID: string
}

export type EnsureResult =
  | { managed: false }
  | { managed: true; reused: boolean; pid: number }

type ServerState = {
  pid: number
  modelPath: string
  port: number
  log: string
  startedAt: number
  /** OS start identity and command digest; absent in older state files. */
  processIdentity?: string
}

/** Optional per-model overrides (model `options` in gizzi.json). */
export type ManagedModelOptions = {
  modelPath?: string
  /** Full command override, e.g. "mlx_lm.server" or "python3 -m mlx_lm.server". */
  serverCmd?: string
  /** Startup wait in ms (model load time). Default 300_000. */
  startupTimeoutMs?: number
}

/** The subset of the gizzi.json provider block this manager reads. */
export type ManagedProviderConfig = {
  options?: Record<string, unknown>
  models?: Record<string, { options?: Record<string, unknown> } | undefined>
}

type Spawned = {
  pid: number
  exit: Promise<{ code: number | null; error?: string }>
  kill: (signal?: NodeJS.Signals) => void
}

export type LocalModelServerDeps = {
  /** Directory holding per-provider state files. Injected in tests. */
  stateDir: string
  fetchImpl: typeof fetch
  spawnImpl: (argv: string[], opts: { logFile: string }) => Spawned
  /** Resolve a command name to an absolute path, or null if not found. */
  which: (cmd: string) => Promise<string | null>
  sleep: (ms: number) => Promise<void>
  now: () => number
  isAlive: (pid: number) => boolean
  /** Kill a pid we own (spawned or adopted). */
  kill: (pid: number) => void
  defaultStartupTimeoutMs: number
  /** Best-effort pid of the process listening on a port (undefined = unknown). */
  listenerPid: (port: number) => number | undefined
  /** OS start identity + command digest, undefined when it cannot be proven. */
  processIdentity: (pid: number) => string | undefined
}

export function spawnToLog(argv: string[], logFile: string): Spawned {
  const fd = openSync(logFile, "a", 0o600)
  let child: ChildProcess
  try {
    child = spawn(argv[0], argv.slice(1), {
      detached: process.platform !== "win32",
      stdio: ["ignore", fd, fd],
    })
  } finally {
    // The child owns its duplicated descriptors; the parent never retains one.
    closeSync(fd)
  }
  const exit = new Promise<{ code: number | null; error?: string }>((resolve) => {
    child.once("error", () => resolve({ code: null, error: "could not launch server binary" }))
    child.once("exit", (code) => resolve({ code }))
  })
  return {
    pid: child.pid ?? 0,
    exit,
    kill: () => {
      // A live ChildProcess handle stops authorizing cleanup once it exits.
      if (child.exitCode !== null || child.signalCode !== null || !child.pid) return
      killProcessTree(child.pid, process.platform !== "win32")
    },
  }
}

function whichCommand(cmd: string): string | null {
  try {
    const found = execFileSync("which", [cmd], { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] }).trim()
    return found || null
  } catch {
    return null
  }
}

function lsofListenerPid(port: number): number | undefined {
  if (process.platform === "win32") return undefined
  try {
    const out = execFileSync("lsof", ["-ti", `tcp:${port}`, "-sTCP:LISTEN"], {
      encoding: "utf8",
      stdio: ["ignore", "pipe", "ignore"],
    }).trim()
    const pid = Number(out.split("\n")[0])
    return Number.isFinite(pid) && pid > 0 ? pid : undefined
  } catch {
    return undefined
  }
}

function pidAlive(pid: number): boolean {
  try {
    process.kill(pid, 0)
    return true
  } catch {
    return false
  }
}

function processIdentity(pid: number): string | undefined {
  try {
    let identity: string
    if (process.platform === "linux") {
      const stat = readFileSync(`/proc/${pid}/stat`, "utf8")
      // comm can contain spaces/parentheses; fields after its closing ')' begin at field 3.
      const startTicks = stat.slice(stat.lastIndexOf(")") + 2).split(" ")[19]
      const command = readFileSync(`/proc/${pid}/cmdline`)
      if (!startTicks || !command.length) return undefined
      identity = `${readFileSync("/proc/sys/kernel/random/boot_id", "utf8").trim()}:${startTicks}:${command.toString("base64")}`
    } else if (process.platform === "darwin") {
      identity = execFileSync("ps", ["-ww", "-p", String(pid), "-o", "lstart=", "-o", "command="], {
        encoding: "utf8", timeout: 2000, maxBuffer: 65536, stdio: ["ignore", "pipe", "ignore"],
      }).trim()
      if (!identity) return undefined
    } else return undefined
    return createHash("sha256").update(identity).digest("hex")
  } catch { return undefined }
}

const managerCleanups = new Set<() => void>()
let cleanupInstalled = false
function registerManagerCleanup(cleanup: () => void): void {
  managerCleanups.add(cleanup)
  if (cleanupInstalled) return
  cleanupInstalled = true
  const run = () => { for (const fn of managerCleanups) { try { fn() } catch {} } }
  process.once("exit", run)
  registerCleanup(async () => run())
}

const realDeps: LocalModelServerDeps = {
  stateDir: path.join(GlobalPaths.state, "local-model-server"),
  fetchImpl: fetch,
  spawnImpl: (argv, opts) => spawnToLog(argv, opts.logFile),
  which: async (cmd) => whichCommand(cmd),
  sleep: (ms) => new Promise((r) => setTimeout(r, ms)),
  now: () => Date.now(),
  isAlive: pidAlive,
  kill: (pid) => killProcessTree(pid, process.platform !== "win32"),
  defaultStartupTimeoutMs: 300_000,
  listenerPid: lsofListenerPid,
  processIdentity,
}

function safeName(providerID: string): string {
  return providerID.replace(/[^a-zA-Z0-9._-]/g, "_")
}

function stateFile(deps: LocalModelServerDeps, providerID: string): string {
  return path.join(deps.stateDir, `${safeName(providerID)}.json`)
}

async function readState(deps: LocalModelServerDeps, providerID: string): Promise<ServerState | undefined> {
  try {
    const raw = await Filesystem.readJson<ServerState>(stateFile(deps, providerID))
    if (Number.isSafeInteger(raw?.pid) && raw.pid > 0 && raw.pid !== process.pid && typeof raw?.modelPath === "string" && Number.isSafeInteger(raw?.port) && raw.port > 0 && raw.port <= 65535) {
      return raw
    }
  } catch {
    // missing or corrupt — treat as no state
  }
  return undefined
}

async function writeState(deps: LocalModelServerDeps, providerID: string, state: ServerState): Promise<void> {
  await Filesystem.write(stateFile(deps, providerID), JSON.stringify(state, null, 2))
}

async function clearState(deps: LocalModelServerDeps, providerID: string): Promise<void> {
  await new Promise<void>((resolve) => fsRm(stateFile(deps, providerID), { force: true }, () => resolve()))
}

function baseURLPort(baseURL: string): number | undefined {
  try {
    const url = new URL(baseURL)
    return Number(url.port || (url.protocol === "https:" ? 443 : 80))
  } catch {
    return undefined
  }
}

async function probeModels(deps: LocalModelServerDeps, baseURL: string): Promise<string[] | undefined> {
  try {
    const res = await deps.fetchImpl(`${baseURL.replace(/\/$/, "")}/models`, {
      signal: AbortSignal.timeout(3000),
    })
    if (!res.ok) return undefined
    const json = (await res.json()) as { data?: { id?: string }[] }
    const ids = (json.data ?? []).map((m) => m.id ?? "")
    // An endpoint with zero models is treated as not serving — some servers
    // answer /models before any model is loaded.
    return ids.length > 0 ? ids : undefined
  } catch {
    return undefined
  }
}

/** Absolute paths must match in full. A repository id must match in full too;
 * equal basenames across different directories do not establish identity. */
export function servedModelMatches(served: string[], modelPath: string): boolean {
  const normalize = (value: string) => value.replace(/\/+$/, "")
  const expected = normalize(modelPath)
  return expected.length > 0 && served.some((id) => normalize(id) === expected)
}

export function createLocalModelServerManager(deps: LocalModelServerDeps) {
  // Serialize ensure() per provider — concurrent first requests must not
  // double-spawn.
  const locks = new Map<string, Promise<void>>()
  const live = new Map<string, { child: Spawned; state: ServerState; exited: boolean }>()
  const adopted = new Map<string, ServerState>()

  function identityMatches(state: ServerState): boolean {
    return typeof state.processIdentity === "string" && state.processIdentity.length > 0 && deps.processIdentity(state.pid) === state.processIdentity
  }

  /** Synchronous, bounded shutdown: revalidate orphan identity immediately before signaling. */
  function cleanup(): void {
    for (const entry of live.values()) {
      if (!entry.exited && (!entry.state.processIdentity || identityMatches(entry.state))) entry.child.kill("SIGKILL")
    }
    for (const state of adopted.values()) {
      if (identityMatches(state)) deps.kill(state.pid)
    }
    live.clear()
    adopted.clear()
    managerCleanups.delete(cleanup)
  }

  async function withLock<T>(key: string, fn: () => Promise<T>): Promise<T> {
    const prev = locks.get(key) ?? Promise.resolve()
    let release!: () => void
    const next = new Promise<void>((r) => (release = r))
    const chained = prev.then(() => next)
    locks.set(key, chained)
    await prev
    try {
      return await fn()
    } finally {
      release()
      if (locks.get(key) === chained) locks.delete(key)
    }
  }

  /** Resolve the server argv, honoring the serverCmd override. */
  async function resolveArgv(serverCmd: string | undefined): Promise<string[] | undefined> {
    if (serverCmd) {
      const parts = serverCmd.split(/\s+/).filter(Boolean)
      return parts.length > 0 ? parts : undefined
    }
    const bin = await deps.which("mlx_lm.server")
    if (bin) return [bin]
    return ["python3", "-m", "mlx_lm.server"]
  }

  async function killAndClear(providerID: string, state: ServerState, reason: string): Promise<void> {
    const entry = live.get(providerID)
    if (entry && entry.child.pid === state.pid && !entry.exited &&
        (!entry.state.processIdentity || identityMatches(entry.state))) {
      // Same-session cleanup uses our retained child handle, never a stale file PID.
      entry.child.kill("SIGKILL")
      live.delete(providerID)
    } else if (identityMatches(state)) {
      // Recheck the OS start identity/command at the actual kill boundary.
      deps.kill(state.pid)
    } else {
      adopted.delete(providerID)
      await clearState(deps, providerID)
      throw new Error(`${providerID}: saved process ownership cannot be verified; refusing to kill it`)
    }
    adopted.delete(providerID)
    log.info("stopped owned local model server", { providerID, pid: state.pid, reason })
    await clearState(deps, providerID)
  }

  async function spawnAndWait(
    providerID: string,
    modelID: string,
    modelPath: string,
    port: number,
    baseURL: string,
    opts: ManagedModelOptions,
  ): Promise<number> {
    const argv = await resolveArgv(opts.serverCmd)
    if (!argv) throw new Error(`${providerID}/${modelID}: invalid serverCmd`)

    await Filesystem.mkdir(deps.stateDir, { recursive: true })
    const logFile = path.join(deps.stateDir, `${safeName(providerID)}.log`)

    log.info("starting local model server", { providerID, modelID, modelPath, port, argv: argv.join(" ") })
    const child = deps.spawnImpl([...argv, "--model", modelPath, "--port", String(port)], { logFile })
    if (!child.pid) throw new Error(`${providerID}/${modelID}: server failed to start (no pid)`)

    const startedAt = deps.now()
    const state: ServerState = { pid: child.pid, modelPath, port, log: logFile, startedAt, processIdentity: deps.processIdentity(child.pid) }
    const entry = { child, state, exited: false }
    live.set(providerID, entry)
    registerManagerCleanup(cleanup)
    void child.exit.then(() => {
      entry.exited = true
      if (live.get(providerID) === entry) live.delete(providerID)
    })
    try {
      await writeState(deps, providerID, state)
    } catch (error) {
      if (!entry.exited) child.kill("SIGKILL")
      live.delete(providerID)
      throw error
    }

    const timeoutMs = opts.startupTimeoutMs ?? deps.defaultStartupTimeoutMs
    const deadline = startedAt + timeoutMs
    const exited = child.exit.then(({ code, error }) => error ?? `exited with code ${code ?? "null"}`)

    while (deps.now() < deadline) {
      const models = await probeModels(deps, baseURL)
      if (!entry.exited && models && servedModelMatches(models, modelPath)) {
        log.info("local model server ready", { providerID, modelID, pid: child.pid })
        return child.pid
      }
      const early = await Promise.race([exited.then((msg) => msg), deps.sleep(1000).then(() => undefined)])
      if (early) {
        await clearState(deps, providerID)
        throw new Error(`${providerID}/${modelID}: server ${early} during startup (log: ${logFile})`)
      }
    }

    await killAndClear(providerID, state, "startup-timeout")
    throw new Error(`${providerID}/${modelID}: server not ready within ${Math.round(timeoutMs / 1000)}s (log: ${logFile})`)
  }

  /**
   * Ensure the server for `ref` is running and serving `modelPath`.
   * `configProvider` is the provider block from gizzi.json (injected in
   * tests); models without `options.modelPath` are unmanaged BYOS and pass
   * straight through.
   */
  async function ensure(ref: LocalServerRef, configProvider: ManagedProviderConfig | undefined): Promise<EnsureResult> {
    const modelCfg = configProvider?.models?.[ref.modelID]
    const opts = (modelCfg?.options ?? {}) as ManagedModelOptions
    const modelPath = opts.modelPath
    const baseURL = (configProvider?.options?.baseURL ?? "") as string
    if (!modelPath || !baseURL) return { managed: false }

    const port = baseURLPort(baseURL)
    if (!port) throw new Error(`${ref.providerID}/${ref.modelID}: cannot parse port from baseURL "${baseURL}"`)

    return withLock(ref.providerID, async () => {
      // 1. Reconcile our own state file (covers abrupt-termination orphans).
      const state = await readState(deps, ref.providerID)
      if (state) {
        const entry = live.get(ref.providerID)
        const hasLiveHandle = entry?.child.pid === state.pid && !entry.exited &&
          (!entry.state.processIdentity || identityMatches(entry.state))
        if (deps.isAlive(state.pid)) {
          // Legacy state without a start identity cannot authorize adoption or a kill.
          if (!hasLiveHandle && !identityMatches(state)) {
            adopted.delete(ref.providerID)
            await clearState(deps, ref.providerID)
            throw new Error(`${ref.providerID}: saved process ownership cannot be verified; refusing to kill it`)
          }
          if (state.modelPath === modelPath && state.port === port) {
            const models = await probeModels(deps, baseURL)
            if (models && servedModelMatches(models, modelPath) &&
                (hasLiveHandle
                  ? !entry.exited && (!entry.state.processIdentity || identityMatches(entry.state))
                  : deps.listenerPid(port) === state.pid && identityMatches(state))) {
              if (!hasLiveHandle) {
                adopted.set(ref.providerID, state)
                registerManagerCleanup(cleanup)
              }
              return { managed: true, reused: true, pid: state.pid }
            }
            await killAndClear(ref.providerID, state, "unhealthy")
          } else {
            await killAndClear(ref.providerID, state, "model-switch")
          }
        } else {
          adopted.delete(ref.providerID)
          await clearState(deps, ref.providerID)
        }
      }

      // 2. A listener without proven recorded ownership is always foreign.
      const models = await probeModels(deps, baseURL)
      if (models) {
        if (servedModelMatches(models, modelPath)) {
          const pid = deps.listenerPid(port)
          if (pid !== undefined) {
            throw new Error(`${ref.providerID}/${ref.modelID}: matching model is served by an unowned process; stop it yourself or select another port`)
          }
          throw new Error(
            `${ref.providerID}/${ref.modelID}: port ${port} serves this model but its process is unknown — ` +
              `kill it manually so gizzi can manage its own server`,
          )
        }
        throw new Error(
          `${ref.providerID}/${ref.modelID}: port ${port} is occupied by a server serving [${models.join(", ")}] ` +
            `that gizzi-code did not start — free the port or pick another`,
        )
      }

      // 3. Spawn and wait.
      const pid = await spawnAndWait(ref.providerID, ref.modelID, modelPath, port, baseURL, opts)
      return { managed: true, reused: false, pid }
    })
  }

  return { ensure, cleanup }
}

export const LocalModelServer = createLocalModelServerManager(realDeps)
