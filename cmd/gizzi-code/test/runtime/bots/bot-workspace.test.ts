import { describe, expect, test } from "bun:test"
import {
  abilityLines,
  abilityPatch,
  parseAbilityRef,
  parseAccent,
  parsePermissionLevel,
  permissionLabel,
  stylePatchFromArgs,
  triggerLines,
} from "@/runtime/bots/bot-workspace"
import { platformBotFields } from "@/runtime/bots/platform-bot"
import type { Bot } from "@/runtime/bots/bot-store"

describe("permission level", () => {
  test("plain words and ids both parse", () => {
    expect(parsePermissionLevel("ask")).toBe("ask")
    expect(parsePermissionLevel("Low-Risk")).toBe("low_risk")
    expect(parsePermissionLevel("Allow all")).toBe("all")
    expect(parsePermissionLevel("Ask every time")).toBe("ask")
  })
  test("unknown level is one plain line", () => {
    expect(() => parsePermissionLevel("yolo")).toThrow("'yolo' is not a permission level. Use ask, low_risk or all.")
  })
  test("labels", () => {
    expect(permissionLabel("ask")).toBe("Ask every time")
    expect(permissionLabel("low_risk")).toBe("Allow low-risk")
    expect(permissionLabel("all")).toBe("Allow all")
  })
})

describe("accent", () => {
  test("normalises to #RRGGBB", () => {
    expect(parseAccent("#3d6bff")).toBe("#3D6BFF")
    expect(parseAccent("3D6BFF")).toBe("#3D6BFF")
  })
  test("rejects anything else", () => {
    for (const bad of ["#fff", "blue", "#GGGGGG", "#3D6BFF00", ""]) expect(() => parseAccent(bad)).toThrow("6-digit hex")
  })
})

describe("abilities", () => {
  test("kind:id parses, with aliases", () => {
    expect(parseAbilityRef("skill:research")).toEqual({ kind: "skill", id: "research" })
    expect(parseAbilityRef("mcp:mcp_1")).toEqual({ kind: "connector", id: "mcp_1" })
    expect(parseAbilityRef("tools:web_search")).toEqual({ kind: "tool", id: "web_search" })
  })
  test("bad refs throw", () => {
    for (const bad of ["research", "skill:", ":x", "nope:x"]) expect(() => parseAbilityRef(bad)).toThrow("is not an ability")
  })
  test("add and remove touch only their field", () => {
    const cur = { skills: ["a"], connectors: [{ id: "c1" }], plugins: [], tools: { allowed: ["web_search"] } }
    expect(abilityPatch(cur, "add", { kind: "skill", id: "b" })).toEqual({ skills: ["a", "b"] })
    expect(abilityPatch(cur, "remove", { kind: "connector", id: "c1" })).toEqual({ connectors: [] })
    expect(abilityPatch(cur, "add", { kind: "tool", id: "bash" })).toEqual({ tools: { allowed: ["web_search", "bash"] } })
    expect(() => abilityPatch(cur, "add", { kind: "skill", id: "a" })).toThrow("already on this bot")
    expect(() => abilityPatch(cur, "remove", { kind: "plugin", id: "p" })).toThrow("not on this bot")
  })
  test("list shows kinds and the level", () => {
    const lines = abilityLines({ skills: ["research"], permission_level: "ask" })
    expect(lines).toContain("Skills: ")
    expect(lines).toContain("  skill:research")
    expect(lines).toContain("Connectors: none")
    expect(lines.at(-1)).toBe("Permission: Ask every time")
  })
})

describe("triggers", () => {
  test("grouped Schedule / Webhook / Connector event", () => {
    const lines = triggerLines([
      { kind: "connector_event", id: "s1", name: "issue.opened", status: "active", event: "issue.opened" },
      { kind: "schedule", id: "r1", name: "Morning", status: "active", cron: "0 9 * * *" },
      { kind: "webhook", id: "w1", name: "Push", status: "error", source: "github", event: "push", errorReason: "bad secret" },
    ])
    expect(lines.filter((l) => !l.startsWith(" "))).toEqual(["Schedule:", "Webhook:", "Connector event:"])
    expect(lines).toContain("  Push  error · github push · bad secret")
  })
  test("empty list says so", () => {
    expect(triggerLines([])[0]).toContain("No triggers")
  })
})

describe("style flags", () => {
  test("no flag = empty patch", () => {
    expect(stylePatchFromArgs({})).toEqual({})
  })
  test("fields and instructions", () => {
    expect(stylePatchFromArgs({ warmth: "more", emoji: "less", instructions: "Be brief." })).toEqual({
      warmth: "more",
      emoji: "less",
      instructions: "Be brief.",
    })
    expect(stylePatchFromArgs({ instructions: "" })).toEqual({ instructions: "" })
  })
  test("bad stop names the flag", () => {
    expect(() => stylePatchFromArgs({ headers: "lots" })).toThrow("--headers takes less, default or more.")
  })
  test("long instructions refused", () => {
    expect(() => stylePatchFromArgs({ instructions: "x".repeat(4001) })).toThrow("over 4000")
  })
})

describe("accent syncs to the platform profile", () => {
  const bot = {
    schemaVersion: 1, name: "ada", title: "Ada", description: "A helper bot for tests", model: null,
    avatar: null, canonicalSession: null, capabilityEpoch: null, createdAt: "", updatedAt: "",
  } as Bot
  test("unset leaves the profile (and sync hash) as before", () => {
    expect(JSON.stringify(platformBotFields(bot, null).bot_profile)).not.toContain("accentColor")
  })
  test("set is sent as accentColor", () => {
    expect(platformBotFields({ ...bot, accent: "#3D6BFF" }, null).bot_profile.accentColor).toBe("#3D6BFF")
  })
})
