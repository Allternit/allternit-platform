import { Guidance } from "@/runtime/session/guidance"
/** Explicit startup selection must never send a paid task under another profile. */
export function requireActiveGuidance(value: unknown, requested: Guidance.Mode): Guidance.State {
  const state = Guidance.State.parse(value)
  if (state.requested !== requested || state.status !== "active" || state.pending !== undefined || state.context === "external" || (requested !== "auto" && state.effective !== requested))
    throw new Error(`Guidance not active: requested=${state.requested} effective=${state.effective} status=${state.status} pending=${state.pending ?? "none"} context=${state.context} reason=${state.reason}; next=${state.nextAction ?? "none"}. No task sent.`)
  return state
}
