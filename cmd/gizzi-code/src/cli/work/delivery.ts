/**
 * Delivery crew client for gizzi (contract CONTRACT-delivery-2026-12-11 §9, §11).
 *
 * The cloud MCP edge serves `/mcp/delivery`. The model sees six tools; the
 * `/delivery` command here calls the same tools. Texts are never sent from
 * here: a tool returns holds in `pending_texts`, and a person approves each
 * one on a full review surface. Contract §11.4 lists `gizzi` as one, so the
 * TUI can show the exact text, recipient and hash. Standalone OAuth lacks
 * human Clerk session proof, so the review action opens the first-party
 * Delivery screen and leaves the hold unapproved.
 *
 * Exact review may show the recipient only in the human TUI; no credential/proof is placed in model arguments.
 */
import { McpAuth } from "@/runtime/tools/mcp/auth"
import open from "open"

export const DELIVERY_SERVER_KEY = "allternit-delivery"
export const GIZZI_SURFACE = "gizzi"
export class DeliveryError extends Error {}
export function deliveryMcpUrl(): string {
  return `${(process.env.ALLTERNIT_MCP_URL?.trim() || "https://mcp.allternit.com/mcp").replace(/\/+$/, "")}/delivery`
}
/** OAuth is available before membership discovery; the cloud enforces membership for every operation. */
export function deliveryMcpServer() {
  return { type: "remote" as const, url: deliveryMcpUrl(), oauth: {
    scope: "openid profile",
    ...(process.env.ALLTERNIT_DELIVERY_OAUTH_CLIENT_ID?.trim() ? { clientId: process.env.ALLTERNIT_DELIVERY_OAUTH_CLIENT_ID.trim() } : {}),
  } }
}
const MODEL_TOOLS = new Set(["delivery_today", "delivery_week", "delivery_truck_load", "delivery_find_order", "delivery_add_order_from_photo", "delivery_book"])
let workspace: string | undefined
export function selectDeliveryWorkspace(id: string): void {
  if (!/^dlw_[A-Za-z0-9_-]+$/.test(id)) throw new DeliveryError("Use the workspace id from Delivery settings (dlw_…).")
  workspace = id
}
export function supportedDeliveryCredential(token: string): boolean {
  // Locally reject known unrelated key families too; server still verifies issuer, audience, scopes and consent.
  return !!token && !/^(allternit_|alt_live_|alt_test_|alt_oat_|dlsend_|gizzi_)/.test(token)
}
export async function loginDelivery(): Promise<string> {
  const { MCP } = await import("@/runtime/tools/mcp")
  const result = await MCP.authenticate(DELIVERY_SERVER_KEY)
  return result.status === "connected" ? "Delivery OAuth connected. Approve the named client for Delivery when prompted by the app." : "Delivery sign-in incomplete. Configure a Clerk OAuth client for the loopback redirect and target delivery consent, then retry /delivery login."
}
export async function refreshMembership(): Promise<boolean> {
  try { await callDeliveryTool("delivery_today"); return true } catch { return false }
}
export async function callDeliveryTool<T = any>(name: string, args: Record<string, unknown> = {}): Promise<T> {
  if (!MODEL_TOOLS.has(name) || "approve" in args || "surface" in args) throw new DeliveryError("Open Delivery for this action. Model tools cannot approve texts.")
  return requestDelivery<T>(name, args)
}

async function requestDelivery<T>(name: string, args: Record<string, unknown>): Promise<T> {
  const selected = workspace
  const credentials = await McpAuth.getForUrl(DELIVERY_SERVER_KEY, deliveryMcpUrl())
  if (!credentials?.tokens || !supportedDeliveryCredential(credentials.tokens.accessToken)) throw new DeliveryError("Delivery needs interactive OAuth. Run /delivery login. Device/API keys cannot sign in to Delivery.")
  const { MCP } = await import("@/runtime/tools/mcp")
  const client = (await MCP.clients())[DELIVERY_SERVER_KEY]
  if (!client) throw new DeliveryError("Delivery isn't connected. Run /delivery login and approve target delivery for the named client.")
  const result = await client.callTool({ name, arguments: { ...args, ...(selected ? { workspace_id: selected } : {}) } })
  const out = result?.structuredContent as any
  if (result?.isError) throw new DeliveryError(errorText(out?.error))
  return out as T
}
export async function openCrewLink(link: string): Promise<string> {
  if (!/^https:\/\/crew-[a-f0-9]{32}\.allternitusercontent\.com\/?$/.test(link)) {
    throw new DeliveryError("Use the crew link copied from Delivery settings.")
  }
  await open(link)
  return "Opened the crew link in your browser. Review any invitation there."
}

export async function openDeliveryReview(): Promise<string> {
  const url = deliveryAppUrl()
  await open(url)
  return "Opened Delivery for exact recipient/text review. No text was approved by Gizzi."
}

export function deliveryAppUrl(order?: string): string {
  const url = new URL("https://ai.allternit.com/app/vendor/delivery")
  if (workspace) url.searchParams.set("workspace", workspace)
  if (order !== undefined) {
    if (!/^dlo_[A-Za-z0-9_-]{1,124}$/.test(order)) throw new DeliveryError("Use the Delivery order ID (dlo_…).")
    url.searchParams.set("order", order)
  }
  return url.toString()
}

const ERRORS: Record<string, string> = {
  workspace_required: "Choose a workspace in Delivery, then /delivery workspace <dlw_id> and retry.",
  review_required: "That text can only be approved on a review screen.",
  changed: "The text changed since you saw it. Reopen it to review the new text.",
  already_decided: "That text was already decided.",
  expired: "That hold expired. Ask for the text again.",
  sms_disabled: "Texting is turned off for this workspace.",
  opted_out: "The customer opted out of texts.",
  quiet_hours: "Quiet hours: not sent.",
  daily_cap: "Daily text limit reached.",
}
export function errorText(code: unknown): string {
  const c = typeof code === "string" ? code : "failed"
  return ERRORS[c] ?? `Delivery said: ${c}.`
}

// ── formatting (compact tables, no customer phone numbers) ─────────────────

export function table(headers: string[], rows: string[][]): string {
  if (rows.length === 0) return ""
  const widths = headers.map((h, i) => Math.max(h.length, ...rows.map(r => (r[i] ?? "").length)))
  const line = (cells: string[]) => cells.map((c, i) => (c ?? "").padEnd(widths[i]!)).join("  ").trimEnd()
  return [line(headers), line(widths.map(w => "-".repeat(w))), ...rows.map(line)].join("\n")
}

const hhmm = (s?: string) => (s ? (s.length >= 16 ? s.slice(11, 16) : s) : "")

export interface Hold {
  id?: string
  message_id?: string
  order_id?: string
  order_no?: string
  kind?: string
  body: string
  body_hash: string
  to_last4?: string
  recipient_e164?: string
  recipient_label?: string
  expires_at?: string
  blocked?: string
  status?: string
  to_e164?: string
}

/** Last 4 digits of the recipient. Never returns more, even when the server sends the full number. */
export function last4(h: Pick<Hold, "to_last4" | "to_e164">): string {
  if (h.to_last4) return h.to_last4.slice(-4)
  const digits = (h.to_e164 ?? "").replace(/\D/g, "")
  return digits.slice(-4)
}

export const holdId = (h: Hold) => (h.message_id ?? h.id ?? "") as string

export function formatToday(r: any): string {
  const out: string[] = []
  for (const rt of r?.routes ?? []) {
    out.push(`${rt.truck?.name ?? "Truck"}${rt.route?.status ? `  (${rt.route.status})` : ""}`)
    out.push(table(["#", "Order", "Customer", "Window", "Status"], (rt.stops ?? []).map((s: any, i: number) => [
      String(s.seq ?? i + 1), String(s.order?.order_no ?? s.order_no ?? ""), String(s.order?.customer_name ?? s.customer_name ?? ""),
      `${hhmm(s.window_start ?? s.order?.window_start)}-${hhmm(s.window_end ?? s.order?.window_end)}`, String(s.status ?? s.order?.status ?? ""),
    ])) || "  no stops")
  }
  if (out.length === 0) out.push("No routes today.")
  const holds = (r?.pending_texts ?? []).length
  if (holds) out.push(`${holds} text${holds === 1 ? "" : "s"} waiting for approval. Run /delivery texts.`)
  return out.join("\n")
}

export function formatLoad(r: any): string {
  const current = r?.used_units == null ? "unknown" : `${r?.load_incomplete && r?.available_units == null ? "at least " : ""}${r.used_units}`
  const peak = r?.peak_units == null ? "unknown" : `${r?.load_incomplete ? "at least " : ""}${r.peak_units}`
  const available = r?.available_units == null ? "unknown" : String(r.available_units)
  const head = `${r?.truck?.name ?? "Truck"}: current ${current}/${r?.truck?.capacity_units ?? "?"} units; planned peak ${peak}; available ${available}${r?.load_incomplete ? " · sizes/cargo incomplete" : ""}${r?.over_capacity ? "  OVER CAPACITY" : ""}`
  const rows: string[][] = []
  for (const s of r?.stops ?? []) for (const it of s.items ?? []) rows.push([String(s.seq ?? ""), String(s.order_no ?? ""), String(it.description ?? it.sku ?? ""), String(it.qty ?? ""), `${s.kind ?? "unknown"} · ${s.status ?? "unknown"}${it.is_removal ? " · removal" : ""}`])
  return `${head}\n${table(["Stop", "Order", "Item", "Qty", ""], rows) || "No items."}`
}

export function formatWeek(r: any): string {
  const rows = (r?.days ?? []).map((d: any) => {
    const n = (d.slots ?? []).reduce((a: number, s: any) => a + (s.orders?.length ?? 0), 0)
    const load = (d.load_by_truck ?? []).map((t: any) => `${t.used_units}/${t.capacity_units}`).join(" ")
    return [String(d.date), String(n), load]
  })
  const out = [table(["Day", "Orders", "Load (units/cap per truck)"], rows) || "Nothing scheduled."]
  const un = (r?.unscheduled ?? []).length
  if (un) out.push(`${un} unscheduled`)
  return out.join("\n")
}

export function formatDraft(r: any): string {
  const lines = [`Draft order ${r?.order?.id ?? r?.order_id ?? ""} created. It is not booked.`]
  if (r?.missing?.length) lines.push(`Missing: ${r.missing.join(", ")}`)
  if (r?.low_confidence?.length) lines.push(`Check: ${r.low_confidence.join(", ")}`)
  return lines.join("\n")
}

// ── approvals ──────────────────────────────────────────────────────────────

/** No human Clerk session is present in the standalone CLI OAuth flow. App-only review stays in the trusted host. */
export async function approveHold(_h: Hold): Promise<string> { return openDeliveryReview() }
export async function denyHold(_h: Hold): Promise<string> { return openDeliveryReview() }

// Role URLs are bearer capabilities. Only the signed-in crew UI requests them.
// Keep service operations outside the general model tool dispatcher.
export async function deliveryService(action: string, order: string | undefined, interactive: boolean): Promise<string> {
  if (action !== "app" && !order) throw new DeliveryError("Give the Delivery order ID (dlo_…).")
  const url = deliveryAppUrl(order)
  if (action === "links" || action === "app") {
    if (!interactive) throw new DeliveryError("Open Delivery in an interactive terminal.")
    try { await open(url) } catch { throw new DeliveryError("Couldn't open the browser. Open Delivery from Apps.") }
    return action === "links"
      ? "Opened the order in Delivery. Sign in as owner or dispatcher to manage customer and rep links."
      : "Opened Delivery in your browser. Sign in if prompted."
  }
  if (action !== "service_summary" && action !== "summary") throw new DeliveryError("Unknown Delivery action.")
  try {
    const data = await requestDelivery<Record<string, unknown>>("delivery_service", { op: "service_summary", order_id: order })
    return formatServiceSummary(data)
  } catch {
    throw new DeliveryError("Service summary unavailable. Check Delivery sign-in, workspace and order access. Use the app command to open the order.")
  }
}

// Project only typed fields. Never echo raw errors, media, notes, access codes or journey URLs.
export function formatServiceSummary(data: Record<string, unknown>): string {
  const status = data?.status
  if (typeof status !== "string" || !/^[a-z][a-z0-9_-]{0,47}$/i.test(status)) throw new DeliveryError("Invalid service status.")
  const lines = [`Service · ${status.replaceAll("_", " ")}`]
  const estimate = data.estimate as Record<string, unknown> | undefined
  const money = (v: unknown) => typeof v === "number" && Number.isSafeInteger(v) && v >= 0 ? "$" + (v / 100).toFixed(2) : null
  const approved = money(estimate?.approved_cents)
  const low = money(estimate?.low_cents)
  const high = money(estimate?.high_cents)
  lines.push(approved ? `Approved quote · ${approved}` : low && high ? `Estimate · ${low}–${high}` : "Quote pending review")
  const slot = data.slot as Record<string, unknown> | undefined
  const instant = (v: unknown) => typeof v === "string" && /^\d{4}-\d\d-\d\dT/.test(v) && Number.isFinite(Date.parse(v)) ? new Date(v).toISOString() : null
  const start = instant(slot?.start)
  const end = instant(slot?.end)
  if (start && end) lines.push(`Window · ${start} – ${end}`)
  if (Array.isArray(data.media)) lines.push(`Files · ${data.media.length}`)
  return lines.join("\n")
}
