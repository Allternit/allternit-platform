import http from "node:http"
import fs from "node:fs/promises"
import path from "node:path"
import os from "node:os"
import { randomUUID } from "node:crypto"
import z from "zod/v4"
import type { Tool } from "@/runtime/tools/builtins/tool"
import type { McpScript } from "@/runtime/tools/builtins/mcp-script"
import { Guidance } from "./guidance"
import { SecretRedactor } from "@/shared/util/secret-redactor"
import { VmSession } from "@/runtime/context/vm/vm-session"
import { SessionTrace } from "./trace"

/** Session-scoped catalog over wrapped dispatch; command-scoped transport carries no host/provider credentials. */
export namespace GuidanceShell {
  const Request = z.object({ op: z.enum(["list", "schema", "invoke", "context"]),
    name: z.string().optional(), args: z.record(z.string(), z.unknown()).optional(),
    action: z.enum(["status", "compact", "clear"]).optional() }).strict()
  type Scope = { token: string; entries: McpScript.Entry[]; remote: boolean; sequence: number }
  const scopes = new Map<string, Scope>()
  export function register(sessionID: string, entries: McpScript.Entry[], remote: boolean) {
    const token = randomUUID()
    scopes.set(sessionID, { token, entries, remote, sequence: 0 })
    return { token, description: `Guidance capabilities: use shell command guidance '{"op":"list"}' (JSON argument or stdin), pipe/filter results or call from scripts. Use op schema/invoke with name and args object; op context/action status. Compact/clear and VM/network placement are unsupported without a safe codec/transport.` }
  }
  export function revoke(sessionID: string) { scopes.delete(sessionID) }
  export async function execute(command: string, ctx: Tool.Context): Promise<string | undefined> {
    if (!ctx.extra?.guidanceCapabilityToken || !command.startsWith("guidance {")) return undefined
    return request(JSON.parse(command.slice("guidance ".length)), ctx)
  }
  /** Command-scoped Unix transport. Every request reuses this bash call's real context. */
  export async function transport(ctx: Tool.Context, unsupportedReason?: string) {
    const scope = scopes.get(ctx.sessionID)
    if (!scope || scope.token !== ctx.extra?.guidanceCapabilityToken) throw new Error("Guidance scope unavailable")
    if (scope.remote || VmSession.isEnabled() || VmSession.get(ctx.sessionID) || process.platform === "win32") {
      return undefined
    }
    ctx.abort.throwIfAborted()
    const dir = await fs.mkdtemp(path.join(os.tmpdir(), "gzg-"))
    await fs.chmod(dir, 0o700)
    const socket = path.join(dir, "bridge.sock")
    const token = randomUUID()
    let closed = false
    const server = http.createServer(async (req, res) => {
      res.setHeader("Content-Type", "application/json")
      if (closed || ctx.abort.aborted || scopes.get(ctx.sessionID) !== scope || req.method !== "POST" || req.url !== "/guidance" || req.headers.authorization !== `Bearer ${token}`) {
        res.writeHead(403).end(JSON.stringify({ error: "guidance_scope_revoked" })); return
      }
      try {
        const chunks: Buffer[] = []
        let size = 0
        for await (const chunk of req) {
          size += chunk.length
          if (size > 1024 * 1024) throw new Error("Guidance request exceeds 1 MiB")
          chunks.push(Buffer.from(chunk))
        }
        const result = await request(JSON.parse(Buffer.concat(chunks).toString("utf8")), ctx)
        res.end(result)
      } catch (error) {
        res.writeHead(400).end(JSON.stringify({ error: SecretRedactor.deep(error instanceof Error ? error.message : String(error)) }))
      }
    })
    server.requestTimeout = 30_000
    const dispose = async () => {
      if (closed) return
      closed = true
      ctx.abort.removeEventListener("abort", onAbort)
      server.closeAllConnections()
      await new Promise<void>((resolve) => server.close(() => resolve()))
      await fs.rm(dir, { recursive: true, force: true })
    }
    const onAbort = () => { void dispose() }
    try {
      if (unsupportedReason) {
        await fs.writeFile(path.join(dir, "guidance"), `#!/bin/sh
echo '{"status":"unsupported","reason":"capability_frontend_sandbox_placement_unsupported"}'
`, { mode: 0o700 })
        return { env: { ALLTERNIT_GUIDANCE_SOCKET: "", ALLTERNIT_GUIDANCE_TOKEN: "", ALLTERNIT_GUIDANCE_BIN: dir }, dispose }
      }
      await fs.writeFile(path.join(dir, "guidance"), `#!/bin/sh
if [ "$#" -gt 0 ]; then
  exec curl --silent --show-error --fail-with-body --unix-socket "$ALLTERNIT_GUIDANCE_SOCKET" -H "Authorization: Bearer $ALLTERNIT_GUIDANCE_TOKEN" -H 'Content-Type: application/json' --data-binary "$1" http://localhost/guidance
fi
exec curl --silent --show-error --fail-with-body --unix-socket "$ALLTERNIT_GUIDANCE_SOCKET" -H "Authorization: Bearer $ALLTERNIT_GUIDANCE_TOKEN" -H 'Content-Type: application/json' --data-binary @- http://localhost/guidance
`, { mode: 0o700 })
      await new Promise<void>((resolve, reject) => { server.once("error", reject); server.listen(socket, () => { server.off("error", reject); resolve() }) })
      await fs.chmod(socket, 0o600)
      ctx.abort.addEventListener("abort", onAbort, { once: true })
      ctx.abort.throwIfAborted()
      return { env: { ALLTERNIT_GUIDANCE_SOCKET: socket, ALLTERNIT_GUIDANCE_TOKEN: token, ALLTERNIT_GUIDANCE_BIN: dir }, dispose }
    } catch (error) { await dispose(); throw error }
  }
  async function request(value: unknown, ctx: Tool.Context): Promise<string> {
    const req = Request.parse(value)
    const scope = scopes.get(ctx.sessionID)
    if (!scope || scope.token !== ctx.extra?.guidanceCapabilityToken) throw new Error("Guidance capability scope expired or invalid")
    ctx.abort.throwIfAborted()
    if (scope.remote || VmSession.isEnabled() || VmSession.get(ctx.sessionID)) {
      return JSON.stringify({ status: "unsupported", reason: "capability_frontend_placement_unsupported" })
    }
    if (req.op === "context") {
      return JSON.stringify(req.action === undefined || req.action === "status"
        ? { status: "active", guidance: await Guidance.get(ctx.sessionID) }
        : { status: "unsupported", reason: "provider_safe_context_codec_required", nextAction: "new_session" })
    }
    if (req.op === "list") return JSON.stringify(scope.entries.map((e) => ({ name: e.key, description: e.description })))
    const entry = scope.entries.find((e) => e.key === req.name)
    if (!entry) throw new Error("Capability is unavailable in this turn")
    if (req.op === "schema") return JSON.stringify({ name: entry.key, inputSchema: entry.inputSchema, outputSchema: entry.outputSchema })
    if (ctx.extra?.guidanceBridgeUnsupported) return JSON.stringify({ status: "unsupported", reason: ctx.extra.guidanceBridgeUnsupported })
    const args = req.args ?? {}
    entry.validateInput?.(args)
    const callID = `${ctx.callID ?? "guidance"}:capability:${++scope.sequence}`
    // Session/message/agent identity comes only from the bash context, never request data.
    const child = { ...ctx, callID }
    let status = "failed"
    try {
      const result = await entry.call(args, child)
      ctx.abort.throwIfAborted()
      if (scopes.get(ctx.sessionID) !== scope) throw new Error("Guidance capability scope revoked")
      status = "completed"
      return JSON.stringify(SecretRedactor.deep(result))
    } finally {
      SessionTrace.append({ sessionID: ctx.sessionID, kind: "guidance.capability", data: { name: entry.key, callID, status } })
    }
  }
}
