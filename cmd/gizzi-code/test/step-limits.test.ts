import { describe, expect, test } from "bun:test"
import { mkdirSync, mkdtempSync, symlinkSync } from "node:fs"
import { tmpdir } from "node:os"
import path from "node:path"
import { claudeStepFlags, stepLimits, stepOffersTool, stepVerdict, type StepRule } from "../src/runtime/drivers/step-limits"
import { isConsentedTask } from "../src/runtime/providers/person-plan/rules"

const rule = (permission: string, action: StepRule["action"], pattern = "*"): StepRule => ({ permission, pattern, action })
const CLOSED = [rule("*", "deny"), rule("automation_step", "deny")]
const READS = [...CLOSED, rule("read", "allow"), rule("websearch", "allow"), rule("mcp__allternit-connectors__read_action", "allow"), rule("read", "deny", "*.env")]
const at = { cwd: "/work/shop", bridge: "allternit" }

describe("a step of a task on Claude's own program", () => {
  test("a session that is no step keeps its usual flags", () => {
    expect(stepLimits([rule("*", "deny"), rule("read", "allow")])).toBeUndefined()
  })

  test("it has the step's tools and no others", () => {
    expect(stepLimits(CLOSED)).toEqual({ tools: [] })
    const limits = stepLimits(READS)!
    expect(limits.tools).toEqual(["Read", "WebSearch"])
    const flags = claudeStepFlags(limits)
    expect(flags[flags.indexOf("--tools") + 1]).toBe("Read,WebSearch")
    expect(flags).not.toContain("bypassPermissions")
    expect(stepVerdict(limits, "Bash", { command: "ls" }, at).allow).toBe(false)
    expect(stepVerdict(limits, "mcp__other__send", {}, at).allow).toBe(false)
  })

  test("it stays in its folder, leaves secrets and can't approve", () => {
    const limits = stepLimits([...READS, rule("edit", "allow"), rule("bash", "allow")])!
    const asks = (tool: string, input: Record<string, unknown>) => stepVerdict(limits, tool, input, at).allow
    expect(asks("Edit", { file_path: "/work/shop/a.ts" })).toBe(true)
    expect(asks("Read", { file_path: "~/.ssh/id_rsa" })).toBe(false)
    expect(asks("Edit", { file_path: "/work/shop/../bank/a.ts" })).toBe(false)
    expect(asks("Read", { file_path: "/work/shop/.env" })).toBe(false)
    expect(asks("Bash", { command: "npm test" })).toBe(true)
    expect(asks("Bash", { command: "gizzi inbox approve x" })).toBe(false)
    expect(asks("Bash", { command: "gizzi automations run x" })).toBe(false)
    expect(asks("Bash", { command: "gizzi debug recordings verify r --url http://a.test" })).toBe(false)
  })

  test("links and patterns don't lead out of its folder", () => {
    const limits = stepLimits([...READS, rule("glob", "allow"), rule("edit", "allow")])!
    const root = mkdtempSync(path.join(tmpdir(), "step-limits-"))
    const cwd = path.join(root, "shop")
    mkdirSync(cwd)
    mkdirSync(path.join(root, "bank"))
    symlinkSync(path.join(root, "bank"), path.join(cwd, "link"))
    symlinkSync(path.join(root, "bank", "new.txt"), path.join(cwd, "dangling"))
    const asks = (tool: string, input: Record<string, unknown>) => stepVerdict(limits, tool, input, { cwd }).allow
    expect(asks("Edit", { file_path: path.join(cwd, "link", "a.txt") })).toBe(false)
    expect(asks("Write", { file_path: path.join(cwd, "dangling") })).toBe(false)
    expect(asks("Write", { file_path: path.join(cwd, "new", "a.txt") })).toBe(true)
    expect(asks("Glob", { pattern: "/etc/**" })).toBe(false)
    expect(asks("Glob", { pattern: "../bank/*" })).toBe(false)
    expect(asks("Glob", { pattern: "src/**/*.ts" })).toBe(true)
  })

  test("gizzi's own bridge can't be the way round", () => {
    for (const tool of ["automation", "settings", "send_user_message", "media_generate"]) expect(stepOffersTool(READS, tool)).toBe(false)
    expect(stepOffersTool(READS, "mcp_script")).toBe(true)
    expect(stepOffersTool(CLOSED, "mcp_script")).toBe(false)
  })
})

test("only ChatGPT, in a task, with the person's word, answers without them", () => {
  const word = { automation_run: { runId: "r" }, plan_consent: "chatgpt" }
  expect(isConsentedTask("chatgpt", word)).toBe(true)
  expect(isConsentedTask("chatgpt", { automation_run: { runId: "r" } })).toBe(false)
  expect(isConsentedTask("chatgpt", { plan_consent: "chatgpt" })).toBe(false)
  expect(isConsentedTask("plan", word)).toBe(false)
})
