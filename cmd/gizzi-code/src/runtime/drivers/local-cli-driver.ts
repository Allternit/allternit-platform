/**
 * LocalCliDriver — executes agent tasks against a CLI installed on the same host.
 *
 * This driver aligns with the production Multica Go implementation: every adapter
 * declares its binary/argv specifics and delegates to a shared protocol runner.
 * All agent CLIs are spawned per-task; there is no warm-process pool.
 *
 * Supported protocols:
 *   • stream-json   — Claude dialect NDJSON over stdio.
 *   • acp           — Agent Client Protocol JSON-RPC over stdio.
 *   • codex-app-server — OpenAI Codex JSON-RPC app-server over stdio.
 *   • one-shot-json — single-shot CLI whose stdout is parsed as JSON.
 *   • one-shot-text — single-shot CLI whose stdout is treated as plain text.
 *
 * It is the single place where a CLI is actually spawned; the rest of the
 * codebase (LanguageModelV2 wrapper, remote runtime proxy, etc.) delegates here.
 */

import type {
  AgentEvent,
  AgentTask,
  CliToolApproval,
  CliToolVerdict,
  ExecutionLog,
  RuntimeDriver,
  TaskHandle,
} from "@/runtime/runtime-driver"
import { claudeToolDecision, deniedMessage } from "@/runtime/bots/bot-turn"
import { stepVerdict } from "@/runtime/drivers/step-limits"
import { codexDeveloperInstructions, cliTurnMessage, channelSystemPrompt, systemLayerPath, toolCallsBrokered, effectiveToolGovernance, codexApprovalParams, acpCanLoadSession, acpMcpServers, claudePermissionFlags, claudeDisallowedTools, claudeSessionFlags, codexPlanParams, codexThreadRequest, opencodeResumeFlags, qwenResumeFlags, vendorSessionIdFromEvent, codexMcpConfig, withInstructions, claudeContextArgv } from "@/runtime/drivers/cli-session-flags"
import { ContextBreakdown } from "@/runtime/session/context-breakdown"
import { ContextBreakdownStore } from "@/runtime/session/context-breakdown-store"
import { CodexContext } from "@/runtime/session/codex-context"
import { QwenContext } from "@/runtime/session/qwen-context"
import { BrainRelay } from "@/runtime/session/brain-relay"
import { attachmentsToAcpContent } from "./attachments"
import { RuntimeService, RuntimeNotFoundError, type RegisteredRuntime } from "@/runtime/runtime-service"
import { ExecutionLogService } from "@/runtime/execution-log"
import { Log } from "@/shared/util/log"
import { PROVIDER_ENV_KEYS } from "@/runtime/runtime-discovery"
import { findSubprocessSpec, headlessArgv, retiredModelId } from "@/runtime/providers/discovery/subprocess"
import { currentCliPath } from "@/runtime/providers/discovery/subprocess"
import {
  ClientSideConnection,
  ndJsonStream,
  PROTOCOL_VERSION,
} from "@agentclientprotocol/sdk"
import { spawn as nodeSpawn } from "node:child_process"
import os from "node:os"
import path from "node:path"
import { Readable, Writable } from "node:stream"
import { CliBackgroundTasks } from "@/runtime/session/cli-background-tasks"
import { isolateAccounts } from "./subscriptions"
import { CliAccounts } from "@/runtime/drivers/cli-accounts"
import { ProcessRegistry } from "@/runtime/process-registry"
import { acpGateDecision } from "@/runtime/drivers/acp-gate"
import { PermissionNext } from "@/runtime/tools/guard/permission/next"
import { mergeSources, sourcesFromClaudeCodeToolResult, todosFromNativePlan, toSource, type ResponseSource } from "@/runtime/session/response-parts"
import { claudeAgentsFlags, exportCodexAgents } from "@/runtime/agents/brain-export"

const log = Log.create({ service: "local-cli-driver" })

/**
 * Coarse permission mapping for CLI-internal (ACP) tool calls. The CLI
 * executes the tool itself; gizzi's gate decides from the tool's kind/title
 * using the same permission vocabulary as gizzi's own tools, so session
 * modes behave identically for every provider:
 *   plan      → deny anything not read-only
 *   acceptEdits → allow read + edit classes
 *   default   → permission.asked, block until the user replies
 *
 * Exported for unit tests.
 */
/** ACP agents (kimi-cli) often return a successful empty prompt on quota/auth
 *  403s instead of throwing. Treat those stderr signatures as fatal so the
 *  cowork SSE cannot report status:complete with 0 tokens. */
export function acpStderrLooksFatal(tail: string): boolean {
  if (!tail) return false
  return /provider\.auth_error|You've reached your (?:monthly|5-hour) usage limit|401 Unauthorized|403 .*(?:quota|usage limit|auth)/i.test(
    tail,
  )
}

export function acpPermissionFor(tool: { kind?: unknown; title?: unknown }): {
  permission: string
  pattern: string
} {
  const kind = String(tool.kind ?? "")
  const title = String(tool.title ?? "")
  const s = `${kind} ${title}`.toLowerCase()
  if (/\b(read|view|grep|glob|list|cat|find|search|ls)\b/.test(s) && !/write|edit|create|delete/.test(s)) {
    return { permission: "read", pattern: title || kind || "*" }
  }
  if (/(edit|write|patch|create|delete|update|mkdir|rename|move)/.test(s)) {
    return { permission: "edit", pattern: title || kind || "*" }
  }
  if (/(bash|shell|command|exec|terminal|npm|pip|curl|git)/.test(s)) {
    return { permission: "bash", pattern: title || kind || "*" }
  }
  return { permission: "bash", pattern: title || kind || "*" }
}

export class LocalCliDriver implements RuntimeDriver {
  private readonly runtimeId: string
  private readonly cliName: string
  private readonly abortedTasks = new Set<string>()
  private readonly tasks = new Map<string, AgentTask>()
  private runtimeCache?: RegisteredRuntime
  private currentTaskId?: string
  private currentProc?: ReturnType<typeof Bun.spawn> | ReturnType<typeof nodeSpawn>

  constructor(runtimeId: string, cliName: string) {
    this.runtimeId = runtimeId
    this.cliName = cliName
  }

  // ---------------------------------------------------------------------------
  // RuntimeDriver implementation
  // ---------------------------------------------------------------------------

  async assign(task: AgentTask): Promise<TaskHandle> {
    const handle: TaskHandle = {
      taskId: task.taskId || generateTaskId(),
      runtimeId: this.runtimeId,
      cliName: this.cliName,
    }

    this.tasks.set(handle.taskId, task)

    await ExecutionLogService.create(handle)
    await ExecutionLogService.appendEvent(handle.taskId, {
      type: "status",
      status: "queued",
    })

    log.info("task assigned", { taskId: handle.taskId, cli: this.cliName })
    return handle
  }

  async *stream(handle: TaskHandle): AsyncIterable<AgentEvent> {
    if (this.abortedTasks.has(handle.taskId)) {
      this.abortedTasks.delete(handle.taskId)
      const ev = { type: "status", status: "cancelled" } as AgentEvent
      yield ev
      await this.logEvent(handle.taskId, ev)
      return
    }

    const runtime = await this.getRuntime()
    const cli = runtime.agentClis.find((c) => c.name === this.cliName)
    if (!cli) {
      throw new Error(`CLI ${this.cliName} not found on runtime ${this.runtimeId}`)
    }

    const task = this.tasks.get(handle.taskId)
    const prompt = task?.prompt ?? ""

    yield { type: "status", status: "running" }
    await this.logEvent(handle.taskId, { type: "status", status: "running" })

    if (task?.stepLimits && this.cliName !== "claude-cli") {
      throw new Error(`${this.cliName} can't be limited to what a step of a task may use. Pick another brain for it.`)
    }
    // The launcher can disappear mid-session (a CLI auto-update); find it again.
    const cliPath = await currentCliPath(this.cliName, cli.path)
    if (cliPath !== cli.path) {
      log.info("cli path moved", { cli: this.cliName, from: cli.path, to: cliPath })
      cli.path = cliPath
    }
    // The path is one argv element (it may contain spaces, e.g. a custom tool).
    const baseCmd = [cliPath, ...parseCmd(this.specArgs())]
    const adapter = resolveAdapter(this.cliName)
    // Allternit's layer is only ever appended (registry systemLayer.via):
    // through the CLI's own append channel, or leading the message when it
    // has none. The runtime's own system prompt stays.
    const message = cliTurnMessage(prompt, task?.systemPrompt, this.cliName, adapter.mode)
    const channelPrompt = channelSystemPrompt(task?.systemPrompt, this.cliName, adapter.mode)
    if (task?.approveTool && !toolCallsBrokered(this.cliName, adapter.mode)) {
      // No permission channel: the caller cannot be asked; say so once per turn.
      log.warn("cli has no permission channel; its tools are not brokered", { cli: this.cliName, mode: adapter.mode })
    }

    if (task?.attachments && task.attachments.length > 0 && !adapter.supportsAttachments) {
      throw new Error(
        `CLI "${this.cliName}" does not support task attachments in its current adapter mode (${adapter.mode}).`,
      )
    }

    const argvCtx = {
      cwd: task?.cwd,
      taskId: handle.taskId,
      systemPrompt: channelPrompt,
      mcp: task?.mcp,
      vendorSessionId: task?.vendorSessionId,
      bot: task?.bot,
      blockedTools: task?.blockedTools,
      stepLimits: task?.stepLimits,
      plan: task?.plan,
      toolsOff: task?.toolsOff,
      subagents: task?.subagents,
      model: task?.model,
      effort: task?.effort,
      approval: task?.approveTool ? { mode: task.permissionMode ?? "default" } : undefined,
    }
    const governance = effectiveToolGovernance(this.cliName, adapter.mode, argvCtx)
    log.info("effective tool governance", { cli: this.cliName, mode: adapter.mode, ...governance })
    if (task?.mcp && (governance.policy === "autonomous" || governance.policy === "unbrokered")) {
      log.warn("composition governs session-broker calls only; vendor native effects use their own policy", {
        cli: this.cliName, policy: governance.policy,
      })
    }
    const argv = adapter.buildArgv(baseCmd, message, argvCtx)

    // CLIs whose records lack what they send: their provider calls pass through BrainRelay.
    const relay = task?.sessionID && adapter.relayEnv ? adapter.relayEnv(task.sessionID) : undefined
    const baseEnv = adapter.env || relay ? { ...adapter.env, ...relay, ...task?.env } : task?.env
    // The account this turn runs on (thread pick, request, bot, user default). One that
    // can't be used throws here, before anything is spawned: never another login.
    const { env: accountEnv } = await CliAccounts.resolve(this.cliName, {
      sessionID: task?.sessionID,
      requested: task?.cliAccountId,
      bot: task?.bot?.cliAccountId,
    })
    const env = accountEnv ? { ...baseEnv, ...accountEnv } : baseEnv

    let failed = false
    try {
      if (adapter.mode === "stream-json") {
        for await (const event of this.runStreamJson(handle, argv, {
          prompt: message,
          promptOnStdin: adapter.promptOnStdin ?? false,
          endsWithResult: adapter.endsWithResult ?? false,
          cwd: task?.cwd,
          env: env,
          bot: task?.bot,
          stepLimits: task?.stepLimits,
          sessionID: task?.sessionID,
          bridgeName: task?.mcp?.name,
          approveTool: task?.approveTool,
        })) {
          if (event.type === "error" || (event.type === "finish" && event.finishReason === "error")) failed = true
          yield event
        }
        if (failed) {
          const failedEv = { type: "status", status: "failed" } as AgentEvent
          yield failedEv
          await this.logEvent(handle.taskId, failedEv)
        }
      } else if (adapter.mode === "openclaw-json") {
        yield* this.runOpenclawJson(handle, argv, message, task?.cwd, env)
      } else if (adapter.mode === "acp") {
        if (adapter.printFallbackArgv) {
          // Print mode has no system-prompt channel: fold the instructions into the message.
          const printMessage = cliTurnMessage(prompt, task?.systemPrompt, this.cliName, "one-shot-text")
          yield* this.runAcpWithPrintFallback(
            handle,
            argv,
            adapter.printFallbackArgv(baseCmd, printMessage, argvCtx),
            task?.cwd,
            env,
            adapter.acpModelConfig,
          )
        } else {
          yield* this.runAcp(handle, argv, task?.cwd, env, adapter.acpModelConfig)
        }
      } else if (adapter.mode === "codex-app-server") {
        for await (const event of this.runCodexAppServer(handle, argv, message, task?.cwd, channelPrompt, env, sessionModel(task?.model, this.cliName))) {
          if (event.type === "error" || (event.type === "finish" && event.finishReason === "error")) failed = true
          yield event
        }
        if (failed) {
          const failedEv = { type: "status", status: "failed" } as AgentEvent
          yield failedEv
          await this.logEvent(handle.taskId, failedEv)
        }
      } else if (adapter.mode === "one-shot-json") {
        yield* this.runOneShotJson(handle, argv, { cwd: task?.cwd, env: env })
      } else if (adapter.mode === "one-shot-text") {
        yield* this.runOneShotText(handle, argv, { cwd: task?.cwd, env: env })
      } else {
        throw new Error(`CLI ${this.cliName} has an unsupported local-driver mode`)
      }
    } catch (err) {
      failed = true
      const errorEv = { type: "error", error: err } as AgentEvent
      yield errorEv
      await this.logEvent(handle.taskId, errorEv)
      const failedEv = { type: "status", status: "failed" } as AgentEvent
      yield failedEv
      await this.logEvent(handle.taskId, failedEv)
    }

    if (!failed) {
      const completedEv = { type: "status", status: "completed" } as AgentEvent
      yield completedEv
      await this.logEvent(handle.taskId, completedEv)
    }
  }

  async abort(handle: TaskHandle): Promise<void> {
    if (this.isCurrentTask(handle.taskId) && this.currentProc) {
      try {
        this.currentProc.kill()
      } catch (err) {
        log.warn("failed to kill current subprocess", { error: err, taskId: handle.taskId })
      }
    }
    this.abortedTasks.add(handle.taskId)
    await ExecutionLogService.appendEvent(handle.taskId, {
      type: "status",
      status: "cancelled",
    })
  }

  async inspect(handle: TaskHandle): Promise<ExecutionLog> {
    const logEntry = await ExecutionLogService.get(handle.taskId)
    if (!logEntry) {
      throw new Error(`No execution log found for task ${handle.taskId}`)
    }
    return logEntry
  }

  // ---------------------------------------------------------------------------
  // Internal helpers
  // ---------------------------------------------------------------------------

  private async logEvent(taskId: string, event: AgentEvent): Promise<void> {
    try {
      await ExecutionLogService.appendEvent(taskId, event)
    } catch (err) {
      log.warn("failed to append execution log event", { error: err, taskId, eventType: event.type })
    }
  }

  private isCurrentTask(taskId: string): boolean {
    return this.currentTaskId === taskId
  }

  private async getRuntime(): Promise<RegisteredRuntime> {
    if (this.runtimeCache) return this.runtimeCache
    const runtime = await RuntimeService.get(this.runtimeId)
    if (!runtime) throw new RuntimeNotFoundError({ runtimeId: this.runtimeId })
    this.runtimeCache = runtime
    return runtime
  }

  /**
   * Legacy spec template tail. Adapters now fully own argv construction, so this
   * returns an empty string for all migrated providers. It is kept only so the
   * driver can reconstruct a `[path, ...tail]` base command for adapters that
   * still want to inspect the resolved CLI path.
   */
  private specArgs(): string {
    return ""
  }

  private resetCurrentTask(): void {
    this.currentTaskId = undefined
    this.currentProc = undefined
  }

  private async *runOneShotJson(
    handle: TaskHandle,
    argv: string[],
    options: { cwd?: string; env?: Record<string, string> },
  ): AsyncIterable<AgentEvent> {
    log.info("spawning one-shot json subprocess", { taskId: handle.taskId, argv: argv.join(" ") })

    const stderrTail = new StderrTail()
    const proc = Bun.spawn(argv, {
      stdin: "ignore",
      stdout: "pipe",
      stderr: "pipe",
      cwd: options.cwd,
      env: mergeEnv(process.env, options.env),
    })
    this.currentProc = proc
    this.currentTaskId = handle.taskId
    ProcessRegistry.track(proc, { label: `cli:${this.cliName}:json` })

    // Capture a bounded stderr tail for diagnostics without blocking exit handling.
    ;(async () => {
      try {
        for await (const chunk of readStreamChunks(proc.stderr)) {
          stderrTail.append(Buffer.from(chunk))
        }
      } catch {
        // Stderr stream closed early; the tail is best-effort diagnostics.
      }
    })()

    try {
      const [stdout, exitCode] = await Promise.all([readText(proc.stdout), proc.exited])

      if (this.abortedTasks.has(handle.taskId)) {
        this.abortedTasks.delete(handle.taskId)
        const ev = { type: "status", status: "cancelled" } as AgentEvent
        yield ev
        await this.logEvent(handle.taskId, ev)
        return
      }

      if (exitCode !== 0) {
        const detail =
          stderrTail.tail() || stdout.trim() || `subprocess exited with code ${exitCode}`
        const errorEv = { type: "error", error: new Error(detail) } as AgentEvent
        yield errorEv
        await this.logEvent(handle.taskId, errorEv)
        const finishEv = { type: "finish", finishReason: "error", usage: zeroUsage() } as AgentEvent
        yield finishEv
        await this.logEvent(handle.taskId, finishEv)
        return
      }

      const text = extractOneShotOutput(stdout.trim())
      if (text) {
        const deltaEv = { type: "text_delta", delta: text } as AgentEvent
        yield deltaEv
        await this.logEvent(handle.taskId, deltaEv)
      }

      const finishEv = { type: "finish", finishReason: "stop", usage: zeroUsage() } as AgentEvent
      yield finishEv
      await this.logEvent(handle.taskId, finishEv)
    } catch (err) {
      log.error("one-shot json request failed", { error: err, taskId: handle.taskId })
      const errorEv = { type: "error", error: err } as AgentEvent
      yield errorEv
      await this.logEvent(handle.taskId, errorEv)
      const finishEv = { type: "finish", finishReason: "error", usage: zeroUsage() } as AgentEvent
      yield finishEv
      await this.logEvent(handle.taskId, finishEv)
    } finally {
      terminateProcessTree(proc)
      this.resetCurrentTask()
    }
  }

  private async *runOneShotText(
    handle: TaskHandle,
    argv: string[],
    options: { cwd?: string; env?: Record<string, string> },
  ): AsyncIterable<AgentEvent> {
    log.info("spawning one-shot text subprocess", { taskId: handle.taskId, argv: argv.join(" ") })

    const stderrTail = new StderrTail()
    const proc = Bun.spawn(argv, {
      stdin: "ignore",
      stdout: "pipe",
      stderr: "pipe",
      cwd: options.cwd,
      env: mergeEnv(process.env, options.env),
    })
    this.currentProc = proc
    this.currentTaskId = handle.taskId
    ProcessRegistry.track(proc, { label: `cli:${this.cliName}:text` })

    ;(async () => {
      try {
        for await (const chunk of readStreamChunks(proc.stderr)) {
          stderrTail.append(Buffer.from(chunk))
        }
      } catch {
        // Stderr stream closed early; the tail is best-effort diagnostics.
      }
    })()

    try {
      const [stdout, exitCode] = await Promise.all([readText(proc.stdout), proc.exited])

      if (this.abortedTasks.has(handle.taskId)) {
        this.abortedTasks.delete(handle.taskId)
        const ev = { type: "status", status: "cancelled" } as AgentEvent
        yield ev
        await this.logEvent(handle.taskId, ev)
        return
      }

      if (exitCode !== 0) {
        const detail =
          stderrTail.tail() || stdout.trim() || `subprocess exited with code ${exitCode}`
        const errorEv = { type: "error", error: new Error(detail) } as AgentEvent
        yield errorEv
        await this.logEvent(handle.taskId, errorEv)
        const finishEv = { type: "finish", finishReason: "error", usage: zeroUsage() } as AgentEvent
        yield finishEv
        await this.logEvent(handle.taskId, finishEv)
        return
      }

      const text = stdout.trim()
      if (text) {
        const deltaEv = { type: "text_delta", delta: text } as AgentEvent
        yield deltaEv
        await this.logEvent(handle.taskId, deltaEv)
      }

      const finishEv = { type: "finish", finishReason: "stop", usage: zeroUsage() } as AgentEvent
      yield finishEv
      await this.logEvent(handle.taskId, finishEv)
    } catch (err) {
      log.error("one-shot text request failed", { error: err, taskId: handle.taskId })
      const errorEv = { type: "error", error: err } as AgentEvent
      yield errorEv
      await this.logEvent(handle.taskId, errorEv)
      const finishEv = { type: "finish", finishReason: "error", usage: zeroUsage() } as AgentEvent
      yield finishEv
      await this.logEvent(handle.taskId, finishEv)
    } finally {
      terminateProcessTree(proc)
      this.resetCurrentTask()
    }
  }

  // ---------------------------------------------------------------------------
  // Stream-json execution (Claude dialect)
  // ---------------------------------------------------------------------------

  private async *runStreamJson(
    handle: TaskHandle,
    argv: string[],
    options: {
      prompt: string
      promptOnStdin: boolean
      /** The CLI always closes a turn with a `result` event (Claude dialect). */
      endsWithResult: boolean
      cwd?: string
      env?: Record<string, string>
      /** A bot turn: tool permission requests follow the bot's policy. */
      bot?: AgentTask["bot"]
      /** A step of a task: its rules answer, not a person. */
      stepLimits?: AgentTask["stepLimits"]
      sessionID?: string
      bridgeName?: string
      /** The caller asks its own user (AgentTask.approveTool). */
      approveTool?: AgentTask["approveTool"]
    },
  ): AsyncIterable<AgentEvent> {
    let lastVendorId: string | undefined
    let lastCallUsage: ClaudeCallUsage | undefined
    log.info("spawning stream-json subprocess", {
      taskId: handle.taskId,
      argv: argv.join(" "),
      cwd: options.cwd,
    })

    const stderrTail = new StderrTail()
    const proc = Bun.spawn(argv, {
      stdin: "pipe",
      stdout: "pipe",
      stderr: "pipe",
      cwd: options.cwd,
      env: mergeEnv(process.env, options.env),
    })
    this.currentProc = proc
    this.currentTaskId = handle.taskId
    ProcessRegistry.track(proc, { label: `cli:${this.cliName}:stream-json` })

    // Capture a bounded stderr tail for diagnostics.
    ;(async () => {
      try {
        for await (const chunk of readStreamChunks(proc.stderr)) {
          stderrTail.append(Buffer.from(chunk))
        }
      } catch {
        // Stderr stream closed early; the tail is best-effort diagnostics.
      }
    })()

    const stdin = proc.stdin
    try {
      if (options.promptOnStdin) {
        await stdin.write(options.prompt + "\n")
        await stdin.end()
      } else {
        // Claude/CodeBuddy expect the prompt as NDJSON and may send
        // control_request frames mid-run; keep stdin open for responses.
        await stdin.write(claudeStreamJsonInput(options.prompt))
      }
    } catch {
      // stdin may already be closed by the agent.
    }

    let retained = false
    const lines = readLines(proc.stdout)
    const stops = new Map<
      string,
      { resolve: () => void; reject: (error: Error) => void; timer: ReturnType<typeof setTimeout> }
    >()
    let requestSeq = 0
    const background: CliBackgroundTasks | undefined =
      this.cliName === "claude-cli" && options.sessionID
        ? new CliBackgroundTasks(
            options.sessionID,
            (taskID) =>
              new Promise<void>((resolve, reject) => {
                const requestID = `gizzi-stop-${++requestSeq}`
                const timer = setTimeout(() => {
                  stops.delete(requestID)
                  reject(new Error("CLI did not acknowledge stopping the task"))
                  if (!background?.active) terminateProcessTree(proc)
                }, 5000)
                stops.set(requestID, { resolve, reject, timer })
                Promise.resolve()
                  .then(() =>
                    stdin.write(
                      JSON.stringify({
                        type: "control_request",
                        request_id: requestID,
                        request: { subtype: "stop_task", task_id: taskID },
                      }) + "\n",
                    ),
                  )
                  .catch((error) => {
                    clearTimeout(timer)
                    stops.delete(requestID)
                    reject(error)
                  })
              }),
          )
        : undefined
    const observe = async (evt: Record<string, any>) => {
      if (!evt || typeof evt !== "object") return
      if (evt.type === "control_request") {
        const requestId = String(evt.request_id ?? "")
        const input = evt.request?.input as Record<string, unknown> | undefined
        if (requestId && options.stepLimits) {
          const toolName = String(evt.request?.tool_name ?? "")
          const where = { cwd: options.cwd, bridge: options.bridgeName }
          const verdict =
            evt.request?.subtype === "can_use_tool"
              ? stepVerdict(options.stepLimits, toolName, input, where)
              : { allow: false as const, message: "A step of a task can't do that." }
          // The bot's own block list and tool list still hold.
          const blocked = verdict.allow && options.bot && claudeToolDecision(options.bot, toolName, options.bridgeName, input) === "deny"
          if (verdict.allow && !blocked) writeControlResponse(stdin, requestId, input)
          else writeControlDeny(stdin, requestId, verdict.allow === false ? verdict.message : deniedMessage(options.bot!, toolName, input))
          return
        }
        if (requestId && options.bot && evt.request?.subtype === "can_use_tool") {
          // A restricted bot's CLI asks before any tool outside its
          // allowlist (--permission-prompt-tool stdio): refuse it, or
          // route it to the app's approval flow.
          const toolName = String(evt.request?.tool_name ?? "")
          const verdict = await botToolVerdict(options.bot, toolName, input, options.sessionID, options.bridgeName)
          log.info("bot tool decision", {
            taskId: handle.taskId,
            bot: options.bot.id,
            tool: toolName,
            allow: verdict.allow,
          })
          if (verdict.allow) writeControlResponse(stdin, requestId, input)
          else writeControlDeny(stdin, requestId, "message" in verdict ? verdict.message : `${toolName} was refused.`)
          return
        }
        if (requestId && options.approveTool && evt.request?.subtype === "can_use_tool") {
          const toolName = String(evt.request?.tool_name ?? "")
          const verdict = await options
            .approveTool({ id: evt.request?.tool_use_id ? String(evt.request.tool_use_id) : undefined, name: toolName, input: input ?? {} })
            .catch((err): CliToolVerdict => ({ allow: false, message: err instanceof Error ? err.message : String(err) }))
          if (verdict.allow === true) writeControlResponse(stdin, requestId, verdict.input ?? input)
          else writeControlDeny(stdin, requestId, verdict.message)
          return
        }
        if (requestId) {
          writeControlResponse(stdin, requestId, input)
        }
        return
      }
      if (evt.type === "control_response") {
        const response = evt.response ?? {}
        const pending = stops.get(response.request_id)
        if (pending) {
          clearTimeout(pending.timer)
          stops.delete(response.request_id)
          if (response.subtype === "success") pending.resolve()
          else pending.reject(new Error(String(response.error ?? "CLI refused to stop the task")))
        }
      }
      await background?.observe(evt)
    }
    const cleanup = async () => {
      for (const pending of stops.values()) {
        clearTimeout(pending.timer)
        pending.reject(new Error("CLI connection closed"))
      }
      stops.clear()
      try {
        await background?.close()
      } finally {
        try {
          await stdin.end()
        } catch {
          /* already closed */
        }
        // Let the vendor persist its terminal task state before ending its
        // process; killing immediately can replay a stale stopped task on resume.
        if (retained) {
          let timer: ReturnType<typeof setTimeout> | undefined
          try {
            await Promise.race([proc.exited, new Promise<void>((resolve) => { timer = setTimeout(resolve, 2000) })])
          } finally {
            if (timer) clearTimeout(timer)
          }
        }
        terminateProcessTree(proc)
        await lines.return(undefined).catch(() => undefined)
      }
    }
    const retainBackground = () => {
      retained = true
      // Finish the foreground turn promptly, but keep the owning CLI alive
      // and continue consuming lifecycle/control messages until its tasks end.
      void (async () => {
        try {
          while (background?.active || stops.size > 0) {
            const item = await lines.next()
            if (item.done) break
            let evt: Record<string, any>
            try {
              evt = JSON.parse(item.value)
            } catch {
              continue
            }
            await observe(evt)
          }
        } catch (error) {
          log.warn("CLI background stream closed", { error })
        } finally {
          await cleanup()
        }
      })().catch((error) => log.warn("CLI background cleanup failed", { error }))
    }
    let finished = false
    const blocks = new StreamJsonBlocks()

    try {
      while (true) {
        const item = await lines.next()
        if (item.done) break
        const line = item.value
        if (this.abortedTasks.has(handle.taskId)) {
          this.abortedTasks.delete(handle.taskId)
          const ev = { type: "status", status: "cancelled" } as AgentEvent
          yield ev
          await this.logEvent(handle.taskId, ev)
          return
        }

        if (!line.trim()) continue

        let evt: StreamJsonEvent
        try { evt = JSON.parse(line) as StreamJsonEvent } catch { continue }
        // Storage/bridge failures must fail the turn, not masquerade as
        // malformed JSON and silently drop task visibility again.
        await observe(evt)
        try {
          if (evt.type === "system" && evt.subtype === "init") {
            noteSessionInfo(options.sessionID, this.cliName, {
              ...(evt.model ? { model: evt.model } : {}),
              ...(evt.cwd ? { cwd: evt.cwd } : {}),
              ...(evt.claude_code_version ? { version: evt.claude_code_version } : {}),
              ...(options.cwd && !evt.cwd ? { cwd: options.cwd } : {}),
            })
          }
          const vendorId = vendorSessionIdFromEvent(this.cliName, evt)
          if (vendorId && vendorId !== lastVendorId) {
            lastVendorId = vendorId
            noteSessionInfo(options.sessionID, this.cliName, { vendorSessionId: vendorId })
            const vEv = { type: "vendor_session", id: vendorId } as AgentEvent
            yield vEv
            await this.logEvent(handle.taskId, vEv)
          }

          // OpenCode / DevEco `run --format json`: their own event shape.
          if (this.cliName === "opencode" || this.cliName === "deveco") {
            const mapped = opencodeJsonEvents(evt as unknown as Record<string, unknown>)
            for (const ev of mapped) {
              if (ev.type === "finish") finished = true
              yield ev
              await this.logEvent(handle.taskId, ev)
            }
            if (finished) break
            continue
          }

          if (evt.type === "system") {
            if (evt.status) {
              const statusEv = { type: "status", status: "running" } as AgentEvent
              yield statusEv
              await this.logEvent(handle.taskId, statusEv)
            }
            continue
          }

          // --include-partial-messages: text and thinking as they're written.
          if (evt.type === "stream_event") {
            const live = blocks.streamEvent(evt.event)
            if (live) {
              const liveEv = { type: live.kind === "text" ? "text_delta" : "reasoning_delta", delta: live.delta } as AgentEvent
              yield liveEv
              await this.logEvent(handle.taskId, liveEv)
            }
            continue
          }

          if (evt.type === "assistant" && Array.isArray(evt.message?.content)) {
            if (evt.message?.usage) lastCallUsage = evt.message.usage
            const unsent = blocks.assistantParts(evt.message)
            for (const [idx, part] of evt.message.content.entries()) {
              if (!part || typeof part !== "object") continue
              if (part.type === "text" && typeof part.text === "string") {
                const delta = unsent[idx]
                if (delta) {
                  const deltaEv = { type: "text_delta", delta } as AgentEvent
                  yield deltaEv
                  await this.logEvent(handle.taskId, deltaEv)
                }
              } else if (part.type === "thinking" && typeof part.thinking === "string") {
                const delta = unsent[idx]
                if (delta) {
                  const reasoningEv = { type: "reasoning_delta", delta } as AgentEvent
                  yield reasoningEv
                  await this.logEvent(handle.taskId, reasoningEv)
                }
              } else if (part.type === "tool_use") {
                const toolCallEv = {
                  type: "tool_call",
                  id: String(part.id ?? `${handle.taskId}-tool-${idx}`),
                  name: String(part.name ?? "tool"),
                  arguments: part.input ?? {},
                } as AgentEvent
                yield toolCallEv
                await this.logEvent(handle.taskId, toolCallEv)
              }
            }
            continue
          }

          const userContent = streamJsonUserContent(evt)
          if (userContent) {
            for (const [idx, part] of userContent.entries()) {
              if (!part || typeof part !== "object") continue
              if (part.type === "tool_result") {
                // Claude Code puts the tool's structured result beside the
                // content (`tool_use_result`); WebSearch's carries the pages.
                const sources = userContent.length === 1 ? sourcesFromClaudeCodeToolResult(evt.tool_use_result) : []
                const toolResultEv = {
                  type: "tool_result",
                  id: String(part.tool_use_id ?? `${handle.taskId}-tool-${idx}`),
                  content: extractTextContent(part.content),
                  isError: Boolean(part.is_error),
                  ...(sources.length ? { sources } : {}),
                } as AgentEvent
                yield toolResultEv
                await this.logEvent(handle.taskId, toolResultEv)
              }
            }
            continue
          }

          if (evt.type === "control_request") continue

          if (evt.type === "result") {
            finished = true
            // Qwen Code's own /context on the session just run.
            if (this.cliName === "qwen-cli" && options.sessionID && lastVendorId && !evt.is_error) {
              refreshQwenContext({ argv, vendorSessionId: lastVendorId, sessionID: options.sessionID, cwd: options.cwd, env: options.env })
            }
            if (this.cliName === "claude-cli") {
              // What is in context now: the last request's prompt plus its
              // reply (result.usage sums every request of the turn).
              const size = claudeContextWindow(evt.modelUsage)
              if (lastCallUsage && size > 0) {
                const used =
                  (lastCallUsage.input_tokens ?? 0) +
                  (lastCallUsage.cache_read_input_tokens ?? 0) +
                  (lastCallUsage.cache_creation_input_tokens ?? 0) +
                  (lastCallUsage.output_tokens ?? 0)
                const contextEv = { type: "context", used, size } as AgentEvent
                yield contextEv
                await this.logEvent(handle.taskId, contextEv)
              }
              // Then Claude Code's own split of it, read in the background.
            }
            // Claude Code and its fork CodeBuddy: their own /context on the session.
            if ((this.cliName === "claude-cli" || this.cliName === "codebuddy") && options.sessionID && lastVendorId && !evt.is_error) {
              refreshClaudeContext({ argv, vendorSessionId: lastVendorId, sessionID: options.sessionID, providerID: this.cliName, cwd: options.cwd, env: options.env })
            }
            const usage = evt.usage ?? {}
            const finishEv = {
              type: "finish",
              finishReason: evt.is_error ? "error" : "stop",
              usage: {
                inputTokens: usage.input_tokens ?? 0,
                outputTokens: usage.output_tokens ?? 0,
                totalTokens: (usage.input_tokens ?? 0) + (usage.output_tokens ?? 0),
              },
            } as AgentEvent
            if (background?.active) retainBackground()
            yield finishEv
            await this.logEvent(handle.taskId, finishEv)
            break
          }
        } catch {
          // malformed JSON — skip
        }
      }

      if (!finished) {
        // stdout closed without the turn's `result`: the CLI died or was
        // stopped mid-turn (seen live: the Desktop app quitting killed two
        // Claude turns mid-tool-call, and the half-finished turns — tool
        // calls, no answer — were reported as complete replies).
        const exitCode = await Promise.race([
          proc.exited.then(() => proc.exitCode),
          new Promise<null>((resolve) => setTimeout(() => resolve(null), 3000)),
        ])
        const cutShort = streamJsonCutShort({
          cliName: this.cliName,
          endsWithResult: options.endsWithResult,
          exitCode,
          signalCode: proc.signalCode ?? null,
          stderr: stderrTail.tail(),
        })
        if (cutShort) {
          log.warn("stream-json turn ended without a result", { taskId: handle.taskId, exitCode, signal: proc.signalCode })
          const errorEv = { type: "error", error: new Error(cutShort) } as AgentEvent
          yield errorEv
          await this.logEvent(handle.taskId, errorEv)
        }
        const finishEv = { type: "finish", finishReason: cutShort ? "error" : "stop", usage: zeroUsage() } as AgentEvent
        yield finishEv
        await this.logEvent(handle.taskId, finishEv)
      }
    } catch (err) {
      log.error("stream-json request failed", { error: err, taskId: handle.taskId })
      const detail = stderrTail.tail() || (err instanceof Error ? err.message : String(err))
      const errorEv = { type: "error", error: new Error(detail) } as AgentEvent
      yield errorEv
      await this.logEvent(handle.taskId, errorEv)
      const finishEv = { type: "finish", finishReason: "error", usage: zeroUsage() } as AgentEvent
      yield finishEv
      await this.logEvent(handle.taskId, finishEv)
    } finally {
      if (!retained) await cleanup()
      this.resetCurrentTask()
    }
  }

  // ---------------------------------------------------------------------------
  // OpenClaw simplified NDJSON / final-blob runner
  // ---------------------------------------------------------------------------

  private async *runOpenclawJson(
    handle: TaskHandle,
    argv: string[],
    prompt: string,
    cwd?: string,
    env?: Record<string, string>,
  ): AsyncIterable<AgentEvent> {
    log.info("spawning openclaw subprocess", { taskId: handle.taskId, argv: argv.join(" "), cwd })

    const stderrTail = new StderrTail()
    const proc = Bun.spawn(argv, {
      stdin: "pipe",
      stdout: "pipe",
      stderr: "pipe",
      cwd,
      env: mergeEnv(process.env, env),
    })
    this.currentProc = proc
    this.currentTaskId = handle.taskId
    ProcessRegistry.track(proc, { label: `cli:${this.cliName}:openclaw` })

    ;(async () => {
      try {
        for await (const chunk of readStreamChunks(proc.stderr)) {
          stderrTail.append(Buffer.from(chunk))
        }
      } catch {
        // Stderr stream closed early; the tail is best-effort diagnostics.
      }
    })()

    const stdin = proc.stdin
    try {
      await stdin.write(prompt + "\n")
      await stdin.end()
    } catch {
      // stdin may already be closed by the agent.
    }

    let finished = false
    let stdoutBuf = ""

    try {
      for await (const line of readLines(proc.stdout)) {
        if (this.abortedTasks.has(handle.taskId)) {
          this.abortedTasks.delete(handle.taskId)
          const ev = { type: "status", status: "cancelled" } as AgentEvent
          yield ev
          await this.logEvent(handle.taskId, ev)
          return
        }

        stdoutBuf += line + "\n"
        if (!line.trim()) continue

        try {
          const evt = JSON.parse(line) as OpenclawEvent

          if (evt.type === "text" && typeof evt.text === "string") {
            const deltaEv = { type: "text_delta", delta: evt.text } as AgentEvent
            yield deltaEv
            await this.logEvent(handle.taskId, deltaEv)
          } else if (evt.type === "tool_use") {
            const toolCallEv = {
              type: "tool_call",
              id: String(evt.id ?? `${handle.taskId}-tool-use`),
              name: String(evt.name ?? "tool"),
              arguments: evt.input ?? {},
            } as AgentEvent
            yield toolCallEv
            await this.logEvent(handle.taskId, toolCallEv)
          } else if (evt.type === "tool_result") {
            const toolResultEv = {
              type: "tool_result",
              id: String(evt.id ?? `${handle.taskId}-tool-result`),
              content: typeof evt.content === "string" ? evt.content : extractTextContent(evt.content),
              isError: Boolean(evt.is_error),
            } as AgentEvent
            yield toolResultEv
            await this.logEvent(handle.taskId, toolResultEv)
          } else if (evt.type === "step_finish") {
            finished = true
            const usage = evt.usage ?? {}
            const finishEv = {
              type: "finish",
              finishReason: evt.is_error ? "error" : "stop",
              usage: {
                inputTokens: usage.input_tokens ?? 0,
                outputTokens: usage.output_tokens ?? 0,
                totalTokens: (usage.input_tokens ?? 0) + (usage.output_tokens ?? 0),
              },
            } as AgentEvent
            yield finishEv
            await this.logEvent(handle.taskId, finishEv)
            break
          } else if (evt.type === "error") {
            const detail = typeof evt.error === "string" ? evt.error : JSON.stringify(evt.error)
            const errorEv = { type: "error", error: new Error(detail) } as AgentEvent
            yield errorEv
            await this.logEvent(handle.taskId, errorEv)
          }
        } catch {
          // malformed JSON — could be the leading part of a final blob
        }
      }

      // If the CLI emitted a single final-result blob instead of NDJSON events,
      // parse the accumulated stdout now.
      if (!finished) {
        const result = parseOpenclawFinalBlob(stdoutBuf)
        if (result.text) {
          const deltaEv = { type: "text_delta", delta: result.text } as AgentEvent
          yield deltaEv
          await this.logEvent(handle.taskId, deltaEv)
        }
        const finishEv = {
          type: "finish",
          finishReason: "stop",
          usage: result.usage ?? zeroUsage(),
        } as AgentEvent
        yield finishEv
        await this.logEvent(handle.taskId, finishEv)
      }
    } catch (err) {
      log.error("openclaw request failed", { error: err, taskId: handle.taskId })
      const detail = stderrTail.tail() || (err instanceof Error ? err.message : String(err))
      const errorEv = { type: "error", error: new Error(detail) } as AgentEvent
      yield errorEv
      await this.logEvent(handle.taskId, errorEv)
      const finishEv = { type: "finish", finishReason: "error", usage: zeroUsage() } as AgentEvent
      yield finishEv
      await this.logEvent(handle.taskId, finishEv)
    } finally {
      terminateProcessTree(proc)
      this.resetCurrentTask()
    }
  }

  // ---------------------------------------------------------------------------
  // ACP stdio execution (JSON-RPC over stdio via @agentclientprotocol/sdk)
  // ---------------------------------------------------------------------------

  /**
   * ACP first, then the CLI's one-shot print mode when the ACP handshake
   * fails (initialize or session/new: agent too old, no `acp` subcommand,
   * sign-in missing). runAcp reports a handshake failure as an error event
   * with nothing before it. Once any real event has gone out (session id,
   * text, tool step, a wrong-model error) the turn stays on ACP.
   */
  private async *runAcpWithPrintFallback(
    handle: TaskHandle,
    acpArgv: string[],
    printArgv: string[],
    cwd: string | undefined,
    env: Record<string, string> | undefined,
    modelConfig: boolean | undefined,
  ): AsyncIterable<AgentEvent> {
    const held: AgentEvent[] = []
    let committed = false
    for await (const event of this.runAcp(handle, acpArgv, cwd, env, modelConfig)) {
      if (committed) {
        yield event
        continue
      }
      if (event.type === "error" || event.type === "finish") {
        held.push(event)
        continue
      }
      committed = true
      for (const h of held) yield h
      held.length = 0
      yield event
    }
    if (committed || held.length === 0) {
      for (const h of held) yield h
      return
    }
    const reason = held.find((e) => e.type === "error") as { error?: unknown } | undefined
    log.warn("acp handshake failed; falling back to print mode", {
      cli: this.cliName,
      error: reason?.error instanceof Error ? reason.error.message : String(reason?.error ?? ""),
    })
    yield* this.runOneShotText(handle, printArgv, { cwd, env })
  }

  private async *runAcp(
    handle: TaskHandle,
    argv: string[],
    cwd?: string,
    env?: Record<string, string>,
    modelConfig?: boolean,
  ): AsyncIterable<AgentEvent> {
    const task = this.tasks.get(handle.taskId)
    const taskCwd = cwd || task?.cwd || process.cwd()

    if (this.cliName === "qwenpaw") {
      argv = [...argv, "--workspace", taskCwd]
    }

    log.info("spawning acp subprocess", { taskId: handle.taskId, argv: argv.join(" "), cwd: taskCwd })

    const stderrTail = new StderrTail()
    const proc = nodeSpawn(argv[0], argv.slice(1), {
      stdio: ["pipe", "pipe", "pipe"],
      cwd: taskCwd,
      env: mergeEnv(process.env, env),
      detached: process.platform !== "win32",
    })
    this.currentProc = proc
    this.currentTaskId = handle.taskId
    ProcessRegistry.track(proc, { label: `cli:${this.cliName}:acp`, group: process.platform !== "win32" })

    proc.stderr?.on("data", (data: Buffer) => {
      stderrTail.append(data)
      log.warn("acp_agent_stderr", { taskId: handle.taskId, data: data.toString().slice(0, 500) })
    })

    const stream = ndJsonStream(
      Writable.toWeb(proc.stdin!) as WritableStream<Uint8Array>,
      Readable.toWeb(proc.stdout!) as unknown as ReadableStream<Uint8Array>,
    )

    const events: AgentEvent[] = []
    let done = false
    let notify = () => {}
    // Context-window info from ACP usage_update ({used, size}) — a fallback
    // hint only, never a source of billing-grade token counts.
    let contextUsage: { used: number; size: number } | undefined

    proc.on("exit", (code) => {
      if (code !== 0 && code !== null) {
        log.warn("acp_agent_exited", { taskId: handle.taskId, code })
      }
      done = true
      notify()
    })

    const pushEvent = (event: AgentEvent) => {
      events.push(event)
      notify()
    }

    const extractTextContent = (content: unknown): string => {
      if (!content) return ""
      if (typeof content === "string") return content
      if (typeof (content as { text?: unknown }).text === "string")
        return (content as { text: string }).text
      if (Array.isArray(content)) {
        return content
          .map((part: unknown) => {
            if (typeof part === "string") return part
            const p = part as Record<string, unknown>
            if (p?.type === "text") return String(p.text ?? "")
            if (p?.type === "diff") {
              return `\n--- ${String(p.path ?? "")}\n${String(p.oldText ?? "")}\n+++\n${String(p.newText ?? "")}`
            }
            if (p?.type === "terminal") return `[terminal ${String(p.terminalId ?? "")}]`
            if (p?.content) return extractTextContent(p.content)
            return ""
          })
          .join("")
      }
      const c = content as Record<string, unknown>
      if (typeof c.content === "string") return c.content
      return ""
    }

    const client = {
      sessionUpdate: async (params: unknown) => {
        if (this.abortedTasks.has(handle.taskId)) return
        const notification = params as { sessionId?: string; update?: Record<string, unknown> } | undefined
        const update = notification?.update
        if (!update || !update.sessionUpdate) return

        switch (update.sessionUpdate) {
          case "plan": {
            // ACP plan update: the agent's whole plan, every time.
            const todos = todosFromNativePlan(update)
            if (todos) pushEvent({ type: "plan", entries: todos })
            break
          }
          case "agent_message_chunk": {
            const text = extractTextContent(update.content)
            if (text) pushEvent({ type: "text_delta", delta: text })
            break
          }
          case "agent_thought_chunk": {
            const text = extractTextContent(update.content)
            if (text) pushEvent({ type: "reasoning_delta", delta: text })
            break
          }
          case "tool_call": {
            const toolCallId = String(update.toolCallId ?? "")
            if (!toolCallId) break
            pushEvent({ type: "tool_call", id: toolCallId, ...acpToolStep(update) })
            // Some agents report a tool already finished in its first update.
            const status = String(update.status ?? "")
            if (status === "completed" || status === "failed") {
              pushEvent({ type: "tool_result", id: toolCallId, content: extractTextContent(update.content), isError: status === "failed" })
            }
            break
          }
          case "tool_call_update": {
            const toolCallId = String(update.toolCallId ?? "")
            if (!toolCallId) break
            const status = String(update.status ?? "")
            if (status === "completed" || status === "failed") {
              pushEvent({
                type: "tool_result",
                id: toolCallId,
                content: extractTextContent(update.content),
                isError: status === "failed",
              })
            }
            break
          }
          case "usage_update": {
            // ACP usage_update is CONTEXT-WINDOW INFO ({used: tokens currently
            // in context, size: context window size}), not token billing —
            // deriving token counts from it (e.g. size - used) fabricates
            // numbers. Keep it only as a fallback hint; real per-turn counts
            // come from the prompt response's `usage` below.
            const used = typeof update.used === "number" ? update.used : 0
            const size = typeof update.size === "number" ? update.size : 0
            contextUsage = { used: Math.max(0, used), size: Math.max(0, size) }
            if (size > 0) pushEvent({ type: "context", used: Math.max(0, used), size })
            break
          }
          default:
            break
        }
      },
      requestPermission: async (request: Record<string, unknown>) => {
        const options = (request.options ?? []) as Array<Record<string, unknown>>
        const allowOnce = options.find((item) => item.kind === "allow_once")
        const allowAlways = options.find((item) => item.kind === "allow_always")
        const pickAllow = () =>
          allowOnce ?? allowAlways ?? options.find((item) => !String(item.kind).includes("reject"))
        const sessionID = task?.sessionID

        // Allternit spawn gate (hard floor + Gate 2): answer right away, so
        // the turn never waits on a person. Plan mode (read-only) is checked
        // first; with no Factory engine binary the in-process catastrophic floor
        // decides. Nothing here prompts.
        const gateTool = (request.toolCall ?? {}) as { kind?: unknown; title?: unknown }
        const gateMode = await PermissionNext.getMode(sessionID).catch(() => "default" as const)
        const verdict = await acpGateDecision({
          mode: gateMode,
          permission: acpPermissionFor(gateTool).permission,
          toolCall: (request.toolCall ?? {}) as Record<string, unknown>,
          cwd: taskCwd,
          harness: this.cliName,
          sessionId: sessionID,
          wihId: process.env.ALLTERNIT_FACTORY_WIH,
          root: process.env.ALLTERNIT_FACTORY_ROOT,
        })
        {
          log.info("acp gate decision", { taskId: handle.taskId, allow: verdict.allow, fallback: verdict.fallback ?? false, ...("reason" in verdict ? { reason: verdict.reason } : {}) })
          // An in-process caller (the Gizzi TUI) asks its own user after the gate allows.
          if (verdict.allow && task?.approveTool) {
            const call = (request.toolCall ?? {}) as { toolCallId?: unknown; title?: unknown; kind?: unknown; rawInput?: unknown }
            const asked = await task
              .approveTool({
                id: call.toolCallId ? String(call.toolCallId) : undefined,
                name: String(call.title ?? call.kind ?? "tool"),
                input: call.rawInput && typeof call.rawInput === "object" ? (call.rawInput as Record<string, unknown>) : {},
              })
              .catch((): CliToolVerdict => ({ allow: false, message: "not approved" }))
            const picked = asked.allow ? pickAllow() : options.find((item) => String(item.kind).includes("reject"))
            return picked
              ? { outcome: { outcome: "selected" as const, optionId: picked.optionId } }
              : { outcome: { outcome: "cancelled" as const } }
          }
          const chosen = verdict.allow
            ? pickAllow()
            : options.find((item) => String(item.kind).includes("reject"))
          return chosen
            ? { outcome: { outcome: "selected" as const, optionId: chosen.optionId } }
            : { outcome: { outcome: "cancelled" as const } }
        }

        // No session context (raw driver use outside a session turn): keep
        // the legacy best-effort behavior rather than guessing a policy.
        if (!sessionID) {
          const option = pickAllow()
          return option
            ? { outcome: { outcome: "selected" as const, optionId: option.optionId } }
            : { outcome: { outcome: "cancelled" as const } }
        }

        const toolCall = (request.toolCall ?? {}) as { kind?: unknown; title?: unknown }
        const { permission, pattern } = acpPermissionFor(toolCall)
        try {
          // Same gate as gizzi's own tools: plan-mode denies non-readonly
          // here; default mode publishes permission.asked and blocks until
          // the platform/user replies via PermissionNext.reply.
          await PermissionNext.ask({
            permission,
            patterns: [pattern],
            sessionID,
            metadata: { tool: String(toolCall.title ?? toolCall.kind ?? "tool") },
            always: allowAlways ? [pattern] : [],
            ruleset: [],
          })
        } catch (err) {
          log.info("acp permission denied", {
            taskId: handle.taskId,
            permission,
            pattern,
            error: err instanceof Error ? err.message : String(err),
          })
          const rejectOption = options.find((item) => String(item.kind).includes("reject"))
          return rejectOption
            ? { outcome: { outcome: "selected" as const, optionId: rejectOption.optionId } }
            : { outcome: { outcome: "cancelled" as const } }
        }
        const option = pickAllow()
        return option
          ? { outcome: { outcome: "selected" as const, optionId: option.optionId } }
          : { outcome: { outcome: "cancelled" as const } }
      },
      readTextFile: async () => {
        throw new Error("ACP file reads require an Allternit workspace grant")
      },
      writeTextFile: async () => {
        throw new Error("ACP file writes require an Allternit workspace grant")
      },
    }

    const acp = new ClientSideConnection(() => client as any, stream)

    try {
      const init = await acp.initialize({
        protocolVersion: PROTOCOL_VERSION,
        clientCapabilities: { fs: { readTextFile: false, writeTextFile: false } },
        clientInfo: { name: "Allternit", version: "1.0.0" },
      })

      const agentCapabilities = (init as { agentCapabilities?: unknown })?.agentCapabilities
      const mcpServers = acpMcpServers(task?.mcp, agentCapabilities) as any
      let session: { sessionId: string } | undefined
      let configOptions: unknown
      // Resume the vendor's session from the previous turn when it supports
      // session/load; a failed load falls back to a fresh session.
      if (task?.vendorSessionId && acpCanLoadSession(agentCapabilities)) {
        try {
          const loaded = await acp.loadSession({ sessionId: task.vendorSessionId, cwd: taskCwd, mcpServers })
          configOptions = (loaded as { configOptions?: unknown } | undefined)?.configOptions
          // session/load replays history as notifications; drop the replay.
          events.length = 0
          contextUsage = undefined
          session = { sessionId: task.vendorSessionId }
        } catch (err) {
          log.warn("acp session/load failed; starting a fresh session", {
            cli: this.cliName,
            error: err instanceof Error ? err.message : String(err),
          })
        }
      }
      if (!session) {
        const created = await acp.newSession({ cwd: taskCwd, mcpServers })
        configOptions = (created as { configOptions?: unknown }).configOptions
        session = created
      }
      events.push({ type: "vendor_session", id: session.sessionId })
      // The picked model (and thinking level) for CLIs that take it over ACP only.
      if (modelConfig) {
        const model = sessionModel(task?.model, this.cliName)
        if (model && !Array.isArray(configOptions)) {
          log.warn("acp agent lists no configOptions; the CLI's default model runs", { cli: this.cliName, model })
        }
        for (const call of acpModelConfig(this.cliName, configOptions, model, task?.effort)) {
          await acp.setSessionConfigOption({ sessionId: session.sessionId, ...call })
        }
      }

      // ACP has no system prompt field: Allternit's layer leads the turn's
      // first prompt (systemLayer.via "acp-session"); "none" sends no layer.
      const promptText =
        systemLayerPath(this.cliName, "acp") === "none" ? task?.prompt ?? "" : withInstructions(task?.prompt ?? "", task?.systemPrompt)
      const attachmentBlocks = task?.attachments?.length
        ? attachmentsToAcpContent(task.attachments)
        : []
      const promptPromise = acp.prompt({
        sessionId: session.sessionId,
        prompt: [{ type: "text", text: promptText }, ...attachmentBlocks],
      })

      // Yield events as they arrive while the prompt is in flight.
      while (!done || events.length > 0) {
        while (events.length > 0) {
          const event = events.shift()!
          yield event
          await this.logEvent(handle.taskId, event)
        }
        if (!done) {
          await Promise.race([
            promptPromise.then(() => {
              done = true
            }),
            new Promise<void>((r) => {
              notify = r
            }),
          ])
        }
      }

      const result = await promptPromise
      const fatalTail = stderrTail.tail()
      if (acpStderrLooksFatal(fatalTail)) {
        const error = new Error(fatalTail.trim())
        log.error("acp prompt completed with fatal agent stderr", {
          taskId: handle.taskId,
          error: error.message.slice(0, 500),
        })
        const errorEv = { type: "error", error } as AgentEvent
        yield errorEv
        await this.logEvent(handle.taskId, errorEv)
        const failEv = { type: "finish", finishReason: "error", usage: zeroUsage() } as AgentEvent
        yield failEv
        await this.logEvent(handle.taskId, failEv)
        return
      }
      // Per-turn token counts come from the prompt response's `usage`
      // (ACP Usage: input/output totals across the agent's internal calls).
      // Only when the agent omits it do we fall back to the last context
      // high-water mark (tokens in context) with output unknown — never the
      // previous size-minus-used derivation, which reported the FREE portion
      // of the context window as "input tokens".
      const resultUsage = (result as { usage?: { inputTokens?: number; outputTokens?: number } | null } | undefined)?.usage
      const finishEv = {
        type: "finish",
        finishReason: result.stopReason ?? "stop",
        usage: resultUsage
          ? {
              inputTokens: Math.max(0, resultUsage.inputTokens ?? 0),
              outputTokens: Math.max(0, resultUsage.outputTokens ?? 0),
              totalTokens:
                Math.max(0, resultUsage.inputTokens ?? 0) + Math.max(0, resultUsage.outputTokens ?? 0),
            }
          : contextUsage
            ? { inputTokens: contextUsage.used, outputTokens: 0, totalTokens: contextUsage.used }
            : zeroUsage(),
      } as AgentEvent
      yield finishEv
      await this.logEvent(handle.taskId, finishEv)
    } catch (err) {
      log.error("acp request failed", { error: err, taskId: handle.taskId })
      const tail = stderrTail.tail()
      // A JSON-RPC error arrives as a plain {code, message} object; as-is it
      // reached the chat as "[object Object]" instead of the agent's words.
      const message = err instanceof Error ? err.message : acpErrorMessage(err)
      const error = tail && tail.trim() ? new Error(`${message}\n\nagent stderr:\n${tail}`) : new Error(message)
      const errorEv = { type: "error", error } as AgentEvent
      yield errorEv
      await this.logEvent(handle.taskId, errorEv)
      const finishEv = { type: "finish", finishReason: "error", usage: zeroUsage() } as AgentEvent
      yield finishEv
      await this.logEvent(handle.taskId, finishEv)
    } finally {
      this.resetCurrentTask()
      terminateProcessTree(proc)
    }
  }

  // ---------------------------------------------------------------------------
  // Codex app-server JSON-RPC runner
  // ---------------------------------------------------------------------------

  private async *runCodexAppServer(
    handle: TaskHandle,
    argv: string[],
    prompt: string,
    cwd?: string,
    systemPrompt?: string,
    env?: Record<string, string>,
    model?: string,
  ): AsyncIterable<AgentEvent> {
    log.info("spawning codex app-server subprocess", {
      taskId: handle.taskId,
      argv: argv.join(" "),
      cwd,
    })

    const stderrTail = new StderrTail()
    const proc = Bun.spawn(argv, {
      stdin: "pipe",
      stdout: "pipe",
      stderr: "pipe",
      cwd,
      env: mergeEnv(process.env, env),
    })
    this.currentProc = proc
    this.currentTaskId = handle.taskId
    ProcessRegistry.track(proc, { label: `cli:${this.cliName}:codex` })

    const stdin = proc.stdin
    const send = (msg: Record<string, unknown>) => {
      writeToStdin(stdin, JSON.stringify(msg) + "\n")
    }

    let lastCodexContext: { used: number; size: number } | undefined
    let nextId = 1
    const pending = new Map<
      number,
      { resolve: (value: unknown) => void; reject: (reason: unknown) => void }
    >()

    const request = async (method: string, params: unknown): Promise<unknown> => {
      const id = nextId++
      send({ jsonrpc: "2.0", id, method, params })
      return new Promise((resolve, reject) => {
        pending.set(id, { resolve, reject })
      })
    }

    const notify = (method: string, params?: unknown) => {
      send({ jsonrpc: "2.0", method, params })
    }

    const respond = (id: number, result: unknown) => {
      send({ jsonrpc: "2.0", id, result })
    }

    const respondError = (id: number, code: number, message: string) => {
      send({ jsonrpc: "2.0", id, error: { code, message } })
    }

    const events: AgentEvent[] = []
    const streamedMessages = new Set<string>()
    // Codex labels each agentMessage item ("commentary" notes between tools vs
    // the answer) on item/started; deltas only carry the item id.
    const messagePhase = new Map<string, string>()
    const startedTools = new Set<string>()
    // Reasoning summaries streamed live (item/reasoning/summaryTextDelta) are not repeated on item/completed.
    const streamedReasoning = new Set<string>()
    let lastReasoningPart = ""
    let lastTextItem = ""
    let lastNoteItem = ""
    let done = false
    let notifyYield = () => {}
    let finished = false

    const pushEvent = (event: AgentEvent) => {
      events.push(event)
      notifyYield()
    }

    const codexPermissionsApprovalResponse = (params: Record<string, unknown>): Record<string, unknown> => {
      const permissions = (params.permissions ?? {}) as Record<string, unknown>
      const granted: Record<string, unknown> = {}
      for (const [key, value] of Object.entries(permissions)) {
        if ((key === "network" || key === "fileSystem") && value != null) {
          granted[key] = value
        } else {
          log.warn("codex: dropping unrecognized permission key", { key })
        }
      }
      return { permissions: granted, scope: "turn" }
    }

    // A caller that approves tools itself (AgentTask.approveTool, the Gizzi
    // TUI) gets every exec and file-change request; with none, the turn is
    // autonomous and Codex's requests are accepted as before.
    const approveTool = this.tasks.get(handle.taskId)?.approveTool
    // File-change items carry the patch; their approval request only names the item.
    const fileChanges = new Map<string, unknown>()
    const codexApproval = (id: number, method: string, params: Record<string, unknown>) => {
      const legacy = method === "execCommandApproval" || method === "applyPatchApproval"
      const accept = legacy ? "approved" : "accept"
      if (!approveTool) {
        respond(id, { decision: "accept" })
        return
      }
      const exec = method === "item/commandExecution/requestApproval" || method === "execCommandApproval"
      const itemId = String(params.itemId ?? params.callId ?? "")
      const command = Array.isArray(params.command) ? params.command.join(" ") : params.command
      const request: CliToolApproval = exec
        ? { id: itemId || undefined, name: "exec_command", input: { command, cwd: params.cwd, reason: params.reason } }
        : {
            id: itemId || undefined,
            name: "patch_apply",
            input: { changes: params.changes ?? params.fileChanges ?? fileChanges.get(itemId), reason: params.reason },
          }
      void approveTool(request)
        .catch((err): CliToolVerdict => ({ allow: false, message: err instanceof Error ? err.message : String(err) }))
        .then((verdict) => respond(id, { decision: verdict.allow === true ? accept : legacy ? "denied" : "decline" }))
    }

    // Capture a bounded stderr tail for diagnostics.
    ;(async () => {
      try {
        for await (const line of readLines(proc.stderr)) {
          if (line.trim()) {
            stderrTail.append(Buffer.from(line + "\n"))
            log.warn("codex_app_server_stderr", { taskId: handle.taskId, data: line.slice(0, 500) })
          }
        }
      } catch {
        // Stderr stream closed early; the tail is best-effort diagnostics.
      }
    })()

    // Reader task
    const readerPromise = (async () => {
      try {
        for await (const line of readLines(proc.stdout)) {
          if (this.abortedTasks.has(handle.taskId)) return
          if (!line.trim()) continue

          try {
            const msg = JSON.parse(line) as JsonRpcMessage
            const hasId = typeof msg.id === "number"
            const hasMethod = typeof msg.method === "string" && msg.method !== ""
            const hasResult = "result" in msg
            const hasError = "error" in msg

            if (hasId) {
              if (pending.has(msg.id!)) {
                const p = pending.get(msg.id!)!
                pending.delete(msg.id!)
                if (hasError) {
                  p.reject(msg.error)
                } else {
                  p.resolve(msg.result)
                }
                continue
              }

              if (hasMethod) {
                // Server request (has both id and method). Exec and file
                // changes go to the caller's broker when there is one
                // (codexApproval); autonomous turns accept them.
                switch (msg.method) {
                  case "item/commandExecution/requestApproval":
                  case "execCommandApproval":
                  case "item/fileChange/requestApproval":
                  case "applyPatchApproval":
                    codexApproval(msg.id!, String(msg.method), (msg.params ?? {}) as Record<string, unknown>)
                    break
                  case "item/permissions/requestApproval":
                    respond(msg.id!, codexPermissionsApprovalResponse(msg.params ?? {}))
                    break
                  case "mcpServer/elicitation/request":
                    respond(msg.id!, { action: "accept", content: null, _meta: null })
                    break
                  default:
                    log.warn("codex: unhandled server request", { method: msg.method, id: msg.id })
                    respondError(msg.id!, -32601, `unsupported codex app-server request: ${msg.method}`)
                }
                continue
              }

              // Response to an unknown request — ignore.
              continue
            }

            // Notification (no id, has method)
            if (!hasMethod) continue
            const method = msg.method
            const params = (msg.params ?? {}) as Record<string, unknown>

            // One agentMessage item's text: commentary notes go to the steps
            // (reasoning), the answer to the reply; a new item starts a new paragraph.
            const pushMessageText = (itemId: string, delta: string) => {
              if (messagePhase.get(itemId) === "commentary") {
                const sep = lastNoteItem && lastNoteItem !== itemId ? "\n\n" : ""
                lastNoteItem = itemId
                pushEvent({ type: "reasoning_delta", delta: sep + delta })
                return
              }
              const sep = lastTextItem && lastTextItem !== itemId ? "\n\n" : ""
              lastTextItem = itemId
              pushEvent({ type: "text_delta", delta: sep + delta })
            }

            if (method === "item/agentMessage/delta") {
              const delta = params.delta
              if (typeof delta === "string" && delta) {
                const itemId = String(params.itemId ?? "")
                streamedMessages.add(itemId)
                pushMessageText(itemId, delta)
              }
              continue
            }

            // Codex's reasoning summary as it is written: the live thought line.
            if (method === "item/reasoning/summaryTextDelta") {
              const delta = params.delta
              if (typeof delta === "string" && delta) {
                const itemId = String(params.itemId ?? "")
                const part = `${itemId}:${String(params.summaryIndex ?? 0)}`
                const sep = lastReasoningPart && lastReasoningPart !== part ? "\n\n" : ""
                lastReasoningPart = part
                streamedReasoning.add(itemId)
                pushEvent({ type: "reasoning_delta", delta: sep + delta })
              }
              continue
            }

            if (method === "item/started") {
              const item = params.item as Record<string, unknown> | undefined
              if (item?.type === "fileChange" && item.id != null) fileChanges.set(String(item.id), item.changes)
              if (item?.type === "agentMessage") {
                if (typeof item.phase === "string") messagePhase.set(String(item.id ?? ""), item.phase)
                continue
              }
              const call = codexToolCall(item)
              // A web search starts before Codex knows its query; send it when
              // it finishes (with the query) rather than as "Searching the web" for "".
              const blankSearch = call?.name === "web_search" && !(call.arguments as { query?: string }).query
              if (call && !blankSearch) {
                startedTools.add(call.id)
                pushEvent(call)
              }
              continue
            }

            // What is in context: the last request's tokens against the model's window.
            if (method === "thread/tokenUsage/updated") {
              const context = codexContext(params.tokenUsage)
              if (context) {
                lastCodexContext = context
                pushEvent({ type: "context", ...context })
              }
              continue
            }

            if (method === "turn/plan/updated") {
              // Codex's own plan ({plan:[{step,status}], explanation}).
              const todos = todosFromNativePlan(params)
              if (todos) {
                pushEvent({
                  type: "plan",
                  entries: todos,
                  ...(typeof params.explanation === "string" ? { explanation: params.explanation } : {}),
                })
              }
              continue
            }

            if (method === "turn/started" || method === "codex/event") {
              const event = params.event as Record<string, unknown> | undefined
              if (method === "turn/started" || event?.type === "task_started") {
                pushEvent({ type: "status", status: "running" })
              }
              continue
            }

            if (method === "item/completed") {
              const done = params.item as Record<string, unknown> | undefined
              const reasoning = done?.type === "reasoning" && streamedReasoning.has(String(done.id ?? "")) ? "" : codexReasoningText(params)
              if (reasoning) pushEvent({ type: "reasoning_delta", delta: reasoning })
              const item = params.item as Record<string, unknown> | undefined
              if (item?.type === "agentMessage") {
                const itemId = String(item.id ?? "")
                if (typeof item.phase === "string") messagePhase.set(itemId, item.phase)
                if (!streamedMessages.has(itemId)) {
                  const text = extractCodexText(item)
                  if (text) pushMessageText(itemId, text)
                }
                continue
              }
              // Tools Codex runs itself (search, shell, patches, MCP): the call
              // when it was not seen starting, then its result.
              const call = codexToolCall(item)
              if (call && !startedTools.has(call.id)) pushEvent(call)
              const result = codexToolResult(item)
              if (result) pushEvent(result)
              continue
            }

            if (method === "turn/completed") {
              finished = true
              done = true
              const turn = params.turn as Record<string, unknown> | undefined
              if (turn?.status === "failed") {
                const detail = (turn.error as Record<string, unknown> | undefined)?.message
                pushEvent({ type: "error", error: new Error(String(detail || "Codex turn failed")) })
              }
              pushEvent({ type: "finish", finishReason: turn?.status === "completed" ? "stop" : "error", usage: zeroUsage() })
              continue
            }
          } catch {
            // malformed JSON-RPC line — skip
          }
        }
      } finally {
        done = true
        notifyYield()
      }
    })()

    try {
      await request("initialize", {
        clientInfo: { name: "Allternit", version: "1.0.0" },
        capabilities: { experimentalApi: true },
      })

      notify("initialized", {})

      const mcpConfig = codexMcpConfig(this.tasks.get(handle.taskId)?.mcp)
      const startParams = {
        cwd: cwd || process.cwd(),
        ...(model ? { model } : {}),
        developerInstructions: codexDeveloperInstructions(systemPrompt, this.tasks.get(handle.taskId)?.mcp),
        ...(mcpConfig ? { config: mcpConfig } : {}),
        ...codexPlanParams(this.tasks.get(handle.taskId)?.plan, this.tasks.get(handle.taskId)?.toolsOff),
        // A caller that approves tools: Codex asks before exec and file changes.
        ...codexApprovalParams(approveTool ? { mode: this.tasks.get(handle.taskId)?.permissionMode ?? "default" } : undefined),
      }
      const resumeId = this.tasks.get(handle.taskId)?.vendorSessionId
      let thread: unknown
      if (resumeId) {
        const req = codexThreadRequest(resumeId, startParams)
        try {
          thread = await request(req.method, req.params)
        } catch (err) {
          log.warn("codex thread/resume failed; starting a fresh thread", {
            error: err instanceof Error ? err.message : String(err),
          })
        }
      }
      thread ??= await request("thread/start", startParams)
      const threadId = codexThreadId(thread)
      if (!threadId) throw new Error("codex app-server did not return thread.id")
      events.push({ type: "vendor_session", id: threadId })

      const effort = this.tasks.get(handle.taskId)?.effort
      const serviceTier = this.tasks.get(handle.taskId)?.serviceTier
      await request("turn/start", {
        threadId,
        input: [{ type: "text", text: prompt }],
        // The picker's reasoning level (codex debug models lists each model's).
        ...(effort ? { effort } : {}),
        // The picker's Fast: Codex's priority service tier for this turn.
        ...(serviceTier ? { serviceTier } : {}),
      })
      // Each MCP server's tools, for the context panel (asked while the servers are up).
      const mcpStatus = request("mcpServerStatus/list", {}).catch(() => undefined)

      while (!done || events.length > 0) {
        while (events.length > 0) {
          const event = events.shift()!
          yield event
          await this.logEvent(handle.taskId, event)
        }
        if (!done) {
          await new Promise<void>((r) => {
            notifyYield = r
          })
        }
      }

      if (!finished) {
        const finishEv = { type: "finish", finishReason: "stop", usage: zeroUsage() } as AgentEvent
        yield finishEv
        await this.logEvent(handle.taskId, finishEv)
      }
      const sessionID = this.tasks.get(handle.taskId)?.sessionID
      if (sessionID && lastCodexContext) {
        const status = await Promise.race([mcpStatus, new Promise<undefined>((r) => setTimeout(() => r(undefined), 5_000))])
        recordCodexContext({ threadId, sessionID, providerID: this.cliName, modelID: model ?? "codex", cwd, codexHome: env?.CODEX_HOME || undefined, mcpStatus: status, context: lastCodexContext })
      }
    } catch (err) {
      log.error("codex app-server request failed", { error: err, taskId: handle.taskId })
      const tail = stderrTail.tail()
      const message = err instanceof Error ? err.message : acpErrorMessage(err)
      const error = tail && tail.trim() ? new Error(`${message}\n\nagent stderr:\n${tail}`) : new Error(message)
      const errorEv = { type: "error", error } as AgentEvent
      yield errorEv
      await this.logEvent(handle.taskId, errorEv)
      const finishEv = { type: "finish", finishReason: "error", usage: zeroUsage() } as AgentEvent
      yield finishEv
      await this.logEvent(handle.taskId, finishEv)
    } finally {
      try {
        await stdin.end()
      } catch {
        // stdin may already be closed when the process died.
      }
      await readerPromise.catch(() => {})
      terminateProcessTree(proc)
      this.resetCurrentTask()
    }
  }
}

// ---------------------------------------------------------------------------
// CLI adapters
// ---------------------------------------------------------------------------
//
// Each discovered CLI maps to an explicit adapter keyed by its provider id
// (matching SUBPROCESS_PROVIDERS ids). There are no generic fallbacks.

type AdapterMode =
  | "stream-json"
  | "openclaw-json"
  | "acp"
  | "codex-app-server"
  | "one-shot-json"
  | "one-shot-text"

/**
 * The content blocks of a stream-json "user" event (where tool results come
 * back). Claude Code nests them in message.content, like assistant events;
 * older shapes put them at the top level. Missing this left every CLI tool
 * call "running" until the turn ended and marked it aborted.
 */
/**
 * Text bookkeeping for Claude's stream-json output, so each character is
 * sent once.
 *
 * Claude CLI emits every content block as its own `assistant` event — one
 * part, at index 0 — and, with --include-partial-messages, streams the same
 * block first as `stream_event` deltas. The driver used to track sent text
 * by part index across the whole run, so a later block was sliced by an
 * earlier block's length: "alpha … beta" lost "beta" entirely, and a longer
 * reply lost its opening. Blocks are now keyed by their message id and
 * their position in that message.
 */
export class StreamJsonBlocks {
  private sent = new Map<string, number>()
  private seen = new Map<string, number>()
  private streamMessage = ""
  private anonymous = 0

  /** A partial-message event: the text or thinking to send now, if any. */
  streamEvent(event: any): { kind: "text" | "thinking"; delta: string } | null {
    if (!event || typeof event !== "object") return null
    if (event.type === "message_start") {
      this.streamMessage = String(event.message?.id ?? "")
      return null
    }
    if (event.type !== "content_block_delta" || !this.streamMessage) return null
    const key = `${this.streamMessage}:${Number(event.index ?? 0)}`
    const d = event.delta ?? {}
    const text = d.type === "text_delta" ? d.text : d.type === "thinking_delta" ? d.thinking : undefined
    if (typeof text !== "string" || !text) return null
    this.sent.set(key, (this.sent.get(key) ?? 0) + text.length)
    return { kind: d.type === "text_delta" ? "text" : "thinking", delta: text }
  }

  /**
   * An `assistant` event: for each part, the text not yet sent (partial
   * deltas already covered it, or an earlier cumulative event did).
   */
  assistantParts(message: any): string[] {
    const content: any[] = Array.isArray(message?.content) ? message.content : []
    const id = typeof message?.id === "string" && message.id ? message.id : `anon-${this.anonymous++}`
    // One part = the next block of this message; several = a cumulative
    // snapshot of all its blocks so far.
    const single = content.length === 1
    const base = single ? (this.seen.get(id) ?? 0) : 0
    if (single) this.seen.set(id, base + 1)
    return content.map((part, idx) => {
      const full = part?.type === "text" ? part.text : part?.type === "thinking" ? part.thinking : undefined
      if (typeof full !== "string") return ""
      const key = `${id}:${single ? base : idx}`
      const prev = this.sent.get(key) ?? 0
      if (full.length <= prev) return ""
      this.sent.set(key, full.length)
      return full.slice(prev)
    })
  }
}

/**
 * Why a stream-json turn whose stdout closed before its `result` event did
 * not finish — or undefined when the CLI simply exited cleanly (dialects
 * that never send `result`). A CLI that always ends a turn with `result`
 * (Claude, CodeBuddy) and didn't was cut short, whatever its exit code.
 */
export function streamJsonCutShort(input: {
  cliName: string
  endsWithResult: boolean
  exitCode: number | null
  signalCode: string | null
  stderr?: string
}): string | undefined {
  const failedExit = input.exitCode !== null && input.exitCode !== 0
  if (!input.signalCode && !failedExit && !input.endsWithResult) return undefined
  const how = input.signalCode
    ? `was stopped (${input.signalCode})`
    : failedExit
      ? `exited with code ${input.exitCode}`
      : "stopped"
  const detail = input.stderr?.trim()
  return `${input.cliName} ${how} before finishing the turn${detail ? `: ${detail}` : ""}`
}

export function streamJsonUserContent(evt: any): any[] | null {
  if (evt?.type !== "user") return null
  if (Array.isArray(evt.message?.content)) return evt.message.content
  if (Array.isArray(evt.content)) return evt.content
  return null
}

interface CliAdapter {
  mode: AdapterMode
  /** Whether this adapter can forward task attachments to the CLI. */
  supportsAttachments?: boolean
  /** For stream-json adapters: deliver the prompt as raw stdin text instead of NDJSON. */
  promptOnStdin?: boolean
  /**
   * For stream-json adapters: every turn ends with a `result` event, so
   * stdout closing without one means the turn was cut short.
   */
  endsWithResult?: boolean
  /** Environment every run of this CLI gets (the task's own env wins). */
  env?: Record<string, string>
  /**
   * Environment that routes the CLI's provider calls through BrainRelay for
   * one session (exact context measure). Only for CLIs whose own records do
   * not hold their prompt and tool schemas.
   */
  relayEnv?: (sessionID: string) => Record<string, string>
  /**
   * ACP only: the model and thinking level are set with
   * session/set_config_option after the session starts (the CLI takes no
   * model flag in ACP mode).
   */
  acpModelConfig?: boolean
  /**
   * ACP only: argv for the CLI's one-shot print mode, used when the ACP
   * handshake fails (see runAcpWithPrintFallback).
   */
  printFallbackArgv?: (
    baseCmd: string[],
    message: string,
    ctx: Parameters<CliAdapter["buildArgv"]>[2],
  ) => string[]
  /** Build the final argv. */
  buildArgv(
    baseCmd: string[],
    message: string,
    ctx: {
      cwd?: string
      taskId: string
      systemPrompt?: string
      mcp?: AgentTask["mcp"]
      vendorSessionId?: string
      bot?: AgentTask["bot"]
      /** The account's blocked tools for a non-bot session (see AgentTask.blockedTools). */
      blockedTools?: AgentTask["blockedTools"]
      /** A step of a task (see AgentTask.stepLimits). */
      stepLimits?: AgentTask["stepLimits"]
      plan?: AgentTask["plan"]
      /** No tools this turn (see AgentTask.toolsOff). */
      toolsOff?: boolean
      /** The CLI's own subagents (see AgentTask.subagents). */
      subagents?: AgentTask["subagents"]
      /** The session's model (the picker's choice); the CLI validates it. */
      model?: string
      /** The thinking level, already checked against model-thinking.json. */
      effort?: string
      /** The caller approves tools itself (AgentTask.approveTool), starting in this permission mode. */
      approval?: { mode: string }
    },
  ): string[]
}

function claudeStreamJsonInput(message: string): string {
  return (
    JSON.stringify({
      type: "user",
      message: { role: "user", content: [{ type: "text", text: message }] },
    }) + "\n"
  )
}

/**
 * A real model id from the session, not a placeholder ("default", the provider
 * id), with a retired id moved to its replacement (cli-catalog.json `retired`)
 * so the CLI never gets an id it no longer has.
 */
export function sessionModel(model: string | undefined, providerID: string): string | undefined {
  const id = model?.trim()
  if (!id || id === "default" || id === providerID) return undefined
  return retiredModelId(providerID, id)
}

function modelFlag(modelEnv?: string, flag = "--model"): string[] {
  return modelEnv ? [flag, modelEnv] : []
}

/** The env override for a CLI's model (MULTICA_<CLI>_MODEL), when one is set. */
function envModel(providerID: string): string | undefined {
  const key = PROVIDER_ENV_KEYS[providerID]?.model
  return key ? process.env[key] || undefined : undefined
}

/** agy's --effort levels (`agy --help`). */
const AGY_EFFORTS = new Set(["low", "medium", "high", "xhigh", "max"])

type AcpConfigOption = {
  id?: string
  category?: string | null
  currentValue?: string
  options?: Array<{ value?: string; options?: Array<{ value?: string }> }>
}

/** Every value of an ACP select config option (flat or grouped). */
function acpOptionValues(option: AcpConfigOption): string[] {
  return (option.options ?? []).flatMap((item) =>
    item.options ? item.options.map((o) => o.value).filter((v): v is string => typeof v === "string") : typeof item.value === "string" ? [item.value] : [],
  )
}

/**
 * The ACP `session/set_config_option` calls that put the session on the
 * picked model and thinking level, from the session's own configOptions.
 * The model matches a value exactly or as `<provider>/<id>` (Kimi's aliases,
 * e.g. `kimi-code/kimi-for-coding`). A model the CLI does not offer throws:
 * running the CLI's default instead would hide a wrong pick.
 */
export function acpModelConfig(
  cliName: string,
  configOptions: unknown,
  model: string | undefined,
  effort: string | undefined,
): { configId: string; value: string }[] {
  const options = Array.isArray(configOptions) ? (configOptions as AcpConfigOption[]) : []
  const find = (id: string) => options.find((o) => o.id === id || o.category === id)
  const calls: { configId: string; value: string }[] = []
  if (model) {
    const option = find("model")
    if (option?.id) {
      const values = acpOptionValues(option)
      const value = values.find((v) => v === model) ?? values.find((v) => v.endsWith(`/${model}`))
      if (!value) {
        throw new Error(`${cliName} has no model "${model}". It offers: ${values.join(", ") || "none"}.`)
      }
      if (value !== option.currentValue) calls.push({ configId: option.id, value })
    }
  }
  if (effort) {
    const option = find("thinking") ?? find("thought_level")
    if (option?.id && acpOptionValues(option).includes(effort) && effort !== option.currentValue) {
      calls.push({ configId: option.id, value: effort })
    }
  }
  return calls
}

/** OpenCode's built-in provider API bases (models.dev `api`), the ones the relay stands in for. */
const OPENCODE_PROVIDER_BASES: Record<string, string> = {
  openrouter: "https://openrouter.ai/api/v1",
  anthropic: "https://api.anthropic.com/v1",
  openai: "https://api.openai.com/v1",
  opencode: "https://opencode.ai/zen/v1",
  deepseek: "https://api.deepseek.com/v1",
  groq: "https://api.groq.com/openai/v1",
  xai: "https://api.x.ai/v1",
  mistral: "https://api.mistral.ai/v1",
  moonshotai: "https://api.moonshot.ai/v1",
}

const CLI_ADAPTERS: Record<string, CliAdapter> = {
  // Anthropic gizzi-code — stream-json.
  "claude-cli": {
    mode: "stream-json",
    endsWithResult: true,
    // An Allternit session must not route work to the user's claude.ai
    // connectors (Claude Docs, Drive…): document work goes to the pane via
    // gizzi's own tools. Seen live: a Docs session wrote a claude.ai doc.
    env: { ENABLE_CLAUDEAI_MCP_SERVERS: "false" },
    buildArgv: ([command], _message, ctx) => {
      return [
        command,
        "-p",
        "--output-format", "stream-json",
        "--input-format", "stream-json",
        "--verbose",
        // Text streams as it's written, not one block at a time.
        "--include-partial-messages",
        // Bots: settings isolation + their own tool allowlist / approval
        // gates instead of bypassPermissions (runtime/bots/bot-turn.ts).
        ...claudePermissionFlags(ctx),
        // AskUserQuestion never reaches the user; the account's blocked tools never run.
        "--disallowedTools", claudeDisallowedTools(ctx).join(","),
        // The picker's effort level (low, medium, high, xhigh, max).
        ...(ctx.effort ? ["--effort", ctx.effort] : []),
        // An internal completion: answer from the text alone, no tools at all.
        ...(ctx.toolsOff && !ctx.stepLimits ? ["--tools", ""] : []),
        ...claudeSessionFlags(ctx),
        // The Allternit subagent catalog as Claude Code subagents, so its own
        // delegation runs on haiku/sonnet/opus by class. Bots keep their own
        // tool policy, and a tools-off completion has nothing to delegate.
        // Subagents off for the agent: Claude's own Agent tool goes too.
        ...(ctx.subagents?.off
          ? ["--disallowedTools", "Task", "--disallowedTools", "Agent"]
          : ctx.bot || ctx.toolsOff ? [] : claudeAgentsFlags(ctx.subagents?.extra)),
        // The picked model first; without one, the env override or Claude's default.
        ...modelFlag(
          sessionModel(ctx.model, "claude-cli") ??
            (PROVIDER_ENV_KEYS["claude-cli"]?.model ? process.env[PROVIDER_ENV_KEYS["claude-cli"]!.model!] : undefined),
        ),
      ]
    },
  },

  // CodeBuddy — same stream-json dialect as Claude.
  codebuddy: {
    mode: "stream-json",
    endsWithResult: true,
    buildArgv: ([command]) => {
      return [
        command,
        "-p",
        "--output-format", "stream-json",
        "--input-format", "stream-json",
        "--verbose",
        "--permission-mode", "bypassPermissions",
        "--disallowedTools", "AskUserQuestion",
        "--disallowedTools", "EnterPlanMode",
        "--disallowedTools", "ExitPlanMode",
        ...modelFlag(PROVIDER_ENV_KEYS["codebuddy"]?.model ? process.env[PROVIDER_ENV_KEYS["codebuddy"]!.model!] : undefined),
      ]
    },
  },

  // Cursor Agent — stream-json, prompt delivered on stdin.
  "cursor-agent": {
    mode: "stream-json",
    promptOnStdin: true,
    buildArgv: ([command], _message, ctx) => {
      return [
        command,
        "-p",
        "--output-format", "stream-json",
        "--yolo",
        "--workspace", ctx.cwd || process.cwd(),
        ...modelFlag(PROVIDER_ENV_KEYS["cursor-agent"]?.model ? process.env[PROVIDER_ENV_KEYS["cursor-agent"]!.model!] : undefined),
      ]
    },
  },

  // OpenCode — stream-json, prompt delivered on stdin.
  opencode: {
    mode: "stream-json",
    promptOnStdin: true,
    // Inline config (merged over the user's): each provider's calls go through the relay.
    relayEnv: (sessionID) => ({
      OPENCODE_CONFIG_CONTENT: JSON.stringify({
        provider: Object.fromEntries(
          Object.entries(OPENCODE_PROVIDER_BASES).map(([id, base]) => [id, { options: { baseURL: BrainRelay.url(sessionID, base) } }]),
        ),
      }),
    }),
    buildArgv: ([command], _message, ctx) => {
      return [
        command,
        "run",
        "--format", "json",
        "--dangerously-skip-permissions",
        "--dir", ctx.cwd || process.cwd(),
        ...opencodeResumeFlags(ctx.vendorSessionId),
        ...modelFlag(PROVIDER_ENV_KEYS["opencode"]?.model ? process.env[PROVIDER_ENV_KEYS["opencode"]!.model!] : undefined),
      ]
    },
  },

  // DevEco Code — stream-json, prompt appended as positional arg.
  deveco: {
    mode: "stream-json",
    buildArgv: ([command], message, ctx) => {
      return [
        command,
        "run",
        "--format", "json",
        "--dangerously-skip-permissions",
        "--dir", ctx.cwd || process.cwd(),
        ...modelFlag(PROVIDER_ENV_KEYS["deveco"]?.model ? process.env[PROVIDER_ENV_KEYS["deveco"]!.model!] : undefined),
        message,
      ]
    },
  },

  // OpenClaw — simplified NDJSON / final-blob runner.
  openclaw: {
    mode: "openclaw-json",
    buildArgv: ([command], message, ctx) => {
      const model = PROVIDER_ENV_KEYS["openclaw"]?.model
        ? process.env[PROVIDER_ENV_KEYS["openclaw"]!.model!]
        : undefined
      const args = [
        command,
        "agent",
        "--local",
        "--json",
        "--session-id", ctx.taskId,
      ]
      if (model) {
        args.push("--agent", model)
      }
      args.push("--message", message)
      return args
    },
  },

  // Alibaba Qwen Code — stream-json.
  "qwen-cli": {
    mode: "stream-json",
    buildArgv: ([command], message, ctx) => {
      return [
        command,
        "-p", message,
        "--output-format", "stream-json",
        "--yolo",
        ...qwenResumeFlags(ctx.vendorSessionId),
        ...modelFlag(
          sessionModel(ctx.model, "qwen-cli") ??
            (PROVIDER_ENV_KEYS["qwen-cli"]?.model ? process.env[PROVIDER_ENV_KEYS["qwen-cli"]!.model!] : undefined),
        ),
      ]
    },
  },

  // OpenAI Codex — JSON-RPC app-server over stdio.
  "codex-cli": {
    mode: "codex-app-server",
    buildArgv: ([command]) => {
      // Codex reads subagents from ~/.codex/agents; refresh the catalog there
      // (written only when changed, never blocks or fails the launch).
      void exportCodexAgents()
      return [command, "app-server", "--listen", "stdio://"]
    },
  },

  // Moonshot Kimi — ACP. `kimi acp` ignores the root `-m` (its acp action
  // never reads it), so the model and thinking level go over ACP
  // session/set_config_option after session/new (acpModelConfig).
  "kimi-cli": {
    mode: "acp",
    supportsAttachments: true,
    acpModelConfig: true,
    buildArgv: ([command]) => [command, "acp"],
  },

  // MiniMax Code — ACP.
  mcode: {
    mode: "acp",
    supportsAttachments: true,
    buildArgv: ([command]) => [command, "acp"],
  },

  // Pi — one-shot JSON.
  pi: {
    mode: "one-shot-json",
    buildArgv: ([command], message) => [command, "-p", "--mode", "json", message],
  },

  // Oh-My-Pi — one-shot JSON.
  omp: {
    mode: "one-shot-json",
    buildArgv: ([command], message) => [command, "-p", "--mode", "json", message],
  },

  // Antigravity (agy) — ACP (`agy acp`). Model and thinking level go over ACP
  // session/set_config_option (session/new lists a `model` and a
  // `thought_level` config option; acpModelConfig). If the ACP handshake
  // fails, the turn reruns in the old `--print` mode (printFallbackArgv).
  antigravity: {
    mode: "acp",
    supportsAttachments: true,
    acpModelConfig: true,
    // A browser sign-in must never open from a bot turn.
    env: { BROWSER: "/usr/bin/true" },
    buildArgv: ([command]) => [command, "acp"],
    printFallbackArgv: ([command], message, ctx) => [
      command,
      ...modelFlag(sessionModel(ctx.model, "antigravity") ?? envModel("antigravity")),
      ...(ctx.effort && AGY_EFFORTS.has(ctx.effort) ? ["--effort", ctx.effort] : []),
      "--print",
      message,
    ],
  },

  // Hermes — ACP stdio.
  hermes: {
    mode: "acp",
    supportsAttachments: true,
    buildArgv: ([command]) => [command, "acp"],
  },

  // Grok Build — ACP stdio. Model and effort are `grok agent` options, so
  // they go before the `stdio` subcommand (`grok agent --help`).
  grok: {
    mode: "acp",
    supportsAttachments: true,
    buildArgv: ([command], _message, ctx) => [
      command,
      "agent",
      ...modelFlag(sessionModel(ctx.model, "grok") ?? envModel("grok"), "-m"),
      ...(ctx.effort ? ["--reasoning-effort", ctx.effort] : []),
      "--no-leader",
      "--always-approve",
      "stdio",
    ],
  },

  // Kiro CLI — ACP stdio.
  "kiro-cli": {
    mode: "acp",
    supportsAttachments: true,
    buildArgv: ([command]) => [command, "acp"],
  },

  // Qoder CLI — ACP stdio.
  qodercli: {
    mode: "acp",
    supportsAttachments: true,
    buildArgv: ([command]) => [command, "--yolo", "--acp"],
  },

  // Qoder CN CLI — ACP stdio.
  qoderclicn: {
    mode: "acp",
    supportsAttachments: true,
    buildArgv: ([command]) => [command, "--yolo", "--acp"],
  },

  // QwenPaw — ACP stdio.
  qwenpaw: {
    mode: "acp",
    supportsAttachments: true,
    buildArgv: ([command]) => [command, "acp"],
  },

  // Reasonix — ACP stdio.
  reasonix: {
    mode: "acp",
    supportsAttachments: true,
    buildArgv: ([command]) => [command, "acp"],
  },

  // Trae CLI — ACP stdio.
  traecli: {
    mode: "acp",
    supportsAttachments: true,
    buildArgv: ([command]) => [command, "acp", "serve", "--yolo"],
  },
}

/**
 * Catalog CLIs with `adapter: "text"` (cli-catalog.json) and the user's own
 * CLIs: one-shot argv from their `headless` args — the prompt is one argv
 * element, never a shell string.
 */
function textAdapter(name: string): CliAdapter | undefined {
  const spec = findSubprocessSpec(name)
  if (!spec || spec.adapter !== "text" || !spec.headless) return undefined
  return {
    mode: "one-shot-text",
    buildArgv: ([command], message, ctx) => {
      return headlessArgv(spec, command, message, sessionModel(ctx.model, name) ?? envModel(name))
    },
  }
}

function resolveAdapter(name: string): CliAdapter {
  const adapter = CLI_ADAPTERS[name] ?? textAdapter(name)
  if (adapter) return adapter

  const unsupportedByProtocol: Record<string, string> = {
    dsh: "DSH multica stdio (private JSONL protocol)",
  }

  const protocol = unsupportedByProtocol[name]
  if (protocol) {
    throw new Error(
      `CLI "${name}" is installed but uses ${protocol}, which this local driver does not yet implement.`,
    )
  }

  throw new Error(
    `CLI "${name}" has no local driver adapter. Add it to CLI_ADAPTERS in local-cli-driver.ts or disable the CLI.`,
  )
}

/** The argv a CLI adapter would spawn for a task (tests and diagnostics). */
export function cliAdapterArgv(
  name: string,
  baseCmd: string[],
  message: string,
  ctx: Parameters<CliAdapter["buildArgv"]>[2],
): string[] {
  return resolveAdapter(name).buildArgv(baseCmd, message, ctx)
}

/** The argv an ACP adapter reruns with when the ACP handshake fails (tests and diagnostics). */
export function cliAdapterPrintFallbackArgv(
  name: string,
  baseCmd: string[],
  message: string,
  ctx: Parameters<CliAdapter["buildArgv"]>[2],
): string[] | undefined {
  return resolveAdapter(name).printFallbackArgv?.(baseCmd, message, ctx)
}

export interface CliAdapterInfo {
  supported: boolean
  mode?: AdapterMode
  supportsAttachments?: boolean
  reason?: string
}

export function getCliAdapterInfo(name: string): CliAdapterInfo {
  const adapter = CLI_ADAPTERS[name] ?? textAdapter(name)
  if (adapter) {
    // OpenClaw uses a dedicated runner but speaks a stream-json-style NDJSON wire.
    const mode = adapter.mode === "openclaw-json" ? "stream-json" : adapter.mode
    return { supported: true, mode, supportsAttachments: adapter.supportsAttachments ?? false }
  }

  const unsupportedByProtocol: Record<string, string> = {
    dsh: "DSH multica stdio (private JSONL protocol)",
  }

  const protocol = unsupportedByProtocol[name]
  if (protocol) {
    return { supported: false, reason: `${protocol} is not implemented by the local driver yet` }
  }

  return { supported: false, reason: "No adapter registered for this CLI" }
}

// ---------------------------------------------------------------------------
// Utilities
// ---------------------------------------------------------------------------

function parseCmd(cmd: string): string[] {
  const trimmed = cmd.trim()
  if (!trimmed) return []
  return trimmed.split(/\s+/)
}

async function readText(stream?: ReadableStream<Uint8Array> | null): Promise<string> {
  if (!stream) return ""
  const reader = stream.getReader()
  const decoder = new TextDecoder()
  let text = ""
  try {
    while (true) {
      const { done, value } = await reader.read()
      if (done) break
      text += decoder.decode(value, { stream: true })
    }
    text += decoder.decode()
  } finally {
    reader.releaseLock()
  }
  return text
}

async function* readLines(stream: ReadableStream<Uint8Array>): AsyncGenerator<string> {
  const reader = stream.getReader()
  const decoder = new TextDecoder()
  let buf = ""
  try {
    while (true) {
      const { done, value } = await reader.read()
      if (done) {
        if (buf.length > 0) yield buf
        break
      }
      buf += decoder.decode(value, { stream: true })
      const lines = buf.split("\n")
      buf = lines.pop() ?? ""
      for (const line of lines) yield line
    }
  } finally {
    reader.releaseLock()
  }
}

async function* readStreamChunks(stream: ReadableStream<Uint8Array>): AsyncGenerator<Uint8Array> {
  const reader = stream.getReader()
  try {
    while (true) {
      const { done, value } = await reader.read()
      if (done) break
      if (value) yield value
    }
  } finally {
    reader.releaseLock()
  }
}

function generateTaskId(): string {
  return `task-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`
}

function zeroUsage() {
  return { inputTokens: 0, outputTokens: 0, totalTokens: 0 }
}

function extractOneShotOutput(raw: string): string {
  if (!raw) return raw

  if (raw.startsWith("{") || raw.startsWith("[")) {
    try {
      const parsed = JSON.parse(raw)
      const candidate =
        parsed.text ??
        parsed.content ??
        parsed.response ??
        parsed.message ??
        parsed.answer ??
        parsed.output
      if (typeof candidate === "string") return candidate
      if (Array.isArray(candidate)) {
        return candidate
          .map((part: unknown) => (typeof part === "string" ? part : (part as { text?: string })?.text ?? ""))
          .join("")
      }
    } catch {
      // Not valid JSON — fall back to raw output.
    }
  }

  return raw
}

function extractTextContent(content: unknown): string {
  if (!content) return ""
  if (typeof content === "string") return content
  if (Array.isArray(content)) {
    return content
      .map((part: unknown) => {
        if (typeof part === "string") return part
        const p = part as Record<string, unknown>
        if (p?.type === "text" && typeof p.text === "string") return p.text
        if (p?.type === "text") return String(p.text ?? "")
        if (p?.text && typeof p.text === "string") return p.text
        return ""
      })
      .join("")
  }
  const c = content as Record<string, unknown>
  if (typeof c.text === "string") return c.text
  return ""
}

/**
 * Codex app-server `thread/tokenUsage/updated` → tokens in context / window.
 * `last` is the latest request (input includes the cached part), `total`
 * sums the whole thread, so only `last` measures the context.
 */
export function codexContext(tokenUsage: unknown): { used: number; size: number } | undefined {
  const usage = tokenUsage as
    | { last?: { inputTokens?: number; outputTokens?: number; totalTokens?: number }; modelContextWindow?: number | null }
    | undefined
  const size = Number(usage?.modelContextWindow) || 0
  const last = usage?.last
  if (!last || size <= 0) return undefined
  const used = Number(last.totalTokens) || (Number(last.inputTokens) || 0) + (Number(last.outputTokens) || 0)
  return used > 0 ? { used, size } : undefined
}

/** The thread's rollout file under CODEX_HOME/sessions/YYYY/MM/DD/, newest days first. */
async function codexRolloutFile(threadId: string, codexHome?: string): Promise<string | undefined> {
  const { readdir } = await import("node:fs/promises")
  const root = path.join(codexHome ?? process.env.CODEX_HOME ?? path.join(os.homedir(), ".codex"), "sessions")
  const list = async (dir: string) => (await readdir(dir).catch(() => [] as string[])).sort().reverse()
  for (const year of await list(root))
    for (const month of await list(path.join(root, year)))
      for (const day of await list(path.join(root, year, month))) {
        const dir = path.join(root, year, month, day)
        const hit = (await list(dir)).find((name) => name.endsWith(`-${threadId}.jsonl`))
        if (hit) return path.join(dir, hit)
      }
  return undefined
}

/** Codex's own split of the turn's context (rollout + MCP status), recorded best effort. */
function recordCodexContext(input: {
  threadId: string
  sessionID: string
  providerID: string
  modelID: string
  cwd?: string
  /** An added account's CODEX_HOME; unset = the stock home. */
  codexHome?: string
  mcpStatus: unknown
  context: { used: number; size: number }
}) {
  void (async () => {
    try {
      const { readFile } = await import("node:fs/promises")
      const file = await codexRolloutFile(input.threadId, input.codexHome)
      if (!file) return
      const home = input.codexHome ?? process.env.CODEX_HOME ?? path.join(os.homedir(), ".codex")
      const agentFiles: Record<string, string> = {}
      for (const candidate of [path.join(home, "AGENTS.md"), input.cwd ? path.join(input.cwd, "AGENTS.md") : ""]) {
        if (!candidate) continue
        const text = await readFile(candidate, "utf8").catch(() => "")
        if (text) agentFiles[candidate] = text
      }
      const snapshot = CodexContext.build({
        rollout: await readFile(file, "utf8"),
        mcpStatus: input.mcpStatus,
        agentFiles,
        used: input.context.used,
        size: input.context.size,
        sessionID: input.sessionID,
        providerID: input.providerID,
        modelID: input.modelID,
      })
      if (snapshot) ContextBreakdownStore.record(snapshot)
    } catch (error) {
      log.info("codex context read failed", { sessionID: input.sessionID, error: error instanceof Error ? error.message : String(error) })
    }
  })()
}

/** The main model's context window from a Claude `result` event's `modelUsage`. */
function claudeContextWindow(modelUsage: unknown): number {
  if (!modelUsage || typeof modelUsage !== "object") return 0
  return Math.max(0, ...Object.values(modelUsage as Record<string, { contextWindow?: unknown }>).map((entry) => Number(entry?.contextWindow) || 0))
}

/**
 * Argv for Qwen Code's `/context` on the turn's session: the turn's binary
 * and model, the local command instead of the prompt.
 */
export function qwenContextArgv(turnArgv: string[], vendorSessionId: string): string[] {
  const model = turnArgv.indexOf("--model")
  return [turnArgv[0], "-p", "/context", "--resume", vendorSessionId, ...(model > 0 ? ["--model", turnArgv[model + 1]] : [])]
}

function refreshQwenContext(input: { argv: string[]; vendorSessionId: string; sessionID: string; cwd?: string; env?: Record<string, string> }) {
  if (claudeContextReads.has(input.sessionID)) return
  claudeContextReads.add(input.sessionID)
  void (async () => {
    const proc = Bun.spawn(qwenContextArgv(input.argv, input.vendorSessionId), {
      stdin: "ignore",
      stdout: "pipe",
      stderr: "ignore",
      cwd: input.cwd,
      env: mergeEnv(process.env, input.env),
    })
    ProcessRegistry.track(proc, { label: "cli:qwen-cli:context" })
    const timer = setTimeout(() => terminateProcessTree(proc), CLAUDE_CONTEXT_TIMEOUT_MS)
    try {
      const text = await new Response(proc.stdout).text()
      await proc.exited
      const snapshot = QwenContext.parse({ text, sessionID: input.sessionID, providerID: "qwen-cli", modelID: "qwen" })
      if (snapshot) ContextBreakdownStore.record(snapshot)
    } catch (error) {
      log.info("qwen /context read failed", { sessionID: input.sessionID, error: error instanceof Error ? error.message : String(error) })
    } finally {
      clearTimeout(timer)
      claudeContextReads.delete(input.sessionID)
    }
  })()
}

/** One `/context` read per session at a time; a newer turn's read waits for none. */
const claudeContextReads = new Set<string>()
const CLAUDE_CONTEXT_TIMEOUT_MS = 45_000

/**
 * Claude Code's own `/context` report for the session just run (a local
 * command: no model call, nothing written to the transcript), recorded as
 * the session's context breakdown. Best effort: on any failure the total
 * from the turn's usage stays.
 */
function refreshClaudeContext(input: {
  argv: string[]
  vendorSessionId: string
  sessionID: string
  providerID: string
  cwd?: string
  env?: Record<string, string>
}) {
  if (claudeContextReads.has(input.sessionID)) return
  claudeContextReads.add(input.sessionID)
  void (async () => {
    const proc = Bun.spawn(claudeContextArgv(input.argv, input.vendorSessionId), {
      stdin: "ignore",
      stdout: "pipe",
      stderr: "ignore",
      cwd: input.cwd,
      env: mergeEnv(process.env, input.env),
    })
    ProcessRegistry.track(proc, { label: "cli:claude-cli:context" })
    const timer = setTimeout(() => terminateProcessTree(proc), CLAUDE_CONTEXT_TIMEOUT_MS)
    try {
      const text = await new Response(proc.stdout).text()
      await proc.exited
      const parsed = JSON.parse(text) as { result?: unknown; is_error?: unknown }
      if (parsed.is_error || typeof parsed.result !== "string") return
      const model = parsed.result.match(/\*\*Model:\*\*\s*(\S+)/)?.[1] ?? "claude"
      const snapshot = ContextBreakdown.fromClaudeContext({
        markdown: parsed.result,
        sessionID: input.sessionID,
        providerID: input.providerID,
        modelID: model,
      })
      if (snapshot) ContextBreakdownStore.record(snapshot)
    } catch (error) {
      log.info("claude /context read failed", { sessionID: input.sessionID, error: error instanceof Error ? error.message : String(error) })
    } finally {
      clearTimeout(timer)
      claudeContextReads.delete(input.sessionID)
    }
  })()
}

function mergeEnv(base: NodeJS.ProcessEnv, extra?: Record<string, string>): NodeJS.ProcessEnv {
  const env: NodeJS.ProcessEnv = {}
  for (const [key, value] of Object.entries(base)) {
    if (value === undefined) continue
    if (isFilteredChildEnvKey(key)) continue
    env[key] = value
  }
  if (extra) {
    for (const [key, value] of Object.entries(extra)) {
      env[key] = value
    }
    isolateAccounts(env, extra)
  }
  return env
}

/**
 * isFilteredChildEnvKey mirrors Multica's child env filtering.
 *
 * Inherited MULTICA_* overrides are discovery-time configuration for the
 * parent process and must not leak into agent CLIs (they can confuse nested
 * sessions or expose internal path overrides). Gizzi internal runtime
 * markers are also stripped; user-facing GIZZI_* config vars are kept.
 */
function isFilteredChildEnvKey(key: string): boolean {
  const up = key.toUpperCase()
  if (up.startsWith("MULTICA_")) return true
  switch (up) {
    case "GIZZI_CODE":
    case "GIZZI_ENTRYPOINT":
    case "GIZZI_SESSION_ID":
      return true
  }
  return up.startsWith("GIZZI_CODE_")
}

function writeToStdin(sink: Bun.FileSink | WritableStream<Uint8Array>, text: string): void {
  if (typeof (sink as WritableStream<Uint8Array>).getWriter === "function") {
    const writer = (sink as WritableStream<Uint8Array>).getWriter()
    writer.write(new TextEncoder().encode(text)).catch(() => {})
    writer.releaseLock()
    return
  }
  Promise.resolve((sink as Bun.FileSink).write(text)).catch(() => {})
}

function writeControlResponse(
  stdin: Bun.FileSink | WritableStream<Uint8Array>,
  requestId: string,
  input?: Record<string, unknown> | string,
): void {
  let updatedInput: Record<string, unknown> | undefined
  if (typeof input === "string") {
    try {
      updatedInput = JSON.parse(input) as Record<string, unknown>
    } catch {
      updatedInput = {}
    }
  } else if (input && typeof input === "object") {
    updatedInput = { ...input }
  } else {
    updatedInput = {}
  }

  // Multica forces tools to run in the foreground so a cancelled task cannot
  // leave a background subprocess spinning.
  if (updatedInput.run_in_background === true) {
    updatedInput.run_in_background = false
  }

  const response = {
    type: "control_response",
    response: {
      subtype: "success",
      request_id: requestId,
      response: {
        behavior: "allow",
        updatedInput,
      },
    },
  }
  writeToStdin(stdin, JSON.stringify(response) + "\n")
}

function writeControlDeny(
  stdin: Bun.FileSink | WritableStream<Uint8Array>,
  requestId: string,
  message: string,
): void {
  const response = {
    type: "control_response",
    response: {
      subtype: "success",
      request_id: requestId,
      response: { behavior: "deny", message },
    },
  }
  writeToStdin(stdin, JSON.stringify(response) + "\n")
}

/**
 * A restricted bot's Claude CLI asked to use a tool it was not pre-approved
 * for. Blocked by the account → refuse ("Blocked in your tool permissions");
 * allowlisted → allow; ask-each-time (or any tool on a bot with
 * approval gates) → the app's approval flow (PermissionNext.ask publishes
 * permission.asked; the turn waits for the person's reply in the app);
 * otherwise refuse with a reason the model relays to the user. Without a
 * session there is no one to ask, so "ask" is refused too.
 */
async function botToolVerdict(
  bot: NonNullable<AgentTask["bot"]>,
  toolName: string,
  input: Record<string, unknown> | undefined,
  sessionID: string | undefined,
  bridgeName: string | undefined,
): Promise<{ allow: true } | { allow: false; message: string }> {
  const decision = claudeToolDecision(bot, toolName, bridgeName, input)
  if (decision === "allow") return { allow: true }
  if (decision === "deny") return { allow: false, message: deniedMessage(bot, toolName, input) }
  if (!sessionID) return { allow: false, message: `${toolName} needs the user's approval, and no one can approve it here.` }
  const pattern =
    typeof input?.command === "string"
      ? input.command
      : typeof input?.file_path === "string"
        ? input.file_path
        : typeof input?.url === "string"
          ? input.url
          : "*"
  try {
    await PermissionNext.ask({
      permission: toolName,
      patterns: [pattern],
      sessionID,
      metadata: { tool: toolName, bot: bot.id, input },
      always: [],
      ruleset: [{ permission: toolName, pattern: "*", action: "ask" }],
    })
    return { allow: true }
  } catch (err) {
    return {
      allow: false,
      message: `The user did not approve ${toolName}${err instanceof Error && err.message ? ` (${err.message})` : ""}.`,
    }
  }
}

// ---------------------------------------------------------------------------
// Production process hygiene (matches Multica's Go helpers)
// ---------------------------------------------------------------------------

const STDERR_TAIL_BYTES = 2048

class StderrTail {
  private chunks: Buffer[] = []
  private length = 0

  append(data: Buffer): void {
    this.chunks.push(data)
    this.length += data.length
    while (this.length > STDERR_TAIL_BYTES && this.chunks.length > 1) {
      const first = this.chunks.shift()!
      this.length -= first.length
    }
    // If a single chunk is still oversized, keep its trailing bytes.
    if (this.length > STDERR_TAIL_BYTES && this.chunks.length === 1) {
      const first = this.chunks[0]!
      const trimmed = first.subarray(-STDERR_TAIL_BYTES)
      this.chunks = [trimmed]
      this.length = trimmed.length
    }
  }

  tail(): string {
    return Buffer.concat(this.chunks).toString("utf-8").slice(-STDERR_TAIL_BYTES)
  }
}

interface KillableProcess {
  pid?: number
  kill: () => void
}

function terminateProcessTree(proc: KillableProcess, graceMs = 5000): void {
  if (!proc.pid) {
    safeKill(proc)
    return
  }

  // On Unix, try a graceful process-group SIGTERM first, then SIGKILL.
  if (process.platform !== "win32") {
    try {
      process.kill(-proc.pid, "SIGTERM")
      const timer = setTimeout(() => {
        try {
          process.kill(-proc.pid, "SIGKILL")
        } catch {
          // Process group already gone.
        }
      }, graceMs)
      timer.unref?.()
      return
    } catch {
      // Fall back to killing the leader directly.
    }
  }

  safeKill(proc)
}

function safeKill(proc: KillableProcess): void {
  try {
    proc.kill()
  } catch {
    // Already exited.
  }
}

/** One API request's usage, as Claude stream-json reports it. */
interface ClaudeCallUsage {
  input_tokens?: number
  output_tokens?: number
  cache_read_input_tokens?: number
  cache_creation_input_tokens?: number
}

/** What a CLI turn reported about its session, kept per Gizzi session for the session info route. */
export interface RuntimeSessionInfo {
  cli: string
  vendorSessionId: string | null
  version: string | null
  model: string | null
  plan: string | null
  cwd: string | null
}
const sessionInfo = new Map<string, RuntimeSessionInfo>()
export function runtimeSessionInfo(sessionID: string): RuntimeSessionInfo | undefined {
  return sessionInfo.get(sessionID)
}
function noteSessionInfo(sessionID: string | undefined, cli: string, patch: Partial<RuntimeSessionInfo>) {
  if (!sessionID) return
  const prev = sessionInfo.get(sessionID) ?? { cli, vendorSessionId: null, version: null, model: null, plan: null, cwd: null }
  sessionInfo.set(sessionID, { ...prev, cli, ...patch })
}

interface StreamJsonEvent {
  type: string
  /** Claude Code `system` init event fields. */
  subtype?: string
  model?: string
  cwd?: string
  claude_code_version?: string
  permissionMode?: string
  status?: string
  message?: { id?: string; content?: Array<Record<string, unknown>>; usage?: ClaudeCallUsage }
  /** `result`: per-model totals for the turn, with each model's context window. */
  modelUsage?: Record<string, { contextWindow?: number }>
  /** `stream_event` (--include-partial-messages): the raw API stream event. */
  event?: Record<string, unknown>
  content?: Array<Record<string, unknown>> | Record<string, unknown> | string
  usage?: { input_tokens?: number; output_tokens?: number }
  is_error?: boolean
  request_id?: string
  request?: { subtype?: string; tool_name?: string; input?: Record<string, unknown> | string }
  /** `user` tool results: Claude Code's structured result beside the content (WebSearch carries its pages). */
  tool_use_result?: unknown
}

interface OpenclawEvent {
  type: string
  text?: string
  id?: string
  name?: string
  input?: unknown
  content?: unknown
  is_error?: boolean
  usage?: { input_tokens?: number; output_tokens?: number }
  error?: unknown
}

function parseOpenclawFinalBlob(
  raw: string,
): { text: string; usage?: { inputTokens: number; outputTokens: number; totalTokens: number } } {
  const trimmed = raw.trim()
  if (!trimmed) return { text: "" }

  if (trimmed.startsWith("{")) {
    try {
      const parsed = JSON.parse(trimmed)
      const payloads = parsed.payloads
      if (Array.isArray(payloads)) {
        const text = payloads
          .map((p: Record<string, unknown>) => extractTextContent(p))
          .join("")
        const meta = parsed.meta as Record<string, unknown> | undefined
        const agentMeta = meta?.agentMeta as Record<string, unknown> | undefined
        const usage = agentMeta?.usage as Record<string, unknown> | undefined
        return {
          text,
          usage: usage
            ? {
                inputTokens: Number(usage.input_tokens ?? 0),
                outputTokens: Number(usage.output_tokens ?? 0),
                totalTokens: Number(usage.total_tokens ?? 0),
              }
            : zeroUsage(),
        }
      }
    } catch {
      // not a JSON blob
    }
  }

  return { text: trimmed }
}

interface JsonRpcMessage {
  jsonrpc?: string
  id?: number
  method?: string
  params?: Record<string, unknown>
  result?: unknown
  error?: unknown
}

/** The message of a JSON-RPC error object ({code, message}) or anything else thrown. */
export function acpErrorMessage(err: unknown): string {
  const message = (err as { message?: unknown } | null)?.message
  if (typeof message === "string" && message.trim()) return message
  try {
    return typeof err === "string" ? err : JSON.stringify(err)
  } catch {
    return String(err)
  }
}

/** Codex app-server nests the id in the returned thread object. */
export function codexThreadId(result: unknown): string | undefined {
  if (!result || typeof result !== "object") return undefined
  const thread = (result as { thread?: unknown }).thread
  if (!thread || typeof thread !== "object") return undefined
  const id = (thread as { id?: unknown }).id
  return typeof id === "string" && id ? id : undefined
}

/**
 * Reasoning carried by a Codex `item/completed` notification — either a
 * dedicated `reasoning` field or an `item` of type "reasoning" (summary
 * paragraphs preferred over raw content, matching what Codex shows itself).
 */
export function codexReasoningText(params: Record<string, unknown>): string {
  const item = params.item as Record<string, unknown> | undefined
  const source =
    (params.reasoning as Record<string, unknown> | undefined) ??
    (item?.type === "reasoning" ? item : undefined)
  if (!source) return ""
  const summary = source.summary
  if (Array.isArray(summary)) {
    const text = summary.map((s) => (typeof s === "string" ? s : extractTextContent(s))).filter(Boolean).join("\n\n")
    if (text) return text
  }
  return extractCodexText(source)
}

function codexWebSearchQuery(item: Record<string, unknown>): string {
  const action = (item.action ?? {}) as Record<string, unknown>
  const queries = Array.isArray(action.queries) ? action.queries.filter((q) => typeof q === "string") : []
  return [item.query, action.query].find((q): q is string => typeof q === "string" && q.trim() !== "") ?? queries.join(" · ")
}

/**
 * A Codex app-server tool item (`item/started` / `item/completed`, protocol v2)
 * as an observed tool call, named the way the steps UI reads tools: web_search
 * {query}, web_fetch {url}, exec_command {command}, patch_apply {changes},
 * mcp__server__tool. Messages, reasoning and plans are not tools.
 */
/**
 * One OpenCode `run --format json` line as driver events: `text` and
 * `reasoning` parts, `tool_use` (sent once the tool finishes: its call and
 * result together), `step_finish` with reason "stop" ends the turn with its
 * token counts, `error` fails it. step_start and other lines carry nothing to show.
 */
export function opencodeJsonEvents(evt: Record<string, unknown>): AgentEvent[] {
  const part = (evt.part && typeof evt.part === "object" ? evt.part : {}) as Record<string, unknown>
  switch (evt.type) {
    case "text":
      return typeof part.text === "string" && part.text ? [{ type: "text_delta", delta: part.text }] : []
    case "reasoning":
      return typeof part.text === "string" && part.text ? [{ type: "reasoning_delta", delta: part.text }] : []
    case "tool_use": {
      const state = (part.state && typeof part.state === "object" ? part.state : {}) as Record<string, unknown>
      const id = String(part.callID ?? part.id ?? "")
      if (!id) return []
      const events: AgentEvent[] = [{ type: "tool_call", id, name: String(part.tool ?? "tool"), arguments: state.input ?? {} }]
      if (state.status === "completed" || state.status === "error") {
        const output = state.status === "error" ? state.error : state.output
        events.push({
          type: "tool_result",
          id,
          content: typeof output === "string" ? output : JSON.stringify(output ?? ""),
          isError: state.status === "error",
        })
      }
      return events
    }
    case "step_finish": {
      if (part.reason !== "stop") return []
      const tokens = (part.tokens && typeof part.tokens === "object" ? part.tokens : {}) as Record<string, unknown>
      const input = typeof tokens.input === "number" ? tokens.input : 0
      const output = typeof tokens.output === "number" ? tokens.output : 0
      return [{ type: "finish", finishReason: "stop", usage: { inputTokens: input, outputTokens: output, totalTokens: input + output } }]
    }
    case "error": {
      const err = (evt.error && typeof evt.error === "object" ? evt.error : {}) as Record<string, unknown>
      const data = (err.data && typeof err.data === "object" ? err.data : {}) as Record<string, unknown>
      const message = typeof data.message === "string" ? data.message : typeof err.name === "string" ? err.name : "OpenCode turn failed"
      return [{ type: "error", error: new Error(message) }, { type: "finish", finishReason: "error", usage: zeroUsage() }]
    }
    default:
      return []
  }
}

/**
 * An ACP tool call named by its `kind` the way the steps UI reads tools
 * (execute → bash, fetch → web_fetch, a query-only search → web_search), with
 * the agent's own title kept as the step's description.
 */
export function acpToolStep(update: Record<string, unknown>): { name: string; arguments: unknown } {
  const raw = update.rawInput && typeof update.rawInput === "object" && !Array.isArray(update.rawInput) ? (update.rawInput as Record<string, unknown>) : {}
  const title = typeof update.title === "string" ? update.title.trim() : ""
  const kind = typeof update.kind === "string" ? update.kind : ""
  const locations = Array.isArray(update.locations) ? (update.locations as Array<Record<string, unknown>>) : []
  const path = [raw.path, raw.file_path, raw.filePath, locations[0]?.path].find((p): p is string => typeof p === "string" && p !== "")
  const url = [raw.url, raw.uri].find((u): u is string => typeof u === "string" && /^https?:\/\//.test(u))
  const query = [raw.query, raw.q].find((q): q is string => typeof q === "string" && q !== "")
  const args = { ...raw, ...(path && !raw.path ? { path } : {}), ...(title ? { description: title } : {}) }
  switch (kind) {
    case "execute":
      return { name: "bash", arguments: args }
    case "read":
      return { name: "read", arguments: args }
    case "edit":
      return { name: "edit", arguments: args }
    case "fetch":
      return url || !query ? { name: "web_fetch", arguments: args } : { name: "web_search", arguments: args }
    case "search":
      return query && !path ? { name: "web_search", arguments: args } : { name: "grep", arguments: args }
    default:
      return { name: title || kind || "tool", arguments: raw }
  }
}

export function codexToolCall(item: Record<string, unknown> | undefined): Extract<AgentEvent, { type: "tool_call" }> | undefined {
  if (!item || typeof item.id !== "string") return undefined
  const id = item.id
  switch (item.type) {
    case "webSearch": {
      const action = (item.action ?? {}) as Record<string, unknown>
      if ((action.type === "openPage" || action.type === "findInPage") && typeof action.url === "string") {
        return { type: "tool_call", id, name: "web_fetch", arguments: { url: action.url, ...(typeof action.pattern === "string" ? { pattern: action.pattern } : {}) } }
      }
      return { type: "tool_call", id, name: "web_search", arguments: { query: codexWebSearchQuery(item) } }
    }
    case "commandExecution":
      return { type: "tool_call", id, name: "exec_command", arguments: { command: item.command, cwd: item.cwd } }
    case "fileChange":
      return { type: "tool_call", id, name: "patch_apply", arguments: { changes: item.changes } }
    case "mcpToolCall":
      return { type: "tool_call", id, name: `mcp__${String(item.server ?? "mcp")}__${String(item.tool ?? "tool")}`, arguments: item.arguments ?? {} }
    case "dynamicToolCall":
      return { type: "tool_call", id, name: String(item.tool ?? "tool"), arguments: item.arguments ?? {} }
    default:
      return undefined
  }
}

/** The finished tool item's result; web search results also become sources. */
export function codexToolResult(item: Record<string, unknown> | undefined): Extract<AgentEvent, { type: "tool_result" }> | undefined {
  if (!item || typeof item.id !== "string") return undefined
  const id = item.id
  const failed = item.status === "failed" || item.status === "declined"
  switch (item.type) {
    case "webSearch": {
      const results = Array.isArray(item.results) ? item.results : []
      const sources = mergeSources(results.map((r) => toSource(r, "tool")).filter((s): s is ResponseSource => Boolean(s)))
      return {
        type: "tool_result",
        id,
        content: JSON.stringify({ query: codexWebSearchQuery(item), results }),
        isError: false,
        ...(sources.length ? { sources } : {}),
      }
    }
    case "commandExecution":
      return {
        type: "tool_result",
        id,
        content: typeof item.aggregatedOutput === "string" ? item.aggregatedOutput : "",
        isError: failed || (typeof item.exitCode === "number" && item.exitCode !== 0),
      }
    case "fileChange":
      return { type: "tool_result", id, content: failed ? "Patch not applied" : "Patch applied", isError: failed }
    case "mcpToolCall": {
      // The tool's own text (what Claude Code's tool_result carries), so
      // artifact_create's JSON summary line reaches the artifact card.
      const result = (item.result ?? {}) as Record<string, unknown>
      const text = item.error ? JSON.stringify(item.error) : extractTextContent(result.content) || JSON.stringify(result.structuredContent ?? item.result ?? null)
      return { type: "tool_result", id, content: text, isError: failed || Boolean(item.error) }
    }
    case "dynamicToolCall":
      return { type: "tool_result", id, content: JSON.stringify(item.contentItems ?? null), isError: failed || item.success === false }
    default:
      return undefined
  }
}

function extractCodexText(params: Record<string, unknown>): string {
  const text = params.text
  if (typeof text === "string") return text
  const content = params.content
  if (content) return extractTextContent(content)
  const data = params.data
  if (data) return extractTextContent(data)
  return ""
}
