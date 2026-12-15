import { AsyncCalls } from "./calls"
import { SteerSignal } from "../../primitives/steer-signal"
import { AsyncToolsRules } from "@/shared/async-tools/rules"

export namespace AsyncHold {
  // Per provider attempt. execute() can start before the last parallel call parses.
  export function response() {
    let count = 0
    let finish!: (calls: number) => void
    const done = new Promise<number>((resolve) => { finish = resolve })
    const stream = new TransformStream<any, any>({
      transform(chunk, controller) {
        if (chunk.type === "tool-call") count++
        if (chunk.type === "finish" || chunk.type === "error") finish(count)
        controller.enqueue(chunk)
      },
      flush() { finish(count) },
    })
    return { stream, done }
  }

  export function pending(sessionID: string) {
    return AsyncCalls.history(sessionID).some(({ async: a }) => {
      if (!a) return false
      const merged = new Set(a.results.flatMap(r => r.sent?.merged ?? []))
      return a.results.some(r => !r.sent && !merged.has(r.seq))
    })
  }

  export async function hold(sessionID: string, abort: AbortSignal, seconds?: number) {
    const started = Date.now()
    if (abort.aborted) return "abort"
    if (pending(sessionID)) return "result"
    if (!AsyncCalls.hasRunning(sessionID)) return "idle"
    const stop = new AbortController()
    const signal = AbortSignal.any([abort, stop.signal])
    try {
      const steer = SteerSignal.wait(sessionID, signal).then(() => "user" as const)
      while (true) {
        const timeoutMs = seconds === undefined ? undefined : Math.max(0, seconds * 1000 - (Date.now() - started))
        const event = await Promise.race([steer, AsyncCalls.nextChange(sessionID, { signal, timeoutMs })])
        if (event === "user") return "user"
        if (!event) return "timeout"
        if (event.result || !AsyncCalls.hasRunning(sessionID)) return "result"
      }
    } catch (error) {
      if (!abort.aborted) throw error
      return "abort"
    } finally {
      stop.abort()
    }
  }

  export function canWait(sessionID: string) {
    return AsyncCalls.hasRunning(sessionID) && !pending(sessionID)
  }

  export async function answer(sessionID: string, abort: AbortSignal, calls: number, seconds: number, queued = false) {
    const start = Date.now()
    const reason = calls !== 1 ? undefined : queued ? "user" : await hold(sessionID, abort, seconds)
    return AsyncToolsRules.chooseWaitAnswer({
      messageHasLateResult: reason === "result" || pending(sessionID),
      callStaysRunning: AsyncCalls.hasRunning(sessionID),
      heldSeconds: Math.floor((Date.now() - start) / 1000),
      userMessageInterrupted: reason === "user",
    })
  }
}
