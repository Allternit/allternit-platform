/**
 * The `automation` tool's actions on Automation Tasks (docs/contracts/CONTRACT-automation-tasks.md):
 * list, read, draft and start. Shared by the runtime builtin and the Ink adapter.
 *
 * Nothing here can answer a review, and `draft_task` saves nothing: the person saves and approves in
 * the app. Every call names its session, and a turn that a task or routine started can't start one:
 * refused here, and again by the server, which looks the session up.
 */
import { createHash } from "node:crypto"
import z from "zod/v4"
import * as Tasks from "@/runtime/services/api/automations"
import { needsYouLine, runLine, stepLines, taskLine } from "@/runtime/services/api/automation-review"
import { Automation } from "@/runtime/primitives/automation"

export namespace AutomationTasks {
  export const ACTIONS = ["list_tasks", "read_task", "read_run", "draft_task", "start_task"] as const
  export type Action = (typeof ACTIONS)[number]
  /** These change nothing, so they never ask. */
  export const READS: readonly string[] = ["list_tasks", "read_task", "read_run", "draft_task"]
  const MAX_OUTPUT = 40_000

  /** The tool's whole input: scheduled tasks (Automation) and Automation Tasks. */
  export const toolParameters = Automation.parameters.extend({
    action: z
      .enum([...Automation.parameters.shape.action.options, ...ACTIONS])
      .describe(
        "Scheduled tasks: list before create, so you don't make a duplicate; update, delete, run_now. The user's Automation Tasks: list_tasks, read_task, read_run, draft_task (checks a definition, saves nothing), start_task",
      ),
    task: z.string().max(200).optional().describe("read_task, start_task: the Automation Task's id or exact name"),
    run: z.string().max(80).optional().describe("read_run: the run's id"),
    definition: z
      .record(z.string(), z.any())
      .optional()
      .describe(
        'draft_task: the whole task, in the form read_task returns, without id and version. Set reads on every bot, code and plan step: "apps" when it needs mail, calendar, files or another connected app, "web" for research. A step has one, not both. A step takes outside data from any event start, from app, wait, iphone, replay, command or call results, and from a step that reads apps. It can\'t use the web then: research in a step before it',
      ),
    text: z.string().max(2000).optional().describe("start_task: text to start it with"),
    test: z.boolean().optional().describe("start_task: a test run, which sends nothing"),
  })
  export type ToolParams = z.infer<typeof toolParameters>

  export function handles(action: string): action is Action {
    return (ACTIONS as readonly string[]).includes(action)
  }

  export interface Result {
    title: string
    text: string
    run?: string
  }

  function needed(value: string | undefined, name: string): string {
    if (!value?.trim()) throw new Automation.AutomationError("invalid", `Give ${name}.`)
    return value.trim()
  }

  /** What is wrong with the call before anybody is asked about it. */
  export function check(params: ToolParams, fromAutomation: boolean): void {
    if (params.action === "start_task") {
      if (fromAutomation) {
        throw new Automation.AutomationError("automation_run", "A task can't start, make or change tasks. Tell the user in your reply instead.")
      }
      needed(params.task, "task")
    }
    if (params.action === "read_task") needed(params.task, "task")
    if (params.action === "read_run") needed(params.run, "run")
    if (params.action === "draft_task" && !params.definition) throw new Automation.AutomationError("invalid", "Give definition.")
  }

  const whole = (value: unknown) => {
    const text = JSON.stringify(value, null, 1)
    return text.length > MAX_OUTPUT ? `${text.slice(0, MAX_OUTPUT)}\n(The rest was left out.)` : text
  }

  /** `callID` makes a repeated call the same start. */
  export async function send(params: ToolParams, ctx: { sessionID: string; callID?: string; fromAutomation: boolean; signal?: AbortSignal }): Promise<Result> {
    check(params, ctx.fromAutomation)
    const options = { sessionID: ctx.sessionID, signal: ctx.signal }
    switch (params.action) {
      case "list_tasks": {
        const all = await Tasks.listTasks(options)
        return { title: `Tasks (${all.length})`, text: all.length ? all.map(taskLine).join("\n") : "The user has no tasks." }
      }
      case "read_task": {
        const { definition, pausedReason, lastRun } = await Tasks.readTask(await Tasks.findTask(params.task!, options), options)
        return { title: definition.name, text: whole({ definition, pausedReason, lastRun }) }
      }
      case "read_run": {
        const run = await Tasks.readRun(params.run!.trim(), options)
        const results = run.steps.map((s) => ({ stepId: s.stepId, result: s.result ?? null }))
        return { title: run.automationName, text: [runLine(run), ...stepLines(run), needsYouLine(run) ?? "", whole(results)].filter(Boolean).join("\n") }
      }
      case "draft_task": {
        const { ok, problems } = await Tasks.checkTask(params.definition!, options)
        return ok
          ? { title: "Draft is ready", text: "Nothing is wrong with this draft. It is not saved: show it to the user step by step, and tell them to save it in the Allternit app." }
          : { title: "Draft needs changes", text: `This draft can't be saved yet:\n${problems.map(Tasks.problemLine).join("\n")}` }
      }
      case "start_task": {
        const id = await Tasks.findTask(params.task!, options)
        const key = `tool-${createHash("sha256").update(`${ctx.sessionID}\n${ctx.callID ?? crypto.randomUUID()}`).digest("hex")}`
        const run = await Tasks.startTask(id, { key, text: params.text, test: params.test }, options)
        return {
          title: `Started: ${run.automationName}`,
          text: `${runLine(run)}\nA step that sends something waits for the user's yes in the Allternit app. You can't give it.`,
          run: run.id,
        }
      }
      default:
        throw new Automation.AutomationError("invalid", `${params.action} is not about Automation Tasks.`)
    }
  }
}
