import { describe, expect, test } from "bun:test"
import { lowerAccess, pickAccount, type MailAccount } from "../../src/cli/commands/mail-access"

const gmail: MailAccount = { service: "gmail", serviceName: "Gmail", id: "c1", account: "ann@example.invalid", access: "read" }
const calendar: MailAccount = { ...gmail, service: "googlecalendar", serviceName: "Google Calendar", id: "c2" }

describe("gizzi mail access", () => {
  test("never raises a level, and treats an unknown current level as one it can't lower from", async () => {
    await expect(lowerAccess(gmail, "draft")).rejects.toThrow("only lower")
    await expect(lowerAccess({ ...gmail, access: undefined }, "off")).rejects.toThrow("only lower")
    expect(await lowerAccess(gmail, "read")).toContain("already at read")
  })

  test("an address connected twice needs the service named", () => {
    expect(() => pickAccount([gmail, calendar], "ann@example.invalid")).toThrow("--service gmail|googlecalendar")
    expect(pickAccount([gmail, calendar], "Ann@Example.invalid", "googlecalendar").id).toBe("c2")
  })
})
