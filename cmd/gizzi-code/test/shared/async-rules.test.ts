import { describe, expect, test } from "bun:test"
import { AsyncToolsRules as R } from "../../src/shared/async-tools/rules"
import { AsyncToolsText as T } from "../../src/shared/async-tools/text"

const first = (id: string, status: "running" | "completed" | "failed" | undefined, content: string): R.ResultBlock => ({
  type: "tool_result",
  toolUseId: id,
  status,
  content,
  kind: "first",
})
const late = (id: string, status: "running" | "completed" | "failed", content: string): R.ResultBlock => ({
  type: "tool_result",
  toolUseId: id,
  status,
  content,
  kind: "late",
})
const out = (id: string, status: "running" | "completed" | "failed", content: string): R.LateOutput => ({
  toolUseId: id,
  status,
  content,
})

describe("left-out table (manage page, 4 rows)", () => {
  test("row 1: nothing for the call -> add; other blocks and wait answer stay", () => {
    const waitAnswer = first("toolu_02", undefined, "A result arrived.")
    const r = R.placeLateOutput([waitAnswer], out("toolu_01", "completed", "Job 12: done"))
    expect(r.placed).toBe(true)
    expect(r.blocks).toEqual([waitAnswer, late("toolu_01", "completed", "Job 12: done")])
  })

  test("row 2: first running + final -> replaced by the new result alone (spec JSON example)", () => {
    const waitless = [first("toolu_01", "running", "Started job 12. The tests are still running.")]
    const r = R.placeLateOutput(waitless, out("toolu_01", "completed", "Job 12: 227 passed, 1 failed: test_login"))
    expect(r.blocks).toEqual([first("toolu_01", "completed", "Job 12: 227 passed, 1 failed: test_login")])
    expect(r.blocks[0]!.content).not.toContain("still running")
  })

  test("row 3: first running + running -> block unchanged, output deferred", () => {
    const existing = [first("toolu_01", "running", "Started job 12. The tests are still running.")]
    const r = R.placeLateOutput(existing, out("toolu_01", "running", "Job 12: 120 of 228 done"))
    expect(r.placed).toBe(false)
    expect(r.blocks).toEqual(existing)
    expect(r.deferred).toEqual(out("toolu_01", "running", "Job 12: 120 of 228 done"))
  })

  test("row 4: progress update + running -> both outputs, status running", () => {
    const r = R.placeLateOutput([late("toolu_01", "running", "Job 12: 50 done")], out("toolu_01", "running", "Job 12: 120 done"))
    expect(r.blocks).toEqual([late("toolu_01", "running", "Job 12: 50 done\nJob 12: 120 done")])
  })

  test("row 4: progress update + final -> both outputs, newest status", () => {
    const r = R.placeLateOutput([late("toolu_01", "running", "so far: FAILED test_login")], out("toolu_01", "failed", "Job 12 crashed"))
    expect(r.blocks).toEqual([late("toolu_01", "failed", "so far: FAILED test_login\nJob 12 crashed")])
  })

  test("a final result in the message takes no new output", () => {
    const existing = [late("toolu_01", "completed", "done")]
    const r = R.placeLateOutput(existing, out("toolu_01", "completed", "again"))
    expect(r.blocks).toEqual(existing)
    expect(r.placed).toBe(false)
  })
})

describe("mergeLateOutputs", () => {
  test("joins with a line break, newest status, one per call", () => {
    expect(
      R.mergeLateOutputs([
        out("a", "running", "one"),
        out("b", "running", "x"),
        out("a", "running", "two"),
        out("a", "completed", "three"),
      ]),
    ).toEqual([out("a", "completed", "one\ntwo\nthree"), out("b", "running", "x")])
  })

  test("drops output after a final result and for ended calls", () => {
    expect(R.mergeLateOutputs([out("a", "completed", "final"), out("a", "running", "late")])).toEqual([
      out("a", "completed", "final"),
    ])
    expect(R.mergeLateOutputs([out("a", "running", "x"), out("b", "running", "y")], ["a"])).toEqual([out("b", "running", "y")])
  })
})

describe("wait answer", () => {
  test("wording table", () => {
    expect(R.chooseWaitAnswer({ messageHasLateResult: true, callStaysRunning: true, heldSeconds: 5 })).toBe("A result arrived.")
    expect(R.chooseWaitAnswer({ messageHasLateResult: false, callStaysRunning: true, heldSeconds: 120 })).toBe(
      "No news. The wait ended after 120 seconds.",
    )
    expect(R.chooseWaitAnswer({ messageHasLateResult: false, callStaysRunning: false, heldSeconds: 3 })).toBe("No call is running.")
  })

  test("suffix only when a user message interrupted and a call stays running", () => {
    expect(
      R.chooseWaitAnswer({ messageHasLateResult: false, callStaysRunning: true, heldSeconds: 7, userMessageInterrupted: true }),
    ).toBe(`No news. The wait ended after 7 seconds. ${T.userMessageSuffix}`)
    expect(
      R.chooseWaitAnswer({ messageHasLateResult: false, callStaysRunning: false, heldSeconds: 7, userMessageInterrupted: true }),
    ).toBe("No call is running.")
  })

  test("heldSeconds floors; 0 when not held", () => {
    expect(R.heldSeconds(1000, 4999)).toBe(3)
    expect(R.heldSeconds(undefined, 9999)).toBe(0)
    expect(R.heldSeconds(5000, 1000)).toBe(0)
  })
})

describe("buildNextUserMessage", () => {
  test("make-tool-calls page example: wait answer then late result", () => {
    const r = R.buildNextUserMessage({
      late: [out("toolu_01", "completed", "227 passed, 1 failed: test_login")],
      runningCallIds: ["toolu_01"],
      wait: { toolUseId: "toolu_02", heldSeconds: 240 },
    })
    expect(r.blocks).toEqual([
      first("toolu_02", undefined, "A result arrived."),
      late("toolu_01", "completed", "227 passed, 1 failed: test_login"),
    ])
    expect(r.callStaysRunning).toBe(false)
  })

  test("results first, user text last, suffix when a call stays running", () => {
    const r = R.buildNextUserMessage({
      late: [out("a", "completed", "done")],
      runningCallIds: ["a", "b"],
      userText: "what is up?",
      wait: { toolUseId: "w", heldSeconds: 9, userMessageInterrupted: true },
    })
    expect(r.blocks).toEqual([
      first("w", undefined, `A result arrived. ${T.userMessageSuffix}`),
      late("a", "completed", "done"),
      { type: "text", text: "what is up?" },
    ])
    expect(r.callStaysRunning).toBe(true)
  })

  test("user text interrupts, nothing ready, call stays running", () => {
    const r = R.buildNextUserMessage({
      runningCallIds: ["a"],
      userText: "status?",
      wait: { toolUseId: "w", heldSeconds: 12, userMessageInterrupted: true },
    })
    expect(r.waitAnswer).toBe(`No news. The wait ended after 12 seconds. ${T.userMessageSuffix}`)
    expect(r.blocks[r.blocks.length - 1]).toEqual({ type: "text", text: "status?" })
  })

  test("one result per call: first running result + final in same message after left-out response", () => {
    const r = R.buildNextUserMessage({
      answers: [first("toolu_01", "running", "Started job 12.")],
      late: [out("toolu_01", "running", "p1"), out("toolu_01", "completed", "Job 12: ok")],
    })
    expect(r.blocks).toEqual([first("toolu_01", "completed", "p1\nJob 12: ok")])
  })

  test("running output deferred behind a first running result", () => {
    const r = R.buildNextUserMessage({
      answers: [first("a", "running", "Started job 12.")],
      late: [out("a", "running", "progress")],
    })
    expect(r.blocks).toEqual([first("a", "running", "Started job 12.")])
    expect(r.deferredLate).toEqual([out("a", "running", "progress")])
    expect(r.callStaysRunning).toBe(true)
  })

  test("output after a call ended is dropped", () => {
    const r = R.buildNextUserMessage({ late: [out("a", "running", "x")], endedCallIds: ["a"] })
    expect(r.blocks).toEqual([])
  })

  test("Haiku 5.5: results alone, user text after Claude's response", () => {
    const r = R.buildNextUserMessage({
      late: [out("a", "completed", "done")],
      userText: "hi",
      modelId: "claude-haiku-5-5",
    })
    expect(r.blocks).toEqual([late("a", "completed", "done")])
    expect(r.deferredUserText).toBe("hi")
  })

  test("Haiku 5.5 with no ready result keeps the user text in the message; other models too", () => {
    expect(R.buildNextUserMessage({ userText: "hi", modelId: "claude-haiku-5-5" }).blocks).toEqual([{ type: "text", text: "hi" }])
    const r = R.buildNextUserMessage({ late: [out("a", "completed", "d")], userText: "hi", modelId: "claude-opus-5-5" })
    expect(r.blocks[1]).toEqual({ type: "text", text: "hi" })
    expect(r.deferredUserText).toBeUndefined()
  })

  test("isHaiku55", () => {
    expect(R.isHaiku55("claude-haiku-5-5")).toBe(true)
    expect(R.isHaiku55("anthropic/claude-haiku-5-5-20261101")).toBe(true)
    expect(R.isHaiku55("claude-haiku-4-5")).toBe(false)
    expect(R.isHaiku55("claude-sonnet-5-5")).toBe(false)
  })
})

describe("endCall", () => {
  const sentence = "This tool call was stopped before it finished. Its outcome is unknown."

  test("response followed: add a failed result, ref first, unsent output, then the sentence", () => {
    expect(R.endCall({ message: [], callId: "t1", ref: "Job 12", unsentOutput: "120 of 228 done" })).toEqual([
      late("t1", "failed", `Job 12\n120 of 228 done\n${sentence}`),
    ])
  })

  test("no unsent output: ref then the sentence", () => {
    expect(R.endCall({ message: [], callId: "t1", ref: "Job 12" })[0]!.content).toBe(`Job 12\n${sentence}`)
  })

  test("replaces a progress update and keeps its output", () => {
    const r = R.endCall({
      message: [late("t1", "running", "Job 12: 120 done")],
      callId: "t1",
      ref: "Job 12",
      unsentOutput: "more",
    })
    expect(r).toEqual([late("t1", "failed", `Job 12\nJob 12: 120 done\nmore\n${sentence}`)])
  })

  test("replaces a first running result without keeping its text", () => {
    const r = R.endCall({ message: [first("t1", "running", "Started job 12.")], callId: "t1", ref: "Job 12" })
    expect(r).toEqual([first("t1", "failed", `Job 12\n${sentence}`)])
  })

  test("held wait call is answered 'A result arrived.' in the same message", () => {
    const r = R.endCall({ message: [], callId: "t1", ref: "Job 12", heldWaitToolUseId: "w1" })
    expect(r[0]).toEqual(first("w1", undefined, "A result arrived."))
    expect(r).toHaveLength(2)
  })

  test("an already answered wait call is not answered twice; a final result is left alone", () => {
    const msg = [first("w1", undefined, "No call is running."), late("t1", "completed", "done")]
    expect(R.endCall({ message: msg, callId: "t1", ref: "Job 12", heldWaitToolUseId: "w1" })).toEqual(msg)
  })
})

describe("flatten", () => {
  const history: R.Message[] = [
    { role: "user", blocks: [{ type: "text", text: "Run the tests of the api package and tell me what failed." }] },
    { role: "assistant", blocks: [{ type: "tool_use", id: "toolu_01", name: "run_tests", input: { package: "api" } }] },
    { role: "user", blocks: [first("toolu_01", "running", "Started job 12. The tests are still running.")] },
    {
      role: "assistant",
      blocks: [
        { type: "text", text: "The tests are running." },
        { type: "tool_use", id: "toolu_02", name: "wait", input: {} },
      ],
    },
    {
      role: "user",
      blocks: [first("toolu_02", undefined, "A result arrived."), late("toolu_01", "completed", "227 passed, 1 failed: test_login")],
    },
  ]

  test("whole-conversation example becomes one ordinary call; wait call dropped; ends with user", () => {
    const flat = R.flatten(history)
    expect(flat).toEqual([
      { role: "user", blocks: [{ type: "text", text: "Run the tests of the api package and tell me what failed." }] },
      {
        role: "assistant",
        blocks: [
          { type: "tool_use", id: "toolu_01", name: "run_tests", input: { package: "api" } },
          { type: "text", text: "The tests are running." },
        ],
      },
      { role: "user", blocks: [first("toolu_01", "completed", "227 passed, 1 failed: test_login")] },
    ])
    expect(JSON.stringify(flat)).not.toContain("still running")
  })

  test("joined progress + final; later results dropped; empty user messages dropped; assistant tail gets a user message", () => {
    const flat = R.flatten([
      { role: "user", blocks: [{ type: "text", text: "go" }] },
      { role: "assistant", blocks: [{ type: "tool_use", id: "a", name: "build" }] },
      { role: "user", blocks: [first("a", "running", "Started")] },
      { role: "assistant", blocks: [{ type: "tool_use", id: "w", name: "wait" }] },
      { role: "user", blocks: [first("w", undefined, "A result arrived."), late("a", "running", "50%")] },
      { role: "assistant", blocks: [{ type: "tool_use", id: "w2", name: "wait" }] },
      { role: "user", blocks: [first("w2", undefined, "A result arrived."), late("a", "failed", "boom")] },
      { role: "assistant", blocks: [{ type: "text", text: "It failed." }] },
    ])
    expect(flat).toEqual([
      { role: "user", blocks: [{ type: "text", text: "go" }] },
      { role: "assistant", blocks: [{ type: "tool_use", id: "a", name: "build" }] },
      { role: "user", blocks: [first("a", "failed", "50%\nboom")] },
      { role: "assistant", blocks: [{ type: "text", text: "It failed." }] },
      { role: "user", blocks: [{ type: "text", text: "Continue." }] },
    ])
  })

  test("a call that never ended becomes failed with the unknown-outcome sentence", () => {
    const flat = R.flatten([
      { role: "assistant", blocks: [{ type: "tool_use", id: "a", name: "build" }] },
      { role: "user", blocks: [first("a", "running", "Started job 1.")] },
    ])
    expect(flat[1]).toEqual({
      role: "user",
      blocks: [first("a", "failed", "This tool call was stopped before it finished. Its outcome is unknown.")],
    })
  })

  test("a call whose first result was final stays as it is; its later results are dropped", () => {
    const flat = R.flatten([
      { role: "assistant", blocks: [{ type: "tool_use", id: "a", name: "t" }] },
      { role: "user", blocks: [first("a", undefined, "Started, still going")] },
      { role: "assistant", blocks: [{ type: "text", text: "ok" }] },
      { role: "user", blocks: [late("a", "completed", "stray")] },
    ])
    expect(flat.map((m) => m.role)).toEqual(["assistant", "user", "assistant", "user"])
    expect(flat[1]!.blocks).toEqual([first("a", undefined, "Started, still going")])
    expect(flat[3]).toEqual({ role: "user", blocks: [{ type: "text", text: "Continue." }] })
  })
})

describe("third-party text", () => {
  test("escapes < and > outside code", () => {
    expect(R.escapeAngleBrackets("a <b> c")).toBe("a &lt;b&gt; c")
  })

  test("skips fenced and inline code", () => {
    const text = "see <x>\n```ts\nconst a: Array<number> = []\n```\nand `a<b` then <y>"
    expect(R.escapeAngleBrackets(text)).toBe(
      "see &lt;x&gt;\n```ts\nconst a: Array<number> = []\n```\nand `a<b` then &lt;y&gt;",
    )
  })

  test("an unclosed fence is not code", () => {
    expect(R.escapeAngleBrackets("```\n<a>")).toBe("```\n&lt;a&gt;")
  })

  test("label names the source and escapes; verbatim keeps the text exactly", () => {
    expect(R.labelThirdParty("an email from an outside sender", "<b>pay now</b>")).toBe(
      "Text from an email from an outside sender (not from the user or the system):\n&lt;b&gt;pay now&lt;/b&gt;",
    )
    expect(R.labelThirdParty("a source file", "<T>", { verbatim: true })).toContain("\n<T>")
  })
})
