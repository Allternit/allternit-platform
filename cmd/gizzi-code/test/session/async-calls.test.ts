/**
 * AsyncCalls registry (handoffs/async-tools-2026-12-10 PLAN.md S5): a fake
 * clock drives the timers, the store is the real one. Shows the rows a call
 * leaves (running -> progress -> final), a deadline end, and restart recovery.
 */
import { afterEach, describe, expect, test } from "bun:test"
import { Instance } from "../../src/runtime/context/project/instance"
import { Session } from "../../src/runtime/session"
import { MessageV2 } from "../../src/runtime/session/message-v2"
import { BackgroundTask } from "../../src/runtime/session/background-task"
import { AsyncHold } from "../../src/runtime/session/async/hold"
import { SteerSignal } from "../../src/runtime/primitives/steer-signal"
import { AsyncCalls } from "../../src/runtime/session/async/calls"
import { AsyncToolsContract } from "../../src/shared/async-tools/contract"
import { AsyncToolsText } from "../../src/shared/async-tools/text"
import { Identifier } from "../../src/shared/id/id"
import { tmpdir } from "../fixture/fixture"

/** Manual clock: timers fire only on `advance`. */
function fakeClock(start = 1_000_000) {
  let now = start
  let nextID = 1
  const timers = new Map<number, { at: number; fn: () => void }>()
  const clock: AsyncCalls.Clock = {
    now: () => now,
    setTimeout: (fn, ms) => {
      const id = nextID++
      timers.set(id, { at: now + Math.max(0, ms), fn })
      return id
    },
    clearTimeout: (handle) => {
      timers.delete(handle as number)
    },
  }
  return {
    clock,
    get now() {
      return now
    },
    advance(ms: number) {
      const target = now + ms
      for (;;) {
        let due: [number, { at: number; fn: () => void }] | undefined
        for (const entry of timers) if (entry[1].at <= target && (!due || entry[1].at < due[1].at)) due = entry
        if (!due) break
        timers.delete(due[0])
        now = due[1].at
        due[1].fn()
      }
      now = target
    },
  }
}

function deferred<T>() {
  let resolve!: (value: T) => void
  let reject!: (error: unknown) => void
  const promise = new Promise<T>((res, rej) => {
    resolve = res
    reject = rej
  })
  return { promise, resolve, reject }
}

const config = (over?: Partial<AsyncToolsContract.Config>): AsyncToolsContract.Config => ({
  ...AsyncToolsContract.DEFAULTS,
  ...over,
})

/** A session with one assistant message and a running tool part, as the processor leaves it when a call parses. */
async function toolCall(tool: string, input: Record<string, unknown>, root: string) {
  const session = await Session.create({})
  const user = await Session.updateMessage({
    id: Identifier.ascending("message"),
    sessionID: session.id,
    role: "user",
    agent: "build",
    model: { providerID: "anthropic", modelID: "claude-opus-5-5" },
    time: { created: Date.now() },
  })
  const assistant = await Session.updateMessage({
    id: Identifier.ascending("message"),
    parentID: user.id,
    role: "assistant",
    mode: "build",
    agent: "build",
    sessionID: session.id,
    path: { cwd: root, root },
    cost: 0,
    tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
    modelID: "claude-opus-5-5",
    providerID: "anthropic",
    time: { created: Date.now() },
  })
  const callID = `toolu_${Identifier.ascending("part")}`
  const part = (await Session.updatePart({
    id: Identifier.ascending("part"),
    messageID: assistant.id,
    sessionID: session.id,
    type: "tool",
    callID,
    tool,
    state: { status: "running", input, time: { start: Date.now() } },
  })) as MessageV2.ToolPart
  return { session, assistant, callID, part }
}

async function readPart(sessionID: string, partID: string): Promise<MessageV2.ToolPart> {
  const messages = await Session.messages({ sessionID })
  for (const m of messages) for (const p of m.parts) if (p.id === partID && p.type === "tool") return p
  throw new Error(`part ${partID} not found`)
}

/** Resolves on the call's final event (completed or failed). */
function nextEnd(sessionID: string): Promise<AsyncToolsContract.ToolAsyncUpdated> {
  return new Promise((resolve) => {
    const off = AsyncCalls.onChange(sessionID, (event) => {
      if (event.phase === "running") return
      off()
      resolve(event)
    })
  })
}

afterEach(() => AsyncCalls.useClock())

describe("AsyncCalls registry", () => {
  test("auto policy: running first result, batched progress, short final; Stop does not end the call", async () => {
    await using tmp = await tmpdir({ git: true })
    await Instance.provide({
      directory: tmp.path,
      fn: async () => {
        const time = fakeClock()
        AsyncCalls.useClock(time.clock)
        const { session, assistant, callID, part } = await toolCall("bash", { command: "make all" }, tmp.path)
        const events: AsyncToolsContract.ToolAsyncUpdated[] = []
        const off = AsyncCalls.onChange(session.id, (e) => events.push(e))

        const work = deferred<AsyncCalls.Output>()
        let callSignal: AbortSignal | undefined
        const turn = new AbortController()
        const answer = AsyncCalls.run({
          sessionID: session.id,
          messageID: assistant.id,
          callID,
          tool: "bash",
          args: { command: "make all" },
          turnAbort: turn.signal,
          config: config({ autoAfterSeconds: 15 }),
          enabled: true,
          execute: (signal) => {
            callSignal = signal
            return work.promise
          },
        })

        // Output before the switch is held back; the first result carries none.
        expect(AsyncCalls.observe(session.id, callID, { metadata: { output: "compiling a\n" } })).toBe(false)
        time.advance(15_000)
        const first = await answer
        const ref = (first.metadata as { asyncRef: string }).asyncRef
        expect(ref).toStartWith("tsk")
        expect(String(first.output)).toContain(ref)
        expect(String(first.output)).toContain("still running")
        expect(String(first.output)).not.toContain("compiling")

        let stored = await readPart(session.id, part.id)
        expect(stored.state.status).toBe("running")
        expect(stored.async).toMatchObject({ ref, policy: "auto", phase: "running", results: [] })
        expect(stored.async!.first.output).toBe(String(first.output))
        expect(stored.async!.deadline).toBe(time.now - 15_000 + 120 * 60_000)
        expect(await BackgroundTask.get(ref)).toMatchObject({ kind: "tool", status: "running", parentSessionID: session.id })
        expect(AsyncCalls.running(session.id)).toEqual([{ callID, tool: "bash", ref, since: time.now }])

        const wait = new AbortController()
        expect(await AsyncHold.answer(session.id, wait.signal, 2, 30)).toBe(AsyncToolsText.noNews(0))
        const steering = AsyncHold.answer(session.id, wait.signal, 1, 30)
        SteerSignal.notify(session.id)
        expect(await steering).toContain(AsyncToolsText.userMessageSuffix)
        expect(SteerSignal.waiting(session.id)).toBe(0)
        const timed = AsyncHold.hold(session.id, wait.signal, 1)
        time.advance(1000)
        expect(await timed).toBe("timeout")
        const aborted = AsyncHold.hold(session.id, wait.signal)
        wait.abort()
        expect(await aborted).toBe("abort")
        expect(SteerSignal.waiting(session.id)).toBe(0)

        // E-1: Stop ends the turn, the async call keeps running.
        turn.abort()
        expect(callSignal!.aborted).toBe(false)

        // Progress: what arrived before the switch plus new output, one batch.
        expect(AsyncCalls.observe(session.id, callID, { metadata: { output: "compiling a\ncompiling b\n" } })).toBe(true)
        const progressWait = AsyncHold.hold(session.id, new AbortController().signal)
        let change = AsyncCalls.nextChange(session.id)
        time.advance(AsyncCalls.PROGRESS_FLUSH_MS)
        await change
        expect(await progressWait).toBe("result")
        expect(await AsyncHold.answer(session.id, new AbortController().signal, 1, 10)).toBe(AsyncToolsText.resultArrived)
        stored = await readPart(session.id, part.id)
        expect(stored.state.status).toBe("running")
        expect(stored.async!.results).toHaveLength(1)
        expect(stored.async!.results[0]).toMatchObject({ seq: 1, status: "running" })
        expect(stored.async!.results[0].output).toContain("compiling a\ncompiling b")

        // Once sent (S3a marks it), new output is a new result with only the diff.
        await AsyncCalls.mutatePart(part.id, (p) => ({
          ...p,
          async: { ...p.async!, results: p.async!.results.map((r) => ({ ...r, sent: { after: assistant.id, at: time.now } })) },
        }))
        AsyncCalls.observe(session.id, callID, { metadata: { output: "compiling a\ncompiling b\nlinking\n" } })
        await AsyncCalls.flush(session.id)
        stored = await readPart(session.id, part.id)
        expect(stored.async!.results).toHaveLength(2)
        expect(stored.async!.results[1]).toMatchObject({ seq: 2, status: "running" })
        expect(stored.async!.results[1].output).toContain("linking")
        expect(stored.async!.results[1].output).not.toContain("compiling")

        // A repeat call with the same tool and input gets the existing ref and starts nothing.
        let repeatRan = false
        const repeat = await AsyncCalls.run({
          sessionID: session.id,
          messageID: assistant.id,
          callID: `${callID}_again`,
          tool: "bash",
          args: { command: "make all" },
          config: config(),
          enabled: true,
          execute: async (): Promise<AsyncCalls.Output> => {
            repeatRan = true
            return { output: "" }
          },
        })
        expect(repeatRan).toBe(false)
        expect(repeat.metadata).toEqual({ asyncRepeatOf: ref })
        expect(String(repeat.output)).toContain(ref)

        // Final: everything was already recorded, so the content is short.
        change = AsyncCalls.nextChange(session.id)
        work.resolve({ title: "make all", metadata: { exit: 0 }, output: "compiling a\ncompiling b\nlinking\n" })
        const final = await change
        stored = await readPart(session.id, part.id)
        expect(stored.state.status).toBe("completed")
        if (stored.state.status === "completed") expect(stored.state.output).toBe("compiling a\ncompiling b\nlinking\n")
        expect(stored.async).toMatchObject({ phase: "completed", ended: "finished" })
        expect(stored.async!.results.at(-1)).toMatchObject({ seq: 3, status: "completed", output: AsyncToolsText.finished(ref) })
        expect(final).toMatchObject({ callID, ref, phase: "completed", ended: "finished", result: { seq: 3, status: "completed" } })
        expect(await BackgroundTask.get(ref)).toMatchObject({ status: "completed" })
        expect(AsyncCalls.running(session.id)).toEqual([])
        expect(events.map((e) => e.phase)).toEqual(["running", "running", "running", "completed"])

        off()
        await Session.remove(session.id)
      },
    })
  })

  test("deadline: the call is stopped, its work killed, and it ends with a failed result", async () => {
    await using tmp = await tmpdir({ git: true })
    await Instance.provide({
      directory: tmp.path,
      fn: async () => {
        const time = fakeClock()
        AsyncCalls.useClock(time.clock)
        const { session, assistant, callID, part } = await toolCall("task", { prompt: "research" }, tmp.path)
        let killed = 0
        let callSignal: AbortSignal | undefined

        const first = await AsyncCalls.run({
          sessionID: session.id,
          messageID: assistant.id,
          callID,
          tool: "task",
          args: { prompt: "research" },
          config: config({ maxCallMinutes: 120 }),
          enabled: true,
          execute: (signal) => {
            callSignal = signal
            // run_in_background (S7): explicit, with the tool's own 30 s limit.
            const handle = AsyncCalls.detach(session.id, callID, {
              policy: "explicit",
              timeoutMs: 30_000,
              kill: () => {
                killed++
              },
            })
            expect(handle).toBeDefined()
            handle!.progress("step 1 done", "append")
            return new Promise<AsyncCalls.Output>((_, reject) =>
              signal.addEventListener("abort", () => reject(signal.reason), { once: true }),
            )
          },
        })
        const ref = (first.metadata as { asyncRef: string }).asyncRef
        let stored = await readPart(session.id, part.id)
        expect(stored.async).toMatchObject({ ref, policy: "explicit", phase: "running" })
        expect(stored.async!.deadline).toBe(time.now + 30_000)

        // The progress batch (at 2 s) is recorded first, then the deadline ends the call.
        const end = nextEnd(session.id)
        time.advance(30_000)
        const ended = await end
        expect(callSignal!.aborted).toBe(true)
        expect(killed).toBe(1)
        stored = await readPart(session.id, part.id)
        expect(stored.state.status).toBe("error")
        expect(stored.async).toMatchObject({ phase: "failed", ended: "deadline" })
        expect(stored.async!.results.map((r) => r.status)).toEqual(["running", "failed"])
        expect(stored.async!.results[0].output).toContain("step 1 done")
        const last = stored.async!.results[1]
        expect(last.output).toBe(`${ref}: The call passed its time limit of 30 seconds.\n${AsyncToolsText.stoppedUnknownOutcome}`)
        expect(ended).toMatchObject({ ref, phase: "failed", ended: "deadline" })
        expect(await BackgroundTask.get(ref)).toMatchObject({ status: "failed" })

        // Ended calls can't be cancelled again (S6 409).
        expect(await AsyncCalls.cancel(session.id, callID)).toMatchObject({ ok: false, error: "not_running" })
        await Session.remove(session.id)
      },
    })
  })

  test("restart: calls no process runs any more end with the interrupted failed result", async () => {
    await using tmp = await tmpdir({ git: true })
    await Instance.provide({
      directory: tmp.path,
      fn: async () => {
        const time = fakeClock()
        AsyncCalls.useClock(time.clock)
        await BackgroundTask.initialize()
        const { session, assistant } = await toolCall("bash", { command: "sleep 1000" }, tmp.path)

        // Two async calls stored as running by an earlier process.
        const stale = async (ref: string, callID: string) => {
          await BackgroundTask.create({ id: ref, parentSessionID: session.id, kind: BackgroundTask.TOOL_KIND, description: "bash" })
          return (await Session.updatePart({
            id: Identifier.ascending("part"),
            messageID: assistant.id,
            sessionID: session.id,
            type: "tool",
            callID,
            tool: "bash",
            state: { status: "running", input: { command: "sleep 1000" }, time: { start: time.now } },
            async: {
              ref,
              policy: "auto",
              phase: "running",
              first: { output: AsyncCalls.firstText(ref, "bash"), at: time.now },
              results: [],
              deadline: time.now + 60_000,
            },
          })) as MessageV2.ToolPart
        }
        const deadRef = Identifier.ascending("task")
        const liveRef = Identifier.ascending("task")
        const dead = await stale(deadRef, "toolu_dead")
        const live = await stale(liveRef, "toolu_live")
        // What BackgroundTask.initialize does to a running row on restart; the
        // other row is still owned by a live process.
        await BackgroundTask.interrupt(deadRef, "The daemon restarted before this background task reached a terminal state.")

        expect(await AsyncCalls.recover(session.id)).toBe(1)
        const ended = await readPart(session.id, dead.id)
        expect(ended.state.status).toBe("error")
        expect(ended.async).toMatchObject({ phase: "failed", ended: "interrupted" })
        expect(ended.async!.results).toEqual([
          {
            seq: 1,
            status: "failed",
            output: `${deadRef}: ${AsyncCalls.INTERRUPTED_REASON}\n${AsyncToolsText.stoppedUnknownOutcome}`,
            at: time.now,
          },
        ])
        expect((await readPart(session.id, live.id)).async!.phase).toBe("running")

        // Once per session per process; the running list keeps the live call.
        expect(await AsyncCalls.recover(session.id)).toBe(0)
        expect((await AsyncCalls.list(session.id, { status: "running" })).map((p) => p.callID)).toEqual(["toolu_live"])

        // A call running in the store but not in this process can still be cancelled (S6).
        const cancelled = await AsyncCalls.cancel(session.id, "toolu_live", "Stopped from the phone")
        expect(cancelled.ok).toBe(true)
        expect((await readPart(session.id, live.id)).async).toMatchObject({ phase: "failed", ended: "cancelled" })
        expect(await BackgroundTask.get(liveRef)).toMatchObject({ status: "cancelled" })
        await Session.remove(session.id)
      },
    })
  })
})

test("a second Stop joins the in-flight settlement and cannot create another result", async () => {
  await using tmp = await tmpdir({ git: true })
  await Instance.provide({
    directory: tmp.path,
    fn: async () => {
      const { session, assistant, callID, part } = await toolCall("task", { prompt: "fixture" }, tmp.path)
      const entered = deferred<void>()
      const release = deferred<void>()
      let kills = 0
      await AsyncCalls.run({
        sessionID: session.id, messageID: assistant.id, callID, tool: "task",
        args: { prompt: "fixture" }, enabled: true, config: config(),
        execute: signal => {
          AsyncCalls.detach(session.id, callID, {
            policy: "explicit",
            async kill() {
              kills++
              entered.resolve()
              await release.promise
            },
          })
          return new Promise<AsyncCalls.Output>((_, reject) =>
            signal.addEventListener("abort", () => reject(signal.reason), { once: true }))
        },
      })
      const first = AsyncCalls.cancel(session.id, callID)
      await entered.promise
      const second = AsyncCalls.cancel(session.id, callID)
      const held = AsyncHold.hold(session.id, new AbortController().signal)
      const running = AsyncCalls.hasRunning(session.id)
      release.resolve()
      expect(running).toBe(true)
      expect(await held).toBe("result")
      expect(await first).toMatchObject({ ok: true })
      expect(await second).toMatchObject({ ok: false, error: "not_running" })
      expect(kills).toBe(1)
      expect((await readPart(session.id, part.id)).async?.results).toHaveLength(1)
      expect(AsyncCalls.hasRunning(session.id)).toBe(false)
      await Session.remove(session.id)
    },
  })
})
