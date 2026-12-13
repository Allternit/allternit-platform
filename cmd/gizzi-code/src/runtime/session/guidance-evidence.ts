import z from "zod/v4"
import { createHash } from "node:crypto"
import { HARNESS_POLICY_REVISION, executionLimits } from "./execution-policy"

const identity = {
  id: z.string().min(1), providerID: z.string().min(1), modelID: z.string().min(1),
  task: z.string().min(1), environment: z.string().min(1), profile: z.literal("lean"),
}
// Legacy declarations still parse, but cannot authorize Auto without provenance.
export const GuidanceEvaluation = z.discriminatedUnion("version", [
  z.object({ version: z.literal(1), ...identity }),
  z.object({ version: z.literal(2), ...identity,
    harnessRevision: z.string().min(1), policyFingerprint: z.string().regex(/^[a-f0-9]{64}$/),
    artifact: z.string().min(1), evaluatedAt: z.string().datetime(), expiresAt: z.string().datetime(),
    accepted: z.literal(true), permissionsPassed: z.literal(true), accountingComplete: z.literal(true),
  }),
])

export function stableJSON(value: unknown): string {
  return JSON.stringify(value, (_key, item) => item && typeof item === "object" && !Array.isArray(item)
    ? Object.fromEntries(Object.keys(item).sort().map(key => [key, item[key]])) : item)
}

/** Evidence does not fingerprint itself. Changed configuration invalidates its approval. */
export function guidancePolicyFingerprint(config: Record<string, unknown>): string {
  const { guidance: _guidance, ...policy } = config
  return createHash("sha256").update(stableJSON({ policy,
    guidance: _guidance && typeof _guidance === "object" ? Object.fromEntries(Object.entries(_guidance).filter(([key]) => key !== "autoEvidence")) : undefined,
    limits: executionLimits("primary"), harnessRevision: HARNESS_POLICY_REVISION,
  })).digest("hex")
}

export type GuidanceEvaluationContext = { providerID: string; modelID: string; task: string; environment: string; policyFingerprint?: string }
export function guidanceEnvironmentIdentity(actualEnvironment: string, deploymentID?: string) {
  return deploymentID ? `${actualEnvironment}@${deploymentID}` : actualEnvironment
}
export function resolveGuidanceEvidence(evidence: z.infer<typeof GuidanceEvaluation>[], context?: GuidanceEvaluationContext, now = Date.now()) {
  if (!context?.policyFingerprint || context.task === "unspecified" || context.environment === "local") return
  return evidence.find(e => e.version === 2 && e.harnessRevision === HARNESS_POLICY_REVISION
    && e.policyFingerprint === context.policyFingerprint && e.providerID === context.providerID && e.modelID === context.modelID
    && e.task === context.task && e.environment === context.environment
    && e.accepted && e.permissionsPassed && e.accountingComplete && !!e.artifact
    && Date.parse(e.evaluatedAt) <= now && Date.parse(e.expiresAt) > now && Date.parse(e.expiresAt) > Date.parse(e.evaluatedAt))
}
