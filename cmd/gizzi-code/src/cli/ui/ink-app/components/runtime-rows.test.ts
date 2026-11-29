import { describe, expect, test } from 'bun:test'
import { buildChoiceRows, choiceStatus, sectionsForChoice, type ChoiceState } from './runtime-rows'
import type { RuntimeChoice } from '../../../../runtime/providers/discovery/runtime-registry'

const cloud: RuntimeChoice = { id: 'cloud', kind: 'cloud', name: 'Allternit Cloud', runtime: 'allternit', logo: 'allternit', brains: 'any' }
const plan: RuntimeChoice = { id: 'plan:claude', kind: 'plan', name: 'Claude', runtime: 'allternit', logo: 'claude', plan: 'claude', provider: 'plan-claude' }
const claude: RuntimeChoice = { id: 'cli:claude', kind: 'cli', name: 'Claude Code', runtime: 'claude', logo: 'claude', tool: 'claude-cli' }
const codex: RuntimeChoice = { id: 'cli:codex', kind: 'cli', name: 'Codex CLI', runtime: 'codex', logo: 'codex', tool: 'codex-cli' }
const choices = [cloud, plan, claude, codex]

const state = (over: Partial<ChoiceState> = {}): ChoiceState => ({
  cloudSignedIn: true,
  connectedPlans: new Set(),
  cli: { claude: { installed: true, signedIn: true }, codex: { installed: false, signedIn: false } },
  ...over,
})

const under = (rows: ReturnType<typeof buildChoiceRows>, title: string): string[] => {
  const out: string[] = []
  let current = ''
  for (const r of rows) {
    if (r.kind === 'header') current = r.title
    else if (r.kind === 'choice' && current === title) out.push(r.choice.id)
  }
  return out
}

describe('buildChoiceRows', () => {
  test('a CLI that is not installed is not under Ready', () => {
    const rows = buildChoiceRows(choices, state(), { showMore: true })
    expect(under(rows, 'Ready')).toEqual(['cloud', 'cli:claude'])
    expect(under(rows, 'Set up more')).toEqual(['plan:claude', 'cli:codex'])
  })
  test('installed but signed out is not Ready, and its action is Sign in', () => {
    const s = state({ cli: { claude: { installed: true, signedIn: false } } })
    expect(choiceStatus(claude, s)).toEqual({ ready: false, action: 'Sign in' })
    expect(choiceStatus(codex, state())).toEqual({ ready: false, action: 'Install' })
  })
  test('unknown install state is never guessed as ready', () => {
    expect(choiceStatus(claude, state({ cli: {} })).ready).toBe(false)
  })
  test('plan is Ready only when connected; Set up more is collapsed by default', () => {
    const rows = buildChoiceRows(choices, state({ connectedPlans: new Set(['claude']) }))
    expect(under(rows, 'Ready')).toContain('plan:claude')
    expect(rows.find((r) => r.kind === 'more')).toEqual({ kind: 'more', key: 'more', count: 1 })
  })
})

describe('sectionsForChoice', () => {
  const m = (id: string, locked?: { reason: string }) => ({ ref: `p/${id}`, providerID: 'p', modelID: id, name: id, default: false, current: false, ...(locked ? { locked } : {}) })
  const sections = [
    { kind: 'cloud', title: 'Cloud', providers: [{ id: 'allternit', name: 'Allternit Cloud', models: [m('a'), m('b', { reason: 'No credits' })] }] },
    { kind: 'subscription', title: 'Plans', providers: [{ id: 'subs-anthropic', name: 'Claude', models: [m('c')] }, { id: 'subs-openai', name: 'ChatGPT', models: [m('d')] }] },
    { kind: 'subscription', title: 'CLIs', providers: [{ id: 'claude-cli', name: 'Claude Code', models: [m('e')] }] },
  ] as never
  const ids = (c: RuntimeChoice) => sectionsForChoice(c, sections).flatMap((s) => s.providers.flatMap((p) => p.models.map((x) => x.modelID)))
  test('cloud: usable cloud models only, no plan providers', () => expect(ids(cloud)).toEqual(['a']))
  test('plan: that plan only', () => expect(ids(plan)).toEqual(['c']))
  test('cli: the tool own models', () => expect(ids(claude)).toContain('e'))
})
