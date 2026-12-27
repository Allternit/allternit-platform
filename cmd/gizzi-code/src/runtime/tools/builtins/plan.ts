import z from "zod/v4"
import path from "path"
import fs from "fs/promises"
import { Tool } from "@/runtime/tools/builtins/tool"
import { Question } from "@/runtime/integrations/question"
import { Session } from "@/runtime/session"
import { MessageV2 } from "@/runtime/session/message-v2"
import { Identifier } from "@/shared/id/id"
import { Provider } from "@/runtime/providers/provider"
import { Instance } from "@/runtime/context/project/instance"
import { Artifacts } from "@/runtime/integrations/artifacts"
import { authorBot } from "@/runtime/tools/builtins/artifact"
import { Todo } from "@/runtime/session/todo"
import { Pairing } from "@/runtime/services/pairing/pairing"
import { Log } from "@/shared/util/log"
import EXIT_DESCRIPTION from "@/runtime/tools/builtins/plan-exit.txt"
import ENTER_DESCRIPTION from "@/runtime/tools/builtins/plan-enter.txt"

async function getLastModel(sessionID: string) {
  for await (const item of MessageV2.stream(sessionID)) {
    if (item.info.role === "user" && item.info.model) return item.info.model
  }
  return Provider.defaultModel()
}

/**
 * The plan-approval answer that also allows the plan's sends and uploads for
 * this bot thread. allternit-api (`agent_session_routes::PLAN_GRANT_LABEL`)
 * matches this exact label on the person's reply and records a one-task grant.
 */
export const PLAN_GRANT_LABEL = "Approve plan and allow its sends and uploads"

/** The approved steps as the agent's instruction: numbered, with the person's edits called out. */
export function approvedStepsText(steps: Question.PlanStep[], edited: boolean): string {
  if (!steps.length) return ""
  const list = steps.map((s, i) => `${i + 1}. ${s.title}${s.detail ? ` (${s.detail})` : ""}`).join("\n")
  return edited
    ? `\n\nThe user edited the plan before approving it. Run these steps, in this order, instead of the plan file's list:\n${list}\nThe to-do list is set to these steps; mark each one in_progress and completed with todowrite as you go.`
    : `\n\nApproved steps:\n${list}\nThe to-do list is set to these steps; mark each one in_progress and completed with todowrite as you go.`
}

/**
 * A plan's steps from its Markdown: the top-level numbered or bulleted items
 * (checkboxes included). Fewer than two items means the plan is prose, not a
 * list, and the card falls back to the plain question.
 */
export function stepsFromMarkdown(markdown: string): Question.PlanStep[] {
  const numbered: string[] = []
  const bullets: string[] = []
  let fence = false
  for (const line of markdown.split("\n")) {
    // Lists inside code blocks are code, not steps.
    if (/^\s*(`{3,}|~{3,})/.test(line)) fence = !fence
    if (fence) continue
    const m = /^(\d+[.)]|[-*+])\s+(?:\[[ xX]\]\s+)?(.+)$/.exec(line)
    if (!m) continue
    const title = m[2].replace(/\*\*/g, "").trim()
    ;(/^\d/.test(m[1]) ? numbered : bullets).push(title)
  }
  // Numbered items are the steps; bullets count only when nothing is numbered.
  const items = numbered.length >= 2 ? numbered : bullets
  return items.length >= 2 ? (Question.readPlan(items.slice(0, Question.MAX_PLAN_STEPS).map((title) => ({ title }))) ?? []) : []
}

/** The plan's title: its first Markdown heading, else the session title. */
function planTitle(markdown: string, fallback: string): string {
  const heading = /^#{1,3}\s+(.+)$/m.exec(markdown)?.[1]?.replace(/[*`]/g, "").trim()
  return (heading || fallback || "Plan").slice(0, 120)
}

function sameSteps(a: Question.PlanStep[], b: Question.PlanStep[]) {
  return a.length === b.length && a.every((s, i) => s.title === b[i].title && (s.detail ?? "") === (b[i].detail ?? ""))
}

const planLog = Log.create({ service: "plan-status" })

/**
 * Sets a plan artifact's status (`open | approved | done`) with PATCH on the
 * artifact. Owner-only on the server. Logged on failure, never throws.
 */
async function setPlanStatus(sessionID: string, status: "open" | "approved" | "done") {
  try {
    if (["1", "true"].includes((process.env.GIZZI_ARTIFACTS_OFFLINE ?? "").toLowerCase())) return
    const stored = await Pairing.load().catch(() => undefined)
    const device = Pairing.tokenUsable(stored) ? stored.deviceToken : undefined
    const tokens = [
      ...new Set([process.env.ALLTERNIT_API_KEY?.trim(), process.env.ALLTERNIT_API_TOKEN?.trim(), device].filter((t): t is string => !!t)),
    ]
    for (const token of tokens) {
      const res = await fetch(`${Artifacts.cloudBase()}/api/v2/artifacts/${encodeURIComponent(Artifacts.planId(sessionID))}`, {
        method: "PATCH",
        headers: { Authorization: `Bearer ${token}`, Accept: "application/json", "Content-Type": "application/json" },
        body: JSON.stringify({ plan_status: status }),
        signal: AbortSignal.timeout(10_000),
      })
      if (res.status === 401 || res.status === 403) continue
      if (!res.ok) planLog.warn("plan status not saved", { sessionID, status, http: res.status })
      return
    }
  } catch (error) {
    planLog.warn("plan status not saved", { sessionID, status, error: String(error) })
  }
}

/**
 * Restart recovery: the in-memory "done" watch is lost when Gizzi restarts. On the
 * first todo read or write of a session, if its plan artifact is approved (not done),
 * re-arm the watch, or PATCH done right away when every todo is already completed.
 */
Todo.onFirstTouch((sessionID) => {
  if (Todo.hasWatch(sessionID)) return
  void (async () => {
    try {
      if (["1", "true"].includes((process.env.GIZZI_ARTIFACTS_OFFLINE ?? "").toLowerCase())) return
      const stored = await Pairing.load().catch(() => undefined)
      const device = Pairing.tokenUsable(stored) ? stored.deviceToken : undefined
      const tokens = [
        ...new Set([process.env.ALLTERNIT_API_KEY?.trim(), process.env.ALLTERNIT_API_TOKEN?.trim(), device].filter((t): t is string => !!t)),
      ]
      for (const token of tokens) {
        const res = await fetch(`${Artifacts.cloudBase()}/api/v2/artifacts/${encodeURIComponent(Artifacts.planId(sessionID))}`, {
          headers: { Authorization: `Bearer ${token}`, Accept: "application/json" },
          signal: AbortSignal.timeout(10_000),
        })
        if (res.status === 401 || res.status === 403) continue
        if (!res.ok) return
        const json: any = await res.json().catch(() => undefined)
        if (json?.plan_status !== "approved") return
        if (Todo.hasWatch(sessionID)) return
        const todos = Todo.get(sessionID)
        if (todos.length > 0 && todos.every((t) => t.status === "completed")) await setPlanStatus(sessionID, "done")
        else Todo.watchCompletion(sessionID, () => void setPlanStatus(sessionID, "done"))
        return
      }
    } catch (error) {
      planLog.warn("plan status restore failed", { sessionID, error: String(error) })
    }
  })()
})

export const PlanExitTool = Tool.define("plan_exit", {
  description: EXIT_DESCRIPTION,
  parameters: z.object({
    steps: z
      .array(Question.PlanStep)
      .max(Question.MAX_PLAN_STEPS)
      .optional()
      .describe("The plan's steps in order, one short line each. The user can edit them before approving."),
  }),
  async execute(params, ctx) {
    const session = await Session.get(ctx.sessionID)
    const plan = path.relative(Instance.worktree, Session.plan(session))
    const given = Question.readPlan(params.steps ?? []) ?? []
    const markdown = await fs.readFile(Session.plan(session), "utf8").catch(() => "")
    const proposed = given.length ? given : stepsFromMarkdown(markdown)
    // One plan artifact per chat: saved as a new version when the text changed.
    const body = markdown.trim().slice(0, Question.MAX_PLAN_BODY)
    const title = planTitle(body, session.title)
    const saved = body
      ? await Artifacts.savePlan(
          {
            sessionID: ctx.sessionID,
            title,
            body,
            authorBot: await authorBot(ctx),
            origin: {
              session_title: session.title,
              ...(Instance.project.name ? { project_title: Instance.project.name } : {}),
            },
          },
          ctx.abort,
        )
      : undefined
    const { answers, plan: editedPlan } = await Question.askWithPlan({
      sessionID: ctx.sessionID,
      questions: [
        {
          question: `Plan at ${plan} is complete. Would you like to switch to the build agent and start implementing?`,
          header: "Build Agent",
          custom: false,
          ...(proposed.length || saved
            ? {
                plan: {
                  steps: proposed,
                  ...(saved
                    ? { body, title, artifact: { id: saved.id, version: saved.version, persisted: saved.persisted } }
                    : {}),
                },
              }
            : {}),
          options: [
            { label: "Yes", description: "Switch to build agent and start implementing the plan" },
            {
              label: PLAN_GRANT_LABEL,
              description: "Start building, and let the plan's messages and file uploads go out without asking again for this task (payments, signatures and deletions still ask)",
            },
            { label: "No", description: "Stay with plan agent to continue refining the plan" },
          ],
        },
      ],
      tool: ctx.callID ? { messageID: ctx.messageID, callID: ctx.callID } : undefined,
    })

    const answer = answers[0]?.[0]
    if (answer === "No") throw new Question.RejectedError()

    // The steps the person approved (edited or as proposed) become the live to-do list.
    const approved = proposed.length ? (editedPlan?.length ? editedPlan : proposed) : []
    const edited = approved.length > 0 && !sameSteps(approved, proposed)
    if (approved.length) {
      Todo.update({
        sessionID: ctx.sessionID,
        todos: approved.map((s) => ({ content: s.title, status: "pending", priority: "medium" })),
      })
    }

    // Status follows the answer: Yes -> approved; done once every todo is completed. Offline skips it.
    if (saved?.persisted) {
      const sessionID = ctx.sessionID
      void setPlanStatus(sessionID, "approved")
      if (approved.length) Todo.watchCompletion(sessionID, () => void setPlanStatus(sessionID, "done"))
    }

    const model = await getLastModel(ctx.sessionID)

    const userMsg: MessageV2.User = {
      id: Identifier.ascending("message"),
      sessionID: ctx.sessionID,
      role: "user",
      time: {
        created: Date.now(),
      },
      agent: "build",
      model,
    }
    await Session.updateMessage(userMsg)
    await Session.updatePart({
      id: Identifier.ascending("part"),
      messageID: userMsg.id,
      sessionID: ctx.sessionID,
      type: "text",
      text:
        (answer === PLAN_GRANT_LABEL
          ? `The plan at ${plan} has been approved, you can now edit files. Execute the plan. The user also allowed the plan's sends and uploads for this task, so those go out without a new approval (payments, signatures and deletions still ask).`
          : `The plan at ${plan} has been approved, you can now edit files. Execute the plan`) + approvedStepsText(approved, edited),
      synthetic: true,
    } satisfies MessageV2.TextPart)

    return {
      title: "Switching to build agent",
      output: "User approved switching to build agent. Wait for further instructions.",
      metadata: {},
    }
  },
})

export const PlanEnterTool = Tool.define("plan_enter", {
  description: ENTER_DESCRIPTION,
  parameters: z.object({}),
  async execute(_params, ctx) {
    const session = await Session.get(ctx.sessionID)
    const plan = path.relative(Instance.worktree, Session.plan(session))

    const answers = await Question.ask({
      sessionID: ctx.sessionID,
      questions: [
        {
          question: `Would you like to switch to the plan agent and create a plan saved to ${plan}?`,
          header: "Plan Mode",
          custom: false,
          options: [
            { label: "Yes", description: "Switch to plan agent for research and planning" },
            { label: "No", description: "Stay with build agent to continue making changes" },
          ],
        },
      ],
      tool: ctx.callID ? { messageID: ctx.messageID, callID: ctx.callID } : undefined,
    })

    const answer = answers[0]?.[0]

    if (answer === "No") throw new Question.RejectedError()

    const model = await getLastModel(ctx.sessionID)

    const userMsg: MessageV2.User = {
      id: Identifier.ascending("message"),
      sessionID: ctx.sessionID,
      role: "user",
      time: {
        created: Date.now(),
      },
      agent: "plan",
      model,
    }
    await Session.updateMessage(userMsg)
    await Session.updatePart({
      id: Identifier.ascending("part"),
      messageID: userMsg.id,
      sessionID: ctx.sessionID,
      type: "text",
      text: "User has requested to enter plan mode. Switch to plan mode and begin planning.",
      synthetic: true,
    } satisfies MessageV2.TextPart)

    return {
      title: "Switching to plan agent",
      output: `User confirmed to switch to plan mode. A new message has been created to switch you to plan mode. The plan file will be at ${plan}. Begin planning.`,
      metadata: {},
    }
  },
})
