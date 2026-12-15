import { AsyncLocalStorage } from "node:async_hooks"

// Keep the request bound to the stream attempt. A session may run helpers
// concurrently, and a wait must never replay a different request.
export namespace AsyncPrewarm {
  type Replay = (signal: AbortSignal) => Promise<Response>
  export type Attempt = { replay?: Replay }
  export const scope = new AsyncLocalStorage<Attempt>()

  export function capture(url: string, raw: string, send: (body: string, signal: AbortSignal) => Promise<Response>) {
    const attempt = scope.getStore()
    if (!attempt || !/^https:\/\/api\.anthropic\.com\/v1\/messages(?:\?|$)/.test(url)) return
    const request = JSON.parse(raw)
    if (request.thinking?.type === "enabled" || request.output_config?.format ||
        ["any", "tool"].includes(request.tool_choice?.type) || !raw.includes('"cache_control"')) return
    const body = JSON.stringify({ ...request, stream: false, max_tokens: 0 })
    attempt.replay = signal => send(body, signal)
  }

  export function start(attempt: Attempt, minutes: number) {
    const replay = attempt.replay
    if (!replay || minutes <= 0) return () => {}
    const until = Date.now() + minutes * 60_000
    const stop = new AbortController()
    const timer = setInterval(async () => {
      if (Date.now() >= until) return clearInterval(timer)
      try {
        const response = await replay(AbortSignal.any([stop.signal, AbortSignal.timeout(30_000)]))
        await response.body?.cancel()
        if (!response.ok) clearInterval(timer)
      } catch { clearInterval(timer) }
    }, 270_000)
    return () => { clearInterval(timer); stop.abort() }
  }
}
