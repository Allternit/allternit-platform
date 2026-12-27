import { describe, expect, test } from "bun:test"
import { accounting, armOrder, comparisonConfig, summarize } from "../../src/runtime/eval/guidance-comparison"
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
      accounting: { costKnown: true, tokensKnown: true, source: "session_export", children: { sessions: 0, costKnown: true, tokensKnown: true } } } as Attempt
    expect(accounting([a]).cost_usd).toBe(0)
    expect(accounting([a, { ...a, accounting: undefined }]).cost_usd).toBeNull()
    expect(accounting([a, { ...a, accounting: undefined }]).tokens).toBeNull()
  })
  test("a child agent with an unknown cost makes the total unknown", () => {
    const a = { pass: true, cost_usd: 0.5, tokens: 10, ms: 5,
      accounting: { costKnown: true, tokensKnown: true, source: "session_export", children: { sessions: 1, costKnown: false, tokensKnown: true } } } as Attempt
    expect(accounting([a])).toMatchObject({ cost_usd: null, tokens: 10, childAgents: 1 })
    expect(accounting([{ ...a, accounting: { ...a.accounting!, children: undefined } }]).tokens).toBeNull()
  })
  test("compares tasks, not repeats, and leaves out pairs where one mode measured nothing", () => {
    const run = (verdict: Attempt["verdict"], cost_usd = 1) => ({ verdict, pass: verdict === "pass", reason: verdict === "invalid" ? "no_trace" : undefined, cost_usd, tokens: 1, ms: 10,
      accounting: { costKnown: true, tokensKnown: true, source: "session_export", children: { sessions: 0, costKnown: true, tokensKnown: true } } }) as Attempt
    const pair = (full: Attempt, lean: Attempt) => ({ pair: 0, order: armOrder(0), full, lean })
    const s = summarize([
      // Three repeats of one task where Lean fails, one task where both pass.
      { id: "a", pairs: [1, 2, 3].map(() => pair(run("pass"), run("fail", 0.5))) },
      { id: "b", pairs: [pair(run("pass"), run("pass", 0.5)), pair(run("fail"), run("invalid", 0))] },
    ])
    expect(s).toMatchObject({ tasks: 2, pairs: 5, validPairs: 4, difference: -0.5, cost_ratio: 0.5 })
    expect(s.full.pass_rate).toBe(1)
    expect(s.lean).toMatchObject({ pass_rate: 0.5, invalid: 1, invalid_reasons: { no_trace: 1 } })
    expect(s.warnings).toEqual(["invalid_over_10_percent", "invalid_differs_between_arms", "too_few_tasks"])
  })
  test("the Auto limit needs enough tasks and a range above five points of loss", () => {
    const run = (pass: boolean) => ({ verdict: pass ? "pass" : "fail", pass, cost_usd: 1, tokens: 1, ms: 1 }) as Attempt
    const tasks = (n: number, lost: number) => Array.from({ length: n }, (_, i) => ({ id: `t${i}`, pairs: [{ pair: 0, order: armOrder(i), full: run(true), lean: run(i >= lost) }] }))
    expect(summarize(tasks(480, 5)).within_auto_limit).toBe(true)
    expect(summarize(tasks(480, 24)).within_auto_limit).toBe(false) // 5 points down, so the range reaches past it
    expect(summarize(tasks(479, 0)).within_auto_limit).toBe(false)
  })
  test("nothing measured gives no difference, not zero", () => {
    expect(summarize([])).toMatchObject({ tasks: 0, difference: null, ci95: null, cost_ratio: null })
  })
  test("counts attempts that measured nothing apart from failures", () => {
    const a = { pass: false, verdict: "invalid", cost_usd: 0, tokens: 0, ms: 5 } as Attempt
    expect(accounting([a, { ...a, verdict: "fail" }])).toMatchObject({ attempts: 2, passed: 0, invalid: 1 })
  })
  test("allowed effects require explicit consent; identity contains model and environment", () => {
    const opts = { pairs: 2, model: "provider/model", environmentID: "mac-local-v1", providerConfigID: "config-1",
      case: { effects: "allow" } } as Parameters<typeof comparisonConfig>[0]
    expect(() => comparisonConfig(opts)).toThrow("allowEffects")
    const allowed = { ...opts, allowEffects: true }
    expect(comparisonConfig(allowed).id).toBe(comparisonConfig(allowed).id)
    expect(comparisonConfig({ ...allowed, environmentID: "linux-v1" }).id).not.toBe(comparisonConfig(allowed).id)
    expect(() => comparisonConfig({ ...allowed, pairs: 0 })).toThrow("positive integer")
  })
})
