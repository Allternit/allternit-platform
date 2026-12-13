/** Native Guidance V1 wire contract. No client-side profile resolution. */
export type GuidanceMode = "full" | "lean" | "auto"
export interface GuidanceStateV1 {
  version: 1
  requested: GuidanceMode
  effective: "full" | "lean"
  status: "active" | "pending" | "unsupported"
  revision: number
  reason: string
  context: "fresh" | "retained" | "external"
  pending?: GuidanceMode
  nextAction?: "wait" | "new_session" | "native_session"
  actualHarness?: string
  evaluationID?: string
}
export interface GuidancePatch { mode: GuidanceMode; expectedRevision?: number }
