/**
 * Cloud client + pure helpers for `gizzi app` and `gizzi share`
 * (Apps + MCP 2026, plan v3 lane 43). Talks to cloud-api:
 *   GET  /api/v1/apps                       shelf {yours, servers}
 *   POST /api/v1/apps/:kind/:ref/install    {granted_tier, consent?}
 *   GET|PUT /api/v2/artifacts/:id/app
 *   GET /api/v2/artifacts/:id/data-access   (changes need a signed-in person, never this client)
 *   GET|POST /api/v1/share-links, DELETE /:id, POST /:id/pause
 */
import { cloudInferenceToken, cloudOrigin } from "@/runtime/providers/discovery/allternit-cloud"

export const APP_DOMAIN = (process.env.ALLTERNIT_APP_DOMAIN || "allternitusercontent.com").trim()
export const LEVELS = ["browser", "app", "full"] as const
export type Level = (typeof LEVELS)[number]

export type ShelfApp = {
  kind: "artifact" | "vendor"
  ref: string
  name: string
  icon?: string | null
  provenance: string
  tier: string
  installed: boolean
  pinned?: boolean
  navigation_pinned?: boolean
  link?: string
}

export type ShareLink = {
  id: string
  kind: string
  subject: string
  label?: string | null
  subdomain: string
  target_port?: number | null
  auth_mode?: string
  status: string
  url?: string | null
}

export class AppsError extends Error {
  constructor(
    readonly code: string,
    readonly status: number,
    message: string,
  ) {
    super(message)
  }
}

export async function cloud<T>(method: string, path: string, body?: unknown, idempotencyKey?: string): Promise<T> {
  const token = await cloudInferenceToken().catch(() => undefined)
  if (!token) throw new AppsError("unauthorized", 401, "Not signed in. Run `gizzi login`, or set ALLTERNIT_API_TOKEN.")
  let res: Response
  try {
    res = await fetch(`${cloudOrigin()}${path}`, {
      method,
      headers: {
        Accept: "application/json",
        Authorization: `Bearer ${token}`,
        ...(idempotencyKey ? { "Idempotency-Key": idempotencyKey } : {}),
        ...(body === undefined ? {} : { "content-type": "application/json" }),
      },
      body: body === undefined ? undefined : JSON.stringify(body),
      signal: AbortSignal.timeout(20_000),
    })
  } catch (e) {
    throw new AppsError("offline", 0, `Couldn't reach Allternit Cloud: ${(e as Error).message}`)
  }
  const text = await res.text()
  if (res.status === 401) throw new AppsError("unauthorized", 401, "Not signed in. Run `gizzi login`, or set ALLTERNIT_API_TOKEN.")
  if (!res.ok) {
    let code = `http_${res.status}`
    let message = `Allternit Cloud answered ${res.status}.`
    try {
      const j = JSON.parse(text) as { error?: string; message?: string }
      if (j.error) code = j.error
      if (j.message) message = j.message
    } catch {}
    throw new AppsError(code, res.status, message)
  }
  return (text ? JSON.parse(text) : {}) as T
}

/** The slug of an app from its shelf link (`/app/<slug>`). Vendor apps (`/app/vendor/<id>`) have none. */
export function slugOf(app: Pick<ShelfApp, "link" | "kind">): string | undefined {
  if (app.kind !== "artifact") return undefined
  const m = /^\/app\/([a-z][a-z0-9]{0,15})$/.exec(app.link ?? "")
  return m?.[1]
}

/** The app's own address: https://<slug>.<APP_DOMAIN>. */
export function appLink(slug: string, domain: string = APP_DOMAIN): string {
  return `https://${slug}.${domain}`
}

export const validSlug = (s: string) => /^[a-z][a-z0-9]{0,15}$/.test(s)

export async function shelf(): Promise<ShelfApp[]> {
  const r = await cloud<{ yours?: ShelfApp[]; servers?: ShelfApp[] }>("GET", "/api/v1/apps")
  return [...(r.yours ?? []), ...(r.servers ?? [])]
}

export async function findApp(slug: string): Promise<ShelfApp> {
  const all = await shelf()
  const hit = all.find(a => slugOf(a) === slug)
  if (!hit) throw new AppsError("not_found", 404, `No app "${slug}" on your shelf. Run \`gizzi app list\`.`)
  return hit
}

export function pad(rows: string[][]): string {
  const widths = rows[0]!.map((_, i) => Math.max(...rows.map(r => (r[i] ?? "").length)))
  return rows.map(r => r.map((c, i) => (i === r.length - 1 ? c : c.padEnd(widths[i]!))).join("  ").trimEnd()).join("\n")
}

export function formatApps(apps: ShelfApp[]): string {
  if (apps.length === 0) return "No apps yet. Make an artifact an app in Allternit, then run `gizzi app list`."
  return pad([
    ["NAME", "SLUG", "PROVENANCE", "LEVEL", "INSTALLED", "NAV"],
    ...apps.map(a => [a.name, slugOf(a) ?? a.ref, a.provenance, a.tier, a.installed ? "yes" : "no", a.navigation_pinned ? "yes" : "no"]),
  ])
}

export function formatLinks(links: ShareLink[]): string {
  if (links.length === 0) return "No share links."
  return pad([
    ["ID", "KIND", "SUBJECT", "STATUS", "URL"],
    ...links.map(l => [
      l.id,
      l.kind,
      l.subject === "port" && l.target_port ? `port ${l.target_port}` : l.label || l.subdomain,
      l.status,
      l.url ?? "-",
    ]),
  ])
}

/** One row of `GET /api/v2/artifacts/:id/data-access`: counts, field names and rules, never a value. */
export type DataResource = {
  id: string
  enabled: boolean
  read: string
  write: string
  entries?: number | null
  people?: number | null
  fields?: string[]
  fields_truncated?: boolean
}

/** The web page of an app, where its owner changes who can reach its data. */
export const appAccessPage = (artifactId: string) => `https://ai.allternit.com/?artifact=${encodeURIComponent(artifactId)}`

const DATA_NAMES: Record<string, string> = {
  shared_data: "Shared data",
  personal_data: "Each person's own data",
  form_answers: "Form answers",
  site: "Public website",
}

const AUDIENCE_NAMES: Record<string, string> = {
  invited: "people the app is shared with",
  owner: "only you",
  self: "each their own",
  workspace: "your business workspace",
  anyone: "anyone on the internet",
  nobody: "nobody",
}

/** Key names can come from anyone the app is shared with: no control codes reach the terminal. */
const plain = (text: string) => text.replace(/[\u0000-\u001f\u007f-\u009f]/g, "")

export function formatAccess(name: string, resources: DataResource[]): string {
  const rows = resources.map(r => {
    const count = r.entries == null ? "-" : `${r.entries}${r.people ? ` from ${r.people} ${r.people === 1 ? "person" : "people"}` : ""}`
    return [
      (DATA_NAMES[r.id] ?? r.id) + (r.enabled ? "" : " (off)"),
      count,
      AUDIENCE_NAMES[r.read] ?? r.read,
      AUDIENCE_NAMES[r.write] ?? r.write,
    ]
  })
  const fields = resources
    .filter(r => r.fields?.length)
    .map(r => `${DATA_NAMES[r.id] ?? r.id} fields: ${r.fields!.map(plain).join(", ")}${r.fields_truncated ? ", and more" : ""}`)
  return [`Who can reach the data of ${name}`, "", pad([["DATA", "ENTRIES", "CAN READ", "CAN WRITE"], ...rows]), ...(fields.length ? ["", ...fields] : [])].join("\n")
}

export function consentLines(r: { requested_tier?: string; added_capabilities?: string[] }): string[] {
  const lines = [`This app asks for the "${r.requested_tier ?? "browser"}" level.`]
  const caps = r.added_capabilities ?? []
  if (caps.length) lines.push("It can use: " + caps.join(", "))
  return lines
}

export const listLinks = (includeRevoked = false) =>
  cloud<{ links: ShareLink[] }>("GET", `/api/v1/share-links${includeRevoked ? "?include_revoked=true" : ""}`).then(r => r.links ?? [])
export const revokeLink = (id: string) => cloud<{ revoked: boolean; link: ShareLink }>("DELETE", `/api/v1/share-links/${encodeURIComponent(id)}`)
export const pauseLink = (id: string, paused = true) =>
  cloud<{ link: ShareLink }>("POST", `/api/v1/share-links/${encodeURIComponent(id)}/pause`, { paused })

export function fail(e: unknown): never {
  process.stderr.write(`${e instanceof Error ? e.message : String(e)}\n`)
  process.exit(1)
}

export type PersonShare = { principal_type: string; principal_id: string; level: string; display?: string | null }
export type Sharing = { visibility: string; shares: PersonShare[] }

export const getSharing = (id: string) => cloud<Sharing>("GET", `/api/v2/artifacts/${encodeURIComponent(id)}/sharing`)
export const putSharing = (id: string, s: Sharing) =>
  cloud<Sharing>("PUT", `/api/v2/artifacts/${encodeURIComponent(id)}/sharing`, {
    visibility: s.visibility,
    shares: s.shares.map(x => ({ principal_type: x.principal_type, principal_id: x.principal_id, level: x.level })),
  })

export const validEmail = (e: string) => /^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(e)
