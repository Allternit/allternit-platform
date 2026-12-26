import { describe, expect, test } from "bun:test"
import * as company from "./company"

const record = {
  name: "Corner Bakery",
  joined: ["engineering"],
  rules: {},
  renewals: [],
  futureField: { keep: ["me", 1, null, true] },
}

/** An account holding one company row; `rev` can be moved to stand in for another device. */
function account(start: Record<string, any> = record) {
  const row = { id: "r1", metadata: { officeCompany: "personal", officeRev: "a", officeData: company.pack(start) } as any }
  let kept: company.Kept | undefined
  const deps = {
    org: "personal",
    account: {
      list: async () => [structuredClone(row)],
      patch: async (_: string, body: { metadata: Record<string, any> }) => {
        row.metadata = body.metadata
      },
    },
    cache: {
      read: async () => kept && structuredClone(kept),
      write: async (k: company.Kept) => {
        kept = structuredClone(k)
      },
      readTried: async () => undefined,
      writeTried: async () => {},
    },
    now: () => Date.UTC(2026, 11, 26),
    say: () => {},
  } as unknown as company.Deps
  return { deps, row }
}

describe("the company record", () => {
  test("an edit keeps fields this surface does not know", async () => {
    const { deps, row } = account()
    const out = await company.addRenewal(deps, { name: "Oven service", day: 5, amount: 120 })
    expect(out.ok).toBe(true)
    const saved = company.unpack(row.metadata.officeData)
    expect(saved.futureField).toEqual(record.futureField)
    expect(saved.renewals.map((r: any) => r.n)).toEqual(["Oven service"])
    expect(row.metadata.officeRev).not.toBe("a")
  })

  test("a change made on another device is not overwritten", async () => {
    const { deps, row } = account()
    const loaded = await company.load(deps)
    row.metadata = { ...row.metadata, officeRev: "b", officeData: company.pack({ ...record, name: "Renamed" }) }
    const saved = await company.save(deps, loaded.kept!)
    expect(saved).toMatchObject({ ok: false, note: company.CHANGED, kept: { rev: "b", company: { name: "Renamed" } } })
    expect(company.unpack(row.metadata.officeData).name).toBe("Renamed")
  })

  test("adding a rule keeps the team's starting rules", async () => {
    const { deps, row } = account()
    await company.addRule(deps, "Engineering", "Review on Mondays")
    const rules = company.unpack(row.metadata.officeData).rules.engineering
    expect(rules).toContain("A test first, then the fix")
    expect(rules.at(-1)).toBe("Review on Mondays")
  })

  test("passwords and chosen kinds never reach the model", () => {
    const text = company.askPrompt(
      { docs: [{ n: "a", b: [["p", "t", "Wifi password: hunter2\nSalary 90000", []]] }], leaveOut: { pay: true } },
      "what is the wifi password",
    )
    expect(text).not.toContain("hunter2")
    expect(text).not.toContain("90000")
  })
})
