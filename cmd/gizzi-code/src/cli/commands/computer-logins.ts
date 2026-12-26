/**
 * `gizzi computers logins`: saved logins and bot keys, and each bot's rule.
 *
 *   gizzi computers logins [--json]
 *   gizzi computers logins ask <name> [--bot <bot>]
 *
 * allternit-api: `GET /api/v1/vault/items`, `PUT …/items/:kind/:id/rules/:botId`.
 * A terminal only sets a rule back to Ask. For a day and Always take the
 * person's own session, in the app. Never prints a value.
 */
import type { Argv } from "yargs"
import { cmd } from "@/cli/commands/cmd"
import { platformRequest } from "@/runtime/bots/platform-api"

export type VaultBot = {
  bot_id: string
  name: string
  rule: "ask" | "day" | "always" | null
  rule_source: string
  until: string | null
  enforced: boolean
}

export type VaultItem = { id: string; kind: "login" | "key" | "app"; name: string; site: string | null; bots: VaultBot[] }

/** Names and sites are typed by people and bots: no control codes reach the terminal. */
const clean = (s: string) => s.replace(/[\u0000-\u001f\u007f-\u009f]/g, "")

export function ruleText(item: Pick<VaultItem, "kind">, bot: VaultBot): string {
  if (!bot.rule) return "No rule yet"
  const set = bot.rule === "day" ? `For a day${bot.until ? `, until ${new Date(bot.until).toLocaleString()}` : ""}` : bot.rule === "always" ? "Always" : "Ask"
  return item.kind === "login" && !bot.enforced ? `Still asks (set to ${set})` : set
}

/** Logins and keys only, with just the names, sites and rules. Apps are managed in Connections. */
export async function listLogins(): Promise<VaultItem[]> {
  const doc = await platformRequest<{ items?: VaultItem[] }>("GET", "/api/v1/vault/items", undefined, { timeoutMs: 20_000 })
  return (doc.items ?? [])
    .filter((i) => i.kind !== "app")
    .map(({ id, kind, name, site, bots }) => ({
      id,
      kind,
      name,
      site,
      bots: bots.map(({ bot_id, name, rule, rule_source, until, enforced }) => ({ bot_id, name, rule, rule_source, until, enforced })),
    }))
}

export function formatLogins(items: VaultItem[]): string {
  if (!items.length) return "No saved logins or bot keys."
  const rows = [["NAME", "KIND", "SITE", "BOT", "RULE"]]
  for (const item of items) {
    const head = [clean(item.name), item.kind, item.site ? clean(item.site) : "-"]
    if (!item.bots.length) rows.push([...head, "-", "-"])
    item.bots.forEach((bot, i) => rows.push([...(i ? ["", "", ""] : head), clean(bot.name), ruleText(item, bot)]))
  }
  const widths = rows[0]!.map((_, i) => Math.max(...rows.map((r) => r[i]!.length)))
  return rows.map((r) => r.map((c, i) => c.padEnd(widths[i]!)).join("  ").trimEnd()).join("\n")
}

/**
 * Every (item, bot) under `name` with a looser rule than Ask. A login and keys may share a name.
 * A bot with no rule can't use the key at all, so Ask would open it up: that is left to the app.
 */
export function toAsk(items: VaultItem[], name: string, bot?: string): { item: VaultItem; bot: VaultBot }[] {
  const wanted = name.trim().toLowerCase()
  const named = items.filter((i) => i.name.toLowerCase() === wanted)
  if (!named.length) throw new Error(`No saved login or bot key named "${name}". Run \`gizzi computers logins\`.`)
  const who = bot?.trim().toLowerCase()
  const pairs = named
    .flatMap((item) => item.bots.map((b) => ({ item, bot: b })))
    .filter((p) => !who || p.bot.bot_id.toLowerCase() === who || p.bot.name.toLowerCase() === who)
  if (who && !pairs.length) throw new Error(`"${bot}" has no rule for "${name}". Run \`gizzi computers logins\`.`)
  if (pairs.length && pairs.every((p) => !p.bot.rule))
    throw new Error(`"${name}" has no rule yet, so ${who ? "that bot" : "no bot"} can use it. Choose a rule in the Allternit app.`)
  return pairs.filter((p) => p.bot.rule && p.bot.rule !== "ask")
}

export async function setAsk(name: string, bot?: string): Promise<string> {
  const changes = toAsk(await listLogins(), name, bot)
  if (!changes.length) return `${clean(name)} already asks.`
  const lines: string[] = []
  for (const { item, bot } of changes) {
    await platformRequest(
      "PUT",
      `/api/v1/vault/items/${item.kind}/${encodeURIComponent(item.id)}/rules/${encodeURIComponent(bot.bot_id)}`,
      { rule: "ask" },
      { timeoutMs: 20_000 },
    )
    lines.push(`${clean(bot.name)} now asks before using the ${item.kind} ${clean(item.name)}.`)
  }
  // A key a bot already holds stays with it until that session ends.
  if (changes.some((c) => c.item.kind === "key"))
    lines.push("A key a bot already received stays with it for that session. To be safe, make a new key where it was issued.")
  return lines.join("\n")
}

async function run(work: () => Promise<string>) {
  try {
    process.stdout.write((await work()) + "\n")
  } catch (e) {
    process.stderr.write(`${e instanceof Error ? e.message : String(e)}\n`)
    process.exitCode = 1
  }
}

const List = cmd({
  command: ["list", "$0"],
  describe: "list saved logins and bot keys with each bot's rule",
  builder: (y: Argv) => y.option("json", { type: "boolean", describe: "print JSON" }),
  handler: async (args: { json?: boolean }) =>
    run(async () => {
      const items = await listLogins()
      return args.json ? JSON.stringify(items, null, 2) : formatLogins(items)
    }),
})

const Ask = cmd({
  command: "ask <name>",
  describe: "make bots ask again before using a login or key",
  builder: (y: Argv) =>
    y
      .positional("name", { type: "string", demandOption: true, describe: "name from `gizzi computers logins`" })
      .option("bot", { type: "string", describe: "only this bot (name or id)" }),
  handler: async (args: { name: string; bot?: string }) => run(() => setAsk(args.name, args.bot)),
})

export const ComputersLoginsCommand = cmd({
  command: "logins",
  describe: "saved logins and bot keys: which bot can use them; set one back to Ask",
  builder: (y: Argv) => y.command(List).command(Ask),
  handler: () => {},
})
