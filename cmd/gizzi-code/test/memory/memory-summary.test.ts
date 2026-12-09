import { afterEach, beforeEach, describe, expect, test } from "bun:test"
import fs from "fs/promises"
import os from "os"
import path from "path"
import { MemoryRoutes } from "../../src/runtime/server/routes/memory"
import { MemoryDrive } from "../../src/runtime/memory/drive/drive"
import { MemorySummary } from "../../src/runtime/memory/summary"
import { resetDriveAccountCache } from "../../src/runtime/memory/drive/paths"
import { Instance } from "../../src/runtime/context/project/instance"
import { tmpdir } from "../fixture/fixture"

// Fake model: no network. It answers the summary prompt and the ask prompt.
describe("memory summary", () => {
  let driveRoot = ""
  beforeEach(async () => {
    driveRoot = await fs.mkdtemp(path.join(os.tmpdir(), "gizzi-ms-"))
    process.env.GIZZI_MEMORY_DRIVE_ROOT = driveRoot
    delete process.env.ALLTERNIT_API_TOKEN
    resetDriveAccountCache()
    MemoryDrive.resetForTests()
  })
  afterEach(async () => {
    MemorySummary.setModelForTests(undefined)
    delete process.env.GIZZI_MEMORY_DRIVE_ROOT
    MemoryDrive.resetForTests()
    await fs.rm(driveRoot, { recursive: true, force: true })
  })

  const post = (app: ReturnType<typeof MemoryRoutes>, p: string, body: unknown) =>
    app.request(p, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) })

  test("regenerate parses sections, stale flips when an entry changes, no_engine is clear", async () => {
    await using project = await tmpdir()
    await Instance.provide({
      directory: project.path,
      fn: async () => {
        const app = MemoryRoutes()
        const a = await MemoryDrive.remember({ text: "Prefers tabs", type: "user", projectDir: project.path })
        await MemoryDrive.remember({ text: "Works in Minneapolis", type: "user", projectDir: project.path })

        // No model: plain error, nothing written.
        MemorySummary.setModelForTests(async () => {
          throw new Error("no provider")
        })
        const none = await post(app, "/summary/regenerate", { scope: "user" })
        expect(none.status).toBe(503)
        expect(await none.json()).toEqual({ error: "no_engine" })

        MemorySummary.setModelForTests(async () =>
          JSON.stringify({ overview: "Likes tabs.\n- a bullet", sections: [{ title: "Style", body: "Prefers tabs." }, { title: "Place", body: "Minneapolis." }] }),
        )
        const before = await (await app.request("/summary?scope=user")).json()
        expect(before.stale).toBe(true)
        expect(before.entry_count).toBe(2)

        const made = await (await post(app, "/summary/regenerate", { scope: "user" })).json()
        expect(made.sections.map((s: any) => s.title)).toEqual(["Style", "Place"])
        expect(made.overview).toContain("Likes tabs.")
        expect(made.stale).toBe(false)
        expect(made.updated_at).toBeTruthy()

        await MemoryDrive.remember({ text: "Prefers spaces", id: a.entry.id, type: "user", projectDir: project.path })
        expect((await (await app.request("/summary?scope=user")).json()).stale).toBe(true)
      },
    })
  })

  test("ask applies ops on existing ids only, then undo restores the prior entries", async () => {
    await using project = await tmpdir()
    await Instance.provide({
      directory: project.path,
      fn: async () => {
        const app = MemoryRoutes()
        const a = await MemoryDrive.remember({ text: "Prefers tabs", type: "user", projectDir: project.path })
        const b = await MemoryDrive.remember({ text: "Owns a cat", type: "user", projectDir: project.path })
        MemorySummary.setModelForTests(async (system) =>
          system.startsWith("You change")
            ? JSON.stringify({
                ops: [
                  { op: "edit", id: a.entry.id, text: "Prefers spaces" },
                  { op: "forget", id: b.entry.id },
                  { op: "forget", id: "entry-invented" },
                  { op: "add", text: "Likes tea" },
                ],
              })
            : JSON.stringify({ overview: "Summary.", sections: [{ title: "All", body: "Stuff." }] }),
        )
        const res = await (await post(app, "/summary/ask", { scope: "user", text: "tabs are now spaces, forget the cat, add tea" })).json()
        expect(res.changes.map((c: any) => c.op)).toEqual(["edit", "forget", "add"])
        expect(res.undo_token).toBeTruthy()
        const read = async () => {
          const rows: string[] = []
          for (const t of (await MemoryDrive.listTopics()).topics)
            for (const e of (await MemoryDrive.listEntries("personal", t.path)).entries) rows.push(e.text)
          return rows.sort()
        }
        expect(await read()).toEqual(["Likes tea", "Prefers spaces"])

        const undone = await post(app, "/summary/undo", { undo_token: res.undo_token })
        expect(undone.status).toBe(200)
        expect(await read()).toEqual(["Owns a cat", "Prefers tabs"])
        expect((await post(app, "/summary/undo", { undo_token: res.undo_token })).status).toBe(404)
      },
    })
  })
})
