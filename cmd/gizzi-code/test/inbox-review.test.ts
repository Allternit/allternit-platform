// @ts-nocheck
import { describe, expect, test } from "bun:test"
import { readFileSync } from "node:fs"
import { join } from "node:path"
import { approveItem, conflict } from "../src/runtime/services/api/inbox"
import { needsReview, reviewBlocked, reviewLines, visible } from "../src/runtime/services/api/inbox-review"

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
  test("a message is never approved without its review", async () => {
    expect(needsReview(email)).toBe(true)
    expect(needsReview({ id: "x", kind: "approval", contentHash: "h" })).toBe(true)
    expect(needsReview({ id: "x", kind: "approval", contentHash: "h", approveInline: true })).toBe(false)
    await expect(approveItem(email, false)).rejects.toThrow("Read the whole message")
  })
  test("one that can't be shown in full says why", () => {
    expect(reviewBlocked(email)).toBeNull()
    expect(reviewBlocked({ ...email, review: null, reviewUnavailable: { message: "Held before." } })).toBe("Held before.")
    expect(reviewBlocked({ ...email, expiresAt: "2020-01-01T00:00:00Z" })).toContain("expired")
    expect(reviewBlocked({ ...email, review: undefined })).toContain("Update Allternit")
  })
  test("only `changed` reads as a change", () => {
    expect(conflict({ error: "changed" }).code).toBe("changed")
    expect(conflict({ error: "review_required" }).message).toContain("Read the whole message")
    expect(conflict({ error: "constructor" }).code).toBeUndefined()
  })
})
