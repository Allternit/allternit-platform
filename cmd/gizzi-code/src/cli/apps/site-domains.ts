import { AppsError, cloud, findApp, validSlug } from "./client"
import z from "zod/v4"

const snapshot = z.object({
  ready: z.boolean(),
  domains: z.array(z.object({
    id: z.string().optional(),
    hostname: z.string().regex(/^[a-z0-9.-]+$/),
    status: z.enum(["dns", "conflict", "certificate", "active", "paused", "error"]),
  })),
})

const checked = z.object({
  txt: z.string().regex(/^[a-z]+$/),
  cname: z.string().regex(/^[a-z]+$/),
  status: z.string().regex(/^[a-z_]+$/).optional(),
})

async function checkDomain(ref: string, id: string | undefined): Promise<string> {
  if (!id) return "check not available"
  try {
    const r = checked.parse(await cloud("POST", "/api/v2/artifacts/" + ref + "/site/domains/" + encodeURIComponent(id) + "/check"))
    return "TXT " + r.txt + "  CNAME " + r.cname + (r.status ? "  now " + r.status : "")
  } catch (e) {
    if (e instanceof AppsError && e.code === "check_too_soon") return "checked moments ago; run again in 20 seconds"
    if (e instanceof AppsError && (e.status === 404 || e.status === 405)) return "check not available"
    return "check failed: " + (e instanceof AppsError ? e.message : "unexpected answer")
  }
}

// Never send proof values into a terminal transcript.
export async function domainStatus(slug: string, check = false) {
  if (!validSlug(slug)) throw new Error("Choose a slug from gizzi app list.")
  const app = await findApp(slug)
  if (app.kind !== "artifact" || app.provenance !== "you" || !/^[A-Za-z0-9_-]+$/.test(app.ref)) {
    throw new Error("Choose an app you own.")
  }
  const site = snapshot.parse(await cloud("GET", "/api/v2/artifacts/" + app.ref + "/site/domains"))
  const results: string[] = []
  if (check) for (const d of site.domains) results.push("  " + (await checkDomain(app.ref, d.id)))
  return [
    site.ready ? "Published" : "Site unavailable",
    ...site.domains.map((d, i) => d.hostname + "  " + d.status + (results[i] ?? "")),
    "Manage domains  https://ai.allternit.com/publish/" + app.ref + "/domains",
  ].join("\n")
}
