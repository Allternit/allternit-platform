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
 * does not: then this says where to approve. The guard keeps the model's shell from every verb here
 * that isn't a read.
 */
import { randomUUID } from "node:crypto"
import { createInterface } from "node:readline"
import type { Argv } from "yargs"
import { cmd } from "@/cli/commands/cmd"
import * as Tasks from "@/runtime/services/api/automations"
import {
  approvalLine, CANT_PROVE, needsYouLine, oneLine, reviewBlocked, reviewLines, runLine, stateWord, stepLines, taskLine,
} from "@/runtime/services/api/automation-review"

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

/** The whole review, then a person's answer. Also what `gizzi inbox approve` opens for a task. */
export async function reviewTask(id: string): Promise<number> {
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
    const known = (await Tasks.waitingApprovals().catch(() => [])).find((a) => a.id === id)
    if (known) console.log(approvalLine(known))
    console.error(CANT_PROVE)
    return 1
  }
  print(reviewLines(approval))
  console.log("")
  const blocked = reviewBlocked(approval)
  if (blocked) {
    console.error(blocked)
    return 1
  }
  const answer = (await ask(approval.canSendBack ? "Approve? [y]es, [n]o, [b]ack with a note: " : "Approve? [y]es, [n]o: "))?.trim().toLowerCase()
  if (answer === undefined) {
    console.error("Nothing was answered: this needs a terminal where you can type.")
    return 1
  }
  let decision: "approve" | "reject" | "send_back"
  let note: string | undefined
  if (/^y(es)?$/.test(answer)) decision = "approve"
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
        builder: (y: Argv) => y.positional("approval", { type: "string", describe: "the approval's id" }),
        handler: verb(async (argv) => {
          if (argv.approval) return reviewTask(String(argv.approval))
          const all = await Tasks.waitingApprovals()
          print(all.length ? [...all.map(approvalLine), "", "Open one with: gizzi automations review <id>"] : ["Nothing waits for your yes."])
          return 0
        }),
      }),
  handler: () => {},
})
