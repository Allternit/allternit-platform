import { expect, test } from "bun:test"
import { exportedUsage } from "../../src/runtime/eval/usage"

const session = (cost: number) => ({ messages: [{ info: { role: "assistant", cost, tokens: { input: 10, output: 5 } } }] })
test("includes reviewer and nested worker sessions in total cost", () => {
  expect(exportedUsage({ ...session(1), descendants: [session(2), session(3)], descendantsComplete: true }))
    .toEqual({ cost: 6, tokens: 45, costKnown: true, tokensKnown: true, childUsage: "included" })
})
test("missing descendants or unknown child prices never look like free work", () => {
  expect(exportedUsage(session(1))).toMatchObject({ costKnown: false, childUsage: "unknown" })
  expect(exportedUsage({ ...session(1), descendants: [session(0)], descendantsComplete: true })).toMatchObject({ costKnown: false })
  expect(exportedUsage({ ...session(1), descendants: [], descendantsComplete: false })).toMatchObject({ costKnown: false })
})
