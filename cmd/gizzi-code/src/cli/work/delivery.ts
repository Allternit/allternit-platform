/**
 * Delivery crew client for gizzi (contract CONTRACT-delivery-2026-12-11 §9, §11).
 *
 * The cloud MCP edge serves `/mcp/delivery`. The model sees six tools; the
 * `/delivery` command here calls the same tools. Texts are never sent from
 * here: a tool returns holds in `pending_texts`, and a person approves each
 * one on a full review surface. Contract §11.4 lists `gizzi` as one, so the
 * TUI shows the exact text and the recipient's last 4 digits and approves
 * with the app-only tool `delivery_approve_texts` (surface "gizzi", bound to
 * the body hash that was shown).
 *
 * PII: full phone numbers are never printed or logged; only the last 4.
 */
import { readFileSync, writeFileSync, mkdirSync } from "node:fs"
import path from "node:path"
import { CLOUD_URLS } from "@/shared/constants/cloudUrls"
import { Global } from "@/runtime/context/global/index"
import { platformFetch, platformTokens } from "@/runtime/bots/platform-api"

export const DELIVERY_SERVER_KEY = "allternit-delivery"
export const GIZZI_SURFACE = "gizzi"

export class DeliveryError extends Error {}

function cloudBase(): string {
  return (process.env.ALLTERNIT_CLOUD_API_URL?.trim() || process.env.GIZZI_PLATFORM_API_URL?.trim() || CLOUD_URLS.api).replace(/\/+$/, "")
}

/** `https://mcp.allternit.com/mcp/delivery` by default; MCP_PUBLIC_URL (the edge's own base, ending in /mcp) wins. */
export function deliveryMcpUrl(): string {
  const edge = process.env.ALLTERNIT_MCP_URL?.trim()
  return `${(edge || "https://mcp.allternit.com/mcp").replace(/\/+$/, "")}/delivery`
}

// ── membership cache (sync, so bundled MCP registration can read it) ───────

const TTL_MS = 60 * 60 * 1000
const cacheFile = () => path.join(Global.Path.data, "delivery-member.json")

export function cachedMembership(): { member: boolean; at: number } | undefined {
  try {
    const v = JSON.parse(readFileSync(cacheFile(), "utf8"))
    return typeof v?.member === "boolean" && typeof v?.at === "number" ? v : undefined
  } catch {
    return undefined
  }
}

function writeMembership(member: boolean) {
  try {
    mkdirSync(Global.Path.data, { recursive: true })
    writeFileSync(cacheFile(), JSON.stringify({ member, at: Date.now() }))
  } catch {
    // cache only; a failed write just means a re-check next time
  }
}

/** True when the signed-in user belongs to at least one delivery workspace. Signed out or offline: false. */
export async function refreshMembership(): Promise<boolean> {
  try {
    const res = await platformFetch("GET", "/api/v2/delivery/workspaces", undefined, { timeoutMs: 8000 }).catch(() => undefined)
    if (!res) return false
    if (res.status === 401 || res.status === 403 || res.status === 404) {
      writeMembership(false)
      return false
    }
    if (!res.ok) return false
    const body = (await res.json().catch(() => undefined)) as { workspaces?: unknown[] } | undefined
    const member = (body?.workspaces?.length ?? 0) > 0
    writeMembership(member)
    return member
  } catch {
    return false
  }
}

/** Sync token for the MCP header: env first, then the `gizzi login` device token file. */
export function syncToken(): string | undefined {
  const env = process.env.ALLTERNIT_API_TOKEN?.trim()
  if (env) return env
  try {
    const v = JSON.parse(readFileSync(path.join(Global.Path.data, "runtime-device.json"), "utf8"))
    if (v?.deviceToken && Date.parse(v.tokenExpiresAt) > Date.now()) return v.deviceToken as string
  } catch {}
  return undefined
}

/**
 * The remote MCP entry for members, or undefined. Reads the cached membership
 * and, when it is missing or old, refreshes it in the background (the entry
 * then appears on the next start).
 */
export function deliveryMcpServer(): { type: "remote"; url: string; headers: Record<string, string>; oauth: false } | undefined {
  const token = syncToken()
  if (!token) return undefined
  const cached = cachedMembership()
  if (!cached || Date.now() - cached.at > TTL_MS) void refreshMembership()
  if (!cached?.member) return undefined
  return { type: "remote", url: deliveryMcpUrl(), headers: { Authorization: `Bearer ${token}` }, oauth: false }
}

// ── tool calls ─────────────────────────────────────────────────────────────

let rpcId = 0

async function rpc(method: string, params: unknown): Promise<any> {
  const tokens = await platformTokens()
  if (tokens.length === 0) throw new DeliveryError("You're signed out. Run `gizzi login` first.")
  const res = await fetch(deliveryMcpUrl(), {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      Accept: "application/json, text/event-stream",
      Authorization: `Bearer ${tokens[0]}`,
    },
    body: JSON.stringify({ jsonrpc: "2.0", id: ++rpcId, method, params }),
    signal: AbortSignal.timeout(60_000),
  }).catch(() => {
    throw new DeliveryError("Delivery isn't reachable. Check your connection and try again.")
  })
  if (res.status === 401 || res.status === 403) throw new DeliveryError("Delivery needs a member sign-in. Run `gizzi login`, then ask the workspace owner to add you.")
  if (!res.ok) throw new DeliveryError(`Delivery returned HTTP ${res.status}.`)
  const text = await res.text()
  const json = (res.headers.get("content-type") ?? "").includes("event-stream")
    ? text.split("\n").filter(l => l.startsWith("data:")).map(l => l.slice(5).trim()).map(l => { try { return JSON.parse(l) } catch { return undefined } }).find(m => m?.id === rpcId)
    : JSON.parse(text)
  if (!json) throw new DeliveryError("Delivery sent an unreadable reply.")
  if (json.error) throw new DeliveryError(String(json.error.message ?? "Delivery call failed."))
  return json.result
}

export async function callDeliveryTool<T = any>(name: string, args: Record<string, unknown> = {}): Promise<T> {
  const result = await rpc("tools/call", { name, arguments: args })
  const out = result?.structuredContent
  if (result?.isError) throw new DeliveryError(errorText(out?.error))
  return out as T
}

const ERRORS: Record<string, string> = {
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
  const head = `${r?.truck?.name ?? "Truck"}: ${r?.used_units ?? 0}/${r?.truck?.capacity_units ?? "?"} units${r?.over_capacity ? "  OVER CAPACITY" : ""}`
  const rows: string[][] = []
  for (const s of r?.stops ?? []) for (const it of s.items ?? []) rows.push([String(s.seq ?? ""), String(s.order_no ?? ""), String(it.description ?? it.sku ?? ""), String(it.qty ?? ""), it.is_removal ? "remove" : "load"])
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
  const lines = [`Draft order ${r?.order_id ?? ""} created. It is not booked.`]
  if (r?.missing?.length) lines.push(`Missing: ${r.missing.join(", ")}`)
  if (r?.low_confidence?.length) lines.push(`Check: ${r.low_confidence.join(", ")}`)
  return lines.join("\n")
}

// ── approvals ──────────────────────────────────────────────────────────────

export async function listHolds(): Promise<Hold[]> {
  const r = await callDeliveryTool<{ messages?: Hold[] }>("delivery_texts", { status: "held" })
  return r?.messages ?? []
}

/** Approve exactly the text that was shown: the id plus the hash that was on screen. */
export async function approveHold(h: Hold): Promise<string> {
  const r = await callDeliveryTool<{ results?: { status: string; code?: string }[] }>("delivery_approve_texts", {
    surface: GIZZI_SURFACE,
    approvals: [{ message_id: holdId(h), body_hash: h.body_hash }],
  })
  const one = r?.results?.[0]
  return one?.code ? errorText(one.code) : "Approved. The text goes out from the crew phone."
}

export async function denyHold(h: Hold): Promise<string> {
  await callDeliveryTool("delivery_deny_texts", { message_ids: [holdId(h)] })
  return "Denied."
}
