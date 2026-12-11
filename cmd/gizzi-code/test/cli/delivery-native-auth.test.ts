import { describe, expect, test } from "bun:test"
import { supportedDeliveryCredential, deliveryMcpServer, callDeliveryTool, formatLoad, selectDeliveryWorkspace } from "../../src/cli/work/delivery"

describe("Delivery supported auth and review boundary", () => {
  test("device/project/sender and unrelated OAuth keys are not delivery OAuth", () => {
    for (const token of ["allternit_device", "alt_live_key", "alt_test_key", "alt_oat_token", "dlsend_secret", "gizzi_bot", ""]) expect(supportedDeliveryCredential(token)).toBe(false)
    expect(deliveryMcpServer().oauth.scope).toBe("openid profile")
    expect(deliveryMcpServer()).not.toHaveProperty("headers.Authorization")
  })
  test("model call surface cannot approve or smuggle approval", async () => {
    await expect(callDeliveryTool("delivery_approve_texts", { approvals: [] })).rejects.toThrow("cannot approve")
    await expect(callDeliveryTool("delivery_book", { approve: true })).rejects.toThrow("cannot approve")
    await expect(callDeliveryTool("delivery_today", { surface: "gizzi" })).rejects.toThrow("cannot approve")
  })
  test("workspace selection requires a real id shape and never guesses membership", () => {
    expect(() => selectDeliveryWorkspace("not-a-workspace")).toThrow()
    expect(() => selectDeliveryWorkspace("dlw_a")).not.toThrow()
  })
  test("unknown cargo is not printed as an empty truck", () => {
    expect(formatLoad({ truck: { name: "A", capacity_units: 10 }, available_units: null, load_incomplete: true })).toContain("current unknown")
    expect(formatLoad({ used_units: 2, peak_units: 8, available_units: null, load_incomplete: true })).toContain("planned peak at least 8; available unknown")
  })
})
