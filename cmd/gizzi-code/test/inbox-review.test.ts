// @ts-nocheck
import { describe, expect, test } from "bun:test"
import { readFileSync } from "node:fs"
import { join } from "node:path"
import { approveItem, conflict, decisionProblem } from "../src/runtime/services/api/inbox"
import { approvesInApp, inAppUrl, reviewBlocked, reviewLines, visible } from "../src/runtime/services/api/inbox-review"

const email = {
  id: "email:out-1", kind: "email_draft", botName: "Mia", summary: "Email to ann", approveInline: false, contentHash: "h1",
  review: {
    kind: "email", from: { name: "Mia", address: "mia@example.invalid" },
    recipients: [{ role: "to", address: "ann@example.invalid" }, { role: "bcc", address: "archive@example.invalid" }],
    subject: "Invoice 12", body: "Hi Ann", bodyHtml: "<p>Pay to account 99</p>",
    attachments: [{ filename: "invoice.pdf", contentType: "application/pdf", size: 5, sha256: "ab" }],
  },
}

describe("review of a held message in the terminal", () => {
  test("shows every recipient, both bodies and every file", () => {
    const text = reviewLines(email).join("\n")
    for (const part of ["ann@example.invalid", "archive@example.invalid", "Invoice 12", "Hi Ann", "Pay to account 99", "invoice.pdf"]) expect(text).toContain(part)
  })
  test("a bot's text can't move the cursor, hide a line or reorder it", () => {
    expect(visible("a\u001b[2Kb\rc\u202ed")).toBe("a<U+001B>[2Kb<U+000D>c<U+202E>d")
    expect(reviewLines({ ...email, review: { ...email.review, subject: "Hi\nBcc: none" } }).join("\n")).toContain("Hi<U+000A>Bcc: none")
  })
  test("a send is never approved from the terminal: it opens in the app", async () => {
    for (const item of [email, { id: "x", kind: "approval", contentHash: "h" }, { id: "x", kind: "held_send", contentHash: "h", approveInline: true }, { id: "x", kind: "approval", subkind: "mail_send" }]) {
      expect(approvesInApp(item)).toBe(true)
      await expect(approveItem(item)).rejects.toThrow("approved in the Allternit app")
    }
    expect(approvesInApp({ id: "x", kind: "approval", contentHash: "h", approveInline: true })).toBe(false)
    expect(inAppUrl("email:em_1")).toBe("https://ai.allternit.com/?allternit_inbox=email%3Aem_1")
  })
  test("only a send that went out counts as approved", () => {
    const code = (status, json, decision = "approve") => decisionProblem(status, json, decision)?.code
    expect(decisionProblem(200, { result: { state: "approved" } }, "approve")).toBeNull()
    expect(decisionProblem(200, { result: { send: { state: "sent" } } }, "approve")).toBeNull()
    expect(code(200, { result: { send: { state: "channel_offline" } } })).toBe("send_failed")
    expect(code(200, { result: { send: { state: "unconfirmed" } } })).toBe("send_unconfirmed")
    expect(decisionProblem(502, { code: "SEND_FAILED", message: "Not sent. Slack is offline." }, "approve")?.message).toBe("Not sent. Slack is offline.")
    expect(code(502, undefined)).toBe("send_unconfirmed")
    expect(code(502, undefined, "deny")).toBeUndefined()
    expect(code(403, { code: "PERSON_REQUIRED" })).toBe("person_required")
    expect(decisionProblem(409, { code: "ALREADY_DECIDED", message: "This email was already sent." }, "deny")?.message).toBe("This email was already sent.")
  })
  test("one that can't be shown in full says why", () => {
    expect(reviewBlocked(email)).toBeNull()
    expect(reviewBlocked({ ...email, review: null, reviewUnavailable: { message: "Held before." } })).toBe("Held before.")
    expect(reviewBlocked({ ...email, expiresAt: "2020-01-01T00:00:00Z" })).toContain("expired")
    expect(reviewBlocked({ ...email, review: undefined })).toContain("Update Allternit")
  })
  test("only `changed` reads as a change", () => {
    expect(conflict({ error: "changed" }).code).toBe("changed")
    expect(conflict({ error: "review_required" }).message).toContain("Allternit app")
    expect(conflict({ error: "constructor" }).code).toBeUndefined()
  })
})
