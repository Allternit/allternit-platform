// Async tools on the Claude wire (handoffs/async-tools-2026-12-10 PLAN.md S4, DD3, C2, C3).
// Golden: the request-3 body from make-tool-calls-async ("The whole
// conversation in one request"), built from what @ai-sdk/anthropic 2.0.65
// writes (the wait tool as a function tool, no `status` on results).
import { describe, expect, test } from "bun:test"
import { ProviderTransform } from "../../src/runtime/providers/adapters/transform"
import { AsyncToolsContract } from "../../src/shared/async-tools/contract"

// Verbatim from spec/make-tool-calls-async.md (cURL tab), minified by JSON.stringify.
const SPEC_REQUEST_3 = {
  model: "claude-opus-5-5",
  max_tokens: 1024,
  tools: [
    {
      name: "run_tests",
      description: "Run the test suite of one package. A run takes minutes.",
      input_schema: {
        type: "object",
        properties: { package: { type: "string" } },
        required: ["package"],
      },
    },
    { type: "wait_20261101", name: "wait" },
  ],
  messages: [
    { role: "user", content: "Run the tests of the api package and tell me what failed." },
    {
      role: "assistant",
      content: [{ type: "tool_use", id: "toolu_01", name: "run_tests", input: { package: "api" } }],
    },
    {
      role: "user",
      content: [
        {
          type: "tool_result",
          tool_use_id: "toolu_01",
          content: "Started job 12. The tests are still running.",
          status: "running",
        },
      ],
    },
    {
      role: "assistant",
      content: [
        { type: "text", text: "The tests are running." },
        { type: "tool_use", id: "toolu_02", name: "wait", input: {} },
      ],
    },
    {
      role: "user",
      content: [
        { type: "tool_result", tool_use_id: "toolu_02", content: "A result arrived." },
        { type: "tool_result", tool_use_id: "toolu_01", content: "227 passed, 1 failed: test_login" },
      ],
    },
  ],
}

/** The same request as the SDK writes it, before the rewrite. */
function sdkBody(): string {
  const body = structuredClone(SPEC_REQUEST_3) as any
  body.tools[1] = {
    name: "wait",
    description: "Wait for a result of a tool call that is still running.",
    input_schema: { type: "object", properties: { timeout_seconds: { type: "integer" } } },
  }
  delete body.messages[2].content[0].status
  return JSON.stringify(body)
}

/** The request's prompt as the provider gets it, with C2 tags on the async results. */
const PROMPT = [
  { role: "user", content: [{ type: "text", text: "Run the tests of the api package and tell me what failed." }] },
  {
    role: "assistant",
    content: [{ type: "tool-call", toolCallId: "toolu_01", toolName: "run_tests", input: { package: "api" } }],
  },
  {
    role: "tool",
    content: [
      {
        type: "tool-result",
        toolCallId: "toolu_01",
        toolName: "run_tests",
        output: { type: "text", value: "Started job 12. The tests are still running." },
        providerOptions: AsyncToolsContract.tag({ kind: "first", status: "running" }),
      },
    ],
  },
  {
    role: "assistant",
    content: [
      { type: "text", text: "The tests are running." },
      { type: "tool-call", toolCallId: "toolu_02", toolName: "wait", input: {} },
    ],
  },
  {
    role: "tool",
    content: [
      {
        type: "tool-result",
        toolCallId: "toolu_02",
        toolName: "wait",
        output: { type: "text", value: "A result arrived." },
      },
      {
        type: "tool-result",
        toolCallId: "toolu_01",
        toolName: "run_tests",
        output: { type: "text", value: "227 passed, 1 failed: test_login" },
        providerOptions: AsyncToolsContract.tag({ kind: "late", status: "completed" }),
      },
    ],
  },
]

/** Every tool_result block of a body. */
function results(body: any): any[] {
  return body.messages
    .flatMap((m: any) => (Array.isArray(m.content) ? m.content : []))
    .filter((b: any) => b.type === "tool_result")
}

describe("Claude async wire (DD3)", () => {
  test("builds the C3 header from the C2 tags, counting results per call", () => {
    expect(ProviderTransform.asyncWireHeader(PROMPT, { wait: {} })).toEqual({
      v: 1,
      wait: {},
      results: [
        ["toolu_01", 0, "running"],
        ["toolu_01", 1, "completed"],
      ],
    })
  })

  for (const npm of ["@ai-sdk/anthropic", "@ai-sdk/google-vertex/anthropic", "@allternit/foundry-anthropic"]) {
    test(`turns the SDK body into the spec's request 3 byte for byte (${npm})`, () => {
      const header = ProviderTransform.asyncWireHeader(PROMPT, { wait: {} })!
      const init = {
        method: "POST",
        headers: {
          "content-type": "application/json",
          [AsyncToolsContract.HEADER]: AsyncToolsContract.encodeHeader(header),
        } as unknown,
        body: sdkBody(),
      }
      const out = ProviderTransform.applyAsyncWire(npm, init)
      expect(out.rewritten).toBe(true)
      expect(init.body).toBe(JSON.stringify(SPEC_REQUEST_3))
      // The internal header never reaches the network.
      expect((init.headers as Headers).get(AsyncToolsContract.HEADER)).toBeNull()
      expect((init.headers as Headers).get("content-type")).toBe("application/json")
    })
  }

  test("strips the header on other SDKs and leaves their body alone", () => {
    const body = sdkBody()
    const init = {
      method: "POST",
      headers: { [AsyncToolsContract.HEADER]: AsyncToolsContract.encodeHeader({ v: 1, wait: {}, results: [] }) } as unknown,
      body,
    }
    const out = ProviderTransform.applyAsyncWire("@ai-sdk/openai", init)
    expect(out.rewritten).toBe(false)
    expect(init.body).toBe(body)
    expect((init.headers as Headers).get(AsyncToolsContract.HEADER)).toBeNull()
  })

  test("status and is_error never appear together; failed content is non-empty text", () => {
    const body = JSON.stringify({
      tools: [],
      messages: [
        {
          role: "assistant",
          content: [1, 2, 3, 4].map((n) => ({ type: "tool_use", id: `t${n}`, name: "job", input: {} })),
        },
        {
          role: "user",
          content: [
            // The SDK writes is_error for an error output; the tag says failed.
            { type: "tool_result", tool_use_id: "t1", content: "", is_error: true },
            // Failed with only an image: replaced by text.
            {
              type: "tool_result",
              tool_use_id: "t2",
              content: [{ type: "image", source: { type: "base64", media_type: "image/png", data: "x" } }],
            },
            // A running result the SDK marked as an error: status wins, is_error goes.
            { type: "tool_result", tool_use_id: "t3", content: "Job 3 started.", is_error: true },
            // An untagged error result keeps is_error and gets no status.
            { type: "tool_result", tool_use_id: "t4", content: "boom", is_error: true },
          ],
        },
      ],
    })
    const out = JSON.parse(
      ProviderTransform.claudeAsyncWire(body, {
        v: 1,
        results: [
          ["t1", 0, "failed"],
          ["t2", 0, "failed"],
          ["t3", 0, "running"],
        ],
      })!,
    )
    for (const block of results(out)) expect("status" in block && "is_error" in block).toBe(false)
    const [t1, t2, t3, t4] = results(out)
    expect(t1.status).toBe("failed")
    expect(t1.content).toBe(ProviderTransform.ASYNC_FAILED_EMPTY_CONTENT)
    expect(t2.status).toBe("failed")
    expect(typeof t2.content).toBe("string")
    expect(t2.content.trim()).not.toBe("")
    expect(t3).toEqual({ type: "tool_result", tool_use_id: "t3", content: "Job 3 started.", status: "running" })
    expect(t4).toEqual({ type: "tool_result", tool_use_id: "t4", content: "boom", is_error: true })
  })

  test("max_wait_seconds is an integer from 1 to 86400", () => {
    const body = JSON.stringify({ tools: [{ name: "wait", input_schema: { type: "object" } }], messages: [] })
    const wire = (maxWaitSeconds: number) =>
      JSON.parse(ProviderTransform.claudeAsyncWire(body, { v: 1, wait: { maxWaitSeconds }, results: [] })!).tools[0]
    expect(wire(600)).toEqual({ type: "wait_20261101", name: "wait", max_wait_seconds: 600 })
    expect(wire(0).max_wait_seconds).toBe(1)
    expect(wire(1.6).max_wait_seconds).toBe(2)
    expect(wire(1_000_000).max_wait_seconds).toBe(86400)
    for (const n of [600, 0, 1.6, 1_000_000, -5]) expect(Number.isInteger(wire(n).max_wait_seconds)).toBe(true)
    // The header builder clamps too, and a header out of range never decodes.
    expect(ProviderTransform.asyncWireHeader([], { wait: { maxWaitSeconds: 999_999 } })!.wait).toEqual({
      maxWaitSeconds: 86400,
    })
    const bad = Buffer.from(JSON.stringify({ v: 1, wait: { maxWaitSeconds: 0 }, results: [] })).toString("base64")
    expect(AsyncToolsContract.decodeHeader(bad)).toBeUndefined()
  })

  test("keeps cache_control on the wait tool and leaves a typed tool named otherwise alone", () => {
    const body = JSON.stringify({
      tools: [
        { name: "wait", input_schema: { type: "object" }, cache_control: { type: "ephemeral" } },
        { type: "bash_20250124", name: "bash" },
      ],
      messages: [],
    })
    const out = JSON.parse(
      ProviderTransform.claudeAsyncWire(body, { v: 1, wait: { maxWaitSeconds: 600 }, results: [] })!,
    )
    expect(out.tools).toEqual([
      { type: "wait_20261101", name: "wait", max_wait_seconds: 600, cache_control: { type: "ephemeral" } },
      { type: "bash_20250124", name: "bash" },
    ])
  })
})

test("native async requests reject server-managed history and fallback parameters before transport", () => {
  for (const field of ["thread", "fallbacks", "compaction"]) {
    const body = JSON.stringify({ ...SPEC_REQUEST_3, [field]: {} })
    expect(() => ProviderTransform.claudeAsyncWire(body, { v: 1, wait: {}, results: [] })).toThrow(field)
  }
})
