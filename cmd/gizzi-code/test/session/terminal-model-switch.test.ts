import { describe, expect, test } from "bun:test"
import { TerminalLive } from "../../src/runtime/session/terminal-live"

// A pick in the runtime sheet for a session a Gizzi terminal holds switches the
// terminal's model (Desktop UI round 7, step C2a). These cover the decision
// and the terminal that can't switch.
const sonnet = { providerID: "claude-cli", modelID: "claude-sonnet-5-5" }
const gpt = { providerID: "openrouter", modelID: "openai/gpt-6.2-sol" }

describe("TerminalLive.switchDecision", () => {
  const base = { attached: true, canSwitch: true, current: sonnet }

  test("a different model switches; the same model does not", () => {
    expect(TerminalLive.switchDecision({ ...base, requested: gpt })).toBe("switch")
    expect(TerminalLive.switchDecision({ ...base, requested: sonnet })).toBe("none")
    // A reply carries only the API's model id, sometimes with a dated suffix.
    expect(TerminalLive.switchDecision({ ...base, current: { providerID: "claude-cli", modelID: "claude-sonnet-5-5-20261001" }, requested: sonnet })).toBe("none")
    expect(TerminalLive.switchDecision({ ...base, requested: undefined })).toBe("none")
    expect(TerminalLive.switchDecision({ ...base, requested: { providerID: TerminalLive.HARNESS, modelID: "terminal" } })).toBe("none")
  })

  test("a terminal that can't switch models is unsupported, not ignored", () => {
    expect(TerminalLive.switchDecision({ ...base, canSwitch: false, requested: gpt })).toBe("unsupported")
  })

  test("no terminal attached: nothing to switch (the engine runs the prompt's model)", () => {
    expect(TerminalLive.switchDecision({ ...base, attached: false, requested: gpt })).toBe("none")
  })

  test("a re-sent pick does not undo the terminal's own /model; an explicit pick does", () => {
    // The surface asked for gpt earlier, then the terminal user typed /model sonnet.
    expect(TerminalLive.switchDecision({ ...base, requested: gpt, lastRequested: gpt })).toBe("none")
    expect(TerminalLive.switchDecision({ ...base, requested: gpt, lastRequested: gpt, explicit: true })).toBe("switch")
  })

  test("the terminal gets its own provider/model ref", () => {
    expect(TerminalLive.terminalModel(gpt)).toBe("openrouter/openai/gpt-6.2-sol")
  })
})

describe("TerminalLive.switchModel", () => {
  test("no terminal attached returns null and sends nothing", () => {
    expect(TerminalLive.switchModel("ses_none", gpt, { explicit: true })).toBeNull()
  })
})
