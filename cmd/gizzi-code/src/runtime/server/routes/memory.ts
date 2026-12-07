import { Hono } from "hono"
import { validator } from "@/runtime/server/openapi"
import z from "zod/v4"
import { MemoryService } from "@/runtime/memory/memory-service"
import { FeedbackNotes } from "@/runtime/primitives/feedback-notes"
import { errors } from "@/runtime/server/error"
import { BadScopeError, MemorySummary, NoEngineError } from "@/runtime/memory/summary"

const scopeSchema = z.object({ scope: z.string().optional() })

/** Map summary failures to plain JSON: no model reachable is {error: "no_engine"}. */
async function summaryReply(c: any, run: () => Promise<unknown>) {
  try {
    return c.json(await run())
  } catch (error) {
    if (error instanceof NoEngineError) return c.json({ error: "no_engine" }, 503)
    if (error instanceof BadScopeError) return c.json({ error: "bad_scope", message: error.message }, 400)
    return c.json({ error: "summary_failed", message: error instanceof Error ? error.message : String(error) }, 500)
  }
}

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

    // GET /memory/summary?scope=user|bot:<id> — the saved Overview + sections
    .get("/summary", validator("query", scopeSchema), (c) => summaryReply(c, () => MemorySummary.get(c.req.valid("query").scope)))

    // POST /memory/summary/regenerate {scope} — rewrite SUMMARY.md from the entries (spends model tokens)
    .post("/summary/regenerate", validator("json", scopeSchema), (c) =>
      summaryReply(c, () => MemorySummary.regenerate(c.req.valid("json").scope)),
    )

    // POST /memory/summary/ask {scope, text} — model proposes ops over existing ids; applied, summary rebuilt
    .post("/summary/ask", validator("json", scopeSchema.extend({ text: z.string().min(1).max(2000) })), (c) => {
      const b = c.req.valid("json")
      return summaryReply(c, async () => {
        const r = await MemorySummary.ask(b.scope, b.text)
        return { changes: r.changes, undo_token: r.undo_token }
      })
    })

    // POST /memory/summary/undo {undo_token} — restore what an ask changed (15 minutes)
    .post("/summary/undo", validator("json", z.object({ undo_token: z.string().min(1) })), async (c) => {
      const r = await MemorySummary.undo(c.req.valid("json").undo_token).catch((e) => e)
      if (r instanceof Error) return summaryReply(c, async () => { throw r })
      if (!r) return c.json({ error: "undo_expired" }, 404)
      return c.json({ restored: r.restored })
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
