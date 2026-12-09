/** Pinned gateway + account credential. No cloud wake, session-ID claims, or auth metadata. */
import { fetchWithPlatformToken, platformApiBase } from "@/runtime/bots/platform-api"
import { errorFrom, FilesError } from "@/cli/files/drive"
import type { RuntimeCall } from "./client"
export function sessionRuntimeCall(): RuntimeCall {
  const base = platformApiBase()
  return async <T>(method: string, path: string, body?: unknown): Promise<T> => {
    const response = await fetchWithPlatformToken(`${base}/api/v1${path}`, {
      method, headers: { "Content-Type": "application/json" },
      body: body === undefined ? undefined : JSON.stringify(body), signal: AbortSignal.timeout(30_000),
    })
    if (!response) throw new FilesError("unauthorized", 401, "Sign in with gizzi login to use owned-session Drive context.")
    const text = await response.text()
    if (!response.ok) throw errorFrom(response.status, text)
    return (text ? JSON.parse(text) : {}) as T
  }
}
