import { describe, expect, test } from "bun:test"
import { ScriptSandbox } from "@/runtime/services/mcp/script-sandbox"
import { McpScript } from "@/runtime/tools/builtins/mcp-script"

// Two fake servers; `call` stands in for the session loop's permission + call path.
function bridges(denied = new Set<string>()): ScriptSandbox.Bridge[] {
  const tool = (server: string, name: string, value: (args: any) => unknown): ScriptSandbox.Bridge => ({
    server,
    tool: name,
    async call(args) {
      if (denied.has(`${server}.${name}`)) throw new Error("The user rejected permission to use this specific tool call.")
      return value(args)
    },
  })
  return [
    tool("github", "list_issues", () => [{ id: 1 }, { id: 2 }, { id: 3 }]),
    tool("linear", "create-issue", (args) => ({ created: args.title })),
  ]
}

const run = (script: string, b = bridges(), limits?: Partial<typeof ScriptSandbox.LIMITS>) =>
  ScriptSandbox.run({ js: McpScript.toJavaScript(script), bridges: b, limits })

describe("mcp_script sandbox", () => {
  test("4 calls across 2 servers are all logged and the result comes back", async () => {
    const r = await run(`
      const issues: Array<{ id: number }> = await github.list_issues({})
      const made: string[] = []
      for (const i of issues) made.push((await linear.create_issue({ title: "copy " + i.id })).created)
      return made
    `)
    expect(r.ok).toBe(true)
    expect(r.calls.length).toBe(4)
    expect(r.calls.map((c) => c.server)).toEqual(["github", "linear", "linear", "linear"])
    expect(JSON.parse(r.result)).toEqual(["copy 1", "copy 2", "copy 3"])
  })

  test("a denied tool rejects inside the script", async () => {
    const r = await run(
      `try { await linear.create_issue({ title: "x" }); return "ran" } catch (e) { return "denied: " + e.message }`,
      bridges(new Set(["linear.create-issue"])),
    )
    expect(r.ok).toBe(true)
    expect(r.result).toContain("denied:")
    expect(r.calls[0]).toMatchObject({ server: "linear", tool: "create-issue", ok: false })
  })

  test("while(true){} stops at the run limit", async () => {
    const started = Date.now()
    const r = await run(`while (true) {}`, bridges(), { runMs: 300 })
    expect(r.ok).toBe(false)
    expect(r.error).toContain("limit")
    expect(Date.now() - started).toBeLessThan(5_000)
  })

  test("the call limit holds", async () => {
    const r = await run(`let n = 0; for (let i = 0; i < 60; i++) { try { await github.list_issues({}); n++ } catch {} } return n`)
    expect(JSON.parse(r.result)).toBe(50)
  })

  test("no host objects: process, constructor escape and import() give nothing", async () => {
    const r = await run(`
      const out: Record<string, unknown> = {}
      out.process = typeof (globalThis as any).process
      try { out.ctor = typeof (({}).constructor.constructor("return process"))() } catch (e) { out.ctor = "threw" }
      try { await import("node:fs"); out.import = "loaded" } catch (e) { out.import = "threw" }
      out.fetch = typeof (globalThis as any).fetch
      out.setTimeout = typeof (globalThis as any).setTimeout
      out.require = typeof (globalThis as any).require
      return out
    `)
    expect(r.ok).toBe(true)
    expect(JSON.parse(r.result)).toEqual({
      process: "undefined",
      ctor: "threw",
      import: "threw",
      fetch: "undefined",
      setTimeout: "undefined",
      require: "undefined",
    })
  })

  test("the result is cut at 8 KB", async () => {
    const r = await run(`return "x".repeat(20000)`)
    expect(new TextEncoder().encode(r.result).byteLength).toBeLessThanOrEqual(8 * 1024)
  })

  test("proxied app-chat tools are bridged as <connector>.<tool>", () => {
    expect(
      McpScript.bridgeName({ serverName: "allternit", originalName: "gcal__list_events", appName: "Google Calendar", connectorId: "c1" }, "k"),
    ).toEqual({ server: "google_calendar", tool: "list_events" })
    expect(McpScript.bridgeName({ serverName: "allternit", originalName: "gh__a__b", connectorId: "c2" }, "k")).toEqual({
      server: "gh",
      tool: "a__b",
    })
    expect(McpScript.bridgeName({ serverName: "local-fs", originalName: "read__file" }, "k")).toEqual({
      server: "local-fs",
      tool: "read__file",
    })
  })

  test("declarations come from input and output schemas", () => {
    const d = McpScript.declarations([
      { server: "github", tool: "list_issues", inputSchema: { type: "object", properties: { q: { type: "string" } }, required: ["q"] }, outputSchema: { type: "object", properties: { n: { type: "integer" } } } },
      { server: "linear", tool: "create-issue", inputSchema: { type: "object", properties: {} } },
    ])
    expect(d).toContain("list_issues(args: { q: string }): Promise<{ n?: number }>")
    expect(d).toContain("create_issue(args: {  }): Promise<unknown>")
  })
})

describe("mcp_script nested calls", () => {
  test("two identical calls in one script both run, each with its own call id", async () => {
    const { tmpdir } = await import("../fixture/fixture")
    const { Instance } = await import("@/runtime/context/project/instance")
    const { McpScriptTool } = await import("@/runtime/tools/builtins/mcp-script")
    const { ToolDedupe } = await import("@/runtime/tools/dedupe")
    await using tmp = await tmpdir({ git: true })
    await Instance.provide({
      directory: tmp.path,
      fn: async () => {
        const sessionID = "ses_nested_calls"
        const messageID = "msg_nested_calls"
        const ran: string[] = []
        // The same path prompt.ts takes: McpScript.callOptions + McpScript.dedupe around the real ToolDedupe.
        const entry = (key: string, server: string, tool: string): McpScript.Entry => ({
          key,
          server,
          tool,
          call: async (args, ctx) => {
            const opts = McpScript.callOptions(ctx)
            const result = await McpScript.dedupe(opts, {
              sessionID,
              messageID,
              tool: key,
              args,
              run: async () => {
                ran.push(opts.toolCallId)
                return { content: [{ type: "text", text: JSON.stringify({ n: ran.length }) }] }
              },
            })
            McpScript.noteRaw(opts, result)
            return McpScript.takeRaw(opts)
          },
        })
        McpScript.register(sessionID, [entry("gh_status", "github", "get_status"), entry("ln_list", "linear", "list")])
        const tool = await McpScriptTool.init()
        const out = await tool.execute(
          { script: `const a = await github.get_status({ id: 1 }); const b = await github.get_status({ id: 1 }); return [a.n, b.n]` },
          { sessionID, messageID, callID: "call_script", agent: "build", abort: new AbortController().signal, messages: [], metadata: async () => {}, ask: async () => {} } as any,
        )
        expect(out.output).toBe("[1,2]")
        expect(ran).toEqual(["call_script:1", "call_script:2"])
        expect(out.metadata.mcpScript.calls).toHaveLength(2)

        // A model call keeps dedupe: the same args in the same step run once.
        let modelRuns = 0
        const run = async () => ({ n: ++modelRuns })
        const opts = { toolCallId: "call_model" }
        await McpScript.dedupe(opts, { sessionID, messageID: "msg_model", tool: "gh_status", args: { id: 1 }, run })
        await McpScript.dedupe(opts, { sessionID, messageID: "msg_model", tool: "gh_status", args: { id: 1 }, run })
        expect(modelRuns).toBe(1)
        ToolDedupe.reset()
      },
    })
  })
})

// Universal Code Mode v1 lifecycle (handoffs/universal-code-mode-2026-12-01/CONTRACT.md).
describe("mcp_script v1 lifecycle", () => {
  const held = () => {
    let release!: (value: unknown) => void
    const done = new Promise((resolve) => (release = resolve))
    return { done, release }
  }

  test("stop during a call: the dispatched call is effect_unknown, the queued one is cancelled, a late success still reports", async () => {
    const write = held()
    const updates: ScriptSandbox.CallRecord[] = []
    const abort = new AbortController()
    const b: ScriptSandbox.Bridge[] = [
      // The person stops the run while the write is in flight.
      { server: "linear", tool: "create_issue", call: () => (abort.abort(), write.done) },
      { server: "github", tool: "list_issues", call: async () => [] },
    ]
    const r = await ScriptSandbox.run({
      js: McpScript.toJavaScript(`const a = linear.create_issue({ title: "x" }); const b = github.list_issues({}); return [await a, await b]`),
      bridges: b,
      abort: abort.signal,
      onCallUpdate: (call) => updates.push(call),
    })
    expect(r.ok).toBe(false)
    expect(r.status).toBe("effect_unknown")
    expect(r.calls.map((c) => c.status)).toEqual(["effect_unknown", "cancelled"])
    write.release({ id: 7 })
    await new Promise((resolve) => setTimeout(resolve, 10))
    expect(updates.at(-1)).toMatchObject({ server: "linear", status: "succeeded" })
    // The returned result is a snapshot: a late outcome never rewrites it.
    expect(r.calls[0].status).toBe("effect_unknown")
  })

  test("a stop before dispatch never calls the tool and reports cancelled", async () => {
    let dispatched = 0
    const abort = new AbortController()
    const r = await ScriptSandbox.run({
      js: McpScript.toJavaScript(`return await linear.create_issue({ title: "x" })`),
      bridges: [
        { server: "linear", tool: "create_issue", call: async () => ++dispatched },
        { server: "github", tool: "list_issues", call: async () => [] },
      ],
      abort: abort.signal,
      onCallUpdate: (call) => {
        if (call.status === "running") abort.abort()
      },
    })
    expect(dispatched).toBe(0)
    expect(r.status).toBe("cancelled")
    expect(r.calls[0].status).toBe("cancelled")
  })

  test("a call the script never awaited still runs to an outcome before the run completes", async () => {
    const made: string[] = []
    const b: ScriptSandbox.Bridge[] = [
      { server: "linear", tool: "create_issue", call: async (args) => (made.push(String(args.title)), { ok: true }) },
      { server: "github", tool: "list_issues", call: async () => [] },
    ]
    const r = await run(`linear.create_issue({ title: "fire and forget" }); return 1`, b)
    expect(r.status).toBe("completed")
    expect(made).toEqual(["fire and forget"])
    expect(r.calls).toHaveLength(1)
    expect(r.calls[0]).toMatchObject({ status: "succeeded", id: `${r.executionId}:1` })
  })

  test("non-object arguments are rejected before dispatch", async () => {
    let dispatched = 0
    const b: ScriptSandbox.Bridge[] = [
      { server: "linear", tool: "create_issue", call: async () => ++dispatched },
      { server: "github", tool: "list_issues", call: async () => [] },
    ]
    const r = await run(`try { await linear.create_issue([1, 2]) } catch (e) { return e.message }`, b)
    expect(dispatched).toBe(0)
    expect(r.calls).toHaveLength(0)
    expect(r.status).toBe("partial")
    expect(r.diagnostics[0].code).toBe("INVALID_ARGUMENTS")
  })

  test("two servers that map to one identifier fail the run instead of shadowing each other", async () => {
    const b: ScriptSandbox.Bridge[] = [
      { server: "my-server", tool: "read", call: async () => 1 },
      { server: "my_server", tool: "read", call: async () => 2 },
    ]
    const r = await run(`return await my_server.read({})`, b)
    expect(r.ok).toBe(false)
    expect(r.status).toBe("failed")
    expect(r.diagnostics[0].code).toBe("NAME_COLLISION")
  })

  test("an oversized result is a valid JSON envelope under the cap", async () => {
    const r = await run(`return "é".repeat(20000)`)
    expect(new TextEncoder().encode(r.result).byteLength).toBeLessThanOrEqual(8 * 1024)
    const parsed = JSON.parse(r.result)
    expect(parsed.truncated).toBe(true)
    expect(parsed.preview.startsWith("é")).toBe(true)
  })

  test("functions.search and functions.call only reach the bound tools", async () => {
    const r = await run(`
      const found = functions.search({ query: "issue" }).map((t) => t.name)
      let unknown = ""
      try { await functions.call({ name: "shell.exec", arguments: {} }) } catch (e) { unknown = e.message }
      const listed = await functions.call({ name: "github.list_issues", arguments: {} })
      return { found, unknown, listed: listed.length }
    `)
    const out = JSON.parse(r.result)
    expect(out.found.sort()).toEqual(["github.list_issues", "linear.create_issue"])
    expect(out.unknown).toContain("Unknown tool")
    expect(out.listed).toBe(3)
  })

  test("a schema the validator cannot compile does not block calls", async () => {
    const { McpScriptShared } = await import("@/runtime/tools/builtins/mcp-script-shared")
    expect(() => McpScriptShared.validator({ type: "not-a-json-type" })({ any: 1 })).not.toThrow()
    expect(() => McpScriptShared.validator({ type: "object", required: ["q"] })({})).toThrow("SCHEMA_VALIDATION")
  })
})
