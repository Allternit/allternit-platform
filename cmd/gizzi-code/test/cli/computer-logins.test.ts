import { describe, expect, test } from "bun:test"
import { ruleText, toAsk, type VaultBot, type VaultItem } from "../../src/cli/commands/computer-logins"

const bot = (name: string, rule: VaultBot["rule"], enforced = true): VaultBot => ({
  bot_id: `bot_${name}`,
  name,
  rule,
  rule_source: rule ? "set" : "before_rules",
  until: null,
  enforced,
})
const login: VaultItem = { id: "saved:gh", kind: "login", name: "gh", site: "github.com", bots: [bot("Ada", "ask"), bot("Bo", "always", false)] }
const key: VaultItem = { id: "bot:1", kind: "key", name: "gh", site: null, bots: [bot("Cy", null)] }

describe("gizzi computers logins", () => {
  test("says when a rule isn't applied or doesn't exist", () => {
    expect(ruleText(login, login.bots[1]!)).toBe("Still asks (set to Always)")
    expect(ruleText(key, key.bots[0]!)).toBe("No rule yet")
  })

  test("ask only tightens: a bot with no rule is never opened up", () => {
    expect(toAsk([login, key], "gh").map((p) => p.bot.name)).toEqual(["Bo"])
    expect(() => toAsk([key], "gh")).toThrow("no rule yet")
    expect(() => toAsk([login, key], "gh", "Cy")).toThrow("no rule yet")
    expect(toAsk([login, key], "gh", "ada")).toEqual([])
    expect(() => toAsk([login, key], "gh", "Zed")).toThrow("has no rule")
  })
})
