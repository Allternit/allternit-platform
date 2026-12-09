/** Paired Guidance arms over the existing live runner. Does not authorize Auto. */
import { createHash } from "node:crypto"
import fs from "node:fs/promises"
import path from "node:path"
import { runLive, type LiveOptions, type Attempt } from "./live"

export type Arm = "full" | "lean"
export interface ComparisonOptions extends Omit<LiveOptions, "k" | "guidance"> {
  model: string
  /** Stable environment/config identity supplied by the evaluator; never credentials. */
  environmentID: string
  providerConfigID: string
  pairs: number
  outDir: string
  /** Explicitly retain a case's allowed effects; default comparisons refuse them. */
  allowEffects?: boolean
}
export function armOrder(pair: number): readonly Arm[] {
  return pair % 2 === 0 ? ["full", "lean"] : ["lean", "full"]
}
export function accounting(attempts: Attempt[]) {
  const costKnown = attempts.length > 0 && attempts.every(a => a.accounting?.costKnown)
  const tokensKnown = attempts.length > 0 && attempts.every(a => a.accounting?.tokensKnown)
  return {
    attempts: attempts.length, passed: attempts.filter(a => a.pass).length,
    cost_usd: costKnown ? attempts.reduce((s, a) => s + a.cost_usd, 0) : null,
    tokens: tokensKnown ? attempts.reduce((s, a) => s + a.tokens, 0) : null,
    ms: attempts.reduce((s, a) => s + a.ms, 0), scope: "root_session_export" as const, childUsage: "unknown" as const,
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
    case: opts.case, arms: ["full", "lean"] as const, order: "alternating" as const,
  }
  const id = createHash("sha256").update(stableJSON(config)).digest("hex")
  return { id, config }
}
export async function compareGuidance(opts: ComparisonOptions) {
  const { id, config } = comparisonConfig(opts)
  const arms: Record<Arm, Attempt[]> = { full: [], lean: [] }
  const pairs: { pair: number; order: readonly Arm[]; full?: Attempt; lean?: Attempt }[] = []
  await fs.mkdir(opts.outDir, { recursive: true })
  // Manifest exists before execution, including interrupted/failed jobs.
  const manifest = path.join(opts.outDir, "guidance-comparison.json")
  const report = () => ({ id, config, pairs, arms, totals: { full: accounting(arms.full), lean: accounting(arms.lean) },
    complete: pairs.length === opts.pairs && pairs.every(p => p.full && p.lean),
    autoEligible: false as const, limitation: "No Auto promotion; child usage and provider-safe transition verification remain separate." })
  await fs.writeFile(manifest, JSON.stringify(report(), null, 2))
  try {
    for (let pair = 0; pair < opts.pairs && !opts.signal?.aborted; pair++) {
      const row: typeof pairs[number] = { pair, order: armOrder(pair) }
      pairs.push(row)
      for (const guidance of row.order) {
        if (opts.signal?.aborted) break
        // Each runLive restores the same case workspace to a new directory.
        const result = await runLive({ ...opts, k: 1, guidance, outDir: path.join(opts.outDir, `pair-${pair}`, guidance) })
        const attempt = result.attempts[0]
        if (attempt) { row[guidance] = attempt; arms[guidance].push(attempt) }
        await fs.writeFile(manifest, JSON.stringify(report(), null, 2))
      }
    }
    return report()
  } finally {
    await fs.writeFile(manifest, JSON.stringify(report(), null, 2))
  }
}
