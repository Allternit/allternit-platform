import { describe, expect, test } from "bun:test"
import { executionLimits, ResourceNotices } from "../../src/runtime/session/execution-policy"
import { TURN_LIMIT_DEFAULTS, TURN_LIMIT_CEILING } from "../../src/runtime/session/guardrail-defaults"

describe("execution policy independent of Guidance", () => {
  test("uses the existing native budgets for either tool profile", () => {
    expect(executionLimits("primary", {}, {})).toEqual(TURN_LIMIT_DEFAULTS.primary)
    expect(executionLimits("subagent", { steps: 1 }, {})).toMatchObject({ steps: 1 })
  })
  test("explicit environment caps cannot widen a smaller agent limit or bypass ceilings", () => {
    expect(executionLimits("primary", { steps: 5 }, { GIZZI_TURN_MAX_STEPS: "10" }).steps).toBe(5)
    expect(executionLimits("primary", { steps: 50 }, { GIZZI_TURN_MAX_STEPS: "10" }).steps).toBe(10)
    expect(executionLimits("primary", { turnWallClockMs: 999999999 }, { GIZZI_TURN_TIMEOUT_MS: "999999999" }).turnWallClockMs).toBe(TURN_LIMIT_CEILING.turnWallClockMs)
    expect(executionLimits("internal", {}, { GIZZI_TURN_MAX_STEPS: "1000" }).steps).toBe(TURN_LIMIT_DEFAULTS.internal.steps)
    expect(() => executionLimits("primary", {}, { GIZZI_TURN_TIMEOUT_MS: "0" })).toThrow("positive integer")
    expect(() => executionLimits("primary", {}, { GIZZI_TURN_MAX_STEPS: "Infinity" })).toThrow("positive integer")
  })
  test("repeated iterations do not inject repeated resource countdowns", () => {
    const notices = new ResourceNotices()
    expect(notices.take(1000, 1000)).toBe(true)
    expect(notices.take(900, 1000)).toBe(false)
    expect(notices.take(250, 1000)).toBe(true)
    expect(notices.take(200, 1000)).toBe(false)
    expect(notices.take(100, 1000)).toBe(true)
    expect(notices.take(1, 1000)).toBe(false)
    notices.reset()
    expect(notices.take(1000, 1000)).toBe(true)
  })
})
