import { expect, test } from "bun:test"
import { readFreeweightsPages } from "./freeweightsCatalog"

test("relative cursors retain the search and later pins", async () => {
  const calls: string[] = []
  const rows = await readFreeweightsPages("lab/one", async (url) => {
    calls.push(url.href)
    if (!url.searchParams.has("cursor")) {
      return Response.json([{ id: "lab/one-small" }], { headers: { link: '</api/models?cursor=1>; rel="next"' } })
    }
    return Response.json([{ id: "lab/one", sha: "a".repeat(40) }])
  })
  expect(calls.length).toBe(2)
  expect(new URL(calls[1]!).searchParams.get("search")).toBe("lab/one")
  expect(rows.map((r) => r.id)).toEqual(["lab/one-small", "lab/one"])
})

test("an incomplete catalog fails without returning the first page", async () => {
  for (const url of ["/api/models?cursor=0", "https://example.invalid/api/models?cursor=1", "/api/models?cursor=2"]) {
    await expect(readFreeweightsPages("", async () =>
      Response.json([{ id: "lab/test" }], { headers: { link: `<${url}>; rel="next"` } })
    )).rejects.toThrow()
  }
  await expect(readFreeweightsPages("", async (url) => url.searchParams.has("cursor")
    ? new Response(null, { status: 503 })
    : Response.json([{ id: "lab/test" }], { headers: { link: '</api/models?cursor=1>; rel="next"' } })
  )).rejects.toThrow()
})
