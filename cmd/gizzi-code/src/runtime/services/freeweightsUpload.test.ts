import { describe, expect, test } from "bun:test"
import { chunk, commitBody, freeweightsKey, parseRepoId, storageLine, uploadCheckpoint, FREEWEIGHTS_ORIGIN } from "./freeweightsUpload"

describe("freeweightsKey", () => {
  test("takes only alt_ keys", () => {
    expect(freeweightsKey({ HF_TOKEN: "hf_abc", ALLTERNIT_API_KEY: "alt_1" } as any)).toBe("alt_1")
    expect(freeweightsKey({ HF_TOKEN: "hf_abc" } as any)).toBeUndefined()
  })
})
describe("parseRepoId", () => {
  test("accepts handle/name, rejects the rest", () => {
    expect(parseRepoId("eoj/tiny-1b")).toEqual({ namespace: "eoj", name: "tiny-1b" })
    expect(() => parseRepoId("tiny")).toThrow()
    expect(() => parseRepoId("a/b/c")).toThrow()
  })
})
describe("commitBody", () => {
  test("header first, one line per op, lfs carries oid and size", () => {
    const lines = commitBody("s", undefined, [
      { kind: "file", path: "README.md", base64: "aGk=" },
      { kind: "lfs", path: "w.gguf", oid: "ab", size: 5 },
    ]).trim().split("\n").map((l) => JSON.parse(l))
    expect(lines[0].key).toBe("header")
    expect(lines[1].value.encoding).toBe("base64")
    expect(lines[2]).toEqual({ key: "lfsFile", value: { path: "w.gguf", algo: "sha256", oid: "ab", size: 5 } })
  })
})
describe("chunk", () => {
  test("splits by the limit and never loops on a bad one", () => {
    expect(chunk([1, 2, 3, 4, 5], 2)).toEqual([[1, 2], [3, 4], [5]])
    expect(chunk([1, 2], 0)).toEqual([[1], [2]])
  })
})
describe("storageLine", () => {
  test("renders used and cap, flags paused, hides when unknown", () => {
    expect(storageLine({ user_cap_bytes: 5e8, used_bytes: 1e8 })).toBe("Freeweights storage: 100 MB of 500 MB")
    expect(storageLine({ user_cap_bytes: 5e8, open: false })).toContain("paused")
    expect(storageLine(undefined)).toBeUndefined()
  })
})

describe("uploadCheckpoint", () => {
  test("refreshing a signed URL keeps the checkpoint, changing content or reservation resets it", () => {
    const base = FREEWEIGHTS_ORIGIN + "/api/fw/v1/lfs/up_ABC123/complete"
    const id = "a".repeat(64)
    const name = uploadCheckpoint(base + "?sig=first", id, 123, 10)
    expect(uploadCheckpoint(base + "?sig=second", id, 123, 10)).toBe(name)
    expect(uploadCheckpoint(base, "b".repeat(64), 123, 10)).not.toBe(name)
    expect(uploadCheckpoint(base, id, 123, 20)).not.toBe(name)
    expect(uploadCheckpoint(base.replace("up_ABC123", "up_ABC124"), id, 123, 10)).not.toBe(name)
    expect(() => uploadCheckpoint("https://example.invalid/api/fw/v1/lfs/up_ABC123/complete", id, 123, 10)).toThrow()
  })
})
