import { describe, expect, test } from "bun:test"
import { AsyncHold } from "../../src/runtime/session/async/hold"
import { AsyncRepair } from "../../src/runtime/session/async/repair"
import { AsyncPrewarm } from "../../src/runtime/session/async/prewarm"

describe("async request boundaries", () => {
  test("a parsed wait cannot hide a second call later in the stream", async () => {
    const response = AsyncHold.response()
    const writer = response.stream.writable.getWriter()
    const consume = response.stream.readable.pipeTo(new WritableStream())
    await writer.write({ type: "tool-call", toolName: "wait" })
    await writer.write({ type: "tool-call", toolName: "lookup" })
    await writer.write({ type: "finish" })
    expect(await response.done).toBe(2)
    await writer.close()
    await consume
  })

  test("only direct eligible cached requests get a no-output replay", async () => {
    const url = "https://api.anthropic.com/v1/messages"
    const base = { stream: true, max_tokens: 4096, cache_control: { type: "ephemeral" } }
    const capture = (endpoint: string, options: object) => {
      const attempt: AsyncPrewarm.Attempt = {}
      AsyncPrewarm.scope.run(attempt, () => AsyncPrewarm.capture(endpoint, JSON.stringify(options),
        async body => new Response(body)))
      return attempt.replay
    }
    expect(capture("https://example.org/v1/messages", base)).toBeUndefined()
    expect(capture(url, { max_tokens: 1 })).toBeUndefined()
    for (const extra of [{ thinking: { type: "enabled" } }, { output_config: { format: {} } },
      { tool_choice: { type: "tool" } }, { tool_choice: { type: "any" } }]) {
      expect(capture(url, { ...base, ...extra })).toBeUndefined()
    }
    const reply = await capture(url, base)!(new AbortController().signal)
    expect(await reply.json()).toEqual({ ...base, max_tokens: 0, stream: false })
  })

  test("only recognized async validation failures trigger a fallback", () => {
    for (const message of ["does not support async tools", "not available for HIPAA-configured organizations",
      "each tool_use must have a single result", "a request with a running or late result needs an entry for the wait tool"]) {
      expect(AsyncRepair.applicable(400, message)).toBe(true)
      expect(AsyncRepair.applicable(403, message)).toBe(false)
    }
    expect(AsyncRepair.applicable(400, "unknown organization")).toBe(false)
  })
})
