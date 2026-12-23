import { cloud, findApp, validSlug } from "./client"
import z from "zod/v4"

const snapshot = z.object({
  ready: z.boolean(),
  domains: z.array(z.object({
    hostname: z.string().regex(/^[a-z0-9.-]+$/),
    status: z.enum(["dns", "conflict", "certificate", "active", "paused", "error"]),
  })),
})

// Never send proof values into a terminal transcript.
export async function domainStatus(slug: string) {
  if (!validSlug(slug)) throw new Error("Choose a slug from gizzi app list.")
  const app = await findApp(slug)
  if (app.kind !== "artifact" || app.provenance !== "you" || !/^[A-Za-z0-9_-]+$/.test(app.ref)) {
    throw new Error("Choose an app you own.")
  }
  const site = snapshot.parse(await cloud("GET", "/api/v2/artifacts/" + app.ref + "/site/domains"))
  return [
    site.ready ? "Published" : "Site unavailable",
    ...site.domains.map(d => d.hostname + "  " + d.status),
    "Manage domains  https://ai.allternit.com/publish/" + app.ref + "/domains",
  ].join("\n")
}
