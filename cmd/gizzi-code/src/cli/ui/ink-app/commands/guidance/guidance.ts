import type { LocalCommandCall } from "../../types/command"
import { getSessionId } from "../../bootstrap/state"
import { sessionGuidance } from "../../utils/guidanceClient"
import { Guidance } from "@/runtime/session/guidance"

export const call: LocalCommandCall = async (args) => {
  const mode = String(args ?? "").trim() || "status"
  if (mode !== "status" && !Guidance.Mode.safeParse(mode).success)
    return { type: "text", value: "Usage: /guidance full|lean|auto|status" }
  const id = getSessionId()
  if (!id) return { type: "text", value: "Guidance unavailable: no native session." }
  try {
    const state = await sessionGuidance(id, mode === "status" ? undefined : Guidance.Mode.parse(mode))
    return { type: "text", value: [
      `Guidance requested: ${state.requested}; effective: ${state.effective}`,
      `Status: ${state.status}; pending: ${state.pending ?? "none"}; revision: ${state.revision}`,
      `Context: ${state.context}; reason: ${state.reason}`,
      ...(state.actualHarness ? [`Actual harness: ${state.actualHarness}`] : []),
      ...(state.nextAction ? [`Next action: ${state.nextAction}`] : []),
    ].join("\n") }
  } catch (error) {
    return { type: "text", value: `Guidance unavailable: ${error instanceof Error ? error.message : String(error)}` }
  }
}
