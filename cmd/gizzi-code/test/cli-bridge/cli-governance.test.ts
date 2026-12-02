import { describe, expect, test } from "bun:test"
import { effectiveToolGovernance } from "../../src/runtime/drivers/cli-session-flags"

describe("effective CLI tool governance", () => {
  test("a supported Claude protocol does not certify an autonomous launch", () => {
    expect(effectiveToolGovernance("claude-cli", "stream-json", {})).toEqual({
      permissionChannel: false, policy: "autonomous", compositionScope: "session_broker_only",
    })
  })

  test("a default caller approval launch has a permission channel", () => {
    expect(effectiveToolGovernance("claude-cli", "stream-json", { approval: { mode: "default" } }).policy).toBe("caller_approval")
    expect(effectiveToolGovernance("claude-cli", "stream-json", { approval: { mode: "default" } }).permissionChannel).toBe(true)
  })

  test("explicit bypass does not become governed by having a caller", () => {
    expect(effectiveToolGovernance("claude-cli", "stream-json", { approval: { mode: "bypassPermissions" } }).policy).toBe("autonomous")
    expect(effectiveToolGovernance("codex", "codex-app-server", { approval: { mode: "bypassPermissions" } }).permissionChannel).toBe(false)
  })

  test("plan channel uses runtime policy, not the build caller", () => {
    const result = effectiveToolGovernance("claude-cli", "stream-json", {
      plan: { file: "/project/plan.md" },
      mcp: { name: "allternit", url: "http://127.0.0.1/mcp", headers: {} },
      approval: { mode: "default" },
    })
    expect(result.permissionChannel).toBe(true)
    // The plan branch takes precedence over the caller branch.
    expect(result.policy).toBe("runtime_policy")
  })

  test("a self-approving ACP CLI remains unbrokered", () => {
    expect(effectiveToolGovernance("grok", "acp", { approval: { mode: "default" } }).policy).toBe("unbrokered")
  })
})
