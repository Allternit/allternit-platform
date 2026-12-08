import { fetchWithPlatformToken, platformApiBase } from "@/runtime/bots/platform-api"
/** Existing authenticated create route is the sole owner-registration path.
 * This never accepts an existing session ID as a membership claim. */
export async function createOwnedCliSession(name?: string, model?: { providerID: string; modelID: string }): Promise<string> {
  const response = await fetchWithPlatformToken(`${platformApiBase()}/api/v1/agent-sessions`, {
    method: "POST", headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ name, origin_surface: "code", model }), signal: AbortSignal.timeout(30_000),
  })
  if (!response?.ok) throw new Error(`Owned CLI session creation unavailable (${response?.status ?? "signed out"}); existing sessions were not changed.`)
  const created = await response.json() as { id?: string }
  if (!created.id) throw new Error("Runtime did not return an owned session ID")
  return created.id
}
