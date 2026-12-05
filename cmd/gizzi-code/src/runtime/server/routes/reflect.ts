import { Hono } from "hono"
import { BadPeriodError, NoEngineError, Reflect } from "@/runtime/reflect/reflect"

/** Engine side of allternit-api /api/v1/reflect (contract: surfaces/docs/api/reflect.mdx). */
export function ReflectRoutes() {
  const fail = (c: any, error: unknown) => {
    if (error instanceof BadPeriodError) return c.json({ error: "bad_period", message: error.message }, 400)
    if (error instanceof NoEngineError) return c.json({ error: "no_engine" }, 503)
    return c.json({ error: "reflect_failed", message: error instanceof Error ? error.message : "Reflect failed." }, 500)
  }
  return new Hono()
    // GET /reflect?period=30d — latest stored reflection for the period, or null
    .get("/", async (c) => {
      try {
        return c.json({ reflection: await Reflect.latest(c.req.query("period")) })
      } catch (error) {
        return fail(c, error)
      }
    })
    // POST /reflect/generate — write a new reflection (spends model tokens)
    .post("/generate", async (c) => {
      try {
        const body = await c.req.json().catch(() => ({}))
        return c.json({ reflection: await Reflect.generate(body) })
      } catch (error) {
        return fail(c, error)
      }
    })
    // DELETE /reflect — remove every stored reflection
    .delete("/", async (c) => {
      try {
        return c.json({ deleted: await Reflect.remove() })
      } catch (error) {
        return fail(c, error)
      }
    })
}
