import { expect, test } from "bun:test"
import { requireActiveGuidance } from "../../src/cli/commands/guidance-state"
const full = { version: 1, requested: "lean", effective: "full", status: "pending", pending: "lean", revision: 1, reason: "new_session_required", context: "retained" }
test("explicit Lean on resumed Full never starts a task while pending", () => {
  expect(() => requireActiveGuidance(full, "lean")).toThrow("No task sent")
})
test("unsupported or mismatched selections fail closed", () => {
  expect(() => requireActiveGuidance({ ...full, status: "unsupported", context: "external" }, "lean")).toThrow()
  expect(() => requireActiveGuidance({ ...full, requested: "full", status: "active", pending: undefined }, "lean")).toThrow()
})
test("active status cannot hide an effective-profile mismatch", () => {
  expect(() => requireActiveGuidance({ ...full, status: "active", pending: undefined }, "lean")).toThrow("No task sent")
})
test("active Lean and conservative Auto are accepted", () => {
  expect(requireActiveGuidance({ ...full, effective: "lean", status: "active", pending: undefined }, "lean").effective).toBe("lean")
  expect(requireActiveGuidance({ ...full, requested: "auto", status: "active", pending: undefined, reason: "no_evaluation_evidence" }, "auto").effective).toBe("full")
})
