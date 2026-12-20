import { test, expect } from "bun:test"
import { speechCacheReport } from "../../src/runtime/speech/cache-report"

test("voice transitions are per model, omit estimates and exclude private content", () => {
  const step = { role: "assistant" as const, providerID: "p", modelID: "m", time: { completed: 1 }, tokens: { input: 10, cache: { read: 80, write: 3 } } }
  const report = speechCacheReport([
    { role: "user", id: "a" }, { ...step, parentID: "a" },
    { role: "user", id: "b", metadata: { reply_mode: "voice", private: "secret" } },
    { ...step, parentID: "b" }, { ...step, parentID: "b" }, { ...step, parentID: "b", tokensEstimated: true },
    { ...step, parentID: "b", modelID: "other" },
    { role: "user", id: "c" }, { ...step, parentID: "c" },
  ])
  expect(report.map(r => r.transition)).toEqual(["first → text", "text → spoken", "first → spoken", "spoken → text"])
  expect(report[1]).toMatchObject({ steps: 2, read: 160, write: 6 })
  expect(JSON.stringify(report)).not.toContain("secret")
})
