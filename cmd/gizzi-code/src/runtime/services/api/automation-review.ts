/**
 * What the terminal shows of Automation Tasks. Pure: no network, no UI.
 *
 * `reviewLines` is the whole review (contract 6.1): every recipient, every text, the sending
 * account, and the server's notices word for word. An answer is taken only after all of it was
 * shown. `reviewBlocked` says when this terminal can't show all of it.
 */
import { FINAL_STATES, type Approval, type ApprovalItem, type ApprovalSummary, type RunSummary, type TaskItem, type TaskRun } from "./automations"

export const APPROVE_IN_APP = "Approve it in the Allternit app."
export const CANT_PROVE = `This terminal can't show Allternit that it's you, so it can't open this review. ${APPROVE_IN_APP}`

const CONTROL = /[\u0000-\u0008\u000b-\u001f\u007f-\u009f]/g
const INVISIBLE = /[\u00ad\u061c\u200b\u200c\u200e\u200f\u2028-\u202e\u2060-\u206f\ufeff]/g
const code = (c: string) => `<U+${c.codePointAt(0)!.toString(16).toUpperCase().padStart(4, "0")}>`

/** Other people's text: terminal codes and invisible characters are shown, never obeyed. */
export function visible(text: string): string {
  return text.replace(/\r\n/g, "\n").replace(CONTROL, code).replace(INVISIBLE, code).replace(/\t/g, "    ")
}
export const oneLine = (text: unknown) => visible(String(text ?? "")).replace(/\n/g, code("\n"))

/** What each kind of action says in words of its own. Anything else it holds is listed as it is. */
const SAID: Record<string, string[]> = {
  text: ["type", "from", "to", "chatId", "body"],
  call: ["type", "to", "purpose", "maxMinutes", "tries"],
  app: ["type", "tool", "account", "args"],
}

/** Why this review can't be answered here, or null. */
export function reviewBlocked(approval: Approval): string | null {
  if (approval.state !== "pending") return `This was already answered (${stateWord(approval.state)}).`
  if (!approval.hash || !approval.items.length) return `This review came without what it would do. ${APPROVE_IN_APP}`
  const whole = approval.items.every((item) => {
    const a = item.action
    if (item.kind !== a?.type || !SAID[item.kind]) return false
    if (item.kind === "text") return typeof a.body === "string" && reached(item).length > 0
    if (item.kind === "call") return typeof a.purpose === "string" && typeof a.maxMinutes === "number" && reached(item).length > 0
    return typeof a.tool === "string"
  })
  return whole ? null : `This review holds something this Gizzi can't show. ${APPROVE_IN_APP}`
}

/** Everybody an item reaches. The address in the action counts, also when the label leaves it out. */
function reached(item: ApprovalItem): string[] {
  // A chat is only an id until the phone it is on says who it is.
  if (item.kind === "text" && item.action.chatId) {
    const names = (item.display?.recipients ?? []).flatMap((p) => (p.name ? [oneLine(p.name)] : []))
    return names.length ? names : ["A chat on your phone. To see who it is, open Allternit there, then open this again."]
  }
  const people = (item.display?.recipients ?? []).map((p) => (p.name ? `${oneLine(p.name)} <${oneLine(p.address)}>` : oneLine(p.address)))
  const to = item.action.to
  const named = (item.display?.recipients ?? []).some((p) => p.address === to)
  return typeof to === "string" && to && !named ? [...people, oneLine(to)] : people
}

function row(name: string, value: string): string {
  return `${`${name}:`.padEnd(10)}${value}`
}

function itemLines(item: ApprovalItem): string[] {
  const a = item.action
  const lines: string[] = []
  if (item.display?.fromLabel) lines.push(row("From", oneLine(item.display.fromLabel)))
  reached(item).forEach((who, n) => lines.push(n === 0 ? row(item.kind === "call" ? "Calls" : "To", who) : `${"".padEnd(10)}${who}`))
  if (item.kind === "text") lines.push("Message:", ...visible(String(a.body)).split("\n"))
  if (item.kind === "call") {
    lines.push("Why:", ...visible(String(a.purpose)).split("\n"))
    lines.push(row("Longest", `${a.maxMinutes} minutes`))
    if (typeof a.tries === "number") lines.push(row("Tries", a.tries === 2 ? "up to 2" : String(a.tries)))
  }
  if (item.kind === "app") {
    lines.push(row("Does", oneLine(a.tool)))
    const account = a.account as { id?: string; name?: string } | undefined
    if (account) lines.push(row("Account", oneLine(account.name || account.id)))
    lines.push("With:", ...fields(a.args, "  "))
  }
  const rest = Object.entries(a).filter(([key]) => !SAID[item.kind]!.includes(key))
  for (const [key, value] of rest) lines.push(row(oneLine(key), typeof value === "string" ? oneLine(value) : oneLine(JSON.stringify(value))))
  return lines
}

/** An app action's fields, whole, with line breaks kept in long texts. */
function fields(value: unknown, pad: string): string[] {
  if (value === null || typeof value !== "object") return visible(String(value)).split("\n").map((l) => pad + l)
  const entries = Object.entries(value)
  if (!entries.length) return [`${pad}(nothing)`]
  return entries.flatMap(([key, v]) =>
    v !== null && typeof v === "object"
      ? [`${pad}${oneLine(key)}:`, ...fields(v, `${pad}  `)]
      : typeof v === "string" && v.includes("\n")
        ? [`${pad}${oneLine(key)}:`, ...visible(v).split("\n").map((l) => `${pad}  ${l}`)]
        : [`${pad}${oneLine(key)}: ${oneLine(v)}`],
  )
}

/** The whole review, in order. Nothing is left out or shortened. */
export function reviewLines(approval: Approval): string[] {
  const lines = [oneLine(approval.title), row("Task", oneLine(approval.automationName))]
  if (approval.test) lines.push("This is a test: nothing will be sent.")
  approval.items.forEach((item, n) => {
    lines.push("", ...(approval.items.length > 1 ? [`${n + 1} of ${approval.items.length}`] : []), ...itemLines(item))
  })
  if (approval.notices.length) lines.push("", ...approval.notices.flatMap((n) => visible(n).split("\n")))
  return lines
}

const WORDS: Record<string, string> = {
  on: "on",
  off: "off",
  queued: "starting",
  running: "running",
  waiting: "waiting",
  needs_you: "needs you",
  done: "done",
  failed: "didn't work",
  out_of_tries: "out of tries",
  stopped: "stopped",
  pending: "not yet",
  skipped: "skipped",
  result_unknown: "not known if it went out",
  approved: "approved",
  rejected: "not approved",
  sent_back: "sent back",
  expired: "expired",
  cancelled: "cancelled",
}
export const stateWord = (state: string) => WORDS[state] ?? oneLine(state)

export function taskLine(t: TaskItem): string {
  const id = t.source === "flow" ? t.id.replace(/^flow:/, "") : t.id
  const last = t.lastRun ? ` · last run ${stateWord(t.lastRun.state)}` : ""
  return `${id}  ${oneLine(t.name)} · ${oneLine(t.summary)} · ${stateWord(t.status)}${last}`
}

export function runLine(r: RunSummary): string {
  const why = r.needsYou?.message ?? r.waiting?.message ?? r.error?.message
  return `${r.id}  ${oneLine(r.automationName)}${r.test ? " (test)" : ""} · ${stateWord(r.state)} · ${r.createdAt.slice(0, 16).replace("T", " ")} UTC${why ? ` · ${oneLine(why)}` : ""}`
}

export function approvalLine(a: ApprovalSummary): string {
  return `${a.id}  ${oneLine(a.title)} · ${oneLine(a.automationName)}`
}

/** A run's steps, one line each. */
export function stepLines(run: TaskRun): string[] {
  const titles = new Map(run.definition.steps.map((s) => [s.id, s.title]))
  return run.steps.map((s) => `${stateWord(s.state).padEnd(11)} ${oneLine(titles.get(s.stepId) || s.stepId)}${s.error?.message ? `: ${oneLine(s.error.message)}` : ""}`)
}

/** What a person can do about a run that waits for them. */
export function needsYouLine(run: RunSummary): string | null {
  if (!run.needsYou || FINAL_STATES.has(run.state)) return null
  return run.needsYou.approvalId
    ? `${oneLine(run.needsYou.message)} See it with: gizzi automations review ${run.needsYou.approvalId}`
    : `${oneLine(run.needsYou.message)} Answer it in the Allternit app.`
}

export const REVIEW_FIRST = "This is a task's approval. Read all of it first: gizzi automations review"

/** An inbox row that stands for a task's approval (contract section 11). It never takes a yes itself. */
export const isTaskApproval = (row: { subkind?: unknown }): boolean => row.subkind === "flow_step"

/** The approval such a row opens. */
export function taskApprovalOf(row: { subkind?: unknown; detail?: unknown }): string | undefined {
  if (!isTaskApproval(row)) return undefined
  const id = (row.detail as { flow?: { approvalId?: unknown } } | undefined)?.flow?.approvalId
  return typeof id === "string" && id ? id : undefined
}
