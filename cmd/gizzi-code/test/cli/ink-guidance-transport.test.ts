import { describe, expect, test } from "bun:test"
import http from "node:http"
import fs from "node:fs/promises"
import { guidanceTransport } from "../../src/cli/ui/ink-app/query/guidanceTransport"

describe("Ink Guidance command transport", () => {
  test("scripts can compose calls through stdin and the scope disappears after disposal", async () => {
    if (process.platform === "win32") return
    const controller = new AbortController()
    const seen: unknown[] = []
    const transport = await guidanceTransport(controller.signal, async (value) => { seen.push(value); return { output: "authorized" } })
    try {
      const child = Bun.spawn(["/bin/sh", "-c", `printf '%s' '{"op":"list"}' | gizzi-cap`], {
        env: { ...process.env, ...transport.environment, PATH: `${transport.environment.GIZZI_CAP_BIN}:${process.env.PATH ?? "/usr/bin:/bin"}` },
        stdout: "pipe", stderr: "pipe",
      })
      const [code, stdout, stderr] = await Promise.all([child.exited, new Response(child.stdout).text(), new Response(child.stderr).text()])
      expect({ code, stderr }).toEqual({ code: 0, stderr: "" })
      expect(JSON.parse(stdout)).toEqual({ output: "authorized" })
      expect(seen).toEqual([{ op: "list" }])
    } finally { await transport.dispose() }
    expect(await fs.stat(transport.environment.GIZZI_CAP_SOCKET).then(() => true, () => false)).toBe(false)
  })

  test("disposing a command aborts an in-flight child and rejects another command's token", async () => {
    if (process.platform === "win32") return
    const controller = new AbortController()
    let started!: (signal: AbortSignal) => void
    const childStarted = new Promise<AbortSignal>(resolve => { started = resolve })
    const transport = await guidanceTransport(controller.signal, async (_value, signal) => {
      started(signal)
      return await new Promise((_resolve, reject) => signal.addEventListener("abort", () => reject(signal.reason), { once: true }))
    })
    const post = (token: string) => new Promise<number>((resolve, reject) => {
      const req = http.request({ socketPath: transport.environment.GIZZI_CAP_SOCKET, path: "/cap", method: "POST", headers: { authorization: `Bearer ${token}` } }, res => {
        res.resume(); res.on("end", () => resolve(res.statusCode!))
      })
      req.on("error", reject); req.end('{"op":"invoke","calls":[]}')
    })
    try {
      expect(await post("another-command-token")).toBe(403)
      const response = post(transport.environment.GIZZI_CAP_TOKEN).catch(() => 0)
      const signal = await childStarted
      await transport.dispose()
      expect(signal.aborted).toBe(true)
      await response
    } finally { await transport.dispose() }
  })
})
