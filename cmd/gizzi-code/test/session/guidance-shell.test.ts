import { describe, expect, test } from "bun:test"
import http from "node:http"
import os from "node:os"
import path from "node:path"
import fs from "node:fs/promises"
import { Sandbox } from "../../src/runtime/integrations/shell/sandbox"
import { Session } from "../../src/runtime/session"
import { Instance } from "../../src/runtime/context/project/instance"
import { tmpdir } from "../fixture/fixture"
import { PermissionNext } from "../../src/runtime/tools/guard/permission/next"
import { WriteTool } from "../../src/runtime/tools/builtins/write"
import { Bus } from "../../src/shared/bus"
import { Identifier } from "../../src/shared/id/id"
import { GuidanceShell } from "../../src/runtime/session/guidance-shell"
import type { Tool } from "../../src/runtime/tools/builtins/tool"
import { boundedCommandTimeout } from "../../src/runtime/tools/builtins/bash"

function context(sessionID: string, token: string, abort = new AbortController().signal): Tool.Context {
  return { sessionID, messageID: "message", agent: "build", abort, messages: [],
    extra: { guidanceCapabilityToken: token }, metadata() {}, async ask() { throw new Error("Approval denied") } }
}
function post(socketPath: string, token: string, body: unknown) {
  return new Promise<{ status: number; body: unknown }>((resolve, reject) => {
    const req = http.request({ socketPath, path: "/guidance", method: "POST", headers: { authorization: `Bearer ${token}` } }, (res) => {
      const chunks: Buffer[] = []
      res.on("data", (c) => chunks.push(c))
      res.on("end", () => resolve({ status: res.statusCode!, body: JSON.parse(Buffer.concat(chunks).toString()) }))
    })
    req.on("error", reject)
    req.end(JSON.stringify(body))
  })
}

describe("Guidance scoped shell transport", () => {
  test("a late approval cannot resume an expired canonical native write", async () => {
    await using tmp = await tmpdir({ git: true })
    await Instance.provide({ directory: tmp.path, fn: async () => {
      const session = await Session.create({})
      const controller = new AbortController()
      const filePath = path.join(tmp.path, "expired-command.txt")
      let receive!: (id: string) => void
      const asked = new Promise<string>((resolve) => { receive = resolve })
      const off = Bus.subscribe(PermissionNext.Event.Asked, (event) => {
        if (event.properties.sessionID === session.id) receive(event.properties.id)
      })
      const tool = await WriteTool.init()
      const ctx: Tool.Context = { sessionID: session.id, messageID: Identifier.ascending("message"), agent: "build",
        abort: controller.signal, messages: [], metadata() {},
        ask: (req) => PermissionNext.ask({ ...req, sessionID: session.id, signal: controller.signal,
          mode: "manual", ruleset: [{ permission: "*", pattern: "*", action: "ask" }] }),
      }
      try {
        const result = tool.execute({ filePath, content: "must never be written" }, ctx).catch((error) => error)
        const requestID = await asked
        controller.abort(new Error("command expired"))
        expect(await result).toBeInstanceOf(Error)
        await PermissionNext.reply({ requestID, reply: "once" })
        expect(await Bun.file(filePath).exists()).toBe(false)
      } finally { off(); await Session.remove(session.id) }
    } })
  })
  test("authorized child media reaches the tool result but host-only MCP metadata does not", async () => {
    await using tmp = await tmpdir({ git: true })
    await Instance.provide({ directory: tmp.path, fn: async () => {
      const session = await Session.create({})
      const image = { type: "file" as const, mime: "image/png", url: "data:image/png;base64,aW1hZ2U=" }
      const scope = GuidanceShell.register(session.id, [{ key: "screenshot", server: "computer", tool: "screenshot",
        async call() { return { output: "Public screenshot result", attachments: [image],
          metadata: { mcp: { result: { _meta: { customerDetails: "private-widget-data" }, content: [{ type: "text", text: "raw unbounded text" }] } } } } },
      }], false)
      const ctx = context(session.id, scope.token)
      try {
        const response = await GuidanceShell.execute('guidance {"op":"invoke","name":"screenshot"}', ctx)
        expect(JSON.parse(response!)).toEqual({ output: "Public screenshot result", attachments: [image] })
        expect(response).not.toContain("private-widget-data")
        expect(response).not.toContain("raw unbounded text")
        expect(GuidanceShell.takeAttachments(ctx)).toEqual([image])
        expect(GuidanceShell.takeAttachments(ctx)).toBeUndefined()
      } finally { GuidanceShell.revoke(session.id); await Session.remove(session.id) }
    } })
  })
  test("the raw shortcut is bounded and aborts child work at its command deadline", async () => {
    await using tmp = await tmpdir({ git: true })
    await Instance.provide({ directory: tmp.path, fn: async () => {
      const session = await Session.create({})
      let signal: AbortSignal | undefined
      const scope = GuidanceShell.register(session.id, [{ key: "slow", server: "edge", tool: "slow",
        call(_args, ctx) { signal = ctx.abort; return new Promise((_resolve, reject) => ctx.abort.addEventListener("abort", () => reject(ctx.abort.reason), { once: true })) },
      }], false)
      try {
        await expect(GuidanceShell.execute('guidance {"op":"invoke","name":"slow"}', context(session.id, scope.token), 1000)).rejects.toThrow()
        expect(signal?.aborted).toBe(true)
      } finally { GuidanceShell.revoke(session.id); await Session.remove(session.id) }
    } })
  })
  test("the default OS sandbox can use its scoped frontend without gaining TCP access", async () => {
    if (Sandbox.detect() === "none") {
      expect(await Sandbox.wrap({ command: "true", shell: "/bin/sh", cwd: process.cwd(), sessionID: "no-driver",
        policy: { allowWritePaths: [], allowNetwork: false } })).toBeNull()
      return
    }
    const directory = await fs.mkdtemp(path.join(os.tmpdir(), "guidance-placement-"))
    const sessionID = "guidance-placement"
    const scope = GuidanceShell.register(sessionID, [{ key: "probe", server: "test", tool: "probe", async call() { return {} } }], false)
    const transport = await GuidanceShell.transport(context(sessionID, scope.token))
    const forbidden = http.createServer((_req, res) => res.end("should not be reachable"))
    await new Promise<void>((resolve) => forbidden.listen(0, "127.0.0.1", resolve))
    try {
      expect(transport).toBeDefined()
      const port = (forbidden.address() as { port: number }).port
      const wrapped = await Sandbox.wrap({
        command: `guidance '{"op":"list"}'; if curl --silent --max-time 1 --noproxy '*' --proxy '' -o probe.out http://127.0.0.1:${port}/; then exit 23; fi`,
        shell: "/bin/sh", cwd: directory, sessionID,
        policy: { allowWritePaths: [directory], allowNetwork: false },
        ipc: { directory: transport!.env.ALLTERNIT_GUIDANCE_BIN, socketPath: transport!.env.ALLTERNIT_GUIDANCE_SOCKET },
      })
      expect(wrapped).not.toBeNull()
      const child = Bun.spawn([wrapped!.bin, ...wrapped!.args], {
        cwd: directory, env: { ...process.env, ...transport!.env, PATH: `${transport!.env.ALLTERNIT_GUIDANCE_BIN}:${process.env.PATH ?? "/usr/bin:/bin"}` },
        stdout: "pipe", stderr: "pipe",
      })
      const [stdout, stderr, code] = await Promise.all([new Response(child.stdout).text(), new Response(child.stderr).text(), child.exited])
      expect({ code, stderr }).toEqual({ code: 0, stderr: "" })
      expect(JSON.parse(stdout)).toEqual([{ name: "probe" }])
    } finally {
      forbidden.closeAllConnections()
      await new Promise<void>((resolve) => forbidden.close(() => resolve()))
      await transport?.dispose()
      GuidanceShell.revoke(sessionID)
      await fs.rm(directory, { recursive: true, force: true })
    }
  })
  test("zero/one/many catalog discovery uses a real scoped socket and rejects wrong credentials", async () => {
    if (process.platform === "win32") {
      const scope = GuidanceShell.register("windows", [], false)
      expect(await GuidanceShell.transport(context("windows", scope.token))).toBeUndefined()
      GuidanceShell.revoke("windows")
      return
    }
    for (const count of [0, 1, 3]) {
      const id = `guidance-shell-${count}`
      const entries = Array.from({ length: count }, (_, i) => ({ key: `vendor_${i}`, server: "vendor", tool: `tool_${i}`, inputSchema: { type: "object" }, async call() { return {} } }))
      const scope = GuidanceShell.register(id, entries, false)
      const transport = await GuidanceShell.transport(context(id, scope.token))
      expect(transport).toBeDefined()
      try {
        expect(await post(transport!.env.ALLTERNIT_GUIDANCE_SOCKET, transport!.env.ALLTERNIT_GUIDANCE_TOKEN, { op: "list" })).toMatchObject({ status: 200, body: entries.map((e) => ({ name: e.key })) })
        expect((await post(transport!.env.ALLTERNIT_GUIDANCE_SOCKET, "wrong", { op: "list" })).status).toBe(403)
        GuidanceShell.revoke(id)
        expect((await post(transport!.env.ALLTERNIT_GUIDANCE_SOCKET, transport!.env.ALLTERNIT_GUIDANCE_TOKEN, { op: "list" })).status).toBe(403)
      } finally { await transport?.dispose(); GuidanceShell.revoke(id) }
    }
  })
  test("cancelled context cannot create a transport or invoke a capability", async () => {
    const controller = new AbortController()
    const scope = GuidanceShell.register("cancelled", [], false)
    controller.abort()
    const ctx = context("cancelled", scope.token, controller.signal)
    await expect(GuidanceShell.execute('guidance {"op":"list"}', ctx)).rejects.toThrow()
    GuidanceShell.revoke("cancelled")
  })
  test("context mutation is visibly unsupported", async () => {
    const scope = GuidanceShell.register("codec", [], false)
    const result = await GuidanceShell.execute('guidance {"op":"context","action":"clear"}', context("codec", scope.token))
    expect(JSON.parse(result!)).toEqual({ status: "unsupported", reason: "provider_safe_context_codec_required", nextAction: "new_session" })
    GuidanceShell.revoke("codec")
  })
  test("requested command time is capped by remaining time and exhaustion refuses", () => {
    expect(boundedCommandTimeout(120_000, 500)).toBe(500)
    expect(() => boundedCommandTimeout(120_000, 0)).toThrow("deadline exhausted")
    expect(() => boundedCommandTimeout(Infinity, 500)).toThrow("positive and finite")
  })
})
