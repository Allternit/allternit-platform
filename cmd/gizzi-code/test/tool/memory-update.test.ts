import { afterAll, afterEach, beforeEach, describe, expect, test } from "bun:test"
import { mkdtemp, readFile, rm } from "fs/promises"
import os from "os"
import path from "path"
import { MemoryDrive } from "../../src/runtime/memory/drive/drive"
import { localDriveCheckoutPath, resetDriveAccountCache } from "../../src/runtime/memory/drive/paths"
import { MemoryUpdateTool } from "../../src/runtime/tools/builtins/memory-update"

const roots: string[] = []
afterAll(async () => {
  for (const r of roots) await rm(r, { recursive: true, force: true })
})

const ctx = (sessionID = "ses_update") =>
  ({
    sessionID,
    messageID: "msg_1",
    callID: "call_1",
    agent: "build",
    abort: AbortSignal.any([]),
    messages: [],
    metadata: () => {},
    ask: async () => {},
  }) as any

const realFetch = globalThis.fetch

beforeEach(async () => {
  const root = await mkdtemp(path.join(os.tmpdir(), "gizzi-memory-update-"))
  roots.push(root)
  process.env.GIZZI_MEMORY_DRIVE_ROOT = path.join(root, "drives")
  process.env.GIZZI_MEMORY_KERNEL = "0"
  delete process.env.ALLTERNIT_API_TOKEN
  resetDriveAccountCache()
  MemoryDrive.resetForTests()
})

afterEach(() => {
  globalThis.fetch = realFetch
  delete process.env.GIZZI_MEMORY_DRIVE_ROOT
  delete process.env.GIZZI_MEMORY_KERNEL
  delete process.env.ALLTERNIT_API_TOKEN
  resetDriveAccountCache()
  MemoryDrive.resetForTests()
})

async function seed(text: string, topic = "notes"): Promise<{ id: string; version: string }> {
  const saved = await MemoryDrive.remember({ text, topic, type: "user", sessionId: "ses_seed" })
  return { id: saved.entry.id, version: saved.version! }
}

async function update(args: Record<string, unknown>, sessionID?: string) {
  const tool = await MemoryUpdateTool.init()
  return tool.execute(args as any, ctx(sessionID))
}

const topicFile = (rel: string) => readFile(path.join(localDriveCheckoutPath(), rel), "utf8")

describe("memory_update about the user", () => {
  test("changes one memory in place: same id, no second line, the other memories stay", async () => {
    const tea = await seed("Prefers tea in the morning")
    await seed("Lives in Minneapolis")
    const r = await update({ id: tea.id, text: "Prefers coffee in the morning", if_version: tea.version })
    expect(r.title).toBe("Memory updated")
    expect(r.metadata.version).toBeDefined()
    expect(r.metadata.version).not.toBe(tea.version)
    const notes = await topicFile("notes.md")
    expect(notes).toContain("- Prefers coffee in the morning [")
    expect(notes).not.toContain("Prefers tea")
    expect(notes).toContain("- Lives in Minneapolis [")
    expect(notes.split("Prefers coffee").length - 1).toBe(1)
  })

  test("a type-only change keeps the text (never replaces it with the id)", async () => {
    const m = await seed("Wants answers in Spanish")
    const r = await update({ id: m.id, type: "feedback", if_version: m.version })
    expect(r.metadata.refused).toBeUndefined()
    expect(r.output).toContain("Wants answers in Spanish")
    const notes = await topicFile("notes.md")
    expect(notes).toContain("- Wants answers in Spanish [")
  })

  test("topic moves the memory to another file and keeps its id", async () => {
    const m = await seed("Uses a standing desk")
    const r = await update({ id: m.id, topic: "preferences", if_version: m.version })
    expect(r.metadata.path).toBe("preferences.md")
    expect(await topicFile("preferences.md")).toContain("- Uses a standing desk [")
    expect(await topicFile("notes.md")).not.toContain("Uses a standing desk")
  })

  test("a stale or missing version is refused with the current text and nothing is written", async () => {
    const m = await seed("Prefers short answers")
    const first = await update({ id: m.id, text: "Prefers short answers with examples", if_version: m.version })
    const stale = await update({ id: m.id, text: "Prefers long answers", if_version: m.version })
    expect(stale.metadata.refused).toBe(true)
    expect(stale.metadata.current).toBe("Prefers short answers with examples")
    expect(stale.metadata.version).toBe(first.metadata.version)
    const missing = await update({ id: m.id, text: "Prefers long answers" })
    expect(missing.metadata.refused).toBe(true)
    expect(await topicFile("notes.md")).not.toContain("Prefers long answers")
  })

  test("an unknown id or a topic name is refused and never creates or rewrites anything", async () => {
    await seed("Has two cats")
    const unknown = await update({ id: "entry-nope", text: "Has a dog", if_version: "v" })
    expect(unknown.title).toBe("Memory not found")
    // "notes" names a topic file, not a memory: the tool must not overwrite the file.
    const topic = await update({ id: "notes", text: "Has a dog", if_version: "v" })
    expect(topic.title).toBe("Memory not found")
    const notes = await topicFile("notes.md")
    expect(notes).toContain("- Has two cats [")
    expect(notes).not.toContain("Has a dog")
  })

  test("forget removes that one memory and leaves the rest of its topic", async () => {
    const a = await seed("Allergic to peanuts")
    await seed("Drives a blue car")
    const r = await update({ id: a.id, action: "forget", if_version: a.version })
    expect(r.title).toBe("Memory forgotten")
    const notes = await topicFile("notes.md")
    expect(notes).not.toContain("Allergic to peanuts")
    expect(notes).toContain("- Drives a blue car [")
  })
})

describe("memory_update about: self (a bot's own memory)", () => {
  /** The allternit-api edge: roster, GET /cowork/memory?bot=, PATCH/DELETE /cowork/memory/:id. */
  function fakeApi(caller: { id: string; name: string } | null) {
    const calls: { method: string; url: string; body?: unknown }[] = []
    const rows = [
      { id: "m-own", content: "I answer in short lines", type: "feedback" },
    ]
    globalThis.fetch = (async (input: any, init: any = {}) => {
      const url = String(input)
      const method = (init.method ?? "GET").toUpperCase()
      calls.push({ method, url, body: init.body ? JSON.parse(init.body) : undefined })
      if (url.endsWith("/bot-routing/roster")) {
        return caller
          ? Response.json({ caller, bots: [], text: "" })
          : Response.json({ error: "not a bot chat" }, { status: 404 })
      }
      if (url.includes("/cowork/memory?bot=")) return Response.json({ memories: url.includes("bot=b1") ? rows : [] })
      if (url.includes("/cowork/memory/") && (method === "PATCH" || method === "DELETE")) return new Response(null, { status: 204 })
      return new Response("unexpected", { status: 500 })
    }) as typeof fetch
    return calls
  }

  test("edits the bot's own memory with one PATCH", async () => {
    process.env.ALLTERNIT_API_TOKEN = "test-token"
    const calls = fakeApi({ id: "b1", name: "Scout" })
    const r = await update({ about: "self", id: "m-own", text: "I answer in bullet points" }, "ses_self_1")
    expect(r.title).toBe("Memory updated")
    const patch = calls.find((c) => c.method === "PATCH")
    expect(patch?.url).toContain("/api/v1/cowork/memory/m-own")
    expect(patch?.body).toEqual({ content: "I answer in bullet points" })
  })

  test("an id that is not the bot's own changes nothing and lists the bot's memories", async () => {
    process.env.ALLTERNIT_API_TOKEN = "test-token"
    const calls = fakeApi({ id: "b1", name: "Scout" })
    const r = await update({ about: "self", id: "m-someone-else", text: "x" }, "ses_self_2")
    expect(r.metadata.refused).toBe(true)
    expect(r.output).toContain("I answer in short lines (id: m-own)")
    expect(calls.some((c) => c.method === "PATCH" || c.method === "DELETE")).toBe(false)
  })

  test("outside a bot chat about: self is refused", async () => {
    process.env.ALLTERNIT_API_TOKEN = "test-token"
    const calls = fakeApi(null)
    const r = await update({ about: "self", id: "m-own", text: "x" }, "ses_self_3")
    expect(r.title).toBe("Not a bot")
    expect(calls.some((c) => c.method === "PATCH")).toBe(false)
  })
})
