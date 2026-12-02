import { describe, expect, test } from "bun:test"
import { bayer, bitOn, grayValue, revealLevelAt, revealRows } from "../../src/shared/util/dither-reveal"

// H1 shared vectors (handoffs/dither-reveal-2026-12-01/H1-SPEC.md).
describe("dither reveal", () => {
  test("revealLevelAt schedule: five looks at 0/300/600/900/1200 ms", () => {
    expect([0, 299, 300, 600, 900, 1200, 5000].map(revealLevelAt)).toEqual([0, 0, 1, 2, 3, 4, 4])
    expect(revealLevelAt(-5)).toBe(0)
    expect(revealLevelAt(NaN)).toBe(0)
  })

  test("bayer vectors", () => {
    expect(bayer(0, 0)).toBe(0.03125)
    expect(bayer(1, 0)).toBe(0.53125)
    expect(bayer(0, 1)).toBe(0.78125)
    expect(bayer(3, 3)).toBe(0.34375)
  })

  test("bitOn vectors", () => {
    expect(bitOn(0.5, 0.03125)).toBe(false)
    expect(bitOn(0.5, 0.78125)).toBe(true)
    expect(bitOn(0.9, 0.78125)).toBe(false) // dark ink: tone = lum
    expect(bitOn(1 - 0.9, 0.78125)).toBe(true) // light ink: tone = 1 - lum
  })

  test("grayValue vectors", () => {
    expect(grayValue(0, 0.5)).toBe(20)
    expect(grayValue(1, 0.5)).toBe(245)
    expect(grayValue(0.5, 0.53125)).toBe(170)
    expect(grayValue(0.5, 0.03125)).toBe(95)
  })

  test("revealRows: rows above wipeRow show the next look, paper is never painted", () => {
    const white = new Array(2 * 4 * 3).fill(255) // 2 cols x 2 rows x 2 pixel rows, all white
    // dark ink on white: every 1-bit pixel is off, so nothing is painted.
    const bits = revealRows(white, 2, 2, 0, 0, false)
    expect(bits.map(r => r.map(s => s[0]).join(""))).toEqual(["  ", "  "])
    expect(bits[0]![0]![1]).toBe("")
    // level 1 with wipeRow 1: row 0 shows the next look (4 grays, white = 245), row 1 stays 1-bit.
    const wiped = revealRows(white, 2, 2, 1, 1, false)
    expect(wiped[0]).toEqual([["  ", "", "#f5f5f5"]])
    expect(wiped[1]).toEqual([["  ", ""]])
  })
})
