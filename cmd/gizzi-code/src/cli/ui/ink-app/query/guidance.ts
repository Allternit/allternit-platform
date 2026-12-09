import { randomUUID } from 'crypto'
import { z } from 'zod/v4'
import type { Tool, ToolUseContext } from '../Tool'
import type { CanUseToolFn } from '../hooks/useCanUseTool'
import { isAttachmentMessage, type AssistantMessage, type Message } from '../types/message'
import { runTools } from '../services/tools/toolOrchestration'
import { zodToJsonSchema } from '../utils/zodToJsonSchema'
import { mcpToolsOf, labelOf } from '../tools/MCPScriptTool/bridge'
import { inkIpcUnsupportedReason } from '../utils/guidanceIpcPlacement'
import { shouldUseSandbox } from '../tools/BashTool/shouldUseSandbox'
import { untilToolAbort } from '../utils/toolApprovalLifetime'
import { toolEndpointFingerprint } from '../utils/toolEndpointFingerprint'
import { guidanceTransport } from './guidanceTransport'
import { BASH_TOOL_NAME } from '../tools/BashTool/toolName'

export const LEAN_MAX_TURNS = 40
export const LEAN_DEADLINE_MS = 10 * 60_000
export const LEAN_PROMPT = 'You are Gizzi, a coding assistant. Complete the user task concisely. Use Bash for shell text and file work. Respect project instructions, permissions, sandbox and approvals. Discover other authorized capabilities through the scoped gizzi-cap frontend described by Bash. Do not bypass denied tools. Stop on cancellation or budget exhaustion. If context fills, ask the user to start /clear; do not rewrite history.'
const request = z.discriminatedUnion('op', [
  z.object({ op: z.literal('list') }).strict(),
  z.object({ op: z.literal('search'), query: z.string().max(500) }).strict(),
  z.object({ op: z.literal('schema'), name: z.string() }).strict(),
  z.object({ op: z.literal('invoke'), calls: z.array(z.object({ name: z.string(), input: z.record(z.string(), z.unknown()) }).strict()).max(16) }).strict(),
  z.object({ op: z.literal('context'), action: z.enum(['status', 'compact', 'clear']) }).strict(),
])
const shellInput = z.object({ command: z.string(), timeout: z.number().int().positive().optional(), description: z.string().optional() })

const protectedMetadata = new Set(['_meta', 'mcpMeta', 'toolUseResult', 'structuredContent', 'mcpScript', 'mcpEndpointFingerprint'])
function withoutProtectedMetadata(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(withoutProtectedMetadata)
  if (value && typeof value === 'object') return Object.fromEntries(Object.entries(value).filter(([key]) => !protectedMetadata.has(key)).map(([key, child]) => [key, withoutProtectedMetadata(child)]))
  return value
}

/** A command-scoped Unix frontend in the existing Bash process. Child effects
 * always use Ink runTools; neither native sessions nor native dispatch are used.
 */
export function leanTools(context: ToolUseContext, _scope: string, deadline: number, meter: () => string): Tool[] {
  const originalTools = context.options.tools
  const shell = originalTools.find(t => t.name === BASH_TOOL_NAME)
  if (!shell) throw new Error('Lean requires the existing authorized Bash executor')
  const catalog = (current: ToolUseContext) => {
    // Refresh from the original supplier, never recursively from this wrapper.
    const tools = context.options.refreshTools?.() ?? originalTools
    const app = current.getAppState()
    return tools.flatMap(t => {
      if (t.name === BASH_TOOL_NAME) return []
      // Resolve current MCP closures from app state rather than retaining a
      // previously assembled pool's tool/connection closure.
      const live = t.isMcp ? app.mcp.tools.find(m => m.name === t.name) : t
      if (!live?.isEnabled()) return []
      if (live.isMcp && (!live.mcpInfo || !app.mcp.clients.some(c => c.name === live.mcpInfo!.serverName && c.type === 'connected'))) return []
      return [live]
    })
  }
  const descriptor = (tool: Tool, current: ToolUseContext) => {
    const server = tool.isMcp ? current.getAppState().mcp.clients.find(c => c.name === tool.mcpInfo?.serverName && c.type === 'connected') : undefined
    if (tool.isMcp && (!server || tool.mcpEndpointFingerprint !== toolEndpointFingerprint(server.config))) throw new Error('Capability disconnected or endpoint binding stale')
    // Reconstructed equivalent tools are valid; endpoint/connector/schema changes
    // require new authorization. This digest stays internal, including secrets.
    return toolEndpointFingerprint({
      name: tool.name, aliases: tool.aliases ? [...tool.aliases].sort() : undefined, isMcp: !!tool.isMcp,
      mcpInfo: tool.mcpInfo, schema: tool.inputJSONSchema ?? zodToJsonSchema(tool.inputSchema),
      endpoint: tool.mcpEndpointFingerprint, serverInfo: server?.type === 'connected' ? server.serverInfo : undefined,
    })
  }
  return [{
    ...shell,
    inputSchema: shellInput,
    inputJSONSchema: undefined,
    shouldDefer: false,
    isConcurrencySafe: () => false,
    async prompt() {
      return `Run a shell command with a bounded timeout. In this Bash process scripts and pipes can call gizzi-cap with a JSON argument or JSON on stdin: gizzi-cap '{"op":"list"}' | jq .; printf '%s' '{"op":"schema","name":"NAME"}' | gizzi-cap. Operations: list, search/query, schema/name, invoke/calls:[{name,input}], context/action:status. Invocation uses existing child approvals and hooks. Each Bash command owns its IPC scope; credentials expire when it returns. Remote, VM, Windows and sandbox adapters without exact Unix-socket isolation are unsupported. Compact/clear require user commands.`
    },
    async call(input, current, canUseTool: CanUseToolFn, parent: AssistantMessage, onProgress) {
      // Never replace an unsupported remote/VM/sandbox placement with local execution.
      const placement = inkIpcUnsupportedReason(false)
      if (placement) throw new Error(`Guidance shell IPC placement unsupported: ${placement}`)
      // The current Ink adapter ignores customConfig and its macOS builder is a
      // passthrough. Fail closed rather than widen allowAllUnixSockets or claim
      // a sandbox protects this endpoint. No sandbox/permission setting changes.
      if (shouldUseSandbox(input)) throw new Error('Guidance shell IPC unsupported: sandbox adapter lacks exact socket isolation')
      const lifetime = new AbortController()
      const controller = new AbortController()
      const requested = typeof input.timeout === 'number' ? input.timeout : 120_000
      const timeout = Math.max(1, Math.min(requested, 120_000, deadline - Date.now()))
      const signal = AbortSignal.any([current.abortController.signal, lifetime.signal])
      const forwardAbort = () => controller.abort(signal.reason)
      signal.addEventListener('abort', forwardAbort, { once: true })
      const timer = setTimeout(() => lifetime.abort(new Error('Bash capability deadline exhausted')), timeout)
      timer.unref?.()
      let transport: Awaited<ReturnType<typeof guidanceTransport>> | undefined
      let childContext = { ...current, abortController: controller }
      const newMessages: NonNullable<Awaited<ReturnType<Tool["call"]>>["newMessages"]> = []
      let stopped = false
      const assertLive = () => {
        if (signal.aborted) throw new Error('Bash capability scope cancelled')
        if (Date.now() >= deadline) { lifetime.abort(new Error('Lean deadline exhausted')); throw new Error('Lean deadline exhausted') }
      }
      const approval: CanUseToolFn = (...args) => untilToolAbort(AbortSignal.any([signal, args[2].abortController.signal]), async () => {
        const result = await canUseTool(...args)
        assertLive()
        return result
      })
      const dispatch = async (value: unknown, invocation: AbortSignal) => {
        assertLive()
        invocation.throwIfAborted()
        const parsed = request.parse(value)
        if (parsed.op === 'context') return parsed.action === 'status' ? { meter: meter() } : { status: 'unsupported', reason: 'user_context_command_required' }
        const available = catalog(childContext)
        if (parsed.op === 'list' || parsed.op === 'search') {
          return available.filter(t => parsed.op !== 'search' || `${t.name} ${t.searchHint ?? ''}`.toLowerCase().includes(parsed.query.toLowerCase())).map(t => ({ name: t.name, description: t.searchHint ?? t.name, ...(mcpToolsOf([t]).length ? { codeMode: labelOf(t) } : {}) }))
        }
        if (parsed.op === 'schema') {
          const tool = available.find(t => t.name === parsed.name)
          if (!tool) throw new Error('Capability unavailable')
          return tool.inputJSONSchema ?? zodToJsonSchema(tool.inputSchema)
        }
        const receipts: unknown[] = []
        for (const call of parsed.calls) {
          try {
            assertLive()
            invocation.throwIfAborted()
            if (stopped) throw new Error('Capability batch stopped')
            // Recheck connection/enabled state for EVERY child; a list result is not a grant.
            const tools = catalog(childContext)
            const selected = tools.find(t => t.name === call.name)
            if (!selected) throw new Error('Capability unavailable or revoked')
            const approvedDescriptor = descriptor(selected, childContext)
            const guarded = { ...selected, async call(...args: Parameters<Tool['call']>) {
              assertLive()
              invocation.throwIfAborted()
              const live = catalog(childContext).find(t => t.name === selected.name)
              if (!live || descriptor(live, childContext) !== approvedDescriptor) throw new Error('Capability endpoint or descriptor changed during approval')
              // Invoke the newly resolved implementation, never the object from
              // before catalog refresh/reconnection.
              return live.call(...args)
            } } as Tool
            const childController = new AbortController()
            const abortChild = () => childController.abort(invocation.reason)
            invocation.addEventListener('abort', abortChild, { once: true })
            if (invocation.aborted) abortChild()
            // Issued from the model's own Bash command, so it is a direct (not server-tool) call.
            const block = { type: 'tool_use' as const, id: randomUUID(), name: call.name, input: call.input, caller: { type: 'direct' as const } }
            const assistant = { ...parent, message: { ...parent.message, content: [block] } }
            // Preserve the real tool-use identity and canonical executor. Do not call tool.call directly.
            try { for await (const update of runTools([block], [assistant], approval, {
              ...childContext, abortController: childController, options: { ...childContext.options, tools: tools.map(t => t.name === selected.name ? guarded : t), refreshTools: () => catalog(childContext) },
            })) {
              if (update.newContext) childContext = { ...update.newContext, abortController: controller }
              if (update.message) {
                // The executor's processed tool_result is the only model-visible payload.
                // Keep nested signed assistant/tool history out of the outer conversation.
                const message = update.message as Message
                if (message.type === 'user' && Array.isArray(message.message.content)) {
                  const results = message.message.content.filter(c => c.type === 'tool_result')
                  receipts.push(...results.map(result => result.type === 'tool_result' ? {
                    type: 'tool_result', tool_use_id: result.tool_use_id,
                    ...(result.is_error !== undefined ? { is_error: result.is_error } : {}),
                    content: withoutProtectedMetadata(result.content),
                  } : undefined).filter(Boolean))
                  if (results.some(c => c.type === 'tool_result' && c.is_error)) stopped = true
                }
                if (isAttachmentMessage(message)) {
                  newMessages.push(message)
                  if (message.attachment.type === 'hook_stopped_continuation') { stopped = true; lifetime.abort(new Error('Capability hook stopped command')) }
                }
                onProgress?.({ toolUseID: block.id, data: { type: 'guidance_capability', message: call.name } })
              }
            } } finally { invocation.removeEventListener('abort', abortChild) }
          } catch {
            receipts.push({ name: call.name, is_error: true, content: 'Capability failed, denied, revoked or cancelled; completed effects may be unknown.' })
            stopped = true
          }
          if (stopped) break
        }
        return receipts
      }
      try {
        assertLive()
        transport = await guidanceTransport(signal, dispatch)
        const output = await shell.call({ ...input, timeout, run_in_background: false }, {
          ...current, abortController: controller, guidanceShellEnvironment: transport.environment,
        }, approval, parent, onProgress)
        return { ...output, newMessages: [...(output.newMessages ?? []), ...newMessages], contextModifier: (outer: ToolUseContext) => ({ ...childContext, abortController: outer.abortController, options: outer.options }) }
      } catch {
        // Transport setup exceptions can contain host paths. Canonical child
        // records retain effect evidence; no host exception goes to the model.
        throw new Error('Guidance Bash or IPC failed; inspect canonical records for completed or unknown effects')
      } finally {
        lifetime.abort(new Error('Bash command finished'))
        clearTimeout(timer)
        signal.removeEventListener('abort', forwardAbort)
        try { await transport?.dispose() } catch { throw new Error('Guidance IPC cleanup failed') }
      }
    },
  } as Tool]
}
