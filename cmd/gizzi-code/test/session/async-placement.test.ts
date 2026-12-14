// @ts-nocheck
/**
 * S3b runtime placement (handoffs/async-tools-2026-12-10/PLAN.md): where async
 * tool results go in the model's history, native and emulated (DD7), and that
 * a replay is byte-identical (DD2). Goes through the public render path:
 * MessageV2.toModelMessages + ContextProjector.project.
 */
import { describe, expect, test } from "bun:test"
import { MessageV2 } from "../../src/runtime/session/message-v2"
import { ContextProjector } from "../../src/runtime/session/context-projector"
import { AsyncPlacement } from "../../src/runtime/session/async/placement"

const sessionID = "ses"
const model = {
  id: "claude-opus-5-5",
  providerID: "anthropic",
  api: { id: "claude-opus-5-5", url: "https://api.anthropic.com", npm: "@ai-sdk/anthropic" },
  name: "Claude",
  capabilities: { temperature: true, reasoning: false, attachment: false, toolcall: true, input: {}, output: {}, interleaved: false },
  cost: { input: 0, output: 0, cache: { read: 0, write: 0 } },
  limit: { context: 0, input: 0, output: 0 },
  status: "active",
  options: {},
  headers: {},
  release_date: "2026-01-01",
}

const NATIVE = { mode: "native" as const, now: 1000 }
const EMULATED = { mode: "emulated" as const, now: 1000 }
const FIRST = "Started job-1. The bash call is still running; its result will arrive later."
const FINAL = "job-1 has finished.\n227 passed, 1 failed: test_login"

let n = 0
const pid = () => `prt_${String(++n).padStart(4, "0")}`

function user(id: string, text?: string, extra: Record<string, unknown> = {}) {
  return {
    info: {
      id,
      sessionID,
      role: "user",
      time: { created: 0 },
      agent: "user",
      model: { providerID: "anthropic", modelID: "claude-opus-5-5" },
      tools: {},
      mode: "",
      ...extra,
    },
    parts: text === undefined ? [] : [{ id: pid(), sessionID, messageID: id, type: "text", text }],
  }
}

function assistant(id: string, parts: any[], extra: Record<string, unknown> = {}) {
  return {
    info: {
      id,
      sessionID,
      role: "assistant",
      time: { created: 0, completed: 1 },
      parentID: "u",
      modelID: "claude-opus-5-5",
      providerID: "anthropic",
      mode: "",
      agent: "build",
      path: { cwd: "/", root: "/" },
      cost: 0,
      tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
      ...extra,
    },
    parts: parts.map((p) => ({ id: pid(), sessionID, messageID: id, ...p })),
  }
}

const text = (t: string) => ({ type: "text", text: t })

/** A bash call that went async. `results` are C1 results after the first one. */
function asyncCall(callID: string, results: any[] = [], phase = "running") {
  return {
    type: "tool",
    callID,
    tool: "bash",
    state: { status: "running", input: { command: "make test" }, time: { start: 0 } },
    async: {
      ref: "job-1",
      policy: "explicit",
      phase,
      first: { output: FIRST, at: 0 },
      results,
      deadline: 99999,
    },
  }
}

function waitCall(callID: string, answer = "A result arrived.") {
  return {
    type: "tool",
    callID,
    tool: "wait",
    state: { status: "completed", input: {}, output: answer, title: "", metadata: {}, time: { start: 0, end: 1 } },
  }
}

const res = (seq: number, status: string, output: string, sent?: any) => ({ seq, status, output, at: seq, ...(sent ? { sent } : {}) })

/** Commits staged anchors the way the request loop does (applySent on each part). */
function commit(history: any[], staged: AsyncPlacement.Staged[]) {
  return history.map((m) => ({
    ...m,
    parts: m.parts.map((p) => (p.type === "tool" ? (AsyncPlacement.applySent(p, staged) ?? p) : p)),
  }))
}

const render = (history: any[], opts: any) => MessageV2.toModelMessages(history as any, model as any, { async: opts })
const tagOf = (part: any) => part?.providerOptions?.gizzi?.async
const json = (v: unknown) => JSON.stringify(v)

describe("async placement: wait held", () => {
  const history = () => [
    user("msg_u1", "run the tests"),
    assistant("msg_a1", [asyncCall("call_1")]),
    assistant("msg_a2", [text("Waiting for the tests."), waitCall("call_w")]),
  ]

  test("native: first running result, late result after the wait answer, tagged (C2)", () => {
    const h = history()
    h[1].parts[0].async.results = [res(1, "completed", FINAL)]
    const out = render(h, NATIVE)
    expect(out.map((m) => m.role)).toEqual(["user", "assistant", "tool", "assistant", "tool"])
    const first = out[2].content[0]
    expect(first.output).toEqual({ type: "text", value: FIRST })
    expect(tagOf(first)).toEqual({ kind: "first", status: "running" })
    expect(out[4].content.map((p) => p.toolCallId)).toEqual(["call_w", "call_1"])
    expect(out[4].content[0].output).toEqual({ type: "text", value: "A result arrived." })
    expect(out[4].content[1].output).toEqual({ type: "text", value: FINAL })
    expect(tagOf(out[4].content[1])).toEqual({ kind: "late", status: "completed" })
    expect(json(out)).not.toContain("[Tool execution was interrupted]")
  })

  test("emulated: the late result rides in the model's own wait answer, no tags", () => {
    const h = history()
    h[1].parts[0].async.results = [res(1, "completed", FINAL)]
    const out = render(h, EMULATED)
    expect(out.map((m) => m.role)).toEqual(["user", "assistant", "tool", "assistant", "tool"])
    expect(tagOf(out[2].content[0])).toBeUndefined()
    expect(out[4].content).toHaveLength(1)
    expect(out[4].content[0].output.value).toBe(
      `A result arrived.\n\nResult of the bash call call_1 (status: completed):\n${FINAL}`,
    )
  })

  test("replay after commit is byte-identical across two projections (DD2)", () => {
    const h = history()
    h[1].parts[0].async.results = [res(1, "completed", FINAL)]
    const staged = AsyncPlacement.stage(h as any, NATIVE)
    expect(staged).toEqual([
      expect.objectContaining({ callID: "call_1", seq: 1, sent: { after: "msg_a2", at: 1000 } }),
    ])
    const before = ContextProjector.project(render(h, NATIVE))
    const committed = commit(h, staged)
    expect(AsyncPlacement.stage(committed as any, NATIVE)).toEqual([])
    committed.push(assistant("msg_a3", [text("227 passed, 1 failed: test_login.")]))
    const after = ContextProjector.project(render(committed, { ...NATIVE, pending: "omit" }))
    expect(json(after.messages.slice(0, before.messages.length))).toBe(json(before.messages))
    expect(after.messages).toHaveLength(before.messages.length + 1)
    // The late result is kept: not deduped against the first result, not orphaned.
    expect(after.anomalies.filter((a) => a.kind.includes("dropped"))).toEqual([])
    const again = ContextProjector.project(render(committed, { ...NATIVE, pending: "omit" }))
    expect(json(again.messages)).toBe(json(after.messages))
  })
})

describe("async placement: end_turn", () => {
  const history = () => [
    user("msg_u1", "run the tests"),
    assistant("msg_a1", [asyncCall("call_1", [res(1, "completed", FINAL)])]),
    assistant("msg_a2", [text("The tests are running. I'll report when they finish.")]),
    user("msg_u2", "(results)", { async: { kind: "results" } }),
  ]

  test("native: late result after the end_turn response; results-only message adds no text", () => {
    const out = render(history(), NATIVE)
    expect(out.map((m) => m.role)).toEqual(["user", "assistant", "tool", "assistant", "tool"])
    expect(out[4].content).toHaveLength(1)
    expect(out[4].content[0].toolCallId).toBe("call_1")
    expect(tagOf(out[4].content[0])).toEqual({ kind: "late", status: "completed" })
    expect(json(out)).not.toContain("(results)")
  })

  test("emulated: a synthetic wait call/result pair carries it", () => {
    const out = render(history(), EMULATED)
    expect(out.map((m) => m.role)).toEqual(["user", "assistant", "tool", "assistant", "tool"])
    const id = AsyncPlacement.syntheticWaitID("msg_a2")
    expect(out[3].content.at(-1)).toEqual({ type: "tool-call", toolCallId: id, toolName: "wait", input: {} })
    expect(out[4].content).toEqual([
      {
        type: "tool-result",
        toolCallId: id,
        toolName: "wait",
        output: { type: "text", value: `A result arrived.\n\nResult of the bash call call_1 (status: completed):\n${FINAL}` },
      },
    ])
    expect(json(out)).not.toContain("(results)")
    const projected = ContextProjector.project(out)
    expect(projected.anomalies).toEqual([])
  })

  test("a failed late result is an error result", () => {
    const h = history()
    h[1].parts[0].async.results = [res(1, "failed", "job-1 failed: exit 2")]
    const out = render(h, NATIVE)
    expect(out[4].content[0].output).toEqual({ type: "error-text", value: "job-1 failed: exit 2" })
    expect(tagOf(out[4].content[0])).toEqual({ kind: "late", status: "failed" })
  })
})

describe("async placement: empty response (left out)", () => {
  const history = (results: any[]) => [
    user("msg_u1", "run the tests"),
    assistant("msg_a1", [asyncCall("call_1", results)]),
    assistant("msg_a2", [{ type: "step-start" }]),
  ]

  test("native: a final result replaces the first running result in the same message", () => {
    const h = history([res(1, "completed", FINAL)])
    const out = render(h, NATIVE)
    expect(out.map((m) => m.role)).toEqual(["user", "assistant", "tool"])
    expect(out[2].content).toHaveLength(1)
    expect(out[2].content[0].output).toEqual({ type: "text", value: FINAL })
    expect(tagOf(out[2].content[0])).toEqual({ kind: "first", status: "completed" })
    expect(AsyncPlacement.stage(h as any, NATIVE)[0].sent.after).toBe("msg_a1")
  })

  test("native: a running output waits (first running + running is left as it is)", () => {
    const h = history([res(1, "running", "12 tests passed so far")])
    const out = render(h, NATIVE)
    expect(out[2].content[0].output).toEqual({ type: "text", value: FIRST })
    expect(AsyncPlacement.stage(h as any, NATIVE)).toEqual([])
  })

  test("native: unsent outputs are joined into the final result, with merged seqs", () => {
    const h = history([res(1, "running", "12 tests passed so far"), res(2, "completed", FINAL)])
    const out = render(h, NATIVE)
    expect(out[2].content[0].output).toEqual({ type: "text", value: `12 tests passed so far\n${FINAL}` })
    const staged = AsyncPlacement.stage(h as any, NATIVE)
    expect(staged).toEqual([expect.objectContaining({ seq: 2, sent: { after: "msg_a1", at: 1000, merged: [1] } })])
    // After commit the join is replayed from the stored rows, unchanged.
    expect(json(render(commit(h, staged), { ...NATIVE, pending: "omit" }))).toBe(json(out))
  })

  test("emulated: a synthetic wait pair after the last response that was sent", () => {
    const out = render(history([res(1, "completed", FINAL)]), EMULATED)
    expect(out.map((m) => m.role)).toEqual(["user", "assistant", "tool", "assistant", "tool"])
    expect(out[2].content[0].output).toEqual({ type: "text", value: FIRST })
    expect(out[3].content).toEqual([
      { type: "tool-call", toolCallId: AsyncPlacement.syntheticWaitID("msg_a1"), toolName: "wait", input: {} },
    ])
  })
})

describe("async placement: response left out after a sent progress update", () => {
  const history = () => [
    user("msg_u1", "run the tests"),
    assistant("msg_a1", [asyncCall("call_1")]),
    assistant("msg_a2", [text("Still running.")]),
    assistant("msg_a3", [text("partial")], { error: { name: "APIError", message: "overloaded" } }),
  ]

  test("native: the new output joins the progress update after the same anchor", () => {
    const h = history()
    h[1].parts[0].async.results = [
      res(1, "running", "12 tests passed so far", { after: "msg_a2", at: 500 }),
      res(2, "completed", FINAL),
    ]
    const out = render(h, NATIVE)
    expect(out.map((m) => m.role)).toEqual(["user", "assistant", "tool", "assistant", "tool"])
    expect(out[4].content).toHaveLength(1)
    expect(out[4].content[0].output).toEqual({ type: "text", value: `12 tests passed so far\n${FINAL}` })
    expect(tagOf(out[4].content[0])).toEqual({ kind: "late", status: "completed" })
    expect(AsyncPlacement.stage(h as any, NATIVE)[0].sent.after).toBe("msg_a2")
    expect(json(out)).not.toContain("partial")
  })

  test("emulated: both results are listed in the wait answer", () => {
    const h = history()
    h[1].parts[0].async.results = [
      res(1, "running", "12 tests passed so far", { after: "msg_a2", at: 500 }),
      res(2, "completed", FINAL),
    ]
    const out = render(h, EMULATED)
    const answer = out[4].content[0].output.value
    expect(answer).toContain("(status: running):\n12 tests passed so far")
    expect(answer).toContain(`(status: completed):\n${FINAL}`)
  })
})

describe("async placement: Haiku 5.5 split (placeAfter, DD14)", () => {
  const base = () => [
    user("msg_u1", "run the tests"),
    assistant("msg_a1", [asyncCall("call_1", [res(1, "completed", FINAL)])]),
    assistant("msg_a2", [text("Running.")]),
    user("msg_u2", "how is it going?", { placeAfter: "msg_a3" }),
  ]

  for (const opts of [NATIVE, EMULATED]) {
    test(`${opts.mode}: the user's text waits for the results-only response, then follows it`, () => {
      const h = base()
      const first = render(h, opts)
      expect(json(first)).not.toContain("how is it going?")
      // The response exists but has not finished: still held back.
      expect(json(render([...h, assistant("msg_a3", [], { time: { created: 0 } })], opts))).not.toContain(
        "how is it going?",
      )
      const committed = commit(h, AsyncPlacement.stage(h as any, opts))
      committed.push(assistant("msg_a3", [text("The tests finished: 1 failure.")]))
      const second = render(committed, { ...opts, pending: "omit" })
      expect(json(second.slice(0, first.length))).toBe(json(first))
      const tail = second.slice(first.length)
      expect(tail.map((m) => m.role)).toEqual(["assistant", "user"])
      expect(tail[1].content).toEqual([{ type: "text", text: "how is it going?" }])
    })
  }
})

describe("async placement: compaction carry-forward (DD10)", () => {
  const dropped = () => [
    user("msg_u0", "run the tests"),
    assistant("msg_a0", [
      asyncCall("call_1", [res(1, "completed", FINAL, { after: "msg_a4", at: 900 })], "completed"),
      { ...asyncCall("call_old", [res(1, "completed", "done", { after: "msg_a0b", at: 100 })], "completed") },
    ]),
    assistant("msg_a0b", [text("call_old finished.")]),
  ]
  const kept = () => [
    user("msg_uc", "What did we do so far?"),
    assistant("msg_s", [text("Summary: tests are running as job-1.")], { summary: true }),
    user("msg_u3", "continue"),
    assistant("msg_a4", [text("Still waiting on job-1.")]),
  ]

  test("carries open calls only", () => {
    expect(AsyncPlacement.carriedCalls(dropped() as any, kept() as any).map((p) => p.callID)).toEqual(["call_1"])
  })

  for (const opts of [NATIVE, EMULATED]) {
    test(`${opts.mode}: call + first result after the summary, late result after its anchor, kept by the projector`, () => {
      const carried = AsyncPlacement.carriedCalls(dropped() as any, kept() as any)
      const out = render(kept(), { ...opts, carried })
      expect(out.map((m) => m.role)).toEqual(
        opts.mode === "native"
          ? ["user", "assistant", "assistant", "tool", "user", "assistant", "tool"]
          : ["user", "assistant", "assistant", "tool", "user", "assistant", "tool"],
      )
      expect(out[2].content[0]).toMatchObject({ type: "tool-call", toolCallId: "call_1" })
      expect(out[3].content[0].output).toEqual({ type: "text", value: FIRST })
      if (opts.mode === "native") {
        expect(out[6].content[0]).toMatchObject({ toolCallId: "call_1", output: { type: "text", value: FINAL } })
      } else {
        expect(out[6].content[0].output.value).toContain(FINAL)
      }
      const projected = ContextProjector.project(out)
      expect(projected.anomalies.filter((a) => a.kind.includes("dropped"))).toEqual([])
      // json() escapes the newline in FINAL, so look for it the same way.
      expect(json(projected.messages)).toContain(JSON.stringify(FINAL).slice(1, -1))
      expect(json(ContextProjector.project(render(kept(), { ...opts, carried })).messages)).toBe(json(projected.messages))
    })
  }

  test("a pending result after the summary is anchored at the carry message and replays there", () => {
    const d = dropped()
    d[1].parts[0].async.results = [res(1, "completed", FINAL)]
    d[1].parts[0].async.phase = "running"
    const k = kept().slice(0, 2)
    const carried = AsyncPlacement.carriedCalls(d as any, k as any)
    const staged = AsyncPlacement.stage(k as any, { ...NATIVE, carried })
    expect(staged[0].sent.after).toBe("msg_s" + AsyncPlacement.CARRY_SUFFIX)
    const committed = commit(d, staged)
    const again = AsyncPlacement.carriedCalls(committed as any, k as any)
    expect(again.map((p) => p.callID)).toEqual(["call_1"])
    expect(json(render(k, { ...NATIVE, carried: again, pending: "omit" }))).toBe(json(render(k, { ...NATIVE, carried })))
  })
})

describe("projector keeps tagged late results", () => {
  test("a late result is not a duplicate of the first, and an orphan late result is dropped", () => {
    const tag = (kind: string, status: string) => ({ gizzi: { async: { kind, status } } })
    const projected = ContextProjector.project([
      { role: "user", content: [{ type: "text", text: "go" }] },
      { role: "assistant", content: [{ type: "tool-call", toolCallId: "c1", toolName: "bash", input: {} }] },
      { role: "tool", content: [{ type: "tool-result", toolCallId: "c1", toolName: "bash", output: { type: "text", value: "started" }, providerOptions: tag("first", "running") }] },
      { role: "assistant", content: [{ type: "text", text: "waiting" }] },
      {
        role: "tool",
        content: [
          { type: "tool-result", toolCallId: "c1", toolName: "bash", output: { type: "text", value: "done" }, providerOptions: tag("late", "completed") },
          { type: "tool-result", toolCallId: "nope", toolName: "bash", output: { type: "text", value: "x" }, providerOptions: tag("late", "completed") },
        ],
      },
    ] as any)
    expect(projected.messages.map((m) => m.role)).toEqual(["user", "assistant", "tool", "assistant", "tool"])
    expect(projected.messages[4].content.map((p) => p.toolCallId)).toEqual(["c1"])
    expect(projected.anomalies).toEqual([{ kind: "orphan_tool_result_dropped", toolCallId: "nope" }])
  })
})

describe("fenced results replay byte-identical", () => {
  test("an untrusted result renders with the same fence nonce every time", () => {
    const h = [
      user("msg_u1", "read it"),
      assistant("msg_a1", [
        {
          type: "tool",
          callID: "call_w",
          tool: "webfetch",
          state: { status: "completed", input: {}, output: "page text", title: "", metadata: {}, time: { start: 0, end: 1 } },
        },
      ]),
    ]
    const a = json(render(h, NATIVE))
    expect(a).toContain("page text")
    expect(json(render(h, NATIVE))).toBe(a)
  })
})

describe("async history on a different model route", () => {
  test("off mode removes waits and folds a final into the original result", () => {
    const h = [
      user("u", "check"),
      assistant("a1", [asyncCall("one", [res(1, "completed", FINAL)], "completed")]),
      assistant("a2", [waitCall("w")]),
    ]
    const out = render(h, { mode: "off" })
    expect(json(out)).not.toContain("still running")
    expect(json(out)).not.toContain('"toolName":"wait"')
    expect(json(out).split("test_login")).toHaveLength(2)
  })

  test("a compacted snapshot does not promise a future result", () => {
    const h = [user("u", "check"), assistant("a1", [asyncCall("one")])]
    const out = MessageV2.toModelMessages(h, model, { flattenAsync: true })
    expect(json(out)).toContain("outcome is unknown")
    expect(json(out)).not.toContain("still running")
  })

  test("media is delivered once after the late result, only to a compatible model", () => {
    const part = asyncCall("one", [res(1, "completed", FINAL)], "completed")
    part.state = { ...part.state, status: "completed", attachments: [{ mime: "image/png", url: "data:image/png;base64,YQ==" }] }
    const h = [user("u", "check"), assistant("a1", [part]), assistant("a2", [waitCall("w")])]
    const vision = { ...model, capabilities: { ...model.capabilities, input: { image: true } } }
    const out = MessageV2.toModelMessages(h, vision, { async: EMULATED })
    expect(json(out.slice(0, -1))).not.toContain("image/png")
    expect(json(out.at(-1))).toContain("image/png")
    expect(json(render(h, EMULATED))).not.toContain("image/png")
  })
})
