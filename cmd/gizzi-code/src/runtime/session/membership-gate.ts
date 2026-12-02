/**
 * Project membership gate: the one exclusion between a session's turns and a
 * project attach/detach made through allternit-api (Unified Projects,
 * dag_198420).
 *
 * - `hold()` is taken by attach/detach. It is refused while a turn runs in this
 *   engine process (any instance directory) or the session reports busy.
 * - A turn that would start while a hold is live waits for its release
 *   (`whenOpen`), then starts. Nothing starts mid-attach.
 *
 * Stale holds: every hold has a TTL (default 15 s, max 60 s). A caller that
 * crashes or loses its connection before releasing cannot wedge the session;
 * the hold drops itself at expiry and waiting turns go ahead. The engine's own
 * crash or restart clears every hold and every running mark (memory only).
 *
 * Process-wide on purpose: SessionPrompt and SessionStatus state is keyed by
 * instance directory, and a hold request must see a turn that runs in another
 * instance of the same engine.
 */
export namespace MembershipGate {
  export const DEFAULT_TTL_MS = 15_000
  export const MAX_TTL_MS = 60_000
  const MIN_TTL_MS = 1_000

  type Hold = {
    token: string
    expiresAt: number
    waiters: Array<() => void>
    timer?: ReturnType<typeof setTimeout>
  }

  const holds = new Map<string, Hold>()
  const running = new Set<string>()

  function drop(sessionID: string, hold: Hold) {
    if (holds.get(sessionID) !== hold) return
    holds.delete(sessionID)
    if (hold.timer) clearTimeout(hold.timer)
    for (const wake of hold.waiters.splice(0)) wake()
  }

  function live(sessionID: string): Hold | undefined {
    const hold = holds.get(sessionID)
    if (hold && hold.expiresAt <= Date.now()) {
      drop(sessionID, hold)
      return undefined
    }
    return hold
  }

  /** Whether an unexpired attach/detach hold blocks turn starts for this session. */
  export function held(sessionID: string): boolean {
    return live(sessionID) !== undefined
  }

  /**
   * Take the hold for an attach/detach. Undefined when a turn runs (`busy` is
   * the caller's SessionStatus read for its instance) or another hold is live.
   * Synchronous, so the check and the hold are one step.
   */
  export function hold(
    sessionID: string,
    busy: boolean,
    ttlMs: number = DEFAULT_TTL_MS,
  ): { token: string; expiresAt: number } | undefined {
    if (busy || running.has(sessionID) || live(sessionID)) return undefined
    const ttl = Math.min(Math.max(MIN_TTL_MS, Number.isFinite(ttlMs) ? Math.floor(ttlMs) : DEFAULT_TTL_MS), MAX_TTL_MS)
    const hold: Hold = { token: crypto.randomUUID(), expiresAt: Date.now() + ttl, waiters: [] }
    const timer = setTimeout(() => drop(sessionID, hold), ttl)
    ;(timer as { unref?: () => void }).unref?.()
    hold.timer = timer
    holds.set(sessionID, hold)
    return { token: hold.token, expiresAt: hold.expiresAt }
  }

  /** Release a hold. Only its own token releases it; a stale token is a no-op. */
  export function release(sessionID: string, token: string): boolean {
    const hold = holds.get(sessionID)
    if (!hold || hold.token !== token) return false
    drop(sessionID, hold)
    return true
  }

  /**
   * Resolves once no hold is live. The caller must start its turn (`begin`)
   * with no `await` after this resolves, so a new hold cannot slip in between.
   */
  export async function whenOpen(sessionID: string): Promise<void> {
    for (let hold = live(sessionID); hold; hold = live(sessionID)) {
      const current = hold
      await new Promise<void>((resolve) => current.waiters.push(resolve))
    }
  }

  /** Mark a turn running. Called from SessionPrompt.start only. */
  export function begin(sessionID: string) {
    running.add(sessionID)
  }

  /** Clear the running mark. Called on every turn exit (SessionPrompt.cancel). */
  export function end(sessionID: string) {
    running.delete(sessionID)
  }

  /** Test hook: forget every hold and running mark. */
  export function reset() {
    for (const [sessionID, hold] of [...holds]) drop(sessionID, hold)
    running.clear()
  }
}
