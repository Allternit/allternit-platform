import { Guidance } from "@/runtime/session/guidance"
let baseURL: string | undefined
let workerFetch: typeof fetch | undefined
export function configureGuidanceClient(url: string | undefined, fetcher: typeof fetch) {
  baseURL = url
  workerFetch = fetcher
}
export async function sessionGuidance(sessionID: string, mode?: Guidance.Mode): Promise<Guidance.State> {
  if (!baseURL || !workerFetch) throw new Error("native session transport unavailable")
  if (!sessionID.startsWith("ses_")) throw new Error("This Ink conversation uses its own loop. Start a native session with gizzi run --guidance; no native profile was changed.")
  const url = new URL(`session/${encodeURIComponent(sessionID)}/guidance`, baseURL.replace(/\/?$/, "/"))
  url.searchParams.set("directory", process.cwd())
  const response = await workerFetch(url, mode ? { method: "PATCH", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ mode }) } : undefined)
  if (!response.ok) throw new Error(`native Guidance unavailable (HTTP ${response.status}): ${await response.text()}`)
  return Guidance.State.parse(await response.json())
}
