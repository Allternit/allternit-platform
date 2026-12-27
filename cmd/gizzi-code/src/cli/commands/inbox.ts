/**
 * `gizzi inbox` — what is waiting on you, and your decision on it.
 *
 *   gizzi inbox [list] [--json]
 *   gizzi inbox approve <id> [--trust-host]
 *   gizzi inbox deny <id>
 *
 * Approving a held email, text or call prints the whole message, then opens it in the
 * Allternit app: a send is approved only with the person's own sign-in. Deny works here.
 *
 * approve and deny are for a person at their own terminal. The model's tool has
 * no such action and the guard refuses `gizzi inbox approve|deny` from its shell
 * (AllternitOS CONTRACT 4.3, 7.2). Same client as the TUI's `/inbox`.
 *
 * `--trust-host` (CONTRACT 4.2a, D2-15d-scope) approves a kernel web request, then trusts its
 * host on this computer (`POST /api/v1/kernel/trusted-hosts {request_id}`). The approve always
 * comes first; if the trust step then fails, the approve stands and the command exits 1.
 */
import { createInterface } from "node:readline"
import type { Argv } from "yargs"
import { cmd } from "@/cli/commands/cmd"
import { triageTask, approveItem, getInboxItems, InboxError, inboxLine, kernelRequestId, listInbox, openInApp, resolveInbox } from "@/runtime/services/api/inbox"
import { approvesInApp, inAppUrl, reviewBlocked, reviewLines, reviewTitle } from "@/runtime/services/api/inbox-review"
import { hostsProblem, trustHostFrom } from "@/cli/commands/kernel"
import { taskApprovalOf } from "@/runtime/services/api/automation-review"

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

/** The typed answer, or undefined when no terminal can ask. */
async function ask(question: string): Promise<string | undefined> {
  if (!process.stdin.isTTY || !process.stdout.isTTY) return undefined
  const rl = createInterface({ input: process.stdin, output: process.stdout })
  try {
    return await new Promise<string>((res) => {
      rl.once("close", () => res(""))
      rl.question(question, res)
    })
  } finally {
    rl.close()
  }
}

/** Approves one item. False when it is a send: that one is shown in full and approved in the app. */
async function approve(id: string): Promise<boolean> {
  // The kernel route needs only the id. An id that isn't listed goes to the runtime, which says why.
  const item = kernelRequestId(id) ? undefined : (await getInboxItems([id])).found[0]
  if (!item || !approvesInApp(item)) {
    await (item ? approveItem(item) : resolveInbox(id, "approve"))
    return true
  }
  const blocked = reviewBlocked(item)
  if (blocked) throw new Error(blocked)
  console.log(reviewTitle(item))
  for (const line of reviewLines(item)) console.log(line)
  console.log("")
  const answer = await ask("Open it in the Allternit app to approve? [Y/n] ")
  if (answer === undefined) throw new Error(`Nothing was approved. Approve it in the Allternit app: ${inAppUrl(id)}`)
  if (/^n(o)?$/i.test(answer.trim())) console.log(`Nothing was approved. It is still waiting. Deny it with: gizzi inbox deny ${id}`)
  else console.log(await openInApp(id))
  return false
}

async function decide(id: string, decision: "approve" | "deny"): Promise<number> {
  try {
    if (decision === "approve") {
      // A task's yes is given on its whole review, never on the row.
      const row = kernelRequestId(id) ? undefined : (await getInboxItems([id])).found[0]
      const task = row && taskApprovalOf(row)
      if (task) return (await import("@/cli/commands/automations")).reviewTask(task)
    }
    if (decision === "deny") await resolveInbox(id, "deny")
    else if (!(await approve(id))) return 0
    console.log(`${decision === "approve" ? "Approved" : "Denied"} ${id}.`)
    return 0
  } catch (e) {
    console.error(e instanceof Error ? e.message : String(e))
    if (e instanceof InboxError && e.code === "person_required") console.error(await openInApp(id))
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
        describe: "approve one item; a message is shown in full, then opened in the app (a person's decision; the model cannot)",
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
