import { inkIpcUnsupportedReason } from "../../utils/guidanceIpcPlacement"
import type { LocalCommandCall } from "../../types/command"
import { getSessionId } from "../../bootstrap/state"
import { sessionGuidance, GuidanceMode } from "../../utils/guidanceClient"

export const call: LocalCommandCall = async (args) => {
  const mode = String(args ?? "").trim() || "status"
  if (mode !== "status" && !GuidanceMode.safeParse(mode).success)
    return { type: "text", value: "Usage: /guidance full|lean|auto|status" }
  const id = getSessionId()
  if (!id) return { type: "text", value: "Guidance unavailable: no Ink conversation." }
  try {
    const state = await sessionGuidance(id, mode === "status" ? undefined : GuidanceMode.parse(mode))
    const ipcReason = state.status === "unsupported" ? "external_harness_owns_execution" : inkIpcUnsupportedReason()
    return { type: "text", value: [
      `Guidance requested: ${state.requested}; effective: ${state.effective}`,
      `Status: ${state.status}; pending: ${state.pending ?? "none"}; revision: ${state.revision}`,
      `Context: ${state.context}; reason: ${state.reason}`,
      `Lean capabilities IPC: ${ipcReason ? `unsupported (${ipcReason})` : "local command-scoped; each command requires its own placement check"}`,
      ...(state.actualHarness ? [`Actual harness: ${state.actualHarness}`] : []),
      ...(state.nextAction ? [`Next action: ${state.nextAction}${state.nextAction === "new_session" ? " — use /clear to carry this choice into a fresh conversation" : ""}`] : []),
    ].join("\n") }
  } catch (error) {
    return { type: "text", value: `Guidance unavailable: ${error instanceof Error ? error.message : String(error)}` }
  }
}
