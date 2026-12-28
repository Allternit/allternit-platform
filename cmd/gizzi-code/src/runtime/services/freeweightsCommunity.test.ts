import { expect, test } from "bun:test"
import { freeweightsCommunity } from "./freeweightsCommunity"

test("public lists never read a key", async () => {
  await freeweightsCommunity("likers", "lab/data", {
    dataset: true, offset: 100, key: () => { throw new Error("unexpected key read") },
    request: async (url, init) => {
      expect(url.endsWith("/api/datasets/lab/data/likers?offset=100")).toBe(true)
      expect(new Headers(init.headers).has("Authorization")).toBe(false)
      return Response.json([])
    },
  })
})

test("organization unfollow uses authenticated DELETE and refuses redirects", async () => {
  await freeweightsCommunity("unfollow", "lab", {
    org: true, key: () => "alt_fixture",
    request: async (url, init) => {
      expect(url.endsWith("/api/fw/v1/follows")).toBe(true)
      expect(init.method).toBe("DELETE")
      expect(init.redirect).toBe("error")
      expect(new Headers(init.headers).get("Authorization")).toBe("Bearer alt_fixture")
      expect(JSON.parse(String(init.body))).toEqual({ target: { type: "org", name: "lab" } })
      return Response.json({ following: false })
    },
  })
})

test("path traversal and absent account keys fail before fetch", async () => {
  const options = { key: () => undefined, request: async () => { throw new Error("unexpected network") } }
  await expect(freeweightsCommunity("like", "lab/..", options)).rejects.toThrow("Invalid repository")
  await expect(freeweightsCommunity("follow", "lab", options)).rejects.toThrow("FREEWEIGHTS_TOKEN")
})
