import { randomUUID } from "node:crypto"
import { readFile } from "node:fs/promises"
import type { Argv } from "yargs"
import { cmd } from "@/cli/commands/cmd"
import { cloud, fail } from "@/cli/apps/client"

type Detail = {
  release?: { version: string; tier: string }
  installed?: { artifact_id: string }
  consent?: { text_version: string; capabilities: string[]; lines: { text: string }[] }
}
type Args = { action: string; target?: string; approve?: string; file?: string; currentVersion?: number; key?: string }
const base = "/api/v1/apps/"
async function run({ action, target, approve, file, currentVersion: version, key }: Args): Promise<unknown> {
  if (action === "list") return cloud("GET", base + "catalog")
  if (!target || !/^[a-zA-Z0-9_-]+$/.test(target)) throw new Error("Provide a catalog slug or job ID.")
  if (action === "status") return cloud("GET", base + "install-jobs/" + target)
  if (action === "cancel") return cloud("POST", base + "install-jobs/" + target + "/cancel", {})
  const url = base + "catalog/" + target
  if (action === "publish") {
    if (!file) throw new Error("Provide --file with the staff release JSON.")
    const release = JSON.parse(await readFile(file, "utf8"))
    if (!approve || approve !== release.version) throw new Error("Review the release and pass --approve <release>.")
    return cloud("POST", "/api/v1/staff/catalog/" + target + "/releases", release, key ?? randomUUID())
  }
  const app = await cloud<Detail>("GET", url)
  if (action === "show") return app
  const { release, consent } = app
  if (!release || !consent || !Array.isArray(consent.lines)) throw new Error("No release available.")
  if (approve !== release.version) {
    process.stderr.write(JSON.stringify({ release, permissions: consent.lines }, null, 2) + "\n")
    throw new Error("Review access, then pass --approve " + release.version + ".")
  }
  const body = { consent: { release: release.version, tier: release.tier, text_version: consent.text_version,
    capabilities: consent.capabilities, accepted_at: new Date().toISOString() } }
  if (action === "install") return cloud("POST", url + "/install", body, key ?? randomUUID())
  if (!app.installed || !Number.isSafeInteger(version) || !version || version < 1)
    throw new Error("Update needs an installed copy and --current-version <current artifact version>.")
  return cloud("POST", "/api/v2/artifacts/" + encodeURIComponent(app.installed.artifact_id) + "/catalog/update",
    { ...body, expected_version: version, to_release: release.version }, key ?? randomUUID())
}

export const Catalog = cmd({
  command: "catalog <action> [target]",
  describe: "browse the catalog, manage private copies and check jobs",
  builder: (y: Argv) => y.positional("action", { type: "string", demandOption: true,
    choices: ["list","show","install","update","status","cancel","publish"] })
    .positional("target", { type: "string", describe: "catalog slug or job ID" })
    .option("approve", { type: "string", describe: "exact release reviewed and approved" })
    .option("current-version", { type: "number", describe: "current artifact version before replacing content" })
    .option("file", { type: "string", describe: "staff release request JSON" })
    .option("key", { type: "string", describe: "idempotency key for an identical request" }),
  handler: async (args: Args) => {
    try { process.stdout.write(JSON.stringify(await run(args), null, 2) + "\n") }
    catch (e) { fail(e) }
  },
})
