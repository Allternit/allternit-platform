import http from "node:http"
import fs from "node:fs/promises"
import path from "node:path"
import os from "node:os"
import { randomUUID } from "node:crypto"
import z from "zod/v4"
import type { Tool } from "@/runtime/tools/builtins/tool"
import type { McpScript } from "@/runtime/tools/builtins/mcp-script"
import { Guidance } from "./guidance"
import { SecretRedactor } from "@/runtime/session/environment/redactor"
import { VmSession } from "@/runtime/context/vm/vm-session"
import { SessionTrace } from "./trace"
import { MessageV2 } from "./message-v2"

/** Session-scoped catalog over wrapped dispatch; command-scoped transport carries no host/provider credentials. */
export namespace GuidanceShell {
  const Request = z.object({ op: z.enum(["list", "search", "schema", "invoke", "context"]),
    query: z.string().max(500).optional(),
    name: z.string().optional(), args: z.record(z.string(), z.unknown()).optional(),
    action: z.enum(["status", "compact", "clear"]).optional() }).strict()
  const Attachment = MessageV2.FilePart.omit({ id: true, sessionID: true, messageID: true })
  type Attachment = z.infer<typeof Attachment>
  type Scope = { token: string; entries: McpScript.Entry[]; remote: boolean; sequence: number; media: Map<string, Attachment[]> }
  const scopes = new Map<string, Scope>()
  export function register(sessionID: string, entries: McpScript.Entry[], remote: boolean) {
    const token = randomUUID()
    scopes.set(sessionID, { token, entries, remote, sequence: 0, media: new Map() })
    return { token, description: `Guidance capabilities: use shell command guidance '{"op":"list"}' (JSON argument or stdin), pipe/filter results or call from scripts. Use op search with query, schema/invoke with name and args object; op context/action status. Compact/clear and VM/network placement are unsupported without a safe codec/transport.` }
  }
  export function revoke(sessionID: string) { scopes.delete(sessionID) }
  /** Attach authorized child media to the current tool result, never edit an earlier provider turn. */
  export function takeAttachments(ctx: Tool.Context): Attachment[] | undefined {
    const scope = scopes.get(ctx.sessionID)
    const key = ctx.callID ?? ""
    const result = scope?.media.get(key)
    scope?.media.delete(key)
    return result?.length ? result : undefined
  }
  export async function execute(command: string, ctx: Tool.Context, timeoutMs = 120_000): Promise<string | undefined> {
    if (!ctx.extra?.guidanceCapabilityToken || !command.startsWith("guidance {")) return undefined
    const lifetime = new AbortController()
    const signal = AbortSignal.any([ctx.abort, lifetime.signal, AbortSignal.timeout(Math.max(1, Math.floor(timeoutMs)))])
    try {
      signal.throwIfAborted()
      return await new Promise<string>((resolve, reject) => {
        const abort = () => reject(signal.reason)
        signal.addEventListener("abort", abort, { once: true })
        request(JSON.parse(command.slice("guidance ".length)), { ...ctx, abort: signal }).then(
          (value) => { signal.removeEventListener("abort", abort); resolve(value) },
          (error) => { signal.removeEventListener("abort", abort); reject(error) },
        )
      })
    } finally { lifetime.abort(new Error("Guidance command scope ended")) }
  }
  /** Command-scoped Unix transport. Every request reuses this bash call's real context. */
  export async function transport(ctx: Tool.Context) {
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
    const lifetime = new AbortController()
    const transportContext: Tool.Context = { ...ctx, abort: AbortSignal.any([ctx.abort, lifetime.signal]) }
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
        const result = await request(JSON.parse(Buffer.concat(chunks).toString("utf8")), transportContext)
        res.end(result)
      } catch (error) {
        res.writeHead(400).end(JSON.stringify({ error: SecretRedactor.deep(error instanceof Error ? error.message : String(error)) }))
      }
    })
    server.requestTimeout = 30_000
    const dispose = async () => {
      if (closed) return
      closed = true
      lifetime.abort(new Error("Guidance command scope ended"))
      ctx.abort.removeEventListener("abort", onAbort)
      server.closeAllConnections()
      await new Promise<void>((resolve) => server.close(() => resolve()))
      await fs.rm(dir, { recursive: true, force: true })
    }
    const onAbort = () => { void dispose() }
    try {
      await fs.writeFile(path.join(dir, "guidance"), `#!/bin/sh
if [ "$#" -gt 0 ]; then
  exec curl -q --silent --show-error --fail-with-body --noproxy '*' --proxy '' --unix-socket "$ALLTERNIT_GUIDANCE_SOCKET" -H "Authorization: Bearer $ALLTERNIT_GUIDANCE_TOKEN" -H 'Content-Type: application/json' --data-binary "$1" http://localhost/guidance
fi
exec curl -q --silent --show-error --fail-with-body --noproxy '*' --proxy '' --unix-socket "$ALLTERNIT_GUIDANCE_SOCKET" -H "Authorization: Bearer $ALLTERNIT_GUIDANCE_TOKEN" -H 'Content-Type: application/json' --data-binary @- http://localhost/guidance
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
    if (req.op === "search") {
      const query = (req.query ?? "").toLowerCase()
      return JSON.stringify(scope.entries.filter((e) => `${e.key} ${e.description ?? ""}`.toLowerCase().includes(query))
        .slice(0, 20).map((e) => ({ name: e.key, description: e.description?.slice(0, 300) })))
    }
    const entry = scope.entries.find((e) => e.key === req.name)
    if (!entry) throw new Error("Capability is unavailable in this turn")
    if (req.op === "schema") return JSON.stringify({ name: entry.key, inputSchema: entry.inputSchema, outputSchema: entry.outputSchema })
    const args = req.args ?? {}
    entry.validateInput?.(args)
    const callID = `${ctx.callID ?? "guidance"}:capability:${++scope.sequence}`
    // Session/message/agent identity comes only from the bash context, never request data.
    const child = { ...ctx, callID }
    let status = "failed"
    SessionTrace.append({ sessionID: ctx.sessionID, kind: "guidance.capability", data: { name: entry.key, callID, status: "started" } })
    try {
      const result = await entry.call(args, child)
      ctx.abort.throwIfAborted()
      if (scopes.get(ctx.sessionID) !== scope) throw new Error("Guidance capability scope revoked")
      const attachments: Attachment[] = []
      if (result && typeof result === "object" && Array.isArray((result as { attachments?: unknown }).attachments)) {
        const media = scope.media.get(ctx.callID ?? "") ?? []
        for (const raw of (result as { attachments: unknown[] }).attachments) {
          const parsed = Attachment.safeParse(raw)
          if (parsed.success && media.length < 16 && parsed.data.url.length <= 8 * 1024 * 1024) {
            media.push(parsed.data)
            attachments.push(parsed.data)
          }
        }
        scope.media.set(ctx.callID ?? "", media)
      }
      status = "completed"
      // Wrapped execute results contain host-only MCP App metadata. Expose
      // only canonical, already truncated model text and validated media.
      const output = result && typeof result === "object" && typeof (result as { output?: unknown }).output === "string"
        ? (result as { output: string }).output : "Tool completed."
      return JSON.stringify(SecretRedactor.deep({ output, ...(attachments.length ? { attachments } : {}) }))
    } finally {
      if (status !== "completed" && ctx.abort.aborted) status = "effect_unknown"
      SessionTrace.append({ sessionID: ctx.sessionID, kind: "guidance.capability", data: { name: entry.key, callID, status } })
    }
  }
}
