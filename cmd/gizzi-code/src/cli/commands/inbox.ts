/**
 * `gizzi inbox` — what is waiting on you, and your decision on it.
 *
 *   gizzi inbox [list] [--json]
 *   gizzi inbox approve <id> [--trust-host]
 *   gizzi inbox deny <id>
 *
 * approve and deny are for a person at their own terminal. The model's tool has
 * no such action and the guard refuses `gizzi inbox approve|deny` from its shell
 * (AllternitOS CONTRACT 4.3, 7.2). Same client as the TUI's `/inbox`.
 *
 * `--trust-host` (CONTRACT 4.2a, D2-15d-scope) approves a kernel web request, then trusts its
 * host on this computer (`POST /api/v1/kernel/trusted-hosts {request_id}`). The approve always
 * comes first; if the trust step then fails, the approve stands and the command exits 1.
 */
import type { Argv } from "yargs"
import { cmd } from "@/cli/commands/cmd"
import { getInboxItems, inboxLine, kernelRequestId, listInbox, resolveInbox, triageTask } from "@/runtime/services/api/inbox"
import { hostsProblem, trustHostFrom } from "@/cli/commands/kernel"

async function list(json: boolean): Promise<number> {
  try {
    const items = await listInbox("needs_you")
    if (json) console.log(JSON.stringify(items, null, 2))
    else if (!items.length) console.log("Nothing needs you.")
    else for (const i of items) console.log(inboxLine(i))
    return 0
  } catch (e) {
    console.error(e instanceof Error ? e.message : String(e))
    return 1
  }
}

async function decide(id: string, decision: "approve" | "deny"): Promise<number> {
  try {
    await resolveInbox(id, decision)
    console.log(`${decision === "approve" ? "Approved" : "Denied"} ${id}.`)
    return 0
  } catch (e) {
    console.error(e instanceof Error ? e.message : String(e))
    return 1
  }
}

/** The host named on the row, for the failure line; the runtime picks the real host from the stored request. */
async function hostOf(id: string): Promise<string | undefined> {
  try {
    const { found } = await getInboxItems([id])
    return found[0]?.kernel?.trustHost
  } catch {
    return undefined
  }
}

async function approveAndTrust(id: string): Promise<number> {
  const requestId = kernelRequestId(id)
  if (!requestId) {
    // Checked before the approve, so a wrong id never approves something the person meant to trust.
    console.error(`Only a kernel web request can trust its host, and ${id} is not one. Nothing was approved.`)
    return 1
  }
  const named = await hostOf(id)
  try {
    await resolveInbox(id, "approve")
  } catch (e) {
    console.error(e instanceof Error ? e.message : String(e))
    return 1
  }
  const label = named ?? "the host"
  try {
    const added = await trustHostFrom(requestId)
    console.log(`Approved ${id} and trusted ${added.host}. Requests to it stop asking at Balanced and Hands-off.`)
    return 0
  } catch (e) {
    const message = e instanceof Error ? e.message : String(e)
    if (/already_trusted/.test(message)) {
      console.log(`Approved ${id}. ${named ?? "Its host"} was already trusted.`)
      return 0
    }
    const reason = hostsProblem(message)
    console.error(`Approved. Couldn't trust ${label}: ${reason.charAt(0).toLowerCase()}${reason.slice(1)}`)
    return 1
  }
}

const idArg = (y: Argv) => y.positional("id", { type: "string", demandOption: true, describe: "the item id from `gizzi inbox`" })

export const InboxCommand = cmd({
  command: "inbox",
  describe: "See what needs you, and approve or deny it yourself",
  builder: (yargs: Argv) =>
    yargs
      .command({
        command: ["list", "$0"],
        describe: "items waiting on you",
        builder: (y: Argv) => y.option("json", { type: "boolean", default: false, describe: "one JSON document on stdout" }),
        handler: async (argv: any) => {
          process.exitCode = await list(!!argv.json)
        },
      })
      .command({
        command: "task <action> <id>",
        describe: "clear a task reminder or snooze it for one hour without changing the task",
        builder: (y: Argv) => idArg(y).positional("action", { choices: ["clear", "snooze"] as const }),
        handler: async (argv: any) => {
          try {
            await triageTask(String(argv.id), argv.action)
            console.log(argv.action === "clear" ? "Reminder cleared. Task unchanged." : "Reminder snoozed for an hour.")
          } catch (error) {
            console.error(error instanceof Error ? error.message : String(error))
            process.exitCode = 1
          }
        },
      })
      .command({
        command: "approve <id>",
        describe: "approve one item (a person's decision; the model cannot)",
        builder: (y: Argv) =>
          idArg(y).option("trust-host", {
            type: "boolean",
            default: false,
            describe: "also trust this web request's host on this computer, so it stops asking at Balanced and Hands-off",
          }),
        handler: async (argv: any) => {
          process.exitCode = argv.trustHost ? await approveAndTrust(String(argv.id)) : await decide(String(argv.id), "approve")
        },
      })
      .command({
        command: "deny <id>",
        describe: "deny one item (a person's decision; the model cannot)",
        builder: idArg,
        handler: async (argv: any) => {
          process.exitCode = await decide(String(argv.id), "deny")
        },
      }),
  handler: () => {},
})
