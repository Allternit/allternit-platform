/**
 * The full review of a held email, text or call (docs/contracts/CONTRACT-need-you.md).
 * Such an item is approved only after a person saw every line `reviewLines` returns,
 * with the `contentHash` of the item those lines came from. Pure: no network, no UI.
 */
import type { InboxItem } from "@/runtime/services/api/inbox"

export interface InboxReview {
  kind: "text" | "call" | "email"
  from?: { name?: string | null; address?: string | null } | null
  recipients?: Array<{ role?: "to" | "cc" | "bcc"; name?: string | null; address?: string | null }>
  subject?: string | null
  /** Never cut. The HTML source when an email has no plain text part. */
  body: string
  /** What most mail apps show the recipient. */
  bodyHtml?: string | null
  purpose?: string | null
  attachments?: Array<{ filename?: string; contentType?: string; size?: number; sha256?: string }>
}

const CONTROL = /[\u0000-\u0008\u000b-\u001f\u007f-\u009f]/g
const INVISIBLE = /[\u00ad\u061c\u200b\u200c\u200e\u200f\u2028-\u202e\u2060-\u206f\ufeff]/g
const code = (c: string) => `<U+${c.codePointAt(0)!.toString(16).toUpperCase().padStart(4, "0")}>`

/** A bot wrote this text: terminal codes and invisible characters are shown, never obeyed. */
export function visible(text: string): string {
  return text.replace(/\r\n/g, "\n").replace(CONTROL, code).replace(INVISIBLE, code).replace(/\t/g, "    ")
}
const oneLine = (text: string) => visible(text).replace(/\n/g, code("\n"))

/** True when approving takes the full message first. A missing `approveInline` on an item with a hash means no. */
export function needsReview(i: InboxItem): boolean {
  if (i.kernel) return false
  if (i.review !== undefined || i.kind === "email_draft" || i.subkind === "text_send" || i.subkind === "device_write") return true
  return i.approveInline === false || (i.approveInline !== true && Boolean(i.contentHash))
}

/** Why this can't be approved here, or null when `reviewLines` shows all of it. */
export function reviewBlocked(i: InboxItem): string | null {
  const id = i.id.replace(/^approval:/, "")
  if (i.expiresAt && Date.parse(i.expiresAt) <= Date.now()) return "This expired. Nothing was sent. Ask the bot to send it again."
  if (i.review && i.contentHash) return null
  if (i.review === null) return i.reviewUnavailable?.message ?? "The full message is not on file, so it can only be denied. Ask the bot to send it again."
  if (i.subkind === "text_send") return `Review it with: gizzi phone messages approve ${id}`
  if (i.subkind === "device_write") return `Review it with: gizzi device approve ${id}`
  if (i.kind === "email_draft") return "This runtime keeps only the first lines of an email. Update Allternit to review and send it, or deny it."
  return "This needs a review the terminal can't show. Open it in the Allternit app, or deny it."
}

const person = (p: { name?: string | null; address?: string | null }) =>
  oneLine(p.name && p.address && p.name !== p.address ? `${p.name} <${p.address}>` : p.address || p.name || "Unknown")

const TITLE = { email: "Send this email?", text: "Send this text?", call: "Make this call?" } as const

export const reviewTitle = (i: InboxItem): string => (i.review && TITLE[i.review.kind]) || "Allow this?"

/** Everything the approval sends. Nothing is left out or shortened. */
export function reviewLines(i: InboxItem): string[] {
  const r = i.review
  if (!r) return [oneLine(i.action_summary ?? i.summary ?? i.id)]
  const by = (role: string) => (r.recipients ?? []).filter((p) => (p.role ?? "to") === role).map(person)
  const row = (name: string, values: string[]) => (values.length ? values : ["None"]).map((v, n) => `${(n === 0 ? `${name}:` : "").padEnd(10)}${v}`)
  const email = r.kind === "email"
  const lines = [`${"Asked by:".padEnd(10)}${oneLine(i.botName || "A bot")}`]
  if (r.from) lines.push(...row("From", [person(r.from)]))
  lines.push(...row("To", by("to")))
  if (email || by("cc").length) lines.push(...row("Cc", by("cc")))
  if (email || by("bcc").length) lines.push(...row("Bcc", by("bcc")))
  if (email || r.subject) lines.push(...row("Subject", r.subject ? [oneLine(r.subject)] : []))
  if (r.purpose) lines.push("", "Why:", ...visible(r.purpose).split("\n"))
  const files = r.attachments ?? []
  if (files.length) {
    lines.push("", files.length === 1 ? "1 file:" : `${files.length} files:`)
    for (const f of files) {
      lines.push(`  ${oneLine(f.filename ?? "Unnamed file")} (${oneLine(f.contentType ?? "unknown type")}, ${typeof f.size === "number" ? `${f.size} bytes` : "unknown size"})`)
      if (f.sha256) lines.push(`    SHA-256 ${oneLine(f.sha256)}`)
    }
  }
  const html = r.bodyHtml || null
  if (r.body && r.body !== html) lines.push("", r.kind === "call" ? "What it will say:" : "Message:", ...visible(r.body).split("\n"))
  if (html) lines.push("", "HTML source, which most mail apps show instead of plain text:", ...visible(html).split("\n"))
  if (!r.body && !html) lines.push("", r.kind === "call" ? "It has no set words." : "The message is empty.")
  return lines
}
