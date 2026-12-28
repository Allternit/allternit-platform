// Public Freeweights catalog (no token). Used to badge search results.
const URL_ = "https://freeweights.allternit.com/api/models"
const TTL_MS = 5 * 60 * 1000

export interface FreeweightsEntry {
  id: string
  sha?: string
  section?: string
  license?: string
  pipeline_tag?: string
}

let cache: { at: number; entries: FreeweightsEntry[] } | undefined

const PAGE = 1000
let pending: Promise<FreeweightsEntry[]> | undefined

/** Read a complete result, never caching a truncated list as the entire catalog. */
export async function readFreeweightsPages(
  query: string,
  request: (url: URL, init: RequestInit) => Promise<Response> = fetch,
): Promise<FreeweightsEntry[]> {
  const signal = AbortSignal.timeout(15000)
  const url = new URL(URL_)
  url.searchParams.set("limit", String(PAGE))
  if (query) url.searchParams.set("search", query)
  const entries = new Map<string, FreeweightsEntry>()
  for (let page = 0; page < 100; page++) {
    const resp = await request(new URL(url.href), { signal, redirect: "error" })
    if (!resp.ok) throw new Error("Freeweights catalog unavailable")
    const rows = await resp.json()
    if (!Array.isArray(rows) || rows.length > PAGE) throw new Error("Invalid Freeweights page")
    for (const row of rows) {
      if (typeof row?.id !== "string" || !row.id) throw new Error("Invalid Freeweights entry")
      entries.set(row.id.toLowerCase(), row)
    }
    const link = resp.headers.get("link")
    if (!link) return [...entries.values()]
    const target = link.match(/<([^>]+)>\s*;\s*rel="next"/i)?.[1]
    if (!target || !rows.length) throw new Error("Invalid Freeweights continuation")
    const next = new URL(target, url)
    const cursor = next.searchParams.get("cursor")
    const expected = Number(url.searchParams.get("cursor")) + rows.length
    if (next.origin !== url.origin || next.pathname !== url.pathname || cursor !== String(expected)) {
      throw new Error("Unexpected Freeweights cursor")
    }
    // Only the numeric cursor can change the next request.
    url.searchParams.set("cursor", cursor)
  }
  throw new Error("Freeweights page limit exceeded")
}

/** Full reads share one request. A targeted lookup never replaces the badge cache. */
export async function fetchFreeweightsCatalog(query = ""): Promise<FreeweightsEntry[]> {
  const select = () => {
    const entries = cache?.entries ?? []
    return query ? entries.filter((e) => e.id.toLowerCase().includes(query.toLowerCase())) : entries
  }
  if (cache && Date.now() - cache.at < TTL_MS) return select()
  if (query) return readFreeweightsPages(query).catch(select)
  if (!pending) {
    pending = readFreeweightsPages("")
      .then((entries) => {
        cache = { at: Date.now(), entries }
        return entries
      })
      .catch(select)
      .finally(() => { pending = undefined })
  }
  return pending
}

export async function freeweightsIds(): Promise<Set<string>> {
  return new Set((await fetchFreeweightsCatalog()).map((e) => e.id.toLowerCase()))
}
