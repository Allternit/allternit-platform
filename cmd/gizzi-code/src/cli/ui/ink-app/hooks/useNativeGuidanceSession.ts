import { useCallback, useEffect, useRef } from 'react'
import type { Dispatch, SetStateAction } from 'react'
import type { ToolUseConfirm } from '../components/permissions/PermissionRequest'
import { createToolStub } from '../remote/remotePermissionBridge'
import { AskUserQuestionTool } from '../tools/AskUserQuestionTool/AskUserQuestionTool'
import type { Message } from '../types/message'
import { createAssistantMessage, createSystemMessage, createUserMessage } from '../utils/messages'
import type { RemoteMessageContent } from '../utils/teleport/api'

export interface NativeGuidanceSession {
  sessionID: string
  request: (path: string, method?: string, body?: unknown) => Promise<any>
  initialPrompt?: string
  model?: { providerID: string; modelID: string }
  agent?: string
}

/** Ink is a client of SessionPrompt here; it never assembles another profile or tool loop. */
export function useNativeGuidanceSession({ config, setMessages, setIsLoading, setToolUseConfirmQueue }: {
  config?: NativeGuidanceSession
  setMessages: Dispatch<SetStateAction<Message[]>>
  setIsLoading: (value: boolean) => void
  setToolUseConfirmQueue: Dispatch<SetStateAction<ToolUseConfirm[]>>
}) {
  const inFlight = useRef(false)
  const first = useRef(false)
  const notice = useCallback((error: unknown) => setMessages(rows => [...rows, createSystemMessage(String(error instanceof Error ? error.message : error), 'error')]), [setMessages])
  const sendMessage = useCallback(async (content: RemoteMessageContent): Promise<boolean> => {
    if (!config) return false
    if (inFlight.current) { notice("A native turn is in progress. Retry after it finishes. No task sent."); return false }
    const blocks = typeof content === 'string' ? [{ type: 'text', text: content }] : content
    let parts: unknown[]
    try { parts = blocks.map((block: any) => {
      if (block.type === 'text') return { type: 'text', text: block.text }
      if (block.type === 'image' && block.source?.type === 'base64') return { type: 'file', mime: block.source.media_type, url: `data:${block.source.media_type};base64,${block.source.data}` }
      throw new Error('This native session cannot send this attachment type. No task sent.')
    }) } catch (error) { notice(error); return false }
    inFlight.current = true
    setIsLoading(true)
    try {
      await config.request(`/session/${config.sessionID}/message`, 'POST', { parts, model: config.model, agent: config.agent })
      return true
    } catch (error) { notice(error); return false }
    finally { inFlight.current = false; setIsLoading(false) }
  }, [config, notice, setIsLoading])
  const cancelRequest = useCallback(() => {
    if (config) void config.request(`/session/${config.sessionID}/abort`, 'POST').catch(notice)
  }, [config, notice])

  useEffect(() => {
    if (!config) return
    let disposed = false
    let timer: ReturnType<typeof setTimeout> | undefined
    const shown = new Set<string>()
    let previous = ''
    let lastError = ''
    const drop = (id: string) => { shown.delete(id); setToolUseConfirmQueue(rows => rows.filter(r => r.toolUseID !== id)) }
    const poll = async () => {
      try {
        const [messages, permissions, questions] = await Promise.all([
          config.request(`/session/${config.sessionID}/messages`), config.request('/permission'), config.request('/question'),
        ])
        if (disposed) return
        const signature = JSON.stringify(messages)
        if (signature !== previous) {
          previous = signature
          const rows: Message[] = []
          for (const message of messages ?? []) {
            const text = (message.parts ?? []).filter((p: any) => p.type === 'text').map((p: any) => p.text).join('\n')
            if (text) rows.push(message.info?.role === 'user' ? createUserMessage({ content: text }) : createAssistantMessage({ content: text }))
            for (const part of message.parts ?? []) if (part.type === 'tool') rows.push(createSystemMessage(`${part.tool}: ${part.state?.title ?? part.state?.status ?? ''}${part.state?.error ? ` — ${part.state.error}` : ''}`, part.state?.error ? 'error' : 'info'))
            if (message.info?.error) rows.push(createSystemMessage(JSON.stringify(message.info.error), 'error'))
          }
          setMessages(rows)
        }
        const live = new Set<string>()
        for (const request of [...(permissions ?? []), ...(questions ?? [])]) {
          if (request.sessionID !== config.sessionID) continue
          const id = `native-guidance-${request.id}`
          live.add(id)
          if (shown.has(id)) continue
          const question = Array.isArray(request.questions)
          const name = question ? AskUserQuestionTool.name : request.permission
          const input: Record<string, any> = question ? { questions: request.questions.map((q: any) => ({ question: q.question, header: String(q.header ?? '').slice(0, 12), options: q.options, multiSelect: !!q.multiple, ...(q.risk ? { risk: q.risk } : {}), ...(q.context ? { context: q.context } : {}), ...(q.plan ? { plan: q.plan } : {}) })) } : { ...(request.metadata ?? {}), patterns: request.patterns }
          if (question && !AskUserQuestionTool.inputSchema.safeParse(input).success) {
            shown.add(id)
            notice('A native question cannot be rendered. The turn is being cancelled; no answer was fabricated.')
            void config.request(`/session/${config.sessionID}/abort`, 'POST').catch(notice)
            continue
          }
          const answer = async (reply: string, updated?: Record<string, any>) => {
            try {
              if (question && reply !== 'reject') {
                const answers = request.questions.map((q: any) => {
                  const value = updated?.answers?.[q.question] ?? ''
                  return q.multiple && !q.options.some((o: any) => o.label === value) ? String(value).split(', ').filter(Boolean) : value ? [value] : []
                })
                await config.request(`/question/${request.id}/reply`, 'POST', { answers })
              } else await config.request(`/${question ? 'question' : 'permission'}/${request.id}/${question ? 'reject' : 'reply'}`, 'POST', question ? {} : { reply })
              drop(id)
            } catch (error) { notice(error) }
          }
          shown.add(id)
          const confirm: ToolUseConfirm = {
            assistantMessage: createAssistantMessage({ content: [{ type: 'tool_use', id, name, input }] as never }),
            tool: question ? AskUserQuestionTool : createToolStub(name), description: question ? 'Native session question' : `${name} requires permission`,
            input, toolUseContext: {} as ToolUseConfirm['toolUseContext'], toolUseID: id,
            permissionResult: { behavior: 'ask', message: question ? 'Native session question' : `${name} requires permission` }, permissionPromptStartTimeMs: Date.now(),
            onUserInteraction() {}, onAbort: () => { void answer('reject') },
            onAllow: updated => { void answer('once', updated) }, onReject: () => { void answer('reject') }, async recheckPermission() {},
          }
          setToolUseConfirmQueue(rows => [...rows.filter(r => r.toolUseID !== id), confirm])
        }
        for (const id of shown) if (!live.has(id)) drop(id)
      } catch (error) { if (!disposed && String(error) !== lastError) { lastError = String(error); notice(error) } }
      if (!disposed) timer = setTimeout(() => { void poll() }, 500)
    }
    void poll()
    return () => { disposed = true; clearTimeout(timer); setToolUseConfirmQueue(rows => rows.filter(r => !r.toolUseID.startsWith('native-guidance-'))); if (inFlight.current) void config.request(`/session/${config.sessionID}/abort`, 'POST').catch(() => {}) }
  }, [config, notice, setIsLoading, setMessages, setToolUseConfirmQueue])
  useEffect(() => {
    if (!config?.initialPrompt || first.current) return
    first.current = true
    void sendMessage(config.initialPrompt)
  }, [config, sendMessage])
  return { isRemoteMode: !!config, sendMessage, cancelRequest, disconnect: cancelRequest }
}
