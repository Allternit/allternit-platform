/**
 * Pure model behind the terminal answer card: which key does what, how a chart
 * becomes a bar list, what the Allow line says, and when the "N ready" line
 * shows. No React and no network, so bun tests drive it directly.
 */
import type { AnswerAction, AnswerEnvelope } from '@/runtime/integrations/artifacts/answer-contract'

export const DEFAULT_WEB_URL = 'https://ai.allternit.com'
export const MAX_KEYED_ACTIONS = 4

export type KeyedAction = { key: string; action: AnswerAction }

/** `[1]`..`[4]`: the primary action first, the rest in their given order. */
export function keyedActions(actions: readonly AnswerAction[] | undefined): KeyedAction[] {
  const list = [...(actions ?? [])].slice(0, MAX_KEYED_ACTIONS)
  const ordered = [...list.filter(a => a.role === 'primary'), ...list.filter(a => a.role !== 'primary')]
  return ordered.map((action, i) => ({ key: String(i + 1), action }))
}

/** The action a pressed key maps to, or undefined. */
export function actionForKey(actions: readonly AnswerAction[] | undefined, input: string): AnswerAction | undefined {
  return keyedActions(actions).find(k => k.key === input)?.action
}

/** `[1] Apply  [2] Later`, then `[o] Open in Allternit` when the card has an app region. */
export function actionBarText(actions: readonly AnswerAction[] | undefined, hasApp: boolean): string {
  const parts = keyedActions(actions).map(k => `[${k.key}] ${k.action.label}`)
  if (hasApp) parts.push('[o] Open in Allternit')
  return parts.join('  ')
}

/** One `█` bar line per value, scaled to `width` cells (the largest value gets the full width, a non-zero value gets at least one cell). */
export function barLines(labels: readonly string[], values: readonly number[], width: number): string[] {
  const n = Math.min(labels.length, values.length)
  const cells = Math.max(1, Math.floor(width))
  const max = Math.max(0, ...values.slice(0, n).map(v => (Number.isFinite(v) ? Math.abs(v) : 0)))
  const labelWidth = Math.min(16, Math.max(0, ...labels.slice(0, n).map(l => l.length)))
  const out: string[] = []
  for (let i = 0; i < n; i++) {
    const v = values[i]!
    const len = max === 0 ? 0 : Math.max(Math.abs(v) > 0 ? 1 : 0, Math.round((Math.abs(v) / max) * cells))
    const label = labels[i]!.length > labelWidth ? `${labels[i]!.slice(0, labelWidth - 1)}…` : labels[i]!.padEnd(labelWidth)
    out.push(`${label} ${'█'.repeat(len)} ${formatNumber(v)}`)
  }
  return out
}

function formatNumber(v: number): string {
  return Number.isInteger(v) ? String(v) : String(Math.round(v * 100) / 100)
}

function clip(s: string, max: number): string {
  return s.length > max ? `${s.slice(0, max - 1)}…` : s
}

/** What the inline Allow line shows for a mutation: the tool, its server and a short args summary. */
export function allowSummary(action: AnswerAction): string {
  const args = Object.entries(action.args ?? {})
    .map(([k, v]) => `${k}=${clip(typeof v === 'string' ? v : JSON.stringify(v), 40)}`)
    .join(', ')
  return clip(`${action.serverId ?? 'tool'}/${action.tool ?? action.id}${args ? ` (${args})` : ''}`, 160)
}

/** The next user turn when a mutation has no staged inbox approval: ask the model to run the tool, which goes through the normal tool permission prompt. */
export function mutationAsReply(action: AnswerAction): string {
  return `${action.label}: run ${action.serverId}/${action.tool}${action.args ? ` with ${JSON.stringify(action.args)}` : ''}`
}

export type ReadyCounts = { count: number; newestSeq: number; seenSeq: number }

/** Same rule as the contract's `shouldShowReady`. */
export function shouldShowReady(c: ReadyCounts | null | undefined): boolean {
  return !!c && c.count > 0 && c.newestSeq > c.seenSeq
}

/** The one session-start line, or null when nothing new is ready. */
export function readyLine(c: ReadyCounts | null | undefined): string | null {
  return shouldShowReady(c) ? `${c!.count} ready for you · /inbox to review` : null
}

export type CardRow =
  | { kind: 'kv'; label: string; value: string }
  | { kind: 'text'; text: string }
  | { kind: 'table'; headers: string[]; rows: string[][] }
  | { kind: 'bars'; labels: string[]; values: number[] }

const scalar = (v: unknown): string | undefined =>
  typeof v === 'string' ? v : typeof v === 'number' || typeof v === 'boolean' ? String(v) : undefined

/** The body rows of a card: table rows, chart bars, or the template's plain fields (title and answerLine are drawn separately). */
export function cardRows(card: AnswerEnvelope): CardRow[] {
  const rows: CardRow[] = []
  if (card.summary) rows.push({ kind: 'text', text: card.summary })
  const data = (card as { data?: Record<string, unknown> }).data ?? {}
  if (card.template === 'table' && Array.isArray(data.headers) && Array.isArray(data.rows)) {
    rows.push({ kind: 'table', headers: (data.headers as unknown[]).map(h => String(h)), rows: (data.rows as unknown[][]).map(r => r.map(c => scalar(c) ?? '')) })
    return rows
  }
  if (card.template === 'chart' && Array.isArray(data.labels) && Array.isArray(data.values)) {
    rows.push({ kind: 'bars', labels: (data.labels as unknown[]).map(String), values: (data.values as unknown[]).map(Number) })
    return rows
  }
  for (const [k, v] of Object.entries(data)) {
    if (k === 'source' || k === 'query') continue
    const s = scalar(v)
    if (s !== undefined) rows.push({ kind: 'kv', label: k, value: s })
    else if (Array.isArray(v)) {
      const items = v.map(i => scalar(i) ?? (i && typeof i === 'object' ? scalar((i as Record<string, unknown>).text) ?? scalar((i as Record<string, unknown>).label) ?? scalar((i as Record<string, unknown>).title) : undefined)).filter((x): x is string => !!x)
      if (items.length) rows.push({ kind: 'kv', label: k, value: items.map(i => `• ${i}`).join('\n') })
    }
  }
  return rows
}

import { parseAnswerEnvelope } from '@/runtime/integrations/artifacts/answer-contract'

/** The envelope in an `openui` fence when it carries actions, an answerLine or an app region (a plain card without them keeps its existing render). */
export function parseActionCard(lang: string | undefined, code: string): AnswerEnvelope | undefined {
  if (lang?.trim().toLowerCase() !== 'openui' || !/"(actions|answerLine|app)"/.test(code)) return undefined
  const { answer } = parseAnswerEnvelope(code)
  if (!answer || answer.template === 'writing') return undefined
  return answer.actions?.length || answer.answerLine || answer.app ? answer : undefined
}

/** Transcript cards have no inbox item, so `inbox` actions are hidden there (numbering follows the filtered list). */
export function transcriptCard(card: AnswerEnvelope): AnswerEnvelope {
  const actions = card.actions?.filter(a => a.kind !== 'inbox')
  return { ...card, actions: actions?.length ? actions : undefined } as AnswerEnvelope
}

/** The newest action card in the transcript (the last assistant text holding one), already filtered for the transcript. */
export function newestActionCard(messages: readonly any[]): AnswerEnvelope | undefined {
  for (let i = messages.length - 1; i >= 0; i--) {
    const m = messages[i]
    if (m?.type !== 'assistant') continue
    const content = m.message?.content
    const text = typeof content === 'string' ? content : Array.isArray(content) ? content.map((b: any) => (b?.type === 'text' ? b.text : '')).join('\n') : ''
    let found: AnswerEnvelope | undefined
    for (const match of text.matchAll(/```openui[^\n]*\n([\s\S]*?)```/g)) {
      const card = parseActionCard('openui', match[1]!)
      if (card) found = transcriptCard(card)
    }
    if (found) return found
  }
  return undefined
}

export type CardKeyResult =
  | { kind: 'ignore' }
  | { kind: 'open'; url: string }
  | { kind: 'submit'; text: string }
  | { kind: 'confirm'; action: AnswerAction }
  | { kind: 'cancel' }

/**
 * What a single key does to the newest transcript card. Nothing happens unless the prompt is empty
 * (typing is never captured). `pending` is a mutation waiting on its y/n.
 */
export function transcriptKey(card: AnswerEnvelope | undefined, input: string, promptValue: string, pending: AnswerAction | undefined, webUrl = DEFAULT_WEB_URL): CardKeyResult {
  if (!card || promptValue !== '' || input.length !== 1) return { kind: 'ignore' }
  if (pending) {
    if (input === 'y') return { kind: 'submit', text: mutationAsReply(pending) }
    if (input === 'n') return { kind: 'cancel' }
    return { kind: 'ignore' }
  }
  if (input === 'o' && card.app) return { kind: 'open', url: webUrl }
  const action = actionForKey(card.actions, input)
  if (!action) return { kind: 'ignore' }
  if (action.kind === 'reply') return { kind: 'submit', text: action.label }
  if (action.kind === 'mutation') return { kind: 'confirm', action }
  return { kind: 'ignore' }
}

/** The one-line hint under the newest card: `press 1–N (empty prompt)`. */
export function cardHint(card: AnswerEnvelope | undefined): string | null {
  const n = keyedActions(card?.actions).length
  if (!n) return null
  return `press ${n === 1 ? '1' : `1–${n}`}${card?.app ? ', o' : ''} (empty prompt)`
}
