import { beforeEach, describe, expect, test } from "bun:test"
import fs from "fs/promises"
import os from "os"
import path from "path"
import { Usage, USAGE_NOTICE, readShareFlag } from "../src/runtime/services/usage/usage"

type Call = { url: string; init?: RequestInit }

function setup(opts: { token?: string; env?: Record<string, string>; share?: boolean; prefShare?: boolean } = {}) {
  const calls: Call[] = []
  Usage.resetForTest()
  Usage.configure({
    token: async () => opts.token,
    configShare: async () => opts.share,
    origin: () => "https://cloud.test",
    version: "9.9.9",
    env: () => opts.env ?? {},
    fetch: (async (url: string, init?: RequestInit) => {
      calls.push({ url: String(url), init })
      if (String(url).endsWith("/me/usage-prefs")) {
        return new Response(JSON.stringify({ share_usage: opts.prefShare ?? true }), { status: 200 })
      }
      return new Response(null, { status: 204 })
    }) as unknown as typeof fetch,
  })
  return calls
}

const posts = (calls: Call[]) => calls.filter((c) => c.url.endsWith("/api/v1/activity"))
const settle = () => new Promise((r) => setTimeout(r, 20))

describe("usage sharing", () => {
  beforeEach(() => Usage.resetForTest())

  test("signed in: posts a gizzi batch with the command name only", async () => {
    const calls = setup({ token: "tok" })
    Usage.sessionStarted()
    Usage.command("review")
    await settle()
    await Usage.flush()
    const sent = posts(calls)
    expect(sent.length).toBe(1)
    const body = JSON.parse(String(sent[0].init!.body))
    expect(body.surface).toBe("gizzi")
    expect(body.events.map((e: any) => e.event)).toEqual(["code.session_started", "gizzi.command"])
    expect(body.events[1].props).toEqual({ command: "review" })
    expect((sent[0].init!.headers as any).Authorization).toBe("Bearer tok")
  })

  test("arguments, paths and free text never become a command name", async () => {
    const calls = setup({ token: "tok" })
    Usage.command("review /Users/me/secret.ts")
    Usage.command("plan my private idea")
    Usage.command("Plan")
    await settle()
    await Usage.flush()
    const body = JSON.parse(String(posts(calls)[0].init!.body))
    expect(body.events).toHaveLength(1)
    expect(body.events[0].props).toEqual({ command: "plan" })
    expect(JSON.stringify(body)).not.toContain("secret")
  })

  test("signed out sends nothing", async () => {
    const calls = setup({ token: undefined })
    Usage.sessionStarted()
    Usage.command("plan")
    await settle()
    await Usage.flush()
    expect(calls.length).toBe(0)
  })

  test("GIZZI_NO_USAGE=1 sends nothing", async () => {
    const calls = setup({ token: "tok", env: { GIZZI_NO_USAGE: "1" } })
    Usage.command("plan")
    await settle()
    await Usage.flush()
    expect(calls.length).toBe(0)
  })

  test("config usage.share=false sends nothing", async () => {
    const calls = setup({ token: "tok", share: false })
    Usage.command("plan")
    await settle()
    await Usage.flush()
    expect(calls.length).toBe(0)
  })

  test("server pref share_usage=false sends nothing", async () => {
    const calls = setup({ token: "tok", prefShare: false })
    Usage.command("plan")
    await settle()
    await Usage.flush()
    expect(posts(calls).length).toBe(0)
  })

  test("first-run notice shows once, only when signed in and not opted out", async () => {
    const dir = await fs.mkdtemp(path.join(os.tmpdir(), "usage-"))
    setup({ token: undefined })
    expect(await Usage.firstRunNotice(dir)).toBeUndefined()
    setup({ token: "tok", env: { GIZZI_NO_USAGE: "1" } })
    expect(await Usage.firstRunNotice(dir)).toBeUndefined()
    setup({ token: "tok" })
    expect(await Usage.firstRunNotice(dir)).toBe(USAGE_NOTICE)
    expect(await Usage.firstRunNotice(dir)).toBeUndefined()
  })

  test("readShareFlag reads usage.share=false from a config file (comments allowed)", async () => {
    const dir = await fs.mkdtemp(path.join(os.tmpdir(), "usage-cfg-"))
    const file = path.join(dir, "gizzi.jsonc")
    await fs.writeFile(file, '// mine\n{ "usage": { "share": false } }')
    expect(await readShareFlag([path.join(dir, "missing.json"), file])).toBe(false)
    expect(await readShareFlag([path.join(dir, "missing.json")])).toBeUndefined()
  })

  test("first-run notice does not print when config says usage.share=false", async () => {
    const dir = await fs.mkdtemp(path.join(os.tmpdir(), "usage-"))
    setup({ token: "tok", share: false })
    expect(await Usage.firstRunNotice(dir)).toBeUndefined()
  })
})
