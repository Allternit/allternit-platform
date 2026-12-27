/** Paired Guidance arms over the existing live runner. Does not authorize Auto. */
import { createHash } from "node:crypto"
import fs from "node:fs/promises"
import path from "node:path"
import { runLive, spent, type LiveOptions, type Attempt } from "./live"
import type { LoadedCase } from "./estimate"
import { bootstrapMeanCi95, round4 } from "./stats"

export type Arm = "full" | "lean"
export interface ComparisonOptions extends Omit<LiveOptions, "k" | "guidance" | "isolateMemory"> {
  model: string
  /** Stable environment/config identity supplied by the evaluator; never credentials. */
  environmentID: string
  providerConfigID: string
  pairs: number
  outDir: string
  /** Explicitly retain a case's allowed effects; default comparisons refuse them. */
  allowEffects?: boolean
  /** Shifts which arm goes first, so a suite of one-pair cases still alternates. */
  orderOffset?: number
  /** Runs after each pair. A returned reason stops the comparison there. */
  afterPair?: (pair: Pair) => Promise<string | undefined> | string | undefined
}
export interface Pair { pair: number; order: readonly Arm[]; full?: Attempt; lean?: Attempt }
const measured = (p: Pair): p is Pair & { full: Attempt; lean: Attempt } =>
  Boolean(p.full && p.lean && p.full.verdict !== "invalid" && p.lean.verdict !== "invalid")
export function armOrder(pair: number): readonly Arm[] {
  return pair % 2 === 0 ? ["full", "lean"] : ["lean", "full"]
}
export function accounting(attempts: Attempt[]) {
  // Child agents are included. One unknown part makes the whole total unknown, never smaller.
  const total = (pick: "cost" | "tokens") => attempts.length === 0 ? null
    : attempts.reduce<number | null>((sum, a) => { const v = spent(a)[pick]; return sum === null || v === null ? null : sum + v }, 0)
  return {
    attempts: attempts.length, passed: attempts.filter(a => a.pass).length,
    /** Attempts that measured nothing. A rate is only fair over the others. */
    invalid: attempts.filter(a => a.verdict === "invalid").length,
    cost_usd: total("cost"), tokens: total("tokens"),
    ms: attempts.reduce((s, a) => s + a.ms, 0), scope: "session_and_child_agents" as const,
    childAgents: attempts.every(a => a.accounting?.children) ? attempts.reduce((s, a) => s + a.accounting!.children!.sessions, 0) : null,
  }
}
function stableJSON(value: unknown): string {
  return JSON.stringify(value, (_key, item) => item && typeof item === "object" && !Array.isArray(item)
    ? Object.fromEntries(Object.keys(item).sort().map(key => [key, item[key]])) : item)
}
export function comparisonConfig(opts: ComparisonOptions) {
  if (!Number.isInteger(opts.pairs) || opts.pairs < 1) throw new Error("pairs must be a positive integer")
  if (!opts.model.trim() || !opts.environmentID.trim() || !opts.providerConfigID.trim()) throw new Error("model, environmentID and providerConfigID are required")
  if (opts.case.effects === "allow" && !opts.allowEffects) throw new Error("Guidance comparison requires explicit allowEffects for this case")
  const config = {
    version: 1 as const, model: opts.model, environmentID: opts.environmentID,
    providerConfigID: opts.providerConfigID, pairs: opts.pairs,
    timeoutMs: opts.timeoutMs ?? 480000, testsTimeoutMs: opts.testsTimeoutMs ?? null,
    case: opts.case, arms: ["full", "lean"] as const, order: "alternating" as const, orderOffset: opts.orderOffset ?? 0, memory: "isolated" as const,
  }
  const id = createHash("sha256").update(stableJSON(config)).digest("hex")
  return { id, config }
}
export async function compareGuidance(opts: ComparisonOptions) {
  const { id, config } = comparisonConfig(opts)
  const arms: Record<Arm, Attempt[]> = { full: [], lean: [] }
  const pairs: Pair[] = []
  let stopped: string | undefined
  await fs.mkdir(opts.outDir, { recursive: true })
  // Manifest exists before execution, including interrupted/failed jobs.
  const manifest = path.join(opts.outDir, "guidance-comparison.json")
  const report = () => ({ id, config, pairs, arms, totals: { full: accounting(arms.full), lean: accounting(arms.lean) },
    complete: pairs.length === opts.pairs && pairs.every(p => p.full && p.lean),
    /** Pairs where both arms measured something. Only these compare Full with Lean. */
    validPairs: pairs.filter(measured).length, ...(stopped ? { stopped } : {}),
    autoEligible: false as const, limitation: "No Auto promotion." })
  await fs.writeFile(manifest, JSON.stringify(report(), null, 2))
  try {
    for (let pair = 0; pair < opts.pairs && !opts.signal?.aborted; pair++) {
      const row: Pair = { pair, order: armOrder(pair + (opts.orderOffset ?? 0)) }
      pairs.push(row)
      for (const guidance of row.order) {
        if (opts.signal?.aborted) break
        // Each runLive restores the same case workspace to a new directory.
        const result = await runLive({ ...opts, k: 1, guidance, isolateMemory: true, outDir: path.join(opts.outDir, `pair-${pair}`, guidance) })
        const attempt = result.attempts[0]
        if (attempt) { row[guidance] = attempt; arms[guidance].push(attempt) }
        await fs.writeFile(manifest, JSON.stringify(report(), null, 2))
      }
      if (opts.signal?.aborted) break
      stopped = await opts.afterPair?.(row)
      if (stopped) break
    }
    return report()
  } finally {
    await fs.writeFile(manifest, JSON.stringify(report(), null, 2))
  }
}

/** How much worse Lean may do before Auto must not choose it, and the tasks it takes to show that (Eoj, 2026-12-25). */
export const AUTO_MAX_LOSS = 0.05
export const AUTO_MIN_TASKS = 480

export interface CaseResult { id: string; pairs: Pair[] }

/** The task is the unit: repeats of one task make it steadier, they are not more tasks. */
export function summarize(cases: CaseResult[], seed = 1) {
  const all = cases.flatMap(c => c.pairs)
  const tasks = cases.flatMap(c => {
    const valid = c.pairs.filter(measured)
    if (!valid.length) return []
    const share = (arm: Arm) => valid.filter(p => p[arm].pass).length / valid.length
    return [{ id: c.id, validPairs: valid.length, full: share("full"), lean: share("lean") }]
  })
  const mean = (values: number[]) => values.length ? round4(values.reduce((s, v) => s + v, 0) / values.length) : null
  const differences = tasks.map(t => t.lean - t.full)
  const arm = (name: Arm) => {
    const attempts = all.flatMap(p => p[name] ? [p[name]] : [])
    const reasons: Record<string, number> = {}
    for (const a of attempts) if (a.verdict === "invalid") reasons[a.reason ?? "unknown"] = (reasons[a.reason ?? "unknown"] ?? 0) + 1
    return { pass_rate: mean(tasks.map(t => t[name])), ...accounting(attempts), invalid_reasons: reasons }
  }
  const valid = all.filter(measured)
  // Ratios use only pairs that measured both arms, so a broken run never looks like a saving.
  const ratio = (pick: (attempts: Attempt[]) => number | null) => {
    const full = pick(valid.map(p => p.full)), lean = pick(valid.map(p => p.lean))
    return full && lean !== null ? round4(lean / full) : null
  }
  const full = arm("full"), lean = arm("lean")
  const invalidRate = (a: { invalid: number; attempts: number }) => a.attempts ? a.invalid / a.attempts : 0
  const warnings: string[] = []
  if (Math.max(invalidRate(full), invalidRate(lean)) > 0.1) warnings.push("invalid_over_10_percent")
  if (Math.abs(invalidRate(full) - invalidRate(lean)) > 0.05) warnings.push("invalid_differs_between_arms")
  if (tasks.length < 30) warnings.push("too_few_tasks")
  const ci95 = bootstrapMeanCi95(differences, seed)
  return {
    tasks: tasks.length, pairs: all.length, validPairs: valid.length, full, lean,
    /** Lean minus Full, as a share of tasks. Negative: Lean did worse. */
    difference: mean(differences), ci95,
    /** Enough for a person to consider Lean for Auto. It approves nothing. */
    within_auto_limit: tasks.length >= AUTO_MIN_TASKS && !warnings.length && ci95 !== null && ci95.low >= -AUTO_MAX_LOSS,
    cost_ratio: ratio(a => accounting(a).cost_usd), time_ratio: ratio(a => accounting(a).ms),
    warnings, per_case: tasks,
  }
}

export interface SuiteComparisonOptions extends Omit<ComparisonOptions, "case" | "caseDir" | "orderOffset" | "afterPair"> {
  suite: string
  cases: LoadedCase[]
  seed?: number
  /** Runs after each pair with what the run has spent so far (null: unknown). A returned reason stops it. */
  afterPair?: (state: { pair: Pair; done: number; total: number; spent: number | null }) => Promise<string | undefined> | string | undefined
}

/** Every case of a suite, Full and Lean, one attempt at a time. Never authorizes Auto. */
export async function compareSuite(opts: SuiteComparisonOptions) {
  const { suite, cases, seed, afterPair, ...rest } = opts
  // Refuse a bad case before anything runs, not halfway through a paid run.
  for (const c of cases) comparisonConfig({ ...rest, case: c.case, caseDir: c.caseDir })
  const total = cases.length * opts.pairs
  const results: CaseResult[] = []
  const configs: string[] = []
  let done = 0
  let cost: number | null = 0
  let stopped: string | undefined
  for (const [index, c] of cases.entries()) {
    if (opts.signal?.aborted || stopped) break
    const r = await compareGuidance({
      ...rest, case: c.case, caseDir: c.caseDir, orderOffset: index, outDir: path.join(opts.outDir, "cases", c.id),
      afterPair: async pair => {
        done++
        for (const a of [pair.full, pair.lean]) {
          const v = a ? spent(a).cost : 0
          cost = cost === null || v === null ? null : cost + v
        }
        return afterPair?.({ pair, done, total, spent: cost })
      },
    })
    results.push({ id: c.id, pairs: r.pairs })
    configs.push(r.id)
    stopped = r.stopped
  }
  if (opts.signal?.aborted) stopped = "cancelled"
  const report = {
    schema: "allternit.guidance_comparison.v1" as const,
    id: createHash("sha256").update(stableJSON({ suite, configs })).digest("hex"),
    suite, model: opts.model, environmentID: opts.environmentID, providerConfigID: opts.providerConfigID,
    pairs_per_case: opts.pairs, seed: seed ?? 1, complete: !stopped && done === total, ...(stopped ? { stopped } : {}),
    summary: summarize(results, seed), autoEligible: false as const,
  }
  await fs.mkdir(opts.outDir, { recursive: true })
  await fs.writeFile(path.join(opts.outDir, "report.json"), JSON.stringify(report, null, 2))
  return report
}
export type SuiteComparison = Awaited<ReturnType<typeof compareSuite>>
