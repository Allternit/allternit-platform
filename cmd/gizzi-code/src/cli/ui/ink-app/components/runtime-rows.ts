/**
 * Rows of the `/runtime` picker and `gizzi runtime runtimes` (Desktop UI
 * feedback 11-29, lane J). Pure: the caller gathers `ChoiceState`, this decides
 * what is Ready, what goes under "Set up more" (with its one action), and
 * which brains a picked choice lists. Names and tags come from `listChoices()`.
 *
 * Ready rule (PLAN section 3): cloud = signed in to Allternit; plan = its
 * connection row is on with at least one model; cli = installed AND signed in.
 */
import {
  fits,
  getRuntime,
  listChoices,
  listRuntimes,
  planProvider,
  type RuntimeChoice,
} from '../../../../runtime/providers/discovery/runtime-registry'
import type { ModelListSection } from '../utils/model/modelOptions'

export type CliState = { installed: boolean | null; signedIn: boolean | null }

export type ChoiceState = {
  /** Signed in to Allternit (a Cloud credential exists). */
  cloudSignedIn: boolean
  /** Plan ids (`claude`, `chatgpt`...) whose connection is on with at least 1 model. */
  connectedPlans: ReadonlySet<string>
  /** Per runtime id. A missing entry = not checked yet. */
  cli: Readonly<Record<string, CliState | undefined>>
}

export type ChoiceAction = 'Install' | 'Sign in' | 'Connect'

export type ChoiceStatus =
  | { ready: true; action?: undefined }
  | { ready: false; action: ChoiceAction }
  /** Install state could not be read: shown as "Can't check", never guessed. */
  | { ready: false; action: 'Check'; unknown: true }

export const KIND_TAG: Record<RuntimeChoice['kind'], string> = { cloud: 'Cloud', plan: 'Plan', cli: 'CLI' }

export function choiceStatus(choice: RuntimeChoice, state: ChoiceState): ChoiceStatus {
  if (choice.kind === 'cloud') return state.cloudSignedIn ? { ready: true } : { ready: false, action: 'Sign in' }
  if (choice.kind === 'plan') {
    return choice.plan && state.connectedPlans.has(choice.plan) ? { ready: true } : { ready: false, action: 'Connect' }
  }
  const cli = state.cli[choice.runtime]
  if (!cli || cli.installed === null) return { ready: false, action: 'Check', unknown: true }
  if (!cli.installed) return { ready: false, action: 'Install' }
  if (cli.signedIn === true) return { ready: true }
  return { ready: false, action: 'Sign in' }
}

export type ChoiceRow =
  | { kind: 'header'; key: string; title: string }
  | { kind: 'choice'; key: string; choice: RuntimeChoice; tag: string; status: ChoiceStatus }
  | { kind: 'more'; key: string; count: number }

function matchesFilter(query: string, choice: RuntimeChoice): boolean {
  return !query || [choice.id, choice.name, choice.runtime, KIND_TAG[choice.kind]].join(' ').toLowerCase().includes(query.toLowerCase())
}

/** "Ready" first, then "Set up more" (collapsed behind one row unless `showMore` or a filter). */
export function buildChoiceRows(
  choices: RuntimeChoice[],
  state: ChoiceState,
  opts: { filter?: string; showMore?: boolean } = {},
): ChoiceRow[] {
  const filter = opts.filter ?? ''
  const all = choices.filter((c) => matchesFilter(filter, c)).map((choice) => ({ choice, status: choiceStatus(choice, state) }))
  const row = ({ choice, status }: (typeof all)[number]): ChoiceRow => ({ kind: 'choice', key: choice.id, choice, tag: KIND_TAG[choice.kind], status })
  const ready = all.filter((x) => x.status.ready)
  const more = all.filter((x) => !x.status.ready)
  const rows: ChoiceRow[] = []
  if (ready.length > 0) {
    rows.push({ kind: 'header', key: 'h:ready', title: 'Ready' }, ...ready.map(row))
  }
  if (more.length > 0) {
    if (opts.showMore || filter) {
      rows.push({ kind: 'header', key: 'h:more', title: 'Set up more' }, ...more.map(row))
    } else {
      rows.push({ kind: 'more', key: 'more', count: more.length })
    }
  }
  return rows
}

/** The choice for a runtime id (a `cli:` choice, else the cloud choice for `allternit`). */
export function choiceForRuntime(runtimeId: string, choices: RuntimeChoice[] = currentChoices()): RuntimeChoice | undefined {
  return choices.find((c) => c.kind === 'cli' && c.runtime === runtimeId) ?? (runtimeId === 'allternit' ? choices.find((c) => c.kind === 'cloud') : undefined)
}

/** Plans connected in the shared model list: a subscription provider with at least 1 model, not known signed out. */
export function connectedPlansOf(sections: ModelListSection[]): Set<string> {
  const plans = new Set<string>()
  for (const section of sections) {
    if (section.kind !== 'subscription') continue
    for (const p of section.providers) {
      const plan = planProvider(p.id)
      if (plan && p.signedIn !== false && p.models.some((m) => !m.hidden)) plans.add(plan)
    }
  }
  return plans
}

/**
 * Only this choice's brains (PLAN section 3, "Brains shown for a picked choice"):
 * cloud = Cloud models the account can use (no plan providers); plan = that
 * plan's models; cli = the tool's own models plus any vendor models that fit.
 * Sections with no providers left are dropped.
 */
export function sectionsForChoice(choice: RuntimeChoice, sections: ModelListSection[]): ModelListSection[] {
  const runtime = getRuntime(choice.runtime)
  const keep = (sectionKind: string, id: string): boolean => {
    if (choice.kind === 'cloud') return sectionKind === 'cloud' && !planProvider(id)
    if (choice.kind === 'plan') return planProvider(id) === choice.plan
    if (!runtime || sectionKind === 'cloud') return false
    if (id === choice.tool) return true
    // An "any brain" runtime lists only its own CLI here; its other brains are chosen by key or plan.
    return runtime.brains !== 'any' && fits(runtime, id) && (sectionKind !== 'subscription' || (runtime.plans ?? []).includes(planProvider(id) ?? ''))
  }
  const out: ModelListSection[] = []
  for (const s of sections) {
    const providers = s.providers
      .filter((p) => keep(s.kind, p.id))
      .map((p) => (choice.kind === 'cloud' ? { ...p, models: p.models.filter((m) => !m.locked) } : p))
      .filter((p) => p.models.length > 0)
    if (providers.length > 0) out.push({ ...s, providers })
  }
  return out
}

/** Reads this computer's install and sign-in state for every `cli` choice. Never throws; a failed lookup stays null. */
export async function detectCliStates(choices: RuntimeChoice[] = currentChoices()): Promise<Record<string, CliState>> {
  const { findSubprocessSpec, resolveCliPath } = await import('../../../../runtime/providers/discovery/subprocess')
  const { cliSignedIn } = await import('../../../../runtime/providers/discovery/sign-in')
  const out: Record<string, CliState> = {}
  await Promise.all(
    choices
      .filter((c) => c.kind === 'cli' && c.tool)
      .map(async (c) => {
        const spec = findSubprocessSpec(c.tool!)
        if (!spec) return void (out[c.runtime] = { installed: null, signedIn: null })
        try {
          const bin = await resolveCliPath(spec)
          if (!bin) return void (out[c.runtime] = { installed: false, signedIn: false })
          out[c.runtime] = { installed: true, signedIn: (await cliSignedIn(spec, bin)) ?? null }
        } catch {
          out[c.runtime] = { installed: null, signedIn: null }
        }
      }),
  )
  return out
}

/** Cloud sign-in as the Cloud brain sees it. */
export async function detectCloudSignedIn(): Promise<boolean> {
  try {
    const { cloudInferenceToken } = await import('../../../../runtime/providers/discovery/allternit-cloud')
    return (await cloudInferenceToken()) !== undefined
  } catch {
    return false
  }
}

/** Older catalog without `choices`: derive them from the runtime rows with the same rule (one cloud, one `cli` per runtime with a tool). */
export function deriveChoices(): RuntimeChoice[] {
  const cli = listRuntimes({ includeMore: true })
    .filter((r) => r.tool)
    .map((r): RuntimeChoice => ({ id: `cli:${r.id}`, kind: 'cli', name: r.name, runtime: r.id, tool: r.tool ?? undefined, logo: r.id }))
  return [{ id: 'cloud', kind: 'cloud', name: 'Allternit Cloud', runtime: 'allternit', logo: 'allternit', brains: 'any' }, ...cli]
}

/** `listChoices()`, or the derived set when the catalog predates `choices`. */
export function currentChoices(): RuntimeChoice[] {
  const c = listChoices()
  return c.length > 0 ? c : deriveChoices()
}
