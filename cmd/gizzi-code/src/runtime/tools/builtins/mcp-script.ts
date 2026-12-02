import z from "zod/v4"
import { Tool } from "@/runtime/tools/builtins/tool"
import DESCRIPTION from "@/runtime/tools/builtins/mcp-script.txt"
import { ScriptSandbox } from "@/runtime/services/mcp/script-sandbox"
import { McpScriptShared } from "@/runtime/tools/builtins/mcp-script-shared"
import { PermissionNext } from "@/runtime/tools/guard/permission/next"
import { Bus } from "@/shared/bus"
import { ToolDedupe } from "@/runtime/tools/dedupe"
import { KernelTurn } from "@/runtime/kernel/compilers/turn-hook"
import type { ToolCallOptions } from "ai"

/**
 * Code Mode (MCP 2027 step 5): `mcp_script { script }` runs one TypeScript
 * script that calls several MCP tools, inside the QuickJS sandbox. The model
 * gets only the script's return value (<= 8 KB); the script, the call log and
 * the result ride `metadata.mcpScript` to the app part.
 *
 * Flag `mcp.codeMode` (default on): set GIZZI_DISABLE_MCP_CODE_MODE=1 to turn it off.
 */
export namespace McpScript {
  export const ID = McpScriptShared.ID
  export const enabled = McpScriptShared.enabled
  export const bridgeName = McpScriptShared.bridgeName
  export const tsType = McpScriptShared.tsType
  export const declarations = McpScriptShared.declarations
  export const toJavaScript = McpScriptShared.toJavaScript
  export const scriptValue = McpScriptShared.scriptValue

  /** One MCP tool offered this turn, bound to the session loop's wrapped execute. */
  export interface Entry extends McpScriptShared.Declared {
    key: string
    /** The same call a model MCP tool call takes (gates, approvals, dedupe, dispatcher). */
    concurrency?: "independent_read"
    validateInput?: (args: Record<string, unknown>) => void
    call(args: Record<string, unknown>, ctx: Tool.Context): Promise<unknown>
  }

  // Per-session entries for the current turn (prompt.ts sets them each turn).
  const sessions = new Map<string, Entry[]>()
  const MAX_SESSIONS = 200

  export function register(sessionID: string, entries: Entry[]) {
    sessions.delete(sessionID)
    ScriptSandbox.assertNames(entries)
    sessions.set(sessionID, entries.map(e => Object.freeze({ ...e,
      inputSchema: e.inputSchema === undefined ? undefined : JSON.parse(ScriptSandbox.jsonValue(e.inputSchema, ScriptSandbox.LIMITS.argumentBytes)),
      outputSchema: e.outputSchema === undefined ? undefined : JSON.parse(ScriptSandbox.jsonValue(e.outputSchema, ScriptSandbox.LIMITS.argumentBytes)),
    })))
    while (sessions.size > MAX_SESSIONS) sessions.delete(sessions.keys().next().value as string)
  }

  // The raw CallToolResult of a bridged call, keyed by the options object the
  // bridge passed in (the wrapped execute returns model-ready output only).
  const raw = new WeakMap<object, unknown>()
  export function noteRaw(opts: object, result: unknown) {
    raw.set(opts, result)
  }
  export function takeRaw(opts: object): unknown {
    const result = raw.get(opts)
    raw.delete(opts)
    return scriptValue(result)
  }

  /**
   * Each call a script makes gets its own id, `<script call id>:<n>`, so the
   * prefix is the parent link. Keyed by it: the running-part metadata update
   * (finds no part, so the mcp_script part is never written over), the proxy's
   * one-shot approval (one call can't consume or clear another's) and the
   * permission ask.
   */
  export function nestedCallID(parent: string | undefined, n: number): string {
    return `${parent ?? ""}:${n}`
  }
  /** True when `callID` is a call made from inside the script whose id is `parent`. */
  export function isNestedOf(callID: string | undefined, parent: string | undefined): boolean {
    return callID !== undefined && parent !== undefined && callID.startsWith(`${parent}:`)
  }

  // Options objects of calls made from a script (not by the model).
  const scripted = new WeakSet<object>()
  /** The options a bridged call hands the wrapped execute; marked as a script call. */
  export function callOptions(ctx: Tool.Context): ToolCallOptions {
    const opts = { toolCallId: ctx.callID ?? "", abortSignal: ctx.abort, messages: [] } as ToolCallOptions
    scripted.add(opts)
    return opts
  }
  /**
   * ToolDedupe for model calls only. A script is explicit code: two identical
   * calls in it (a poll, a retry) both run, and a script call never shares a
   * model call's promise or gets the "repeated call" reminder.
   */
  export function dedupe<T>(opts: object, input: Parameters<typeof ToolDedupe.execute<T>>[0]): Promise<T> {
    return scripted.has(opts) ? input.run() : ToolDedupe.execute<T>(input)
  }

  export function entries(sessionID: string): Entry[] {
    return [...(sessions.get(sessionID) ?? [])]
  }

  /**
   * Called by the session loop after the MCP tools are added: offers
   * `mcp_script` only when the flag is on and 2+ MCP tools are connected, and
   * adds the typed declarations to its description.
   */
  export function attach(tools: Record<string, { description?: string }>, sessionID: string, list: Entry[]) {
    const tool = tools[ID]
    if (!tool) return
    if (!enabled() || list.length < 2) {
      delete tools[ID]
      sessions.delete(sessionID)
      return
    }
    register(sessionID, list)
    tool.description = `${tool.description ?? DESCRIPTION}\n\n<declarations>\n${declarations(list)}\n</declarations>`
  }
}

export const McpScriptTool = Tool.define(McpScript.ID, {
  description: DESCRIPTION,
  parameters: z.object({
    script: z
      .string()
      .min(1)
      .max(ScriptSandbox.LIMITS.sourceBytes)
      .describe("TypeScript: the body of an async function. Call tools as `await <server>.<tool>(args)` and `return` the result."),
  }),
  async execute(params, ctx) {
    const list = McpScript.entries(ctx.sessionID)
    if (list.length < 2) throw new Error("Code Mode needs 2 or more connected MCP tools in this chat.")

    // Time spent waiting on the person's approval does not count toward the 60 s limit.
    const clock = McpScriptShared.approvalClock()
    const offAsked = Bus.subscribe(PermissionNext.Event.Asked, event => {
      const p = event.properties
      if (p.sessionID === ctx.sessionID && McpScript.isNestedOf(p.tool?.callID, ctx.callID)) clock.begin(p.id, p.tool!.callID!)
    })
    const offReplied = Bus.subscribe(PermissionNext.Event.Replied, event => clock.end(event.properties.requestID))
    // Native independent reads still ask normally. Mixed runnable work must not be discounted.
    const approvalWaitMs = () => clock.milliseconds()

    let js: string
    try {
      js = McpScript.toJavaScript(params.script)
    } catch (error) {
      offAsked()
      offReplied()
      throw new Error(`The script has a syntax error: ${error instanceof Error ? error.message : String(error)}`)
    }

    let run: ScriptSandbox.RunResult
    const childIDs: string[] = []
    try {
      run = await ScriptSandbox.run({
        js,
        executionId: ctx.callID,
        abort: ctx.abort,
        approvalWaitMs,
        onCallUpdate: call => clock.activity(call.id, call.status),
        bridges: list.map((e) => ({
          server: e.server,
          tool: e.tool,
          description: e.description, inputSchema: e.inputSchema, outputSchema: e.outputSchema,
          // Parallel reads require explicit rollout; MCP annotations cannot set this field.
          concurrency: process.env.GIZZI_CODE_MODE_CONCURRENCY === "1" ? e.concurrency : undefined,
          validateInput: e.validateInput ?? McpScriptShared.validator(e.inputSchema),
          call: async (args, invocation) => {
            const callID = invocation!.id; childIDs.push(callID)
            // No output-schema throw here: the call has already run, so a shape
            // mismatch must never report a completed effect as failed.
            try {
              return await e.call(args, { ...ctx, callID, abort: invocation!.signal })
            } catch (error) {
              // Permission refusals are a known outcome (nothing ran), not a tool failure.
              if (error instanceof PermissionNext.RejectedError || error instanceof PermissionNext.CorrectedError || error instanceof PermissionNext.DeniedError)
                throw new ScriptSandbox.BridgeError("PERMISSION_DENIED", error.message)
              throw error
            }
          },
        })),
      })
    } finally {
      offAsked()
      offReplied()
      // The inner calls' gate decisions belong to this call's kernel record.
      for (const id of childIDs)
        for (const d of KernelTurn.takeGateDecisions(id)) KernelTurn.noteGateDecision(ctx.callID, d)
    }

    const servers = [...new Set(run.calls.map((c) => c.server))]
    const output = run.ok ? (run.status === "completed" ? run.result || "(the script returned nothing)" : `Script status: ${run.status}. ${run.result}`) : `Script status: ${run.status}. ${run.error}`
    return {
      title: `${run.calls.length} MCP call${run.calls.length === 1 ? "" : "s"}`,
      output,
      metadata: {
        // Display only (decision 3): the model reads `output` and nothing else.
        mcpScript: {
          version: run.version, executionId: run.executionId, status: run.status, diagnostics: run.diagnostics,
          lang: "ts" as const,
          script: params.script,
          servers,
          calls: run.calls,
          durationMs: run.durationMs,
          result: run.ok ? run.result : "",
        },
        ...(run.ok ? {} : { error: run.error }),
        // The sandbox already capped the result at 8 KB.
        truncated: false,
      },
    }
  },
})
