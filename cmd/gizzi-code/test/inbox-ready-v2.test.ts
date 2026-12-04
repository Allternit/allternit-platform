// @ts-nocheck
import { describe, expect, test } from "bun:test"
import { parseReadyResponse, readyAnswerOf, reviewItems } from "../src/runtime/services/api/inbox-ready"

const v2 = {
  items: [
    { id: "inb_1", readySeq: 42, readyAnswer: "approve", contentHash: "h" },
    { id: "thr_1", readySeq: 43, readyAnswer: "reply" },
  ],
  ready: { count: 2, newestSeq: 43, seenSeq: 41 },
  kinds: ["ready_action", "thread"],
}

describe("ready inbox v1/v2", () => {
  test("a kinds list marks v2 and keeps items without a card", () => {
    const r = parseReadyResponse(v2)
    expect(r.v2).toBe(true)
    expect(reviewItems(r).map(i => i.id)).toEqual(["inb_1", "thr_1"])
    expect(readyAnswerOf(r.items[1])).toBe("reply")
  })
  test("no kinds is v1: only items with a card", () => {
    const r = parseReadyResponse({ items: [{ id: "a", card: {} }, { id: "b" }], ready: { count: 2, newestSeq: 2, seenSeq: 0 } })
    expect(r.v2).toBe(false)
    expect(reviewItems(r).map(i => i.id)).toEqual(["a"])
  })
  test("missing ready gives null, never a count from seenSeq 0", () => {
    expect(parseReadyResponse({ items: [{ id: "a" }], kinds: [] })).toBeNull()
    expect(parseReadyResponse(null)).toBeNull()
  })
})
