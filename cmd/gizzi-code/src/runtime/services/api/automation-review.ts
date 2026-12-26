/**
 * What the terminal shows of Automation Tasks. Pure: no network, no UI.
 *
 * `reviewLines` is the whole review (contract 6.1): every recipient, every text, the sending
 * account, and the server's notices word for word. An answer is taken only after all of it was
 * shown. `reviewBlocked` says when this terminal can't show all of it.
 */
import { FINAL_STATES, type Approval, type ApprovalItem, type ApprovalSummary, type RunSummary, type TaskItem, type TaskRun } from "./automations"

export const APPROVE_IN_APP = "Approve it in the Allternit app."
export const CANT_PROVE = "This terminal can't show Allternit that it's you, so you answer this in your browser."
export const NO_NAME =
  "You can't approve this yet: a chat in it has no name. To see who it is, open Allternit on that phone, then open this again. You can still say no, or send it back."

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

export const NO_REPLY =
  "You can't approve this yet: who gets this email, or what it says, can't all be shown here. You can still say no, or send it back."

/** An email reply or a saved draft: the server reads who gets it and what it says into `approvedReply`. */
const REPLY_TOOL = /(^|\.)(send_draft|reply_email|reply_to_thread|reply_to_message)$/
/** Ids and check sums: they say nothing to a person. */
const HIDDEN = ["contentSha256", "threadId", "draftId"]
const PEOPLE = ["to", "cc", "bcc"] as const

interface Reply {
  to: Person[]
  cc: Person[]
  bcc: Person[]
  subject: string
  body: string
  files: Array<{ name: string }>
}
type Person = { address: string; name?: string | null }

const argsOf = (item: ApprovalItem) => (item.action.args ?? {}) as Record<string, unknown>
const isReply = (item: ApprovalItem) =>
  item.kind === "app" && (REPLY_TOOL.test(String(item.action.tool)) || argsOf(item).approvedReply !== undefined)

/** The reply, only when every part of it can be read. */
function replyOf(item: ApprovalItem): Reply | null {
  const r = argsOf(item).approvedReply as Reply | null | undefined
  const whole =
    !!r &&
    PEOPLE.every((k) => Array.isArray(r[k]) && r[k].every((p) => typeof p?.address === "string" && p.address)) &&
    PEOPLE.some((k) => r[k].length) &&
    typeof r.subject === "string" &&
    typeof r.body === "string" &&
    Array.isArray(r.files) &&
    r.files.every((x) => typeof x?.name === "string" && x.name)
  return whole ? r : null
}

function replyLines(reply: Reply): string[] {
  const lines: string[] = []
  for (const key of PEOPLE) {
    const name = { to: "To", cc: "Cc", bcc: "Bcc" }[key]
    const people = reply[key].map((p) => (p.name ? `${oneLine(p.name)} <${oneLine(p.address)}>` : oneLine(p.address)))
    ;(people.length ? people : ["(nobody)"]).forEach((who, n) => lines.push(n === 0 ? row(name, who) : `${"".padEnd(10)}${who}`))
  }
  lines.push(row("Subject", reply.subject ? oneLine(reply.subject) : "(none)"), "Message:", ...visible(reply.body).split("\n"))
  if (reply.files.length) lines.push("Files:", ...reply.files.map((x) => `  ${oneLine(x.name)}`))
  const rest = Object.entries(reply).filter(([key]) => ![...PEOPLE, "subject", "body", "files", ...HIDDEN].includes(key))
  return [...lines, ...fields(Object.fromEntries(rest), "").filter((l) => l !== "(nothing)")]
}

export const PROFILE_CHANGED =
  "You can't approve this yet: your business profile changed since this was asked. You can still say no, or send it back."

/** A recorded task, run again. */
const isReplay = (item: ApprovalItem) => item.kind === "app" && item.action.connectorId === "replay"
/** A check sum says nothing to a person, and is never shown. */
const isHash = (v: unknown) => typeof v === "string" && /^(hmac-)?sha256:/.test(v)

/**
 * What a recorded task takes from the business profile. The values come with `prepare`, from the
 * computer: undefined there means it hasn't said, and one value missing means it changed.
 */
function profileOf(item: ApprovalItem): { rows: Array<{ name: string; value?: string }>; told: boolean } {
  const told = (item.display as { profile?: Array<{ name: string; value?: unknown }> } | undefined)?.profile
  const values = new Map((told ?? []).map((p) => [p.name, typeof p.value === "string" ? p.value : undefined]))
  const names = new Set([...Object.keys((argsOf(item).profile ?? {}) as object), ...values.keys()])
  return { rows: [...names].map((name) => ({ name, value: values.get(name) })), told: !!told }
}
const profileChanged = (item: ApprovalItem) => {
  const { rows, told } = profileOf(item)
  return told && rows.some((r) => r.value === undefined)
}

function replayLines(item: ApprovalItem): string[] {
  const { title, profile, content, ...others } = argsOf(item)
  const lines = [row("Does", `Runs a recorded task${title ? `: ${oneLine(title)}` : ""}`)]
  const { rows, told } = profileOf(item)
  if (rows.length) {
    lines.push("From your business profile:")
    for (const r of rows) {
      if (!told) lines.push(`  ${oneLine(r.name)}`)
      else if (r.value === undefined) lines.push(`  ${oneLine(r.name)}: changed since this was asked`)
      else lines.push(...fields({ [r.name]: r.value }, "  "))
    }
    if (!told) lines.push("The values show when the computer that runs this is on.")
  }
  const shown = { ...others, ...(content === undefined || isHash(content) ? {} : { content }) }
  if (Object.keys(shown).length) lines.push("With:", ...fields(shown, "  "))
  return lines
}

/** Why this terminal takes no yes for a review it can show, or null. No and Send back still work. */
export function approveBlocked(approval: Approval): string | null {
  const unnamed = approval.items.some((item) => item.kind === "text" && item.action.chatId && !item.display?.recipients?.some((p) => p.name))
  if (unnamed) return NO_NAME
  if (approval.items.some((item) => isReplay(item) && profileChanged(item))) return PROFILE_CHANGED
  return approval.items.some((item) => isReply(item) && !replyOf(item)) ? NO_REPLY : null
}

/** The web app's review of this approval. The address holds its id and nothing it would send. */
export const approvalLink = (id: string): string => `https://ai.allternit.com/?allternit_approval=${encodeURIComponent(id)}`
export const ANSWER_THERE = "Read it there and answer."

/** How an approval ended, or null while it still waits. */
export function answered(a: { state: string; expiresAt?: string | null }, now = Date.now()): string | null {
  if (a.state === "pending") return a.expiresAt && Date.parse(a.expiresAt) <= now ? "expired" : null
  return a.state
}

const OUTCOME: Record<string, string> = {
  approved: "Approved.",
  rejected: "Not approved.",
  sent_back: "Sent back with a note.",
  expired: "It expired before it was answered. Nothing was sent.",
  cancelled: "It was cancelled. Nothing was sent.",
}
export const STILL_WAITING = "Still waiting for your answer."
export const outcomeLine = (state: string | null): string => (state ? (OUTCOME[state] ?? stateWord(state)) : STILL_WAITING)

export const ANSWER_WAIT_MS = 10 * 60_000

/** Looks until the person has answered, or the time is up (null). A look that fails is tried again. */
export async function waitForAnswer(
  id: string,
  list: () => Promise<Array<{ id: string; state: string; expiresAt?: string | null }>>,
  { everyMs = 3_000, forMs = ANSWER_WAIT_MS, signal }: { everyMs?: number; forMs?: number; signal?: AbortSignal } = {},
): Promise<string | null> {
  const until = Date.now() + forMs
  while (!signal?.aborted) {
    const found = (await list().catch(() => [])).find((a) => a.id === id)
    const state = found ? answered(found) : null
    if (state) return state
    if (Date.now() >= until) break
    await new Promise((r) => setTimeout(r, everyMs))
  }
  return null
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
  const reply = isReply(item) ? replyOf(item) : null
  // A reply's people come from the reply itself, with To, Cc and Bcc apart.
  if (!reply) reached(item).forEach((who, n) => lines.push(n === 0 ? row(item.kind === "call" ? "Calls" : "To", who) : `${"".padEnd(10)}${who}`))
  if (item.kind === "text") lines.push("Message:", ...visible(String(a.body)).split("\n"))
  if (item.kind === "call") {
    lines.push("Why:", ...visible(String(a.purpose)).split("\n"))
    lines.push(row("Longest", `${a.maxMinutes} minutes`))
    if (typeof a.tries === "number") lines.push(row("Tries", a.tries === 2 ? "up to 2" : String(a.tries)))
  }
  if (isReplay(item)) lines.push(...replayLines(item))
  else if (item.kind === "app") {
    lines.push(row("Does", oneLine(a.tool)))
    const account = a.account as { id?: string; name?: string } | undefined
    if (account) lines.push(row("Account", oneLine(account.name || account.id)))
    if (isReply(item)) {
      const { approvedReply, ...others } = argsOf(item)
      const shown = Object.fromEntries(Object.entries(others).filter(([key]) => !HIDDEN.includes(key)))
      // What can't be read as a reply is still shown as it came, without the ids.
      if (reply) lines.push(...replyLines(reply))
      else if (approvedReply && typeof approvedReply === "object")
        shown.approvedReply = Object.fromEntries(Object.entries(approvedReply).filter(([key]) => !HIDDEN.includes(key)))
      if (Object.keys(shown).length) lines.push("Also:", ...fields(shown, "  "))
    } else lines.push("With:", ...fields(a.args, "  "))
  }
  const rest = Object.entries(a).filter(([key]) => !SAID[item.kind]!.includes(key) && !(isReplay(item) && key === "connectorId"))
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
