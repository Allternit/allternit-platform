import z from "zod/v4"
import { cloudOrigin } from "@/runtime/providers/discovery/allternit-cloud"

// Reject terminal controls while preserving whitespace in examples.
const field = z.string().regex(/^[^\x00-\x08\x0b\x0c\x0e-\x1f\x7f-\x9f]+$/).refine(s => !!s.trim())
const catalog = z.object({
  capabilities: z.array(z.object({
    id: field, title: field, description: field, requires: z.array(field), operations: z.array(field), example: field,
  })),
})
type Capability = z.infer<typeof catalog>["capabilities"][number]

export async function siteCapabilities(request: (url: string, init: RequestInit) => Promise<Response> = fetch) {
  const response = await request(cloudOrigin() + "/api/v2/public/site-capabilities", {
    headers: { Accept: "application/json" }, credentials: "omit", signal: AbortSignal.timeout(20_000),
  }).catch(() => { throw new Error("Could not reach the site catalog. Check your connection and try again.") })
  if (!response.ok) throw new Error(`Site catalog unavailable (HTTP ${response.status}). Try again later.`)
  const parsed = catalog.safeParse(await response.json().catch(() => null))
  if (!parsed.success) throw new Error("Invalid site catalog response. Try again later.")
  const rows = parsed.data.capabilities
  if (new Set(rows.map(row => row.id)).size !== rows.length) throw new Error("Duplicate site capability IDs.")
  return rows
}

export async function showCapabilities(
  rows: Capability[], id?: string, copy = false, json = false, command = "gizzi app capabilities",
) {
  const item = rows.find(row => row.id === id)
  if (id && !item) throw new Error(`Unknown capability. Run ${command} to list IDs.`)
  if (copy) {
    if (!item || json) throw new Error(`Use ${command} <id> --copy without --json.`)
    try {
      const { default: clipboard } = await import("clipboardy")
      await clipboard.write(item.example)
      return `Copied the ${item.id} example.`
    } catch {
      throw new Error(`Clipboard unavailable. Copy this example manually:\n${item.example}`)
    }
  }
  if (json) return JSON.stringify({ capabilities: item ? [item] : rows }, null, 2)
  if (!rows.length) return "No public site capabilities are available."
  return [
    "Public site capabilities · Browsing and copying grant no access.",
    ...(item ? [
      `${item.title} (${item.id})\n${item.description}`,
      "Requires: " + (item.requires.join(", ") || "none listed"),
      "Service operations: " + (item.operations.join(", ") || "none"),
      item.example,
      `Copy with ${command} ${item.id} --copy`,
    ] : [
      ...rows.map(row => `${row.id} · ${row.title} — ${row.description}`),
      `Inspect with ${command} <id>`,
    ]),
    "To configure a site, sign in at https://ai.allternit.com/?view=library and open Artifacts → your HTML artifact → Make App.",
  ].join("\n")
}
