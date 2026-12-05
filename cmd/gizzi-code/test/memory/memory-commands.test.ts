import { describe, expect, test } from "bun:test"
import { PlatformApiError } from "../../src/runtime/bots/platform-api"
import {
  NO_ENGINE_LINE,
  SIGNED_OUT_LINE,
  parseRef,
  runMemoryVerb,
  splitArgs,
  type MemoryApi,
  type UndoSlot,
} from "../../src/runtime/memory/commands"
import { PlatformSignedOutError } from "../../src/runtime/bots/platform-api"

// Fake engine: records calls, answers from a route table. No network.
function fake(routes: Record<string, (body: any) => any>) {
  const calls: { method: string; path: string; body?: any }[] = []
  const api: MemoryApi = {
    async request(method, path, body) {
      calls.push({ method, path, body })
      const h = routes[`${method} ${path}`]
      if (!h) throw new PlatformApiError(404, "not found")
      return h(body)
    },
  }
  return { api, calls }
}
function slot(): UndoSlot & { token?: string } {
  const s: any = { token: undefined, get: async () => s.token, set: async (t: any) => void (s.token = t) }
  return s
}

describe("arg parsing", () => {
  test("quotes keep spaces", () => {
    expect(splitArgs('ask "I moved to Austin" now')).toEqual(["ask", "I moved to Austin", "now"])
    expect(splitArgs("edit drive:a1 'new text here'")).toEqual(["edit", "drive:a1", "new text here"])
  })
  test("refs", () => {
    expect(parseRef("drive:abc")).toEqual({ store: "drive", id: "abc" })
    expect(parseRef("facts:f:1")).toEqual({ store: "facts", id: "f:1" })
    expect(parseRef("plain")).toEqual({ id: "plain" })
  })
  test("unknown verb is not ours", async () => {
    expect(await runMemoryVerb("search tea", fake({}).api, slot())).toBeUndefined()
  })
})

describe("summary", () => {
  const body = { overview: "Likes tea.", sections: [{ title: "Food", body: "Tea daily." }], updated_at: "2026-12-05", stale: true, entry_count: 3 }
  test("prints the summary and flags stale", async () => {
    const { api } = fake({ "GET /api/v1/memory/summary": () => body })
    const out = (await runMemoryVerb("summary", api, slot()))!
    expect(out).toContain("# Overview")
    expect(out).toContain("## Food")
    expect(out).toContain("3 memories")
    expect(out).toContain("--regenerate")
  })
  test("--regenerate posts", async () => {
    const { api, calls } = fake({ "POST /api/v1/memory/summary/regenerate": () => ({ ...body, stale: false }) })
    const out = (await runMemoryVerb("summary --regenerate", api, slot()))!
    expect(calls[0]!.method).toBe("POST")
    expect(out).not.toContain("changed since")
  })
  test("empty summary", async () => {
    const { api } = fake({ "GET /api/v1/memory/summary": () => ({ overview: "", sections: [] }) })
    expect(await runMemoryVerb("summary", api, slot())).toContain("No summary yet")
  })
})

describe("ask and undo", () => {
  test("prints Changed N + list, stores the token, undo uses it", async () => {
    const { api, calls } = fake({
      "POST /api/v1/memory/summary/ask": () => ({
        undo_token: "tok1",
        changes: [
          { op: "add", id: "n1", text: "Lives in Austin" },
          { op: "edit", id: "e1", text: "Likes green tea", before: "Likes tea" },
          { op: "forget", id: "f1", before: "Lives in Dallas" },
        ],
      }),
      "POST /api/v1/memory/summary/undo": (b) => ({ restored: b.undo_token === "tok1" ? 3 : 0 }),
    })
    const undo = slot()
    const out = (await runMemoryVerb('ask "I moved to Austin"', api, undo))!
    expect(calls[0]!.body).toEqual({ text: "I moved to Austin" })
    expect(out.split("\n")[0]).toBe("Changed 3")
    expect(out).toContain("+ Lives in Austin")
    expect(out).toContain("~ Likes tea -> Likes green tea")
    expect(out).toContain("- Lives in Dallas")
    expect(undo.token).toBe("tok1")
    expect(await runMemoryVerb("undo", api, undo)).toBe("Undone. Restored 3.")
    expect(undo.token).toBeUndefined()
  })
  test("no changes: Changed 0, no token kept", async () => {
    const { api } = fake({ "POST /api/v1/memory/summary/ask": () => ({ changes: [], undo_token: "t" }) })
    const undo = slot()
    expect(await runMemoryVerb('ask "nothing"', api, undo)).toBe("Changed 0")
    expect(undo.token).toBeUndefined()
  })
  test("undo with no token or an expired one", async () => {
    const { api } = fake({ "POST /api/v1/memory/summary/undo": () => { throw new PlatformApiError(404, "undo_expired") } })
    const undo = slot()
    expect(await runMemoryVerb("undo", api, undo)).toContain("Nothing to undo")
    undo.token = "old"
    expect(await runMemoryVerb("undo", api, undo)).toContain("Nothing to undo")
    expect(undo.token).toBeUndefined()
  })
})

describe("list, edit, forget", () => {
  test("list shows refs from /memory/saved", async () => {
    const { api } = fake({
      "GET /api/v1/memory/saved": () => ({ entries: [{ store: "drive", id: "a1", ref: "drive:a1", text: "Likes tea", created_at: "2" }, { store: "facts", id: "f1", ref: "facts:f1", text: "Has a dog", created_at: "1" }] }),
      "GET /api/v1/twin/memory": () => ({ memory: [] }),
    })
    const out = (await runMemoryVerb("list", api, slot()))!
    expect(out).toContain("REF")
    expect(out).toContain("drive:a1")
    expect(out).toContain("facts:f1")
  })
  test("edit routes by store", async () => {
    const { api, calls } = fake({
      "PATCH /api/v1/memory/drive/entries/a1": () => ({}),
      "PATCH /api/v1/cowork/memory/b1": () => undefined,
      "PATCH /api/v1/memory/v2/facts/f1": () => ({ id: "f2" }),
    })
    expect(await runMemoryVerb('edit drive:a1 "Likes coffee"', api, slot())).toBe("Updated drive:a1.")
    expect(calls[0]!.body).toEqual({ text: "Likes coffee" })
    expect(await runMemoryVerb('edit bot:b1 "x"', api, slot())).toBe("Updated bot:b1.")
    expect(await runMemoryVerb('edit facts:f1 "y"', api, slot())).toBe("Updated facts:f1. New ref: facts:f2")
  })
  test("forget routes by store; missing ref is one plain line", async () => {
    const { api, calls } = fake({ "DELETE /api/v1/memory/drive/entries/a1": () => ({ forgotten: true }) })
    expect(await runMemoryVerb("forget drive:a1", api, slot())).toBe("Forgot drive:a1.")
    expect(calls[0]!.method).toBe("DELETE")
    expect(await runMemoryVerb("forget drive:zzz", api, slot())).toContain("No memory with ref drive:zzz")
  })
  test("bare id falls through the stores", async () => {
    const { api, calls } = fake({ "DELETE /api/v1/memory/v2/facts/f9": () => undefined })
    expect(await runMemoryVerb("forget f9", api, slot())).toBe("Forgot facts:f9.")
    expect(calls.map((c) => c.path.split("/")[3])).toEqual(["memory", "twin", "memory"])
  })
  test("usage lines when args are missing", async () => {
    const f = fake({})
    expect(await runMemoryVerb("edit drive:a1", f.api, slot())).toContain("Usage")
    expect(await runMemoryVerb("forget", f.api, slot())).toContain("Usage")
    expect(await runMemoryVerb("ask", f.api, slot())).toContain("Say what to change")
  })
})

describe("failures are one plain line", () => {
  test("signed out", async () => {
    const api: MemoryApi = { request: async () => { throw new PlatformSignedOutError() } }
    expect(await runMemoryVerb("summary", api, slot())).toBe(SIGNED_OUT_LINE)
  })
  test("no engine (503)", async () => {
    const api: MemoryApi = { request: async () => { throw new PlatformApiError(503, "no_engine") } }
    expect(await runMemoryVerb('ask "x"', api, slot())).toBe(NO_ENGINE_LINE)
    expect(await runMemoryVerb("summary --regenerate", api, slot())).toBe(NO_ENGINE_LINE)
  })
  test("404 on summary = older runtime", async () => {
    expect(await runMemoryVerb("summary", fake({}).api, slot())).toContain("no memory summary yet")
  })
})
