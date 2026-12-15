import { describe, expect, test } from "bun:test"
import { deliveryAppUrl, deliveryService, formatServiceSummary, supportedDeliveryCredential, deliveryMcpServer, callDeliveryTool, formatLoad, selectDeliveryWorkspace } from "../../src/cli/work/delivery"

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

describe("Delivery service handoff", () => {
  test("only navigation IDs enter the browser and automation cannot open links", async () => {
    selectDeliveryWorkspace("dlw_a")
    expect(deliveryAppUrl("dlo_42")).toBe("https://ai.allternit.com/app/vendor/delivery?workspace=dlw_a&order=dlo_42")
    expect(() => deliveryAppUrl("dlo_42#fragment")).toThrow()
    expect(() => deliveryAppUrl("dlo_42&role=owner")).toThrow()
    await expect(deliveryService("links", "dlo_42", false)).rejects.toThrow("interactive")
    await expect(deliveryService("links", undefined, true)).rejects.toThrow("order ID")
    await expect(callDeliveryTool("delivery_service", { op: "links" })).rejects.toThrow()
  })

  test("summary excludes capability URLs, free text, media names and terminal escapes", () => {
    const summary = formatServiceSummary({
      status: "requested", estimate: { low_cents: 0, high_cents: 1250 },
      journey: { payment_url: "private" }, customer_url: "private", rep_url: "private",
      details: { access_code: "private" }, media: [{ name: "private" }],
    })
    expect(summary).toBe("Service · requested\nEstimate · $0.00–$12.50\nFiles · 1")
    expect(formatServiceSummary({ status: "approved", estimate: { approved_cents: 0 } })).toContain("Approved quote · $0.00")
    expect(() => formatServiceSummary({ status: "requested\x1b[0m" })).toThrow()
  })
})
