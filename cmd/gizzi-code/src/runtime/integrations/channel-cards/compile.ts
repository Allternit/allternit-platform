/**
 * Envelope v1 -> OpenUI Lang source, one shape per provider (CONTRACT.md §6).
 *
 * Slack, Teams, Discord and Telegram share `Root([Header, Fields, Markdown, Table, Chart, Actions])`.
 * WhatsApp has its own `Card(text, buttons<=3, footer?)`: a shared Fields/Actions source renders no buttons there.
 *
 * Button variables are named `a0`..`a3` (index in the envelope's actions), `allow`, `cancel`, so the
 * engine's actionMap keys map to callback tokens through `channelCallbackToken`.
 */
import {
  CHANNEL_LANG_KEYS,
  CHANNEL_STATE_KEYS,
  WHATSAPP_BUTTON_LABEL_MAX_CHARS,
  clipLabel,
  whatsappActions,
  type AnswerAction,
  type AnswerEnvelope,
  type ChannelProvider,
} from "../artifacts/answer-contract"

type Json = string | number | boolean | null | Json[] | { [key: string]: Json }

export const DEFAULT_WEB_URL = "https://ai.allternit.com"
const MAX_FIELDS = 10
const MAX_TABLE_ROWS = 20
const WHATSAPP_TEXT_MAX = 1024

type Part =
  | { kind: "field"; label: string; value: string }
  | { kind: "md"; text: string }
  | { kind: "table"; headers: string[]; rows: string[][] }
  | { kind: "chart"; type: "bar" | "line" | "area" | "pie"; labels: string[]; values: number[]; title: string }

const q = (v: unknown) => JSON.stringify(v)
const str = (v: unknown): string => (v === null || v === undefined ? "" : typeof v === "string" ? v : typeof v === "object" ? JSON.stringify(v) : String(v))
const bullets = (items: readonly string[]) => items.map((i) => `• ${i}`).join("\n")
const numbered = (items: readonly string[]) => items.map((i, n) => `${n + 1}. ${i}`).join("\n")

/** The card body as neutral parts. Catalog templates fall back to their top-level scalars. */
export function envelopeParts(env: AnswerEnvelope): Part[] {
  const parts: Part[] = []
  const md = (text: string) => text && parts.push({ kind: "md", text })
  const field = (label: string, value: string) => parts.push({ kind: "field", label, value: value || "-" })
  if (env.summary) md(env.summary)
  const d = env.data as any
  switch (env.template) {
    case "quick-answer": md(d.text); break
    case "comparison":
      for (const c of d.columns) field(c.title, bullets(c.points))
      if (d.recommendation) md(`*Recommendation:* ${d.recommendation}`)
      break
    case "decision":
      field("Question", d.question)
      md(bullets(d.options))
      if (d.recommendation) md(`*Recommendation:* ${d.recommendation}`)
      break
    case "plan": {
      const done = new Set<string>(d.checked ?? [])
      md(d.items.map((i: string) => `${done.has(i) ? "☑" : "☐"} ${i}`).join("\n"))
      break
    }
    case "how-to": md(numbered(d.steps)); field("Verify", d.verification); break
    case "troubleshooting": field("Cause", d.cause); field("Fix", numbered(d.fix)); field("Verify", d.verify); break
    case "status-report":
      for (const [k, t] of [["done", "Done"], ["inProgress", "In progress"], ["blocked", "Blocked"], ["next", "Next"]] as const) if (d[k]?.length) field(t, bullets(d[k]))
      break
    case "research-brief":
      md(d.findings.map((f: any) => `• ${f.text} (${f.url})`).join("\n"))
      if (d.openQuestions.length) field("Open questions", bullets(d.openQuestions))
      break
    case "table":
      parts.push({ kind: "table", headers: d.headers.map(str), rows: d.rows.slice(0, MAX_TABLE_ROWS).map((r: unknown[]) => r.map(str)) })
      md(d.source)
      break
    case "chart":
      if (d.values.length) parts.push({ kind: "chart", type: d.kind, labels: d.labels, values: d.values, title: env.title })
      md(d.source)
      break
    case "form": for (const f of d.fields) field(f.label, str(f.value)); break
    case "calculator": for (const f of d.inputs) field(f.label, str(f.value)); break
    default:
      for (const [k, v] of Object.entries(d ?? {})) if (v === null || ["string", "number", "boolean"].includes(typeof v)) field(k, str(v))
  }
  return parts
}

/** Stage of the Allow step read from the stored state. */
export function stageOf(state: Record<string, Json> | undefined) {
  const stage = state?.[CHANNEL_STATE_KEYS.stage]
  const pending = state?.[CHANNEL_STATE_KEYS.pending]
  const note = state?.[CHANNEL_STATE_KEYS.note]
  return {
    stage: typeof stage === "string" ? stage : undefined,
    pending: typeof pending === "string" ? pending : undefined,
    note: typeof note === "string" ? note : undefined,
  }
}

interface Btn { key: string; label: string; style?: "primary" | "secondary" | "danger"; set: [string, Json] | null; url?: string }

/** Buttons for the card: envelope actions, or Allow/Cancel while confirming, or none once the Allow step ran. */
export function buttonsFor(env: AnswerEnvelope, state: Record<string, Json> | undefined, provider: ChannelProvider, webUrl: string): Btn[] {
  const { stage } = stageOf(state)
  if (stage === "confirm") {
    return [
      { key: CHANNEL_LANG_KEYS.allow, label: "Allow", style: "primary", set: [CHANNEL_STATE_KEYS.stage, "running"] },
      { key: CHANNEL_LANG_KEYS.cancel, label: "Cancel", set: [CHANNEL_STATE_KEYS.stage, "cancelled"] },
    ]
  }
  if (stage === "running" || stage === "done" || stage === "cancelled" || stage === "failed") return []
  const actions: Array<{ a: AnswerAction; index: number }> = (env.actions ?? []).map((a, index) => ({ a, index }))
  const kept = provider === "whatsapp" ? whatsappActions(actions.map((x) => ({ ...x, role: x.a.role }))) : actions
  const out: Btn[] = kept.map(({ a, index }) => ({
    key: `${CHANNEL_LANG_KEYS.actionPrefix}${index}`,
    label: provider === "whatsapp" ? clipLabel(a.label, WHATSAPP_BUTTON_LABEL_MAX_CHARS) : a.label,
    style: a.role === "primary" ? "primary" : "secondary",
    set: a.kind === "mutation" ? [CHANNEL_STATE_KEYS.pending, a.id] : ["$ca_pressed", a.id],
  }))
  // An app never renders in a channel: a link button, no callback. WhatsApp has no URL button, so it goes in the text.
  if (env.app && provider !== "whatsapp") out.push({ key: "open", label: "Open in Allternit", set: null, url: webUrl })
  return out
}

function noteLine(state: Record<string, Json> | undefined): string {
  const { stage, note } = stageOf(state)
  if (stage === "running") return "Working on it…"
  if (stage === "done") return `Done${note ? `: ${note}` : ""}`
  if (stage === "failed") return `Failed${note ? `: ${note}` : ""}`
  if (stage === "cancelled") return "Cancelled."
  if (stage === "confirm") return "Allow this change?"
  return note ?? ""
}

function buttonLine(b: Btn): string {
  const action = b.url ? `Action([@OpenUrl(${q(b.url)})])` : `Action([@Set(${b.set![0]}, ${q(b.set![1])})])`
  return `${b.key} = Button(${q(b.label)}, ${action}${b.style ? `, ${q(b.style)}` : ""})`
}

function stateDecls(state: Record<string, Json> | undefined, buttons: Btn[]): string[] {
  const keys = new Map<string, Json>()
  for (const k of Object.values(CHANNEL_STATE_KEYS)) if (state && k in state) keys.set(k, state[k])
  for (const b of buttons) if (b.set && !keys.has(b.set[0])) keys.set(b.set[0], b.set[0] === CHANNEL_STATE_KEYS.stage ? "confirm" : "")
  return [...keys].map(([k, v]) => `${k} = ${q(v)}`)
}

function standardSource(env: AnswerEnvelope, state: Record<string, Json> | undefined, webUrl: string, provider: ChannelProvider): string {
  const lines: string[] = []
  const children: string[] = ["title"]
  lines.push(`title = Header(${q(env.title)})`)
  const parts = envelopeParts(env)
  let i = 0
  let run: string[] = []
  const flush = () => {
    if (!run.length) return
    const n = `fields${i++}`
    lines.push(`${n} = Fields([${run.join(", ")}])`)
    children.push(n)
    run = []
  }
  let fieldCount = 0
  for (const p of parts) {
    if (p.kind === "field") {
      if (fieldCount++ >= MAX_FIELDS) continue
      const n = `f${fieldCount}`
      lines.push(`${n} = Field(${q(p.label)}, ${q(p.value)})`)
      run.push(n)
      continue
    }
    flush()
    const n = `part${i++}`
    lines.push(p.kind === "md" ? `${n} = Markdown(${q(p.text)})` : p.kind === "table" ? `${n} = Table(${q(p.headers)}, ${q(p.rows)})` : `${n} = Chart(${q(p.type)}, ${q(p.labels)}, ${q(p.values)}, ${q(p.title)})`)
    children.push(n)
  }
  flush()
  const tail = [env.answerLine, noteLine(state)].filter(Boolean).join("\n")
  if (tail) { lines.push(`tail = Markdown(${q(tail)})`); children.push("tail") }
  const buttons = buttonsFor(env, state, provider, webUrl)
  if (buttons.length) {
    for (const b of buttons) lines.push(buttonLine(b))
    lines.push(`actions = Actions([${buttons.map((b) => b.key).join(", ")}])`)
    children.push("actions")
  }
  return [`root = Root([${children.join(", ")}])`, ...lines, ...stateDecls(state, buttons)].join("\n")
}

function whatsappSource(env: AnswerEnvelope, state: Record<string, Json> | undefined, webUrl: string): string {
  const out: string[] = [`*${env.title}*`]
  for (const p of envelopeParts(env)) {
    if (p.kind === "field") out.push(`*${p.label}:* ${p.value}`)
    else if (p.kind === "md") out.push(p.text)
    else if (p.kind === "table") out.push([p.headers.join(" | "), ...p.rows.map((r) => r.join(" | "))].join("\n"))
    else out.push(p.labels.map((l, n) => `${l}: ${p.values[n]}`).join("\n"))
  }
  if (env.answerLine) out.push(env.answerLine)
  const note = noteLine(state)
  if (note) out.push(note)
  if (env.app) out.push(`Open in Allternit: ${webUrl}`)
  const text = clipLabel(out.join("\n"), WHATSAPP_TEXT_MAX)
  const buttons = buttonsFor(env, state, "whatsapp", webUrl)
  const lines = buttons.map(buttonLine)
  return [`root = Card(${q(text)}, [${buttons.map((b) => b.key).join(", ")}])`, ...lines, ...stateDecls(state, buttons)].join("\n")
}

/** The Lang source for one provider. Pure: no engine, no network. */
export function compileChannelLang(provider: ChannelProvider, env: AnswerEnvelope, state?: Record<string, Json>, webUrl: string = DEFAULT_WEB_URL): string {
  return provider === "whatsapp" ? whatsappSource(env, state, webUrl) : standardSource(env, state, webUrl, provider)
}
