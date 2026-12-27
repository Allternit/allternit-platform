// @ts-nocheck
import { describe, expect, test } from "bun:test"
import { ProviderTransform } from "../../src/runtime/providers/adapters/transform"
import { MessageV2 } from "../../src/runtime/session/message-v2"
import { PromptSegments } from "../../src/runtime/session/prompt-segments"

function claude(apiID: string, providerID = "anthropic") {
  return {
    id: apiID,
    providerID,
    api: { id: apiID, url: "", npm: "@ai-sdk/anthropic" },
    name: apiID,
    capabilities: { temperature: true, reasoning: true, attachment: true, toolcall: true, interleaved: false,
      input: { text: true, audio: false, image: true, video: false, pdf: true },
      output: { text: true, audio: false, image: false, video: false, pdf: false } },
    cost: { input: 0, output: 0, cache: { read: 0, write: 0 } },
    limit: { context: 1_000_000, output: 128_000 },
    status: "active",
    options: {},
    headers: {},
  } as any
}

describe("Claude 5.x request shapes", () => {
  test("keeps signed thinking blocks that come back with empty text", () => {
    const sig = { anthropic: { signature: "sig-1" } }
    const out = ProviderTransform.message(
      [
        { role: "user", content: "hi" },
        {
          role: "assistant",
          content: [
            { type: "reasoning", text: "", providerOptions: sig },
            { type: "reasoning", text: "" },
            { type: "text", text: "Answer" },
          ],
        },
      ] as any[],
      claude("claude-opus-5-5"),
      {},
    )
    const parts = out[1].content as any[]
    expect(parts.filter((p) => p.type === "reasoning")).toHaveLength(1)
    expect(parts[0].providerOptions).toEqual(sig)
  })

  test("models that reject sampling parameters and forced tool choice", () => {
    for (const id of ["claude-opus-5-5", "claude-fable-5-2", "claude-sonnet-5-5", "anthropic.claude-opus-5.5"]) {
      expect(ProviderTransform.rejectsSampling(claude(id))).toBe(true)
      expect(ProviderTransform.rejectsForcedToolChoice(claude(id))).toBe(true)
    }
    expect(ProviderTransform.rejectsSampling(claude("claude-sonnet-4-6"))).toBe(false)
    expect(ProviderTransform.rejectsForcedToolChoice(claude("claude-opus-5"))).toBe(false)
    expect(ProviderTransform.rejectsSampling(claude("gpt-6-sol"))).toBe(false)
  })

  test("bindsThinking covers the preserved-thinking models only", () => {
    expect(ProviderTransform.bindsThinking("claude-fable-5-2")).toBe(true)
    expect(ProviderTransform.bindsThinking("claude-opus-5-5")).toBe(true)
    expect(ProviderTransform.bindsThinking("claude-opus-5-6")).toBe(true)
    expect(ProviderTransform.bindsThinking("claude-sonnet-5-6")).toBe(true)
    expect(ProviderTransform.bindsThinking("claude-opus-5")).toBe(false)
    expect(ProviderTransform.bindsThinking("gpt-6-sol")).toBe(false)
  })

  test("claudeWire asks for progress updates and drop_block on direct Anthropic", () => {
    const body = JSON.stringify({ model: "claude-opus-5-5", thinking: { type: "adaptive" }, messages: [] })
    const wire = ProviderTransform.claudeWire(claude("claude-opus-5-5"), body, null)!
    expect(JSON.parse(wire.body).thinking).toEqual({
      type: "adaptive",
      display: "updates",
      block_binding: { prefix_mismatch_behavior: "drop_block" },
    })
    expect(wire.betas).toEqual(["thinking-display-updates-2026-08-18", "thinking-binding-controls-2026-08-01"])
  })

  test("claudeWire leaves gateways, older models and other vendors alone", () => {
    const body = JSON.stringify({ thinking: { type: "adaptive" } })
    expect(ProviderTransform.claudeWire(claude("claude-opus-5-5", "allternit"), body, null)).toBeUndefined()
    expect(ProviderTransform.claudeWire(claude("claude-sonnet-4-6"), body, null)).toBeUndefined()
    expect(ProviderTransform.claudeWire(claude("gpt-6-sol"), body, "xhigh")).toBeUndefined()
  })

  test("claudeWire sends xhigh effort the bundled SDK can't express", () => {
    const body = JSON.stringify({ thinking: { type: "adaptive" } })
    const wire = ProviderTransform.claudeWire(claude("claude-opus-5-5", "allternit"), body, "xhigh")!
    expect(JSON.parse(wire.body).output_config).toEqual({ effort: "xhigh" })
    expect(wire.betas).toEqual([])
    expect(ProviderTransform.claudeWire(claude("claude-opus-4-8", "allternit"), body, "xhigh")).toBeUndefined()
  })
})

describe("history stays append-only", () => {
  const info = (id: string, role: "user" | "assistant", extra: any = {}) =>
    ({ id, sessionID: "s", role, time: { created: 0 }, agent: "build", mode: "", parentID: "u1",
      modelID: "claude-opus-5-5", providerID: "anthropic", path: { cwd: "/", root: "/" }, cost: 0,
      tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
      model: { providerID: "anthropic", modelID: "claude-opus-5-5" }, ...extra }) as any
  const text = (messageID: string, id: string, t: string) => ({ id, sessionID: "s", messageID, type: "text", text: t })

  test("a stored step tail is replayed where it was sent, before that reply", () => {
    const tail = PromptSegments.tailText(["Goal: ship it"])!
    const msgs = [
      { info: info("u1", "user"), parts: [text("u1", "p1", "do the thing")] },
      { info: info("a1", "assistant", { tail }), parts: [text("a1", "p2", "done")] },
    ] as any[]
    const out = MessageV2.toModelMessages(msgs, claude("claude-opus-5-5"))
    expect(out).toHaveLength(2)
    expect(JSON.stringify(out[0])).toContain("Goal: ship it")
    expect(out[1].role).toBe("assistant")
    // The live request had the same shape: the tail joined to the user message.
    const live = PromptSegments.withTail([{ role: "user", content: [{ type: "text", text: "do the thing" }] }], ["Goal: ship it"])
    expect(out[0].content).toEqual(live[0].content)
  })
})
