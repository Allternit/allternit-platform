/**
 * `gizzi share …`: share links (Apps + MCP 2026).
 *
 *   gizzi share list
 *   gizzi share stop <id>      revoke a link
 *   gizzi share pause <id>     pause a link (`--resume` turns it back on)
 *   gizzi share <app-slug>     a hosted link for an app
 *   gizzi share <port>         a live link to a local port: prints the URL + token, Ctrl-C stops it
 */
import type { Argv } from "yargs"
import { cmd } from "@/cli/commands/cmd"
import { classifyTarget } from "@/cli/apps/share-target"
import { shareLive } from "@/cli/apps/live-share"
import { AppsError, appAccessPage, cloud, fail, findApp, formatLinks, getSharing, putSharing, validEmail, type Sharing, listLinks, pauseLink, revokeLink, slugOf, type ShareLink } from "@/cli/apps/client"

const ListCmd = cmd({
  command: "list",
  describe: "list your share links",
  builder: (y: Argv) => y.option("all", { type: "boolean", describe: "include revoked links" }).option("json", { type: "boolean" }),
  handler: async (args: { all?: boolean; json?: boolean }) => {
    try {
      const links = await listLinks(!!args.all)
      process.stdout.write((args.json ? JSON.stringify(links, null, 2) : formatLinks(links)) + "\n")
    } catch (e) {
      fail(e)
    }
  },
})

const StopCmd = cmd({
  command: "stop <id>",
  describe: "revoke a share link (a running live link stops on its next heartbeat)",
  builder: (y: Argv) => y.positional("id", { type: "string", demandOption: true }),
  handler: async (args: { id: string }) => {
    try {
      await revokeLink(args.id)
      process.stdout.write(`Stopped ${args.id}.\n`)
    } catch (e) {
      fail(e)
    }
  },
})

const PauseCmd = cmd({
  command: "pause <id>",
  describe: "pause a share link (a live link stops serving until it is started again)",
  builder: (y: Argv) =>
    y.positional("id", { type: "string", demandOption: true }).option("resume", { type: "boolean", describe: "turn the link back on" }),
  handler: async (args: { id: string; resume?: boolean }) => {
    try {
      await pauseLink(args.id, !args.resume)
      process.stdout.write(`${args.resume ? "Resumed" : "Paused"} ${args.id}.\n`)
    } catch (e) {
      fail(e)
    }
  },
})

export const ShareCommand = cmd({
  command: "share [target]",
  describe: "share an app (hosted link) or list and manage share links",
  builder: (y: Argv) =>
    y
      .positional("target", { type: "string", describe: "app slug, or a local port for a live link" })
      .option("public", { type: "boolean", default: false, describe: "live link: anyone with the link can open it (default: signed-in visitors only)" })
      .option("with", { type: "string", describe: "share the app with these emails (comma-separated)" })
      .option("level", { type: "string", choices: ["view", "comment", "edit"], default: "view", describe: "access level for --with" })
      .option("remove", { type: "string", describe: "stop sharing with this email" })
      .option("private", { type: "boolean", default: false, describe: "clear all shares and make the app private" })
      .command(ListCmd)
      .command(StopCmd)
      .command(PauseCmd),
  handler: async (args: { target?: string; public?: boolean; with?: string; level?: string; remove?: string; private?: boolean }) => {
    if (!args.target) return fail(new Error("Say what to share: gizzi share <app-slug>, or see `gizzi share list`."))
    const t = classifyTarget(args.target)
    const scoped = args.with !== undefined || args.remove !== undefined || args.private
    if (scoped && (t.kind === "port" || args.public)) return fail(new Error("Recipient options require an app and cannot create a public link."))
    if ((args.with !== undefined && !args.with.trim()) || (args.remove !== undefined && !args.remove.trim())) {
      return fail(new Error("Enter an email address."))
    }
    if (t.kind === "port") {
      return shareLive(t.port, { public: args.public })
    }
    if (t.kind === "invalid") return fail(new Error(`"${args.target}" is neither an app slug nor a port.`))
    try {
      const app = await findApp(t.slug)
      if (scoped) return await shareWithPeople(app.ref, args)
      const r = await cloud<{ link: ShareLink }>("POST", "/api/v1/share-links", {
        kind: "hosted",
        subject: "artifact",
        artifact_id: app.ref,
        app_kind: "artifact",
        subdomain: slugOf(app) ?? t.slug,
        label: app.name,
      })
      process.stdout.write(`${r.link?.url ?? "Link created."}\n`)
    } catch (e) {
      fail(e)
    }
  },
})

async function shareWithPeople(id: string, args: { with?: string; level?: string; remove?: string; private?: boolean }) {
  const level = args.level ?? "view"
  const add = (args.with ?? "").split(",").map(e => e.trim().toLowerCase()).filter(Boolean)
  const remove = args.remove?.trim().toLowerCase()
  for (const e of [...add, ...(remove ? [remove] : [])]) if (!validEmail(e)) throw new Error(`"${e}" is not an email address.`)
  if (args.private && (add.length || remove)) throw new Error("--private cannot be combined with --with or --remove.")
  if (!args.private && !add.length && !remove) throw new Error("Enter an email address.")
  if (remove && add.includes(remove)) throw new Error("Cannot add and remove the same address.")
  const cur = await getSharing(id)
  let next: Sharing
  if (args.private) {
    next = { visibility: "private", shares: [] }
  } else {
    let shares = cur.shares.filter(s => !(s.principal_type === "email" && s.principal_id.toLowerCase() === remove))
    for (const e of add) {
      shares = shares.filter(s => !(s.principal_type === "email" && s.principal_id.toLowerCase() === e))
      shares.push({ principal_type: "email", principal_id: e, level })
    }
    const vis = cur.visibility === "org" || cur.visibility === "link" ? cur.visibility : shares.length ? "people" : "private"
    next = { visibility: vis, shares }
  }
  const out = await putSharing(id, next).catch((e: unknown) => {
    // An app's access changes only with a person signed in, never with this terminal's token.
    if (e instanceof AppsError && e.code === "session_required")
      throw new Error(`Nothing changed. A terminal can't change who can open an app.\nDo it on the web, signed in as yourself: ${appAccessPage(id)}`)
    throw e
  })
  const done = out?.shares ? out : next
  process.stdout.write(`Visibility: ${done.visibility}\n`)
  if (!done.shares.length) process.stdout.write("Shared with: nobody\n")
  for (const s of done.shares) process.stdout.write(`  ${s.principal_type} ${s.display ?? s.principal_id}  ${s.level}\n`)
}
