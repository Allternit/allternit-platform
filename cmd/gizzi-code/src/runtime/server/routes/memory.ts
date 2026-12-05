import { Hono } from "hono"
import { validator } from "@/runtime/server/openapi"
import z from "zod/v4"
import { MemoryService } from "@/runtime/memory/memory-service"
import { FeedbackNotes } from "@/runtime/primitives/feedback-notes"
import { errors } from "@/runtime/server/error"

export function MemoryRoutes() {
  return new Hono()
    // GET /memory/feedback-notes — local feedback notes (device only), newest first
    .get("/feedback-notes", async (c) => c.json(await FeedbackNotes.list()))

    // DELETE /memory/feedback-notes/:id — delete one local feedback note
    .delete("/feedback-notes/:id", async (c) => {
      const ok = await FeedbackNotes.remove(c.req.param("id"))
      if (!ok) return c.json({ name: "NotFound", message: "Note not found", data: {} }, 404)
      return c.json(true)
    })

    // GET /memory — list all memory entries
    .get("/", async (c) => {
      const entries = await MemoryService.list()
      return c.json(
        entries.map((e) => ({
          filename: e.filename,
          name: e.name,
          description: e.description,
          type: e.type,
          filepath: e.filepath,
        })),
      )
    })

    // GET /memory/search?q=<query> — search memories
    .get("/search", validator("query", z.object({ q: z.string().optional() })), async (c) => {
      const { q } = c.req.valid("query")
      const entries = q ? await MemoryService.search(q) : await MemoryService.list()
      return c.json(entries)
    })

    // GET /memory/:filename — read a specific memory
    .get("/:filename", async (c) => {
      const { filename } = c.req.param()
      const entry = await MemoryService.get(filename.endsWith(".md") ? filename : filename + ".md")
      if (!entry) return c.json({ name: "NotFound", message: `Memory not found: ${filename}`, data: {} }, 404)
      return c.json(entry)
    })

    // DELETE /memory/topic/:path — delete a whole topic file and every memory
    // in it. Separate and explicit so deleting one memory never takes a topic.
    .delete("/topic/:path{.+}", async (c) => {
      const rel = c.req.param("path")
      const ok = await MemoryService.removeTopic(rel)
      if (!ok) return c.json({ name: "NotFound", message: `Memory topic not found: ${rel}`, data: {} }, 404)
      return c.json(true)
    })

    // PUT /memory/:filename — update the named memory (entry id, legacy name,
    // or topic file) in place. Never creates one: 404 when it does not exist.
    .put(
      "/:filename",
      validator(
        "json",
        z.object({
          name: z.string(),
          description: z.string(),
          type: z.enum(["user", "feedback", "project", "reference"]),
          body: z.string(),
        }),
      ),
      async (c) => {
        const { filename } = c.req.param()
        const body = c.req.valid("json")
        const entry = await MemoryService.update(
          filename,
          { name: body.name, description: body.description, type: body.type },
          body.body,
        )
        if (!entry) return c.json({ name: "NotFound", message: `Memory not found: ${filename}`, data: {} }, 404)
        return c.json(entry)
      },
    )

    // DELETE /memory/:filename — forget ONE memory (entry id or legacy name).
    // A whole topic is deleted only through DELETE /memory/topic/:path.
    .delete("/:filename", async (c) => {
      const { filename } = c.req.param()
      const ok = await MemoryService.remove(filename)
      if (!ok) return c.json({ name: "NotFound", message: `Memory not found: ${filename}`, data: {} }, 404)
      return c.json(true)
    })
}
