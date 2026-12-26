// Run with a fixed Node driver so the runtime under measurement never times itself.
// Output is JSON Lines. Never copy credentials, child logs or session payloads into it.
import { execFileSync, spawn } from "node:child_process"
import { createHash, randomInt, randomUUID } from "node:crypto"
import { once } from "node:events"
import { createReadStream, existsSync } from "node:fs"
import { mkdtemp, mkdir, rm, stat } from "node:fs/promises"
import { release } from "node:os"
import { join, resolve } from "node:path"
import { setTimeout as sleep } from "node:timers/promises"
import { parseArgs } from "node:util"

const { values } = parseArgs({ options: {
  baseline: { type: "string" }, candidate: { type: "string" },
  bundle: { type: "string" }, factory: { type: "string" },
  rounds: { type: "string", default: "3" },
  idle: { type: "string", default: "60" },
  sessions: { type: "string", default: "1,4,16,32" },
} })
function integer(value, max) {
  const n = Number(value)
  if (!Number.isSafeInteger(n) || n < 1 || n > max) throw Error("Invalid positive integer: " + value)
  return n
}
const rounds = integer(values.rounds, 1000)
const idle = integer(values.idle, 3600)
const levels = values.sessions.split(",").map(n => integer(n, 64))
if (!values.baseline || !values.candidate) throw Error("Supply --baseline and --candidate executable paths")
if (!["linux", "darwin"].includes(process.platform)) throw Error("This driver needs POSIX process groups and ps")
if (levels.reduce((a, b) => a + b, 0) > 250) throw Error("Session count exceeds the request budget")
if (values.factory && !existsSync(values.factory)) throw Error("Missing Factory executable")
const arms = { A: resolve(values.baseline), B: resolve(values.candidate) }
const bundle = values.bundle && resolve(values.bundle)
const factory = values.factory && resolve(values.factory)
const samples = new Map()
function emit(data) {
  console.log(JSON.stringify(data))
  if (!data.arm || data.failed) return
  const scope = [data.arm, data.command, data.profile, data.idleSeconds, data.concurrency].filter(Boolean)
  for (const [metric, value] of Object.entries(data)) {
    if (!/Ms$|KiB$/.test(metric)) continue
    const key = [...scope, metric].join("/")
    if (!samples.has(key)) samples.set(key, [])
    samples.get(key).push(...[value].flat())
  }
}
const now = () => performance.now()
const stop = new AbortController()
for (const signal of ["SIGINT", "SIGTERM"]) process.once(signal, () => stop.abort())
const signal = stop.signal

async function identity(path) {
  const hash = createHash("sha256")
  for await (const chunk of createReadStream(path)) hash.update(chunk)
  return { bytes: (await stat(path)).size, sha256: hash.digest("hex") }
}

function launch(bin, args, cwd, env) {
  signal.throwIfAborted()
  const child = spawn(bin, bundle ? [bundle, ...args] : args, {
    cwd, env, detached: true, stdio: ["ignore", "ignore", "pipe"],
  })
  const exit = once(child, "exit")
  let log = ""
  child.stderr.setEncoding("utf8").on("data", text => { log = (log + text).slice(-4096) })
  // A failed spawn rejects exit. Always attach a listener before yielding.
  exit.catch(() => {})
  return { child, exit, address: () => log.match(/listening on http:\/\/127\.0\.0\.1:(\d+)\n/)?.[1] }
}

async function close({ child, exit }) {
  if (!child.pid) return
  const group = sig => {
    try { process.kill(-child.pid, sig) }
    catch (err) { if (err.code !== "ESRCH") throw err }
  }
  if (child.exitCode === null && !child.signalCode) {
    child.kill("SIGTERM")
    await Promise.race([exit, sleep(12000, null, { ref: false })])
  }
  group("SIGKILL")
  await exit
}

async function shortCommand(bin, args, cwd, env) {
  const start = now()
  const proc = launch(bin, args, cwd, env)
  try {
    const [code] = await Promise.race([
      proc.exit,
      sleep(30000, [null], { signal, ref: false }),
    ])
    if (code !== 0) throw Error(args[0] + " failed or timed out")
    return now() - start
  } finally { await close(proc) }
}

async function stream(response, start) {
  const decoder = new TextDecoder()
  let pending = "", finished = false
  const deltas = []
  for await (const bytes of response.body) {
    pending += decoder.decode(bytes, { stream: true })
    const lines = pending.split("\n")
    pending = lines.pop()
    for (const line of lines) {
      if (!line.trim()) continue
      const event = JSON.parse(line)
      if (event.delta?.type === "text_delta") deltas.push(now() - start)
      if (event.type === "finish") finished = true
    }
  }
  if (!finished || deltas.length !== 6 || pending.trim()) throw Error("Incomplete golden stream")
  return { firstTextDeltaMs: deltas[0], gapsMs: deltas.slice(1).map((t, i) => t - deltas[i]) }
}

// Real Hono SSE path. Closing the iterator cancels its reader before the next trial.
async function connected(request) {
  const start = now()
  const response = await request("/v1/event")
  let pending = ""
  for await (const chunk of response.body.pipeThrough(new TextDecoderStream())) {
    pending += chunk
    const lines = pending.split("\n")
    pending = lines.pop()
    for (const line of lines) {
      if (line.startsWith("data:") && JSON.parse(line.slice(5)).type === "server.connected") {
        return now() - start
      }
    }
  }
  throw Error("SSE ended before server.connected")
}

async function terminal(request, origin, headers) {
  const { default: WebSocket } = await import("ws")
  const start = now()
  const { id } = await request("/v1/pty/create", { command: "/bin/cat" })
  if (!id) throw Error("Missing PTY id")
  const path = "/v1/pty/" + encodeURIComponent(id)
  try {
    return await new Promise((done, fail) => {
      const ws = new WebSocket(origin.replace("http:", "ws:") + path + "/connect", { headers })
      const timer = setTimeout(() => finish(Error("Terminal timeout")), 15000)
      let sent, data = "", ended = false
      const marker = randomUUID()
      function finish(error) {
        if (ended) return
        ended = true
        clearTimeout(timer)
        signal.removeEventListener("abort", abort)
        if (error) fail(error)
        else done({ attachMs: sent - start, echoMs: now() - sent })
        ws.terminate()
      }
      const abort = () => finish(Error("Interrupted"))
      signal.addEventListener("abort", abort, { once: true })
      ws.on("error", finish)
      ws.on("close", () => finish(Error("Terminal closed before echo")))
      ws.on("message", bytes => {
        if (!sent && bytes[0] === 0) {
          sent = now()
          ws.send(marker + "\n")
        } else if (sent) {
          data += bytes.toString()
          if (data.includes(marker)) finish()
        }
      })
    })
  } finally { await request(path, undefined, "DELETE") }
}

function rssKiB(pid) {
  const rss = Number(execFileSync("ps", ["-o", "rss=", "-p", String(pid)], { encoding: "utf8" }).trim())
  if (!(rss > 0)) throw Error("Missing server RSS")
  return rss
}

async function measure(arm, round, cwd) {
  const bin = arms[arm]
  const record = fields => emit({ round, arm, ...fields })
  const password = randomUUID()
  const headers = { Authorization: "Basic " + Buffer.from("gizzi:" + password).toString("base64") }
  const environment = home => ({
    HOME: home, GIZZI_TEST_HOME: home, PATH: "/usr/bin:/bin:/usr/sbin:/sbin",
    XDG_CONFIG_HOME: join(home, "config"), XDG_STATE_HOME: join(home, "state"),
    XDG_CACHE_HOME: join(home, "cache"), XDG_DATA_HOME: join(home, "data"),
    ALLTERNIT_FACTORY_HOME: join(home, "factory"), TMPDIR: home,
    GIZZI_SERVER_PASSWORD: password, GIZZI_DISABLE_TELEMETRY: "1",
    GIZZI_DISABLE_NONESSENTIAL_TRAFFIC: "1", ALLTERNIT_SELF_HOSTED: "1",
    // Avoid discovering and daemonizing a globally installed pane engine.
    ALLTERNIT_FACTORY_BIN: factory ?? "/usr/bin/false",
    HERDR_SOCKET_PATH: join(home, "pane.sock"),
    XDG_RUNTIME_DIR: home,
  })
  const env = environment(cwd)
  for (const arg of ["--version", "--help"]) {
    const home = join(cwd, arg.slice(2))
    await mkdir(home)
    const local = environment(home)
    for (const profile of ["fresh", "repeat"]) {
      record({ command: arg, profile, elapsedMs: await shortCommand(bin, [arg], home, local) })
    }
  }
  const start = now()
  const proc = launch(bin, ["serve", "--hostname", "127.0.0.1", "--port", "0"], cwd, env)
  try {
    while (!proc.address()) {
      if (!proc.child.pid || proc.child.exitCode !== null || proc.child.signalCode || now() - start > 60000) {
        throw Error("Server exited or did not announce its loopback port")
      }
      await sleep(5, null, { signal })
    }
    const origin = "http://127.0.0.1:" + proc.address()
    async function request(path, body, method = body ? "POST" : "GET") {
      const response = await fetch(origin + path, {
        method, redirect: "error", headers: { ...headers, "Content-Type": "application/json" },
        body: JSON.stringify(body), signal: AbortSignal.any([signal, AbortSignal.timeout(30000)]),
      })
      if (!response.ok) throw Error(method + " " + path + " returned " + response.status)
      return path === "/golden-stream" || path === "/v1/event" ? response : response.json()
    }
    const health = await request("/v1/global/health")
    if (!health.healthy) throw Error("Unhealthy server")
    record({ readyMs: now() - start, version: health.version })
    const idleStart = now()
    for (const seconds of new Set([1, 5, 15, 60, 300, 900, 3600, idle].filter(t => t <= idle))) {
      await sleep(Math.max(0, seconds * 1000 - (now() - idleStart)), null, { signal })
      record({ idleSeconds: seconds, rssKiB: rssKiB(proc.child.pid) })
    }
    for (const concurrency of levels) {
      const begin = now()
      const sessions = await Promise.all(Array.from({ length: concurrency }, async () => {
        const tick = now()
        const { id } = await request("/v1/session", {})
        if (!id) throw Error("Session creation returned no id")
        return { id, writeMs: now() - tick }
      }))
      const created = now()
      const readMs = await Promise.all(sessions.map(async ({ id }) => {
        const tick = now()
        const saved = await request("/v1/session/" + encodeURIComponent(id))
        if (saved.id !== id) throw Error("Session read mismatch")
        return now() - tick
      }))
      record({ concurrency, createBatchMs: created - begin, readBatchMs: now() - created,
        writeMs: sessions.map(s => s.writeMs), readMs, rssKiB: rssKiB(proc.child.pid) })
    }
    record({ sseConnectMs: await connected(request), sseReconnectMs: await connected(request) })
    const tick = now()
    record(await stream(await request("/golden-stream"), tick))
    if (factory) record(await terminal(request, origin, headers))
    record({ drainedRssKiB: rssKiB(proc.child.pid) })
  } finally {
    await close(proc)
    // Only target the socket in our private mkdtemp directory.
    if (factory && existsSync(env.HERDR_SOCKET_PATH)) {
      execFileSync(factory, ["pane", "server", "stop"], {
        env, cwd, timeout: 15000, killSignal: "SIGKILL", stdio: "ignore",
      })
    }
  }
}

emit({ node: process.version, platform: process.platform, os: release(), arch: process.arch,
  rounds, idle, levels, A: await identity(arms.A), B: await identity(arms.B),
  bundle: bundle && await identity(bundle), factory: factory && await identity(factory) })
const first = randomInt(2)
for (let round = 1; round <= rounds; round++) {
  for (const arm of (round + first) % 2 ? ["A", "B"] : ["B", "A"]) {
    const cwd = await mkdtemp("/tmp/gizzi-bench-")
    try { await measure(arm, round, cwd) }
    catch (error) {
      emit({ round, arm, failed: true, error: error.message })
      throw error
    } finally { await rm(cwd, { recursive: true, force: true, maxRetries: 3 }) }
  }
}
for (const [metric, values] of samples) {
  values.sort((a, b) => a - b)
  const quantile = p => values[Math.ceil(p * values.length) - 1]
  emit({ metric, count: values.length, p50: quantile(.5), p95: quantile(.95), p99: quantile(.99) })
}
emit({ complete: true })
