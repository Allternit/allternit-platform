import { TURN_LIMIT_CEILING, TURN_LIMIT_DEFAULTS, type AgentKind, type TurnLimits } from "./guardrail-defaults"

/** Bump when guidance, tool exposure or execution semantics change. */
export const HARNESS_POLICY_REVISION = "2026-12-09.1"

function positive(value: string | undefined, name: string): number | undefined {
  if (value === undefined) return
  const number = Number(value)
  if (!Number.isSafeInteger(number) || number < 1) throw new Error(`${name} must be a positive integer`)
  return number
}

/** Guidance never selects a resource budget. Explicit agent limits still win. */
export function executionLimits(kind: AgentKind, overrides: Partial<TurnLimits> = {}, env = process.env): TurnLimits {
  const defaults = TURN_LIMIT_DEFAULTS[kind]
  const steps = positive(env.GIZZI_TURN_MAX_STEPS, "GIZZI_TURN_MAX_STEPS")
  const timeout = positive(env.GIZZI_TURN_TIMEOUT_MS, "GIZZI_TURN_TIMEOUT_MS")
  const cap = (value: number | undefined, fallback: number, ceiling: number) =>
    Math.min(typeof value === "number" && Number.isFinite(value) && value > 0 ? Math.max(1, Math.floor(value)) : fallback, ceiling)
  return {
    steps: cap(overrides.steps, defaults.steps, Math.min(steps ?? Infinity, TURN_LIMIT_CEILING.steps)),
    toolCalls: cap(overrides.toolCalls, defaults.toolCalls, TURN_LIMIT_CEILING.toolCalls),
    turnWallClockMs: cap(overrides.turnWallClockMs, defaults.turnWallClockMs, Math.min(timeout ?? Infinity, TURN_LIMIT_CEILING.turnWallClockMs)),
  }
}

/** Start and threshold notices; status tools can still report current values on demand. */
export class ResourceNotices {
  private seen = new Set<number>()
  reset() { this.seen.clear() }
  take(remaining: number, total: number): boolean {
    const threshold = remaining <= total * .10 ? 10 : remaining <= total * .25 ? 25 : 100
    if (this.seen.has(threshold)) return false
    this.seen.add(threshold)
    // Do not emit the 25% notice after the 10% notice if time was extended.
    if (threshold === 10) this.seen.add(25)
    return true
  }
}
