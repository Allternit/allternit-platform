import { Hono } from "hono"
import { describeRoute, validator, resolver } from "@/runtime/server/openapi"
import z from "zod/v4"
import { lazy } from "@/shared/util/lazy"
import { runtimeSessionInfo } from "@/runtime/drivers/local-cli-driver"

/**
 * GET /runtime-session-info/:sessionID
 * What the CLI reported for a Gizzi session's runtime: vendor session id,
 * CLI version, model, plan, cwd. Unknown fields are null.
 */
export const RuntimeSessionInfoRoutes = lazy(() =>
  new Hono().get(
    "/:sessionID",
    describeRoute({
      summary: "Runtime session info",
      description: "Vendor session id, CLI version, model, plan and cwd for a runtime session (null when unknown).",
      operationId: "runtimeSessionInfo.get",
      responses: {
        200: { description: "Session info", content: { "application/json": { schema: resolver(z.any()) } } },
        404: { description: "No CLI turn has run for this session" },
      },
    }),
    validator("param", z.object({ sessionID: z.string().min(1) })),
    (c) => {
      const { sessionID } = c.req.valid("param")
      const info = runtimeSessionInfo(sessionID)
      if (!info) return c.json({ error: "not_found", message: "No runtime session info for this session" }, 404)
      return c.json({
        sessionID,
        runtimeId: info.cli,
        vendorSessionId: info.vendorSessionId,
        version: info.version,
        model: info.model,
        plan: info.plan,
        cwd: info.cwd,
      })
    },
  ),
)
