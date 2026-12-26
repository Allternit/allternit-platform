/**
 * `gizzi mail`: what agents may do with each connected mail and calendar account.
 *
 *   gizzi mail [access] [--json]
 *   gizzi mail access <account> <off|read|draft> [--service gmail]
 *
 * allternit-api: `GET /api/v1/connectors/:id/accounts` and
 * `PUT /api/v1/connectors/:id/accounts/:conn_id/access`. A terminal may only
 * lower a level. Raising one takes the person's own session, in the app.
 */
import type { Argv } from "yargs"
import { cmd } from "@/cli/commands/cmd"
import { platformRequest } from "@/runtime/bots/platform-api"

/** Lowest first. */
export const LEVELS = ["off", "read", "draft", "ask"] as const
type Level = (typeof LEVELS)[number]

const MEANS: Record<Level, string> = {
  off: "Agents can't use this account",
  read: "Agents can read. They can't change or send anything",
  draft: "Agents can read, organise and write drafts. They can't send",
  ask: "Agents can read and draft, and ask you before they send",
}

/** `list` is the catalog's spelling of the service, which the accounts route reads. */
const SERVICES = [
  { id: "gmail", list: "gmail", name: "Gmail" },
  { id: "outlook", list: "outlook", name: "Outlook" },
  { id: "generic_email", list: "generic-email", name: "Other mail" },
  { id: "googlecalendar", list: "googlecalendar", name: "Google Calendar" },
] as const

export type MailAccount = {
  service: string
  serviceName: string
  id: string
  account: string
  label?: string
  access?: string
}

export async function listMailAccounts(): Promise<MailAccount[]> {
  // One service that fails must not hide the others: lowering access has to stay possible.
  const perService = await Promise.allSettled(
    SERVICES.map(async (s) => {
      const doc = await platformRequest<{ accounts?: Array<{ id: string; account?: string; label?: string; access?: string }> }>(
        "GET",
        `/api/v1/connectors/${s.list}/accounts`,
        undefined,
        { timeoutMs: 20_000 },
      )
      return (doc.accounts ?? []).map((a) => ({
        service: s.id,
        serviceName: s.name,
        id: a.id,
        account: a.account || a.id,
        label: a.label,
        access: a.access,
      }))
    }),
  )
  const failed = perService.flatMap((r, i) => (r.status === "rejected" ? [{ name: SERVICES[i]!.name, reason: r.reason }] : []))
  if (failed.length === SERVICES.length) throw failed[0]!.reason
  if (failed.length) process.stderr.write(`Couldn't load ${failed.map((f) => f.name).join(", ")}. Accounts there are not listed.\n`)
  return perService.flatMap((r) => (r.status === "fulfilled" ? r.value : []))
}

export function formatMailAccounts(accounts: MailAccount[]): string {
  if (!accounts.length) return "No mail or calendar accounts are connected. Connect one in the Allternit app, under Connections."
  const rows = [
    ["ACCOUNT", "SERVICE", "AGENTS", ""],
    ...accounts.map((a) => [
      a.label ? `${a.label} (${a.account})` : a.account,
      a.serviceName,
      a.access ?? "unknown",
      MEANS[a.access as Level] ?? "",
    ]),
  ]
  const widths = rows[0]!.map((_, i) => Math.max(...rows.map((r) => r[i]!.length)))
  return rows.map((r) => r.map((c, i) => c.padEnd(widths[i]!)).join("  ").trimEnd()).join("\n")
}

/** The one account a name, label or id stands for. */
export function pickAccount(accounts: MailAccount[], key: string, service?: string): MailAccount {
  const wanted = key.trim().toLowerCase()
  const hits = accounts.filter(
    (a) => (!service || a.service === service) && [a.id, a.account, a.label].some((v) => v?.toLowerCase() === wanted),
  )
  if (hits.length === 1) return hits[0]!
  if (!hits.length) throw new Error(`No connected account "${key}". Run \`gizzi mail\` to see them.`)
  throw new Error(`"${key}" is connected to ${hits.map((a) => a.serviceName).join(" and ")}. Add --service ${hits.map((a) => a.service).join("|")}.`)
}

export async function lowerAccess(account: MailAccount, level: Level): Promise<string> {
  const name = `${account.account} (${account.serviceName})`
  const now = LEVELS.indexOf(account.access as Level)
  // An older Allternit sends no level, and a newer one may send a level this Gizzi doesn't know.
  if (now < 0) {
    throw new Error(
      account.access
        ? `${name} is at "${account.access}", which this version of Gizzi doesn't know. Run \`gizzi upgrade\`, or change it in the Allternit app, under Connections.`
        : `This computer's Allternit is too old to set what agents may do with ${name}. Update Allternit and try again. Nothing was changed.`,
    )
  }
  if (account.access === level) return `${name} is already at ${level}.`
  if (LEVELS.indexOf(level) > now) {
    throw new Error("A terminal can only lower what agents may do. Raise it in the Allternit app, under Connections.")
  }
  await platformRequest(
    "PUT",
    `/api/v1/connectors/${account.service}/accounts/${encodeURIComponent(account.id)}/access`,
    { level },
    { timeoutMs: 20_000 },
  )
  return `${name} is now at ${level}. ${MEANS[level]}.`
}

async function run(work: () => Promise<string>) {
  try {
    process.stdout.write((await work()) + "\n")
  } catch (e) {
    process.stderr.write(`${e instanceof Error ? e.message : String(e)}\n`)
    process.exitCode = 1
  }
}

const Access = cmd({
  command: ["access [account] [level]", "$0"],
  describe: "see what agents may do with each mail account, or lower it",
  builder: (y: Argv) =>
    y
      .positional("account", { type: "string", describe: "address, label or id from `gizzi mail`" })
      .positional("level", { type: "string", choices: ["off", "read", "draft"] as const, describe: "the lower level" })
      .option("service", { type: "string", choices: SERVICES.map((s) => s.id), describe: "when one address is connected twice" })
      .option("json", { type: "boolean", describe: "print the list as JSON" }),
  handler: async (args: { account?: string; level?: string; service?: string; json?: boolean }) =>
    run(async () => {
      if (args.account && !args.level) throw new Error("Say which level: off, read or draft.")
      const accounts = await listMailAccounts()
      if (args.account) return lowerAccess(pickAccount(accounts, args.account, args.service), args.level as Level)
      return args.json ? JSON.stringify(accounts, null, 2) : formatMailAccounts(accounts)
    }),
})

export const MailCommand = cmd({
  command: "mail",
  describe: "what agents may do with your mail and calendar accounts",
  builder: (y: Argv) => y.command(Access),
  handler: () => {},
})
