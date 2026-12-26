/**
 * `gizzi automations`: the person's Automation Tasks (docs/contracts/CONTRACT-automation-tasks.md).
 *
 *   gizzi automations [list] | show <task> | run <task> | stop <run> | runs [task] | watch <run>
 *   gizzi automations review [approval]
 *
 * Not `gizzi workspace tasks` (the Factory's queue) and not `gizzi workflows` (Factory plans).
 *
 * A review is answered by a person at their own terminal, after all of it was printed, and only
 * when the server takes the request as that person's. `gizzi login` gives a device token, which it
 * does not: then the review opens in the web app, the person answers there, and this waits and says
 * what they answered. The guard keeps the model's shell from every verb here that isn't a read.
 */
import { randomUUID } from "node:crypto"
import { createInterface } from "node:readline"
import type { Argv } from "yargs"
import { cmd } from "@/cli/commands/cmd"
import * as Tasks from "@/runtime/services/api/automations"
import {
  answered, approvalLine, approvalLink, approveBlocked, CANT_PROVE, needsYouLine, oneLine, outcomeLine, ANSWER_THERE, reviewBlocked, reviewLines,
  runLine, stateWord, stepLines, taskLine, waitForAnswer,
} from "@/runtime/services/api/automation-review"
import { platformFetch } from "@/runtime/bots/platform-api"
import { openBrowser } from "@/shared/utils/browser"

/** The session this shell belongs to, when it says so: the server looks up whether it works for a run. */
const caller = () => ({ sessionID: process.env.GIZZI_SESSION_ID?.trim() || undefined })
const print = (lines: string[]) => lines.forEach((l) => console.log(l))
const WATCH_MS = 2_000

/** One question on a real terminal; undefined where nobody can answer. */
async function ask(question: string): Promise<string | undefined> {
  if (!process.stdin.isTTY || !process.stdout.isTTY) return undefined
  const rl = createInterface({ input: process.stdin, output: process.stdout })
  try {
    return await new Promise<string>((resolve) => {
      rl.once("close", () => resolve(""))
      rl.question(question, resolve)
    })
  } finally {
    rl.close()
  }
}

async function watch(id: string): Promise<number> {
  let shown = ""
  for (;;) {
    const run = await Tasks.readRun(id)
    const now = [runLine(run), ...stepLines(run).map((l) => `  ${l}`), needsYouLine(run)].filter((l): l is string => !!l).join("\n")
    if (now !== shown) console.log(shown ? `\n${now}` : now)
    shown = now
    if (Tasks.FINAL_STATES.has(run.state)) return run.state === "done" ? 0 : 1
    await new Promise((r) => setTimeout(r, WATCH_MS))
  }
}

/** Every approval and how it stands. A list: it carries no text of what would be sent. */
export async function approvalStates(): Promise<Array<Tasks.ApprovalSummary & { expiresAt?: string | null }>> {
  const response = await platformFetch("GET", "/api/v1/automation/approvals", undefined, { timeoutMs: 20_000 })
  if (!response.ok) throw new Error(`Allternit answered ${response.status}.`)
  return ((await response.json()) as { approvals: Tasks.ApprovalSummary[] }).approvals
}

/** For a terminal that isn't the person: they answer in the browser. This only waits and reports. */
async function reviewInBrowser(id: string, open: boolean): Promise<number> {
  const known = (await approvalStates()).find((a) => a.id === id)
  if (!known) {
    console.error(`No approval has the id ${oneLine(id)}.`)
    return 1
  }
  console.log(approvalLine(known))
  let state = answered(known)
  if (!state) {
    const url = approvalLink(id)
    console.log(CANT_PROVE)
    console.log(`Review it at: ${url}`)
    // The address is above either way: with no display or over SSH nothing opens, and this still waits.
    if (open) void openBrowser(url)
    console.log(ANSWER_THERE)
    console.log("Waiting up to 10 minutes. Ctrl+C stops the waiting, not the approval.")
    state = await waitForAnswer(id, approvalStates)
  }
  console.log(outcomeLine(state))
  return state === "approved" || state === "rejected" || state === "sent_back" ? 0 : 1
}

/** The whole review, then a person's answer. Also what `gizzi inbox approve` opens for a task. */
export async function reviewTask(id: string, { open = true }: { open?: boolean } = {}): Promise<number> {
  // The guard and the server refuse this too; a person has their own terminal.
  if (process.env.GIZZI_CODE || process.env.GIZZI_SESSION_ID) {
    console.error("Gizzi can't answer a review. Open it in the Allternit app, or in a terminal of your own.")
    return 1
  }
  let approval: Tasks.Approval
  try {
    approval = await Tasks.reviewApproval(id)
  } catch (e) {
    if (!(e instanceof Tasks.TasksError) || e.code !== "forbidden_caller") throw e
    return reviewInBrowser(id, open)
  }
  print(reviewLines(approval))
  console.log("")
  const blocked = reviewBlocked(approval)
  if (blocked) {
    console.error(blocked)
    return 1
  }
  const noYes = approveBlocked(approval)
  if (noYes) console.log(noYes)
  const choices = [...(noYes ? [] : ["[y]es"]), "[n]o", ...(approval.canSendBack ? ["[b]ack with a note"] : [])]
  const answer = (await ask(`${noYes ? "Answer" : "Approve"}? ${choices.join(", ")}: `))?.trim().toLowerCase()
  if (answer === undefined) {
    console.error("Nothing was answered: this needs a terminal where you can type.")
    return 1
  }
  let decision: "approve" | "reject" | "send_back"
  let note: string | undefined
  if (/^y(es)?$/.test(answer) && !noYes) decision = "approve"
  else if (/^no?$/.test(answer)) decision = "reject"
  else if (approval.canSendBack && /^b(ack)?$/.test(answer)) {
    note = (await ask("What should change? "))?.trim()
    if (!note) {
      console.log("Nothing was answered. It still waits for you.")
      return 1
    }
    decision = "send_back"
  } else {
    console.log("Nothing was answered. It still waits for you.")
    return 1
  }
  const { state } = await Tasks.decideApproval(approval, decision, note)
  console.log(`${oneLine(approval.title)}: ${stateWord(state)}.`)
  return 0
}

async function show(name: string, json: boolean): Promise<number> {
  const found = await Tasks.readTask(await Tasks.findTask(name))
  if (json) {
    console.log(JSON.stringify(found, null, 2))
    return 0
  }
  const { definition: d, pausedReason } = found
  console.log(`${oneLine(d.name)}  ${d.id}, version ${d.version}, ${d.enabled ? "on" : "off"}`)
  if (pausedReason === "failures") console.log("It was turned off after 3 runs in a row that didn't work.")
  console.log(`Brain: ${d.brain ? oneLine(d.brain) : "your usual one"}`)
  d.steps.forEach((s, n) => console.log(`${String(n + 1).padStart(3)}. ${oneLine(s.title)} (${oneLine(s.kind)})`))
  return 0
}

/** Runs one command and turns what goes wrong into one plain line. */
function verb(work: (argv: any) => Promise<number>) {
  return async (argv: any) => {
    try {
      process.exitCode = await work(argv)
    } catch (e) {
      console.error(e instanceof Error ? e.message : String(e))
      process.exitCode = 1
    }
  }
}

const json = (y: Argv) => y.option("json", { type: "boolean", default: false, describe: "one JSON document on stdout" })
const task = (y: Argv) => y.positional("task", { type: "string", demandOption: true, describe: "the task's id or exact name" })
const run = (y: Argv) => y.positional("run", { type: "string", demandOption: true, describe: "the run's id" })

export const AutomationsCommand = cmd({
  command: "automations",
  describe: "Your Automation Tasks: list, run, stop, watch and review them",
  builder: (yargs: Argv) =>
    yargs
      .command({
        command: ["list", "$0"],
        describe: "your tasks",
        builder: json,
        handler: verb(async (argv) => {
          const all = await Tasks.listTasks()
          if (argv.json) console.log(JSON.stringify(all, null, 2))
          else print(all.length ? all.map(taskLine) : ["No tasks yet. Make one in the Allternit app."])
          return 0
        }),
      })
      .command({
        command: "show <task>",
        describe: "one task and its steps",
        builder: (y: Argv) => json(task(y)),
        handler: verb((argv) => show(String(argv.task), !!argv.json)),
      })
      .command({
        command: "run <task>",
        describe: "start a task now",
        builder: (y: Argv) =>
          json(task(y))
            .option("text", { type: "string", describe: "text to start it with" })
            .option("test", { type: "boolean", default: false, describe: "a test run: nothing is sent" }),
        handler: verb(async (argv) => {
          const id = await Tasks.findTask(String(argv.task), caller())
          const started = await Tasks.startTask(id, { key: randomUUID(), text: argv.text, test: !!argv.test }, caller())
          if (argv.json) console.log(JSON.stringify(started, null, 2))
          else print([runLine(started), `Follow it with: gizzi automations watch ${started.id}`])
          return 0
        }),
      })
      .command({
        command: "stop <run>",
        describe: "stop a run",
        builder: run,
        handler: verb(async (argv) => {
          console.log(runLine(await Tasks.stopRun(String(argv.run), caller())))
          return 0
        }),
      })
      .command({
        command: "runs [task]",
        describe: "recent runs",
        builder: (y: Argv) => json(y.positional("task", { type: "string", describe: "only this task's runs" })),
        handler: verb(async (argv) => {
          const all = await Tasks.runsOf(argv.task ? await Tasks.findTask(String(argv.task)) : undefined)
          if (argv.json) console.log(JSON.stringify(all, null, 2))
          else print(all.length ? all.map(runLine) : ["No runs yet."])
          return 0
        }),
      })
      .command({
        command: "watch <run>",
        describe: "follow a run until it ends",
        builder: run,
        handler: verb((argv) => watch(String(argv.run))),
      })
      .command({
        command: "review [approval]",
        describe: "what waits for your yes, in full",
        builder: (y: Argv) =>
          y
            .positional("approval", { type: "string", describe: "the approval's id" })
            .option("open", { type: "boolean", default: true, describe: "open the browser when you answer there (--no-open prints the address)" }),
        handler: verb(async (argv) => {
          if (argv.approval) return reviewTask(String(argv.approval), { open: argv.open !== false })
          const all = await Tasks.waitingApprovals()
          print(all.length ? [...all.map(approvalLine), "", "Open one with: gizzi automations review <id>"] : ["Nothing waits for your yes."])
          return 0
        }),
      }),
  handler: () => {},
})
