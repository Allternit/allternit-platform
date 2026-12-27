import { describe, expect, test } from "bun:test"
import { cloudDetail, formatContext, formatProviderLines, formatUsdPer1M, jsonRows, priceTag } from "./models-rows"

const row = (id: string, extra: object = {}) => ({
  ref: `p/${id}`, providerID: "p", modelID: id, name: id, default: false, current: false, ...extra,
})

describe("formatProviderLines", () => {
  test("locked row shows its reason and the access badge", () => {
    const lines = formatProviderLines("cloud", {
      id: "p", name: "Allternit Cloud",
      models: [row("a", { locked: { reason: "No credits left.", action: "add_credits" } })],
    })
    expect(lines).toHaveLength(1)
    expect(lines[0].access).toBe("credits")
    expect(lines[0].text).toContain("credits")
    expect(lines[0].text).toContain("No credits left.")
  })
  test("hidden rows are omitted", () => {
    const lines = formatProviderLines("api", { id: "p", name: "P", models: [row("a"), row("b", { hidden: true })] })
    expect(lines.map((l) => l.text)).toEqual(["p/a  key"])
  })
  test("offline provider is one line with the fix", () => {
    const lines = formatProviderLines("local", {
      id: "ollama", name: "Ollama — offline", models: [], offline: { reason: "Nothing answered", fix: "Start it or remove it from config" },
    })
    expect(lines).toEqual([{ type: "offline", text: "Ollama — offline · Start it or remove it from config" }])
  })
  test("json rows carry id, section, access, locked, offline", () => {
    const out = jsonRows([{ kind: "subscription", title: "x", providers: [{ id: "p", name: "P", models: [row("a")] }] }] as any)
    expect(out).toEqual([
      { id: "p/a", section: "subscription", access: "plan", locked: null, offline: null, pricing: null, context: null },
    ])
  })
  test("json rows never show a stand-in context", () => {
    const list = (extra: object) =>
      jsonRows([{ kind: "local", title: "x", providers: [{ id: "p", name: "P", models: [row("a", extra)] }] }] as any)[0].context
    expect(list({ context: 128000, contextAssumed: true })).toBeNull()
    expect(list({ context: 200000 })).toBe(200000)
  })
  test("json Cloud rows carry the retail price and the API context", () => {
    const rows = new Map([["a", { id: "a", context_length: 1000000, pricing: { input_per_1m_usd: 3, output_per_1m_usd: 15 } }]])
    const out = jsonRows(
      [{ kind: "cloud", title: "x", providers: [{ id: "allternit", name: "C", models: [row("a", { context: 128000 })] }] }] as any,
      rows,
    )
    expect(out[0].pricing).toEqual({ input_per_1m_usd: 3, output_per_1m_usd: 15 })
    expect(out[0].context).toBe(1000000)
  })
})

describe("price and context format", () => {
  test("prices", () => {
    const cases: [number, string][] = [
      [3, "$3.00"], [15, "$15.00"], [0.075, "$0.075"], [0.36, "$0.36"], [0.11249999999999999, "$0.1125"],
      [0.5, "$0.50"], [0, "$0.00"], [0.00001, "<$0.0001"],
    ]
    for (const [value, text] of cases) expect(formatUsdPer1M(value)).toBe(text)
  })
  test("context and the price tag", () => {
    expect(formatContext(1048576)).toBe("1,048,576")
    expect(formatContext(undefined)).toBe("–")
    expect(priceTag({ context_length: 1000000, pricing: { input_per_1m_usd: 3, output_per_1m_usd: 15 } })).toBe(
      "$3.00/$15.00 per 1M in/out  1,000,000 ctx",
    )
    expect(priceTag({ context_length: 1000000 })).toBeUndefined()
  })
  test("verbose detail keeps only the retail cost", () => {
    const detail = cloudDetail(
      { cost: { input: 9, output: 9 }, limit: { context: 128000, output: 8192 } },
      { context_length: 1000000, pricing: { input_per_1m_usd: 3, output_per_1m_usd: 15 } },
    )
    expect(detail.cost).toEqual({ input: 3, output: 15, cache: { read: 0, write: 0 } })
    expect(detail.limit).toEqual({ context: 1000000, output: 8192 })
  })
})
