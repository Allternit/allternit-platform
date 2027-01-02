/**
 * `gizzi app …`: apps made from artifacts (Apps + MCP 2026).
 *
 *   gizzi app capabilities [id] [--copy | --json]
 *   gizzi app workspace <slug> [--activity] [--start app|chat|browser|computer] [--resume on|off]
 *   gizzi app widgets <slug> [--snapshot id | --spec file.json [--edit id --revision number]]
 *   gizzi app setup <slug>
 *   gizzi app domains <slug> [--check]
 *   gizzi app updates <slug> [--json]
 *   gizzi app publish <slug>
 *   gizzi app undo <slug>
 *   gizzi app list
 *   gizzi app access <slug> [--only-me | --json]
 *   gizzi app open <slug>
 *   gizzi app install <slug> [--level browser|app|full]
 *   gizzi app export <slug> --mcp on|off
 */
import { readFile } from "node:fs/promises"
import { Catalog } from "./app-catalog"
import { showCapabilities, siteCapabilities } from "@/cli/apps/site-capabilities"
import type { Argv } from "yargs"
import { cmd } from "@/cli/commands/cmd"
import {
  AppsError,
  LEVELS,
  appAccessPage,
  appLink,
  appUpdates,
  cloud,
  consentLines,
  fail,
  findApp,
  formatAccess,
  formatApps,
  formatUpdates,
  publishPending,
  shelf,
  slugOf,
  undoUpdate,
  validSlug,
  type DataResource,
  type Level,
} from "@/cli/apps/client"

const slugArg = (y: Argv) => y.positional("slug", { type: "string", demandOption: true, describe: "the app's slug" })

const List = cmd({
  command: "list",
  describe: "list your apps",
  builder: (y: Argv) => y.option("json", { type: "boolean", describe: "print JSON" }),
  handler: async (args: { json?: boolean }) => {
    try {
      const apps = await shelf()
      process.stdout.write((args.json ? JSON.stringify(apps, null, 2) : formatApps(apps)) + "\n")
    } catch (e) {
      fail(e)
    }
  },
})

const Capabilities = cmd({
  command: "capabilities [id]",
  describe: "browse public site capabilities and copy SDK examples",
  builder: (y: Argv) => y.positional("id", { type: "string", describe: "capability ID" })
    .option("copy", { type: "boolean", describe: "copy this example" })
    .option("json", { type: "boolean", describe: "print JSON" }).conflicts("copy", "json"),
  handler: async (args: { id?: string; copy?: boolean; json?: boolean }) => {
    try {
      process.stdout.write(await showCapabilities(await siteCapabilities(), args.id, args.copy, args.json) + "\n")
    } catch (e) {
      fail(e)
    }
  },
})

const Setup = cmd({
  command: "setup <slug>",
  describe: "inspect installation, release and widget setup",
  builder: (y: Argv) => slugArg(y),
  handler: async (args: { slug: string }) => {
    try {
      const { setupStatus } = await import("@/cli/apps/setup")
      process.stdout.write(await setupStatus(args.slug) + "\n")
    } catch (e) { fail(e) }
  },
})

const Domains = cmd({
  command: "domains <slug>",
  describe: "check custom domains and open owner settings",
  builder: (y: Argv) => slugArg(y).option("check", { type: "boolean", describe: "check each domain's DNS records now" }),
  handler: async (args: { slug: string; check?: boolean }) => {
    try {
      const { domainStatus } = await import("@/cli/apps/site-domains")
      process.stdout.write(await domainStatus(args.slug, args.check) + "\n")
    } catch (e) { fail(e) }
  },
})

const Updates = cmd({
  command: "updates <slug>",
  describe: "see the live and pending versions and how updates are published",
  builder: (y: Argv) => slugArg(y).option("json", { type: "boolean", describe: "print JSON" }),
  handler: async (args: { slug: string; json?: boolean }) => {
    try {
      const app = await appUpdates(args.slug)
      process.stdout.write((args.json ? JSON.stringify(app, null, 2) : formatUpdates(args.slug, app)) + "\n")
    } catch (e) { fail(e) }
  },
})

const Publish = cmd({
  command: "publish <slug>",
  describe: "publish the pending version",
  builder: (y: Argv) => slugArg(y),
  handler: async (args: { slug: string }) => {
    try {
      process.stdout.write(await publishPending(args.slug) + "\n")
    } catch (e) { fail(e) }
  },
})

const Undo = cmd({
  command: "undo <slug>",
  describe: "go back to the version before the last update",
  builder: (y: Argv) => slugArg(y),
  handler: async (args: { slug: string }) => {
    try {
      process.stdout.write(await undoUpdate(args.slug) + "\n")
    } catch (e) { fail(e) }
  },
})

const Open = cmd({
  command: "open <slug>",
  describe: "open an app in the browser",
  builder: (y: Argv) => slugArg(y),
  handler: async (args: { slug: string }) => {
    if (!validSlug(args.slug)) fail(new Error(`"${args.slug}" is not an app slug (lowercase letters and digits, letter first).`))
    const url = appLink(args.slug)
    process.stdout.write(url + "\n")
    try {
      const { default: open } = await import("open")
      await open(url)
    } catch {}
  },
})

const Access = cmd({
  command: "access <slug>",
  describe: "see what data your app keeps and who can read or write it",
  builder: (y: Argv) => slugArg(y)
    .option("only-me", { type: "boolean", describe: "open the web page where you can limit shared data to yourself" })
    .option("json", { type: "boolean", describe: "print JSON" }).conflicts("only-me", "json"),
  handler: async (args: { slug: string; onlyMe?: boolean; json?: boolean }) => {
    const app = await findApp(args.slug).catch(fail)
    try {
      if (app.kind !== "artifact") return fail(new Error("Choose an account app."))
      // The server takes this change only from a person signed in on the web or in the app.
      if (args.onlyMe) {
        const url = appAccessPage(app.ref)
        process.stdout.write(`Nothing changed. A terminal can't change who can reach an app's data.\nDo it on the web, signed in as yourself, under "Who can reach this": ${url}\n`)
        try {
          const { default: open } = await import("open")
          await open(url)
        } catch {}
        return
      }
      const report = await cloud<{ resources: DataResource[] }>("GET", `/api/v2/artifacts/${encodeURIComponent(app.ref)}/data-access`)
      if (args.json) {
        process.stdout.write(JSON.stringify(report, null, 2) + "\n")
        return
      }
      process.stdout.write(formatAccess(app.name, report.resources) + "\n")
      process.stdout.write(`\nTo limit shared data to yourself: gizzi app access ${args.slug} --only-me\n`)
    } catch (e) {
      if (e instanceof AppsError && e.status === 404) fail(new Error(`${e.message} Only the app's owner can see this.`))
      fail(e)
    }
  },
})

const Install = cmd({
  command: "install <slug>",
  describe: "install an app",
  builder: (y: Argv) =>
    slugArg(y)
      .option("level", { type: "string", choices: [...LEVELS], default: "browser", describe: "permission level to grant" })
      .option("yes", { type: "boolean", describe: "allow what the app asks for" }),
  handler: async (args: { slug: string; level?: string; yes?: boolean }) => {
    try {
      const app = await findApp(args.slug)
      const level = (args.level ?? "browser") as Level
      const base = `/api/v1/apps/${app.kind}/${encodeURIComponent(app.ref)}/install`
      const first = await cloud<{ install: unknown; needs_consent: boolean; requested_tier?: string; added_capabilities?: string[] }>(
        "POST",
        base,
        { granted_tier: level },
      )
      if (first.needs_consent) {
        // Never auto-consent: print what the app needs, install only with --yes.
        process.stdout.write(consentLines(first).join("\n") + "\n")
        if (!args.yes) {
          process.stdout.write(`Run again with --yes to allow it: gizzi app install ${args.slug} --level ${level} --yes\n`)
          process.exit(2)
        }
        await cloud("POST", base, { granted_tier: level, consent: true })
      }
      process.stdout.write(`Installed ${app.name} at the ${level} level.\n`)
    } catch (e) {
      if (e instanceof AppsError && e.code === "tier_not_allowed") fail(new Error(`${e.message} Try a lower --level.`))
      fail(e)
    }
  },
})

const Pin = cmd({
  command: "pin <slug>",
  describe: "pin an app to Artifacts and navigation by slug or server ref",
  builder: (y: Argv) => slugArg(y).option("off", { type: "boolean", describe: "remove the shortcut" }),
  handler: async (args: { slug: string; off?: boolean }) => {
    try {
      const matches = (await shelf()).filter(a => (slugOf(a) ?? a.ref) === args.slug)
      if (matches.length !== 1) fail(new Error("Choose a unique app from gizzi app list."))
      const app = matches[0]!
      await cloud("POST", `/api/v1/apps/${app.kind}/${encodeURIComponent(app.ref)}/navigation`, { pinned: !args.off })
      process.stdout.write(`${args.off ? "Unpinned" : "Pinned"} ${app.name}\n`)
    } catch (e) {
      fail(e)
    }
  },
})

const Widgets = cmd({
  command: "widgets <slug>",
  describe: "list, inspect, create or edit an account widget",
  builder: (y: Argv) => slugArg(y)
    .option("snapshot", { type: "string", describe: "widget ID to inspect" })
    .option("spec", { type: "string", describe: "create a widget from a reviewed local JSON spec" })
    .option("edit", { type: "string", describe: "update this widget using --spec and --revision" })
    .option("revision", { type: "number", describe: "state_version you reviewed" })
    .conflicts("snapshot", "spec").implies("edit", ["spec", "revision"]).implies("revision", "edit"),
  handler: async (args: { slug: string; snapshot?: string; spec?: string; edit?: string; revision?: number }) => {
    try {
      const app = await findApp(args.slug)
      if (app.kind !== "artifact") return fail(new Error("Choose an account app."))
      const result = await cloud<{ items: Array<{id: string; app_artifact_id: string}> }>("GET", "/api/v1/widgets")
      const items = result.items.filter(item => item.app_artifact_id === app.ref)
      if (args.spec !== undefined) {
        if (!args.spec.trim()) throw new Error("Choose a widget spec file.")
        const raw = await readFile(args.spec, "utf8")
        if (Buffer.byteLength(raw) > 16384) throw new Error("Widget spec exceeds 16 KiB.")
        const spec = JSON.parse(raw)
        if (spec?.schema !== "allternit-widget/1") throw new Error("Choose an allternit-widget/1 spec.")
        if (args.edit !== undefined && (!items.some(item => item.id === args.edit) ||
            !Number.isSafeInteger(args.revision) || (args.revision ?? 0) < 1))
          throw new Error("Choose a widget from this app and its current revision.")
        const saved = args.edit !== undefined
          ? await cloud("PUT", "/api/v1/widgets/" + encodeURIComponent(args.edit), { spec, expected_version: args.revision })
          : await cloud("POST", "/api/v1/widgets", { app_artifact_id: app.ref, spec })
        process.stdout.write(JSON.stringify(saved, null, 2) + "\n")
        return
      }
      if (args.snapshot && !items.some(item => item.id === args.snapshot))
        return fail(new Error("No matching widget for this app."))
      const output = args.snapshot
        ? await cloud("GET", `/api/v1/widgets/${encodeURIComponent(args.snapshot)}/snapshot`)
        : items
      process.stdout.write(JSON.stringify(output, null, 2) + "\n")
    } catch (e) {
      fail(e)
    }
  },
})

const Workspace = cmd({
  command: "workspace <slug>",
  describe: "inspect workspace settings or change personal preferences",
  builder: (y: Argv) => slugArg(y)
    .option("activity", { type: "boolean", describe: "inspect release controls and recent actions without reading their contents" })
    .conflicts("activity", ["start", "resume"])
    .option("start", { type: "string", choices: ["app", "chat", "browser", "computer"] })
    .option("resume", { type: "string", choices: ["on", "off"], describe: "resume a matching workspace chat" }),
  handler: async (args: { slug: string; activity?: boolean; start?: string; resume?: string }) => {
    try {
      const app = await findApp(args.slug)
      if (app.kind !== "artifact") return fail(new Error("Choose an account app."))
      if (args.activity) {
        const { version, tier, mode, stopped, limit, activity } = await cloud<{
          version: number; tier: string; mode: string; stopped: boolean; limit: number
          activity: { operation: string; state: string; at: string }[]
        }>("POST", "/api/v2/artifact-runtime/" + encodeURIComponent(app.ref) + "/control", { op: "session.state" })
        console.log(JSON.stringify({ version, tier, mode, stopped, limit,
          activity: activity.map(({ operation, state, at }) => ({ operation, state, at })) }, null, 2))
        return
      }
      const path = `/api/v2/artifacts/${encodeURIComponent(app.ref)}/workspace`
      type Preferences = { revision: number; settings: { start: string; resume: boolean } }
      const settings = await cloud<{
        defaults: { settings: Record<string, unknown> } | null
        preferences: Preferences | null
      }>("GET", path)
      if (args.start !== undefined || args.resume !== undefined) {
        const enabled = settings.defaults?.settings
        if (args.start && args.start !== "app" && enabled?.[args.start] !== true)
          return fail(new Error("That pane is unavailable for this app."))
        if (args.resume === "on" && enabled?.chat !== true)
          return fail(new Error("Chat is unavailable for this app."))
        const old = settings.preferences
        settings.preferences = await cloud<Preferences>("PUT", path, {
          scope: "preferences",
          revision: old?.revision ?? 0,
          settings: {
            start: args.start ?? old?.settings.start ?? "app",
            resume: args.resume === undefined ? old?.settings.resume ?? false : args.resume === "on",
          },
        })
      }
      process.stdout.write(JSON.stringify(settings, null, 2) + "\n")
    } catch (e) {
      fail(e)
    }
  },
})

const Export = cmd({
  command: "export <slug>",
  describe: "turn the app's MCP export on or off",
  builder: (y: Argv) => slugArg(y).option("mcp", { type: "string", choices: ["on", "off"], demandOption: true }),
  handler: async (args: { slug: string; mcp: string }) => {
    try {
      const app = await findApp(args.slug)
      if (app.kind !== "artifact") fail(new Error("Only your own artifact apps can be exported."))
      const cur = (await cloud<{ app: Record<string, any> }>("GET", `/api/v2/artifacts/${encodeURIComponent(app.ref)}/app`)).app
      // The server stores this in app_capability_snapshot.export_mcp; the PUT body takes it top-level.
      await cloud("PUT", `/api/v2/artifacts/${encodeURIComponent(app.ref)}/app`, {
        name: cur.name ?? app.name,
        ...(cur.icon ? { icon: cur.icon } : {}),
        tier: cur.tier ?? cur.permission_tier ?? app.tier,
        ...(cur.install_scope ? { install_scope: cur.install_scope } : {}),
        ...(cur.tools ? { tools: cur.tools } : {}),
        ...(cur.skill_ref ? { skill_ref: cur.skill_ref } : {}),
        export_mcp: args.mcp === "on",
      })
      process.stdout.write(`MCP export is ${args.mcp} for ${app.name}.\n`)
    } catch (e) {
      fail(e)
    }
  },
})

export const AppCommand = cmd({
  command: "app",
  describe: "apps made from artifacts: list, access, setup, workspace, widgets, pin, updates, publish, undo, domains, capabilities, open, install, export",
  builder: (y: Argv) => y.command(List).command(Access).command(Catalog).command(Setup).command(Workspace).command(Widgets).command(Pin).command(Updates).command(Publish).command(Undo).command(Capabilities).command(Domains).command(Open).command(Install).command(Export).demandCommand(1),
  handler: () => {},
})
