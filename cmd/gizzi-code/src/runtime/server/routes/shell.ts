import { Hono } from "hono"
import { validator } from "@/runtime/server/openapi"
import { PROTECTED, SHELL_SCHEMA_ID, SHELL_SCHEMA_VERSION, ShellBridge, ShellResult } from "@/runtime/tools/builtins/shell"
import type { ShellCommandV1 } from "@/runtime/tools/builtins/shell"
import z from "zod/v4"
import { lazy } from "@/shared/util/lazy"

/**
 * Desktop-only shell request (AllternitOS step 157): the OS boot shell (a local service, not a
 * session agent) asks the app to open a view or focus a window. Only the two layout actions that
 * name a view or window are accepted; start_run / stop_run / install_app / fork_app / arrange /
 * close, free-form `params`, tasks and app sources are refused. The ShellCommandV1 is built here
 * from the two ids, so nothing else the caller sent reaches the app. The protected screens
 * (approval, login, evidence, emergency stop) are refused as in the shell tool. allternit-api
 * enforces the same list again (os_host/shell_request.rs).
 */
export const DESKTOP_SHELL_ACTIONS = ["open", "focus"] as const
export const OS_SHELL_SESSION = "os-shell"
const ID = /^[A-Za-z0-9][A-Za-z0-9_.:-]{0,63}$/

export const DesktopShellRequest = z.object({
  action: z.enum(DESKTOP_SHELL_ACTIONS),
  view_id: z.string().optional(),
  instance_id: z.string().optional(),
})

/** The command to run, or the refusal. Pure: the route test calls it directly. */
export function desktopShellCommand(
  body: unknown,
  commandID: string,
): { ok: true; command: ShellCommandV1 } | { ok: false; error: "bad_request" | "forbidden" } {
  const parsed = DesktopShellRequest.safeParse(body)
  if (!parsed.success) return { ok: false, error: "bad_request" }
  const { action, view_id, instance_id } = parsed.data
  const base = { schema_id: SHELL_SCHEMA_ID, schema_version: SHELL_SCHEMA_VERSION, command_id: commandID } as const
  if (action === "open") {
    if (!view_id) return { ok: false, error: "bad_request" }
    if (PROTECTED.test(view_id)) return { ok: false, error: "forbidden" }
    if (!ID.test(view_id)) return { ok: false, error: "bad_request" }
    return { ok: true, command: { ...base, action, view_id } }
  }
  if (!instance_id || !ID.test(instance_id)) return { ok: false, error: "bad_request" }
  return { ok: true, command: { ...base, action, instance_id } }
}

/**
 * The app answers a `shell` tool request (ShellBridge, AllternitOS step 13):
 * the ShellCommandV1 result or a ShellStateV1. Same shape as PaneBrowserRoutes.
 * A body that is not a contract result still settles the request as
 * `bad_request`, so the tool does not wait out its 30 s timeout.
 */
export const ShellRoutes = lazy(() =>
  new Hono()
    .post("/request", async (c) => {
      const commandID = `os-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`
      const built = desktopShellCommand(await c.req.json().catch(() => undefined), commandID)
      if (built.ok === false) return c.json({ ok: false, error: built.error }, built.error === "forbidden" ? 403 : 400)
      const result = await ShellBridge.request({ sessionID: OS_SHELL_SESSION, kind: "command", command: built.command })
      const ok = (result as { ok?: unknown }).ok === true
      // no_app (nobody answered within ShellBridge.TIMEOUT_MS) is a 504; an app refusal is a 422.
      const status = ok ? 200 : (result as { error?: string }).error === "no_app" ? 504 : 422
      return c.json({ command_id: commandID, result }, status)
    })
    .post(
    "/:requestID/reply",
    validator("param", z.object({ requestID: z.string() })),
    async (c) => {
      const { requestID } = c.req.valid("param")
      const body = await c.req.json().catch(() => undefined)
      const parsed = ShellResult.safeParse(body)
      const result: ShellResult = parsed.success ? parsed.data : { ok: false, error: "bad_request" }
      const found = await ShellBridge.reply({ requestID, result })
      if (!found) return c.json({ error: "Unknown request" }, 404)
      return parsed.success ? c.json(true) : c.json({ error: "Not a ShellCommandV1 result" }, 400)
    },
  ),
)
