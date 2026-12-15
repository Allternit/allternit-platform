import { createHash } from "node:crypto"
import type { Provider } from "../../providers/provider"
import { Storage } from "../storage/storage"

export namespace AsyncRepair {
  // Invalid history is scoped to this session. Only explicit capability
  // rejections are reusable across conversations with the same identity.
  const rejected = new Map<string, number>()
  const lifetime = 24 * 60 * 60 * 1000
  const rules = [
    ["hipaa", /not available for HIPAA-configured organizations/i],
    ["unsupported", /does not support async tools|uses async tools, which that model does not support/i],
    ["wait_definition", /running or late result needs an entry for the wait tool|must leave the wait tool available|tool names must be unique/i],
    ["advisor", /cannot be used as an advisor in a request that uses async tools/i],
    ["compaction", /compaction cannot be used with a running or late tool_result/i],
    ["tool_kind", /only when the call's tool is a custom tool|a tool_result for a call made by a program/i],
    ["reference", /tool_result that holds a tool_reference block|tool_reference.*cannot be mixed with other content/i],
    ["status", /status and is_error cannot be sent together|input should be 'running', 'completed' or 'failed'|running or late tool_result/i],
    ["error_content", /content cannot be empty if is_error is true|all content must be type text if is_error is true/i],
    ["pairing", /tool_use ids were found without tool_result blocks immediately after|unexpected tool_use_id found in tool_result blocks/i],
    ["duplicate", /each tool_use must have a single result|was sent after the call ended/i],
    ["ordering", /tool_result blocks must come before other content/i],
  ] as const
  export type Reason = (typeof rules)[number][0]

  export function classify(status: number | undefined, message: string): Reason | undefined {
    if (status !== 400) return
    const text = message.replace(/[`"]/g, "").replace(/\s+/g, " ")
    return rules.find(([, pattern]) => pattern.test(text))?.[0]
  }
  export function applicable(status: number | undefined, message: string) {
    return classify(status, message) !== undefined
  }

  function digest(parts: unknown[]) {
    return createHash("sha256").update(JSON.stringify(parts)).digest("hex")
  }
  // Only a digest goes to storage. No token, profile, endpoint or session ID
  // appears in the filename or the record. Anonymous routes stay session-local.
  export function route(model: Provider.Model, plan?: Provider.AuthPlan) {
    if (!plan || !(plan.apiKey || plan.token || plan.profileId)) return
    return digest(["async-v1", model.providerID, model.api.url, model.api.id, plan.baseURL,
      plan.profileId, plan.apiKey, plan.token, Object.entries(plan.extraHeaders ?? {}).sort()])
  }
  function local(sessionID: string, model: Provider.Model, plan?: Provider.AuthPlan) {
    return digest([sessionID, model.providerID, model.api.url, model.api.id, route(model, plan)])
  }
  function remember(key: string, until: number) {
    if (rejected.size >= 1024) rejected.delete(rejected.keys().next().value!)
    rejected.set(key, until)
  }
  export function emulated(sessionID: string, model: Provider.Model, plan?: Provider.AuthPlan) {
    const key = route(model, plan)
    return Math.max(rejected.get(local(sessionID, model, plan)) ?? 0, key ? rejected.get(key) ?? 0 : 0) > Date.now()
  }
  export async function restore(model: Provider.Model, plan?: Provider.AuthPlan) {
    const key = route(model, plan)
    if (!key || (rejected.get(key) ?? 0) > Date.now()) return
    const entry = await Storage.read<{ until: number }>(["async-routes", key]).catch(() => undefined)
    if (entry && Number.isFinite(entry.until) && entry.until > Date.now()) remember(key, entry.until)
  }
  export async function reject(sessionID: string, model: Provider.Model, plan: Provider.AuthPlan | undefined, reason: Reason) {
    const until = Date.now() + lifetime
    const key = (reason === "unsupported" || reason === "hipaa") && route(model, plan)
    if (!key) {
      remember(local(sessionID, model, plan), until)
      return
    }
    remember(key, until)
    await Storage.write(["async-routes", key], { until }).catch(() => undefined)
  }
}
