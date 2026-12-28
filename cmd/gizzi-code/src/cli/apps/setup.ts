import { cloud, findApp, validSlug } from "./client"
import z from "zod/v4"

const status = z.object({
  owner: z.boolean(),
  installed: z.boolean(),
  locked: z.boolean(),
  pinned: z.boolean(),
  release: z.object({ version: z.number().int().positive() }).nullable(),
})

/** No host tokens, widget values, private URLs or artwork in terminal output. */
export async function setupStatus(slug: string) {
  if (!validSlug(slug)) throw new Error("Choose a slug from gizzi app list.")
  const app = await findApp(slug)
  if (app.kind !== "artifact") throw new Error("Choose an account app. Server apps have separate settings.")
  const data = status.parse(await cloud("GET", "/api/v2/artifacts/" + encodeURIComponent(app.ref) + "/workspace"))
  return [
    data.owner && data.release ? "Published version " + data.release.version : "My preferences",
    data.installed ? (data.locked ? "Installed · version locked" : "Installed · follows releases") : "No account installation",
    data.pinned ? "Pinned in navigation" : "No navigation pin",
    "Manage setup and widgets  https://ai.allternit.com/app/" + slug + "?settings=1&setup=1",
  ].join("\n")
}
