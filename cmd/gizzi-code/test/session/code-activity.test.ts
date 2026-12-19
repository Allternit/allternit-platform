import { expect, test } from "bun:test"
import { switches } from "../../src/runtime/session/code-activity"
import { patchEntry } from "../../src/runtime/session/code-review"

test("stored switches retain order and exclude malformed records", () => {
  const event = { kind: "Runtime" as const, after: "msg_first", from: "local", to: "cloud", at: 1, position: 1 }
  const back = { ...event, from: "cloud", to: "local", at: 2 }
  expect(switches({
    codeSwitch_second: back,
    codeSwitch_invalid: { ...event, to: "" },
    unrelated: event,
    codeSwitch_first: event,
  })).toEqual([event, back])
})

test("review counts every recorded patch to a file", () => {
  const patch = "--- a/name.txt\n+++ b/name.txt\n@@ -1 +1 @@\n-first\n+second\n"
  const next = patch.replace("-first", "-second").replace("+second", "+third")
  expect(patchEntry(patch + next)).toMatchObject({ file: "name.txt", additions: 2, deletions: 2 })
})
