import { describe, expect, test } from "bun:test"
import { accounting, armOrder, comparisonConfig } from "../../src/runtime/eval/guidance-comparison"
import type { Attempt } from "../../src/runtime/eval/live"

describe("paired Guidance comparison", () => {
  test("counterbalances arm order without changing selection", () => {
    expect(armOrder(0)).toEqual(["full", "lean"])
    expect(armOrder(1)).toEqual(["lean", "full"])
    expect(armOrder(2)).toEqual(armOrder(0))
  })
  test("unknown cost is never reported as a measured zero", () => {
    expect(accounting([]).cost_usd).toBeNull()
    const a = { pass: true, cost_usd: 0, tokens: 10, ms: 5,
      accounting: { costKnown: true, tokensKnown: true, source: "session_export", childUsage: "included" } } as Attempt
    expect(accounting([a]).cost_usd).toBe(0)
    expect(accounting([a, { ...a, accounting: undefined }]).cost_usd).toBeNull()
    expect(accounting([a, { ...a, accounting: undefined }]).tokens).toBeNull()
  })
  test("allowed effects require explicit consent; identity contains model and environment", () => {
    const opts = { pairs: 2, policyFingerprint: "a".repeat(64), cohort: "frontier", model: "provider/model", environmentID: "mac-local-v1", providerConfigID: "config-1",
      case: { effects: "allow" } } as Parameters<typeof comparisonConfig>[0]
    expect(() => comparisonConfig(opts)).toThrow("allowEffects")
    const allowed = { ...opts, allowEffects: true }
    expect(comparisonConfig(allowed).id).toBe(comparisonConfig(allowed).id)
    expect(comparisonConfig({ ...allowed, environmentID: "linux-v1" }).id).not.toBe(comparisonConfig(allowed).id)
    expect(() => comparisonConfig({ ...allowed, pairs: 0 })).toThrow("positive integer")
  })
})
