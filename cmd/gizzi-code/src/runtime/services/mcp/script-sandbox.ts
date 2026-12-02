/**
 * Code Mode sandbox (MCP 2027 plan, step 5; decisions 1-3).
 *
 * Runs a model-written script inside QuickJS compiled to wasm. The script is
 * steered by tool output and, in plan chats with no computer, runs on a shared
 * host, so this is a security boundary:
 *
 * - The QuickJS context has only the ECMAScript built-ins. No host objects:
 *   no fetch, timers, process, require, module loader or file system.
 * - The only host functions are `<server>.<tool>(args)` bridges. Each one hands
 *   plain JSON across (args out, result in) and calls the `call` function the
 *   caller supplies, which goes through the same permission and approval path
 *   a model MCP call takes (runtime/session/prompt.ts).
 * - Limits: 50 calls, 60 s run time (time spent waiting on the person's
 *   approval is excluded), 32 MB memory, an interrupt handler, result <= 8 KB.
 *
 * Never replace this with node:vm (not a security boundary).
 */
import { newQuickJSWASMModuleFromVariant, newVariant, RELEASE_SYNC } from "quickjs-emscripten"
import type { QuickJSContext, QuickJSHandle, QuickJSRuntime, QuickJSWASMModule } from "quickjs-emscripten"
import { readFile } from "node:fs/promises"
import { fileURLToPath } from "node:url"
import { randomUUID } from "node:crypto"

export namespace ScriptSandbox {
  export const LIMITS = {
    calls: 50, runMs: 60_000, wallMs: 300_000,
    memoryBytes: 32 * 1024 * 1024, stackBytes: 512 * 1024,
    resultBytes: 8 * 1024, sourceBytes: 64 * 1024,
    argumentBytes: 256 * 1024, bridgeBytes: 1024 * 1024,
    totalBridgeBytes: 4 * 1024 * 1024, concurrency: 4, jsonDepth: 32,
  }
  export type CallStatus = "queued" | "running" | "succeeded" | "failed" | "denied" | "cancelled" | "effect_unknown"
  export type Status = "completed" | "partial" | "failed" | "cancelled" | "effect_unknown"
  export interface Diagnostic { code: string; message: string }
  export interface Bridge {
    server: string
    tool: string
    description?: string
    inputSchema?: unknown
    outputSchema?: unknown
    /** Trusted host classification only. Never derive this from MCP annotations. */
    concurrency?: "independent_read"
    validateInput?: (args: Record<string, unknown>) => void
    call(args: Record<string, unknown>, invocation?: { id: string; signal: AbortSignal }): Promise<unknown>
  }
  export interface CallRecord {
    id: string; server: string; tool: string; ms: number; ok: boolean
    status: CallStatus; startedAt?: number; endedAt?: number; error?: string
  }
  export interface RunInput {
    js: string
    bridges: Bridge[]
    executionId?: string
    abort?: AbortSignal
    /** Approval-only blocked time; exclude intervals with other runnable work. */
    approvalWaitMs?: () => number
    limits?: Partial<typeof LIMITS>
    /** Existing receipt owner can observe terminal outcomes, including after guest stop. */
    onCallUpdate?: (call: Readonly<CallRecord>) => void
  }
  export interface RunResult {
    version: 1; executionId: string; status: Status
    ok: boolean; result: string; error?: string
    calls: CallRecord[]; diagnostics: Diagnostic[]; durationMs: number
  }
  export class LimitError extends Error {}
  export class BridgeError extends Error {
    /** The message without its code, for text the script itself sees. */
    readonly detail: string
    constructor(readonly code: string, message: string) { super(`${code}: ${message}`); this.name = "BridgeError"; this.detail = message }
  }
  const bytes = (value: string) => new TextEncoder().encode(value).byteLength
  export function jsonValue(value: unknown, max: number, depth = LIMITS.jsonDepth): string {
    const seen = new Set<object>()
    const visit = (v: unknown, d: number): void => {
      if (d > depth) throw new BridgeError("JSON_DEPTH", "JSON nesting limit exceeded.")
      if (v === null || typeof v === "string" || typeof v === "boolean") return
      if (typeof v === "number" && Number.isFinite(v)) return
      if (typeof v !== "object") throw new BridgeError("INVALID_JSON", "Only finite JSON values are allowed.")
      if (seen.has(v)) throw new BridgeError("INVALID_JSON", "Cyclic values are not allowed.")
      seen.add(v)
      for (const item of Object.values(v)) visit(item, d + 1)
      seen.delete(v)
    }
    visit(value, 0)
    const text = JSON.stringify(value)
    if (bytes(text) > max) throw new BridgeError("JSON_BYTES", `JSON value exceeds ${max} bytes.`)
    return text
  }
  export function assertNames(bridges: Pick<Bridge, "server" | "tool">[]) {
    const servers = new Map<string, string>()
    const names = new Set<string>()
    const globals = new Set("functions search describe call Object Function Array Number String Boolean Symbol BigInt JSON Promise Math Date Error TypeError RangeError RegExp Map Set WeakMap WeakSet Reflect Proxy Intl Atomics SharedArrayBuffer ArrayBuffer DataView Uint8Array globalThis __mcpScriptMain __proto__ prototype constructor".split(" "))
    for (const bridge of bridges) {
      const server = identifier(bridge.server), tool = identifier(bridge.tool)
      if (globals.has(server) || ["__proto__", "prototype", "constructor"].includes(tool))
        throw new BridgeError("RESERVED_NAME", `Protected namespace: ${server}.${tool}.`)
      if (servers.has(server) && servers.get(server) !== bridge.server)
        throw new BridgeError("NAME_COLLISION", `Server identifier collision: ${server}.`)
      servers.set(server, bridge.server)
      const name = `${server}.${tool}`
      if (names.has(name)) throw new BridgeError("NAME_COLLISION", `Tool identifier collision: ${name}.`)
      names.add(name)
    }
  }

  // ── wasm module ────────────────────────────────────────────────────────────
  // The wasm bytes are imported, not located on disk: the production build's
  // wasm-embed plugin (script/build-production.js) inlines `*.wasm` imports as a
  // Uint8Array, because /$bunfs/ paths are not readable in the compiled binary.
  // Under `bun run` / `bun test` the same import gives a file path instead.
  let modulePromise: Promise<QuickJSWASMModule> | undefined

  async function wasmBinary(): Promise<ArrayBuffer> {
    const mod = (await import("@jitl/quickjs-wasmfile-release-sync/wasm" as string)) as { default: unknown }
    const value = mod.default
    let bytes: Uint8Array
    if (value instanceof Uint8Array) bytes = value
    else if (value instanceof ArrayBuffer) bytes = new Uint8Array(value)
    else if (typeof value === "string") {
      const file = value.startsWith("file:") ? fileURLToPath(value) : value
      bytes = new Uint8Array(await readFile(file))
    } else throw new Error("QuickJS wasm asset could not be loaded")
    return bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) as ArrayBuffer
  }

  function quickjs(): Promise<QuickJSWASMModule> {
    if (!modulePromise) {
      modulePromise = (async () => {
        const variant = newVariant(RELEASE_SYNC, { wasmBinary: await wasmBinary() })
        return newQuickJSWASMModuleFromVariant(variant)
      })()
      modulePromise.catch(() => {
        modulePromise = undefined
      })
    }
    return modulePromise
  }

  // ── names ─────────────────────────────────────────────────────────────────
  const RESERVED = new Set(
    "break case catch class const continue debugger default delete do else enum export extends false finally for function if import in instanceof new null return super switch this throw true try typeof var void while with yield let static implements interface package private protected public await async arguments eval undefined NaN Infinity globalThis".split(
      " ",
    ),
  )

  /** A server or tool name as a JS identifier (the same mapping the prompt declarations use). */
  export function identifier(name: string): string {
    let id = name.replace(/[^A-Za-z0-9_$]/g, "_")
    if (!id || /^[0-9]/.test(id)) id = `_${id}`
    if (RESERVED.has(id)) id = `${id}_`
    return id
  }

  // ── run ───────────────────────────────────────────────────────────────────
  export async function run(input: RunInput): Promise<RunResult> {
    const limits = { ...LIMITS, ...input.limits }
    for (const [key, value] of Object.entries(limits))
      if (!Number.isSafeInteger(value) || value < 1) throw new BridgeError("INVALID_LIMIT", `Invalid ${key} limit.`)
    const executionId = input.executionId ?? `program-${randomUUID()}`
    const started = Date.now(), calls: CallRecord[] = [], diagnostics: Diagnostic[] = []
    const controller = new AbortController()
    let stopped: string | undefined, cancelled = false, disposed = false, guestDone = false
    let aggregate = 0, running = 0, exclusive = false, sequence = 0
    const queue: Array<{ bridge: Bridge; args: Record<string, unknown>; record: CallRecord; settle: (ok: boolean, value: unknown) => void }> = []
    let wake: (() => void) | undefined
    const notify = () => { const fn = wake; wake = undefined; fn?.() }
    const updated = (record: CallRecord) => {
      try { input.onCallUpdate?.({ ...record }) } catch { /* Observability cannot strand guest promises. */ }
      notify()
    }
    const stop = (reason: string, abort = false) => {
      if (stopped) return
      stopped = reason; cancelled = abort; controller.abort(reason)
      for (const job of queue.splice(0)) {
        job.record.status = "cancelled"; job.record.endedAt = Date.now(); job.record.error = reason
        updated(job.record)
      }
      for (const record of calls) if (record.status === "running") {
        record.status = "effect_unknown"; record.error = "Execution stopped after dispatch; the effect must be reconciled."
        updated(record)
      }
      notify()
    }
    const abort = () => stop("The script was stopped.", true)
    input.abort?.addEventListener("abort", abort, { once: true })
    const activeMs = () => Date.now() - started - Math.min(Date.now() - started, Math.max(0, input.approvalWaitMs?.() ?? 0))
    const check = () => {
      if (input.abort?.aborted) abort()
      if (Date.now() - started > limits.wallMs) stop("WALL_LIMIT: The script exceeded its total wall time limit.")
      if (activeMs() > limits.runMs) stop("RUN_LIMIT: The script exceeded its active run time limit.")
      return stopped !== undefined
    }
    const finish = (ok: boolean, result: string, error?: string): RunResult => {
      const status: Status = calls.some(c => c.status === "effect_unknown") ? "effect_unknown"
        : cancelled ? "cancelled" : !ok ? "failed"
        : calls.some(c => c.status !== "succeeded") || diagnostics.length ? "partial" : "completed"
      return { version: 1, executionId, status, ok, result, ...(error ? { error } : {}),
        // Snapshot: late callbacks update the receipt owner, never mutate a returned result.
        calls: calls.map(c => ({ ...c })), diagnostics: diagnostics.slice(0, limits.calls), durationMs: Date.now() - started }
    }
    let runtime: QuickJSRuntime | undefined, vm: QuickJSContext | undefined
    const owned: QuickJSHandle[] = [], deferreds: ReturnType<QuickJSContext["newPromise"]>[] = []
    let watchdog: ReturnType<typeof setInterval> | undefined
    try {
      if (bytes(input.js) > limits.sourceBytes) throw new BridgeError("SOURCE_LIMIT", "Script source is too large.")
      assertNames(input.bridges)
      if (check()) return finish(false, "", stopped)
      const QuickJS = await quickjs()
      if (check()) return finish(false, "", stopped)
      runtime = QuickJS.newRuntime(); runtime.setMemoryLimit(limits.memoryBytes); runtime.setMaxStackSize(limits.stackBytes)
      runtime.setInterruptHandler(check)
      vm = runtime.newContext()
      const context = vm, heap = runtime
      const json = context.getProp(context.global, "JSON"), parse = context.getProp(json, "parse")
      owned.push(json, parse)
      const toVm = (value: unknown): QuickJSHandle => {
        if (value === undefined) return context.undefined
        const text = jsonValue(value, limits.bridgeBytes, limits.jsonDepth)
        aggregate += bytes(text)
        if (aggregate > limits.totalBridgeBytes) throw new BridgeError("BRIDGE_LIMIT", "Aggregate bridge bytes exceeded.")
        const handle = context.newString(text)
        try { return context.unwrapResult(context.callFunction(parse, context.undefined, handle)) } finally { handle.dispose() }
      }
      const jobs = () => {
        if (disposed || stopped || guestDone) return
        const result = heap.executePendingJobs()
        if (result.error) { const message = errorText(context, result.error); result.error.dispose(); stop(message) }
      }
      const pump = () => {
        if (disposed || check()) return
        while (queue.length && running < limits.concurrency && !exclusive) {
          const job = queue[0], read = job.bridge.concurrency === "independent_read"
          if (!read && running) return
          queue.shift(); running++; if (!read) exclusive = true
          job.record.status = "running"; job.record.startedAt = Date.now(); updated(job.record)
          // Always catch host and conversion failures. No rejected queue can strand later calls.
          void (async () => {
            let dispatched = false
            try {
              // A stop that landed while this call was marked running (an update
              // listener can stop the run) means it was never dispatched: cancelled, not unknown.
              if (stopped) throw new BridgeError("EXECUTION_CLOSED", stopped)
              dispatched = true
              const value = await job.bridge.call(job.args, { id: job.record.id, signal: controller.signal })
              job.record.ok = true; job.record.status = "succeeded"; delete job.record.error
              // The call has run. A result too big or deep to pass in rejects the script's
              // promise, but the call itself stays succeeded.
              if (!stopped) {
                try { job.settle(true, value) } catch (error) {
                  const message = (error instanceof Error ? error.message : String(error)).slice(0, 500)
                  diagnostics.push({ code: error instanceof BridgeError ? error.code : "RESULT_CONVERSION", message })
                  job.settle(false, message)
                }
              }
            } catch (error) {
              // A denial keeps the exact text the person's decision produced (scripts match on it).
              const denied = error instanceof BridgeError && error.code === "PERMISSION_DENIED"
              const message = (denied ? (error as BridgeError).detail : error instanceof Error ? error.message : String(error)).slice(0, 500)
              job.record.ok = false; job.record.error = message
              job.record.status = !dispatched ? "cancelled" : denied ? "denied" : "failed"
              if (!stopped) job.settle(false, message)
            } finally {
              job.record.endedAt = Date.now(); job.record.ms = job.record.endedAt - (job.record.startedAt ?? job.record.endedAt)
              running--; if (!read) exclusive = false
              updated(job.record); queueMicrotask(pump)
            }
          })()
          if (!read) return
        }
      }
      const invoke = (bridge: Bridge, argHandle: QuickJSHandle | undefined) => {
        const deferred = context.newPromise(); deferreds.push(deferred)
        let settled = false
        const settle = (ok: boolean, value: unknown) => {
          if (settled || disposed || stopped || !context.alive || !deferred.alive) return
          if (ok) {
            const handle = toVm(value)
            try { deferred.resolve(handle) } finally { if (handle !== context.undefined) handle.dispose() }
          } else {
            const handle = context.newError(String(value).slice(0, 500)); deferred.reject(handle); handle.dispose()
          }
          settled = true; queueMicrotask(jobs)
        }
        try {
          if (guestDone || stopped) throw new BridgeError("EXECUTION_CLOSED", "No new calls after execution ends.")
          if (calls.length >= limits.calls) throw new BridgeError("CALL_LIMIT", `Call limit reached (${limits.calls}).`)
          const args = argHandle ? context.dump(argHandle) : undefined
          if (!args || typeof args !== "object" || Array.isArray(args)) throw new BridgeError("INVALID_ARGUMENTS", "Tool arguments must be a JSON object.")
          const text = jsonValue(args, limits.argumentBytes, limits.jsonDepth)
          aggregate += bytes(text)
          if (aggregate > limits.totalBridgeBytes) throw new BridgeError("BRIDGE_LIMIT", "Aggregate bridge bytes exceeded.")
          const plain = JSON.parse(text) as Record<string, unknown>
          bridge.validateInput?.(plain)
          const record: CallRecord = { id: `${executionId}:${++sequence}`, server: bridge.server, tool: bridge.tool, ms: 0, ok: false, status: "queued" }
          calls.push(record); queue.push({ bridge, args: plain, record, settle }); updated(record); queueMicrotask(pump)
        } catch (error) {
          const message = (error instanceof Error ? error.message : String(error)).slice(0, 500)
          diagnostics.push({ code: error instanceof BridgeError ? error.code : "SCHEMA_VALIDATION", message })
          queueMicrotask(() => settle(false, message))
        }
        return deferred.handle
      }
      const servers = new Map<string, QuickJSHandle>()
      const sdk = context.newObject(); owned.push(sdk)
      const catalog = new Map<string, Bridge>()
      for (const bridge of input.bridges) {
        const server = identifier(bridge.server), name = identifier(bridge.tool)
        let object = servers.get(server)
        if (!object) { object = context.newObject(); owned.push(object); servers.set(server, object); context.setProp(context.global, server, object); context.setProp(sdk, server, object) }
        const fn = context.newFunction(name, arg => invoke(bridge, arg)); context.setProp(object, name, fn); fn.dispose()
        catalog.set(`${server}.${name}`, bridge)
      }
      const discovery = (name: string, fn: (args: any) => unknown) => {
        const handle = context.newFunction(name, arg => {
          try {
            if (++sequence > limits.calls * 2) throw new BridgeError("DISCOVERY_LIMIT", "Discovery budget exceeded.")
            const args = arg ? context.dump(arg) : undefined
            jsonValue(args, limits.argumentBytes, limits.jsonDepth)
            return toVm(fn(args))
          } catch (error) { return { error: context.newError((error instanceof Error ? error.message : String(error)).slice(0, 500)) } }
        }); context.setProp(sdk, name, handle); handle.dispose()
      }
      discovery("search", args => {
        const query = typeof args?.query === "string" ? args.query.toLowerCase().slice(0, 200) : ""
        return [...catalog].filter(([name, b]) => `${name} ${b.description ?? ""}`.toLowerCase().includes(query)).slice(0, 20).map(([name, b]) => ({ name, description: (b.description ?? "").slice(0, 300) }))
      })
      discovery("describe", args => {
        const bridge = catalog.get(args?.name)
        if (!bridge) throw new BridgeError("UNKNOWN_TOOL", "Unknown tool. Use functions.search({query}) for authorized names.")
        return { name: args.name, inputSchema: bridge.inputSchema ?? null, outputSchema: bridge.outputSchema ?? null, description: bridge.description ?? "" }
      })
      const generic = context.newFunction("call", arg => {
        try {
          const args = arg ? context.dump(arg) : undefined
          const bridge = catalog.get(args?.name)
          if (!bridge) throw new BridgeError("UNKNOWN_TOOL", "Unknown tool. Use functions.search({query}) for authorized names.")
          const value = toVm(args.arguments)
          try { return invoke(bridge, value) } finally { if (value !== context.undefined) value.dispose() }
        } catch (error) { return { error: context.newError((error instanceof Error ? error.message : String(error)).slice(0, 500)) } }
      }); context.setProp(sdk, "call", generic); generic.dispose(); context.setProp(context.global, "functions", sdk)
      const evaluated = context.evalCode(`globalThis.__mcpScriptMain = async function () {\n${input.js}\n};\nglobalThis.__mcpScriptMain();`, "mcp-script.js", { type: "global" })
      if (evaluated.error) { const message = errorText(context, evaluated.error); evaluated.error.dispose(); stop(message); return finish(false, "", message) }
      const main = evaluated.value; owned.push(main)
      let outcome: Awaited<ReturnType<QuickJSContext["resolvePromise"]>> | undefined
      void context.resolvePromise(main).then(value => { outcome = value; guestDone = true; notify() })
      jobs()
      watchdog = setInterval(() => { check(); notify() }, 25)
      while (!outcome && !stopped) await new Promise<void>(resolve => { wake = resolve })
      // A returned guest cannot silently abandon already submitted calls. Drain them under the same limits.
      while ((running || queue.length) && !stopped) await new Promise<void>(resolve => { wake = resolve; queueMicrotask(pump) })
      if (stopped) { if (outcome) (outcome.error ?? outcome.value)?.dispose(); return finish(false, "", stopped) }
      if (!outcome) return finish(false, "", "The script did not settle.")
      if (outcome.error) { const message = errorText(context, outcome.error); outcome.error.dispose(); return finish(false, "", message) }
      let value: unknown
      try { value = context.dump(outcome.value) } finally { outcome.value.dispose() }
      return finish(true, capResult(value, limits.resultBytes))
    } catch (error) {
      const message = (error instanceof Error ? error.message : String(error)).slice(0, 500)
      diagnostics.push({ code: error instanceof BridgeError ? error.code : "EXECUTION_ERROR", message })
      stop(message); return finish(false, "", message)
    } finally {
      clearInterval(watchdog); input.abort?.removeEventListener("abort", abort)
      disposed = true; controller.abort("Guest execution closed.")
      for (const deferred of deferreds) { try { deferred.dispose() } catch {} }
      for (const handle of owned) { try { if (handle.alive) handle.dispose() } catch {} }
      try { vm?.dispose(); runtime?.dispose() } catch { modulePromise = undefined }
    }
  }

  function errorText(vm: QuickJSContext, handle: QuickJSHandle): string {
    try {
      const dumped = vm.dump(handle) as unknown
      if (dumped && typeof dumped === "object" && "message" in dumped) {
        const d = dumped as { name?: string; message?: string }
        return `${d.name ?? "Error"}: ${d.message ?? ""}`
      }
      return String(dumped)
    } catch {
      return "Error"
    }
  }

  /** Preserve legacy small text. Oversized results become a valid JSON envelope, never broken JSON. */
  export function capResult(value: unknown, max: number = LIMITS.resultBytes): string {
    const text = value === undefined ? "" : typeof value === "string" ? value : jsonValue(value, LIMITS.totalBridgeBytes)
    if (bytes(text) <= max) return text
    const envelope = (preview: string) => JSON.stringify({ truncated: true, originalBytes: bytes(text), preview })
    if (bytes(envelope("")) > max) return max >= 2 ? "{}" : "0"
    let low = 0, high = text.length
    while (low < high) { const mid = Math.ceil((low + high) / 2); if (bytes(envelope(text.slice(0, mid))) <= max) low = mid; else high = mid - 1 }
    return envelope(text.slice(0, low).replace(/[\uD800-\uDBFF]$/, ""))
  }
}
