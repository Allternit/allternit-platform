import { afterEach, beforeEach, describe, expect, test } from "bun:test"
import fs from "fs/promises"
import os from "os"
import path from "path"
import { MemoryRoutes } from "../../src/runtime/server/routes/memory"
import { MemoryService } from "../../src/runtime/memory/memory-service"
import { MemoryDrive } from "../../src/runtime/memory/drive/drive"
import { localDriveCheckoutPath, resetDriveAccountCache } from "../../src/runtime/memory/drive/paths"
import { Instance } from "../../src/runtime/context/project/instance"
import { tmpdir } from "../fixture/fixture"

// Regressions (12-05 memory update fix):
// - PUT /memory/:filename ignored :filename and appended a new legacy-<name>
//   bullet, so "edit" added a second memory instead of changing the first.
// - DELETE /memory/:filename (MemoryService.remove) deleted the whole topic
//   file, so deleting one memory took every memory in that topic with it.
describe("memory routes edit and delete ONE memory", () => {
  let driveRoot = ""
  beforeEach(async () => {
    driveRoot = await fs.mkdtemp(path.join(os.tmpdir(), "gizzi-mr-"))
    process.env.GIZZI_MEMORY_DRIVE_ROOT = driveRoot
    delete process.env.ALLTERNIT_API_TOKEN
    resetDriveAccountCache()
    MemoryDrive.resetForTests()
  })
  afterEach(async () => {
    delete process.env.GIZZI_MEMORY_DRIVE_ROOT
    MemoryDrive.resetForTests()
    await fs.rm(driveRoot, { recursive: true, force: true })
  })

  const put = (app: ReturnType<typeof MemoryRoutes>, name: string, description: string, body: string) =>
    app.request(`/${encodeURIComponent(name)}`, {
      method: "PUT",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ name: "anything", description, type: "user", body }),
    })

  test("PUT updates the named entry in place and 404s for an unknown one", async () => {
    await using project = await tmpdir()
    await Instance.provide({
      directory: project.path,
      fn: async () => {
        const app = MemoryRoutes()
        const first = await MemoryDrive.remember({ text: "Prefers tabs", type: "user", projectDir: project.path })
        const id = first.entry.id

        const res = await put(app, id, "Prefers spaces", "")
        expect(res.status).toBe(200)
        const file = await fs.readFile(path.join(localDriveCheckoutPath(), first.path), "utf8")
        expect(file).toContain("Prefers spaces")
        expect(file).not.toContain("Prefers tabs")
        expect(file.match(new RegExp(`id: ${id}`, "g"))?.length).toBe(1)
        expect(file).not.toContain("legacy-anything")

        const missing = await put(app, "entry-does-not-exist", "x", "")
        expect(missing.status).toBe(404)
        expect(await fs.readFile(path.join(localDriveCheckoutPath(), first.path), "utf8")).not.toContain("legacy-anything")
      },
    })
  })

  test("DELETE removes one entry and leaves the rest of its topic; topics go only via /topic/", async () => {
    await using project = await tmpdir()
    await Instance.provide({
      directory: project.path,
      fn: async () => {
        const app = MemoryRoutes()
        const a = await MemoryDrive.remember({ text: "Lives in Minneapolis", type: "user", topic: "user", projectDir: project.path })
        const b = await MemoryDrive.remember({ text: "Works on Allternit", type: "user", topic: "user", projectDir: project.path })
        expect(a.path).toBe(b.path)

        const res = await app.request(`/${a.entry.id}`, { method: "DELETE" })
        expect(res.status).toBe(200)
        const left = await fs.readFile(path.join(localDriveCheckoutPath(), b.path), "utf8")
        expect(left).not.toContain("Lives in Minneapolis")
        expect(left).toContain("Works on Allternit")

        // A topic filename on the one-memory route is not a whole-topic delete.
        expect((await app.request(`/${b.path}`, { method: "DELETE" })).status).toBe(404)
        expect(await MemoryService.get(b.path)).not.toBeNull()

        expect((await app.request(`/topic/${b.path}`, { method: "DELETE" })).status).toBe(200)
        expect(await MemoryService.get(b.path)).toBeNull()
      },
    })
  })
})
