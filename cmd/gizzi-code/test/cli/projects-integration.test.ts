import { afterEach, expect, test } from "bun:test"
import { createHash } from "node:crypto"
import { Drive } from "../../src/cli/files/drive"
import { ProjectsClient, readDriveCitation, requireDestructiveConfirmation, runtimeCall } from "../../src/cli/projects/client"
import { createOwnedCliSession } from "../../src/runtime/session/owned-creation"

const originalFetch = globalThis.fetch
const originalToken = process.env.ALLTERNIT_API_TOKEN
afterEach(() => {
  globalThis.fetch = originalFetch
  if (originalToken === undefined) delete process.env.ALLTERNIT_API_TOKEN
  else process.env.ALLTERNIT_API_TOKEN = originalToken
})
const device = { id: "device", name: "test", userId: "owner" }
const selected = () => new Drive("runtime-A", "A", { kind: "relay", proxyUrl: "https://relay.invalid/proxy", token: "owner-token" }, device, true)

test("trash uses selected runtime relay, retains partial coverage/cursor and performs no wake", async () => {
  globalThis.fetch = (async (url, init) => {
    expect(String(url)).toBe("https://relay.invalid/proxy/no-wake")
    expect((init!.headers as Record<string, string>).Authorization).toBe("Bearer owner-token")
    const envelope = JSON.parse(String(init!.body))
    expect(envelope.method).toBe("GET")
    expect(envelope.bodyEncoding).toBe("utf8")
    expect(envelope).not.toHaveProperty("body_encoding")
    expect(envelope.path).toBe("/api/v1/trash?kind=space&cursor=opaque%2Fnext")
    return Response.json({ items: [], next_cursor: "next", coverage: { local: false, cloud_spaces: false }, warnings: ["Cloud unavailable"] })
  }) as typeof fetch
  const result = await new ProjectsClient(runtimeCall(selected())).trash("space", "opaque/next")
  expect(result.warnings).toEqual(["Cloud unavailable"])
  expect(result.coverage.cloud_spaces).toBe(false)
  expect(result.next_cursor).toBe("next")
})

test("JSON/noninteractive deletion requires explicit yes; prompt defaults to refusal", async () => {
  const noPrompt = async () => { throw new Error("JSON must not prompt") }
  await expect(requireDestructiveConfirmation({ json: true }, "Delete?", true, noPrompt)).rejects.toMatchObject({ code: "confirmation_required" })
  await expect(requireDestructiveConfirmation({}, "Delete?", false, noPrompt)).rejects.toMatchObject({ code: "confirmation_required" })
  await expect(requireDestructiveConfirmation({}, "Delete?", true, async () => "")).rejects.toMatchObject({ code: "confirmation_required" })
  await requireDestructiveConfirmation({ json: true, yes: true }, "Delete?", false, noPrompt)
})

test("detach patches only current session target and never deletes shared mount", async () => {
  const targets = [{ kind: "project", id: "p" }, { kind: "session", id: "current" }, { kind: "session", id: "other" }]
  globalThis.fetch = (async (_url, init) => {
    const env = JSON.parse(String(init!.body))
    if (env.path === "/api/v1/bot-routing/drive/mounts") {
      expect(JSON.parse(env.body)).toEqual({ sessionId: "current" })
      return Response.json({ mounts: [] })
    }
    if (env.path === "/api/v1/drive/mounts") return Response.json({ mounts: [{ id: "m", targets }] })
    expect(env.method).toBe("PATCH")
    expect(env.path).toBe("/api/v1/drive/mounts/m")
    const body = JSON.parse(env.body)
    expect(body.targets).toEqual([targets[0], targets[2]])
    return Response.json({ id: "m", targets: body.targets })
  }) as typeof fetch
  const result = await new ProjectsClient(runtimeCall(selected())).context("current", "remove", "m")
  expect(result).toMatchObject({ id: "m", targets: [targets[0], targets[2]] })
})

test("failed ownership preflight prevents any target mutation", async () => {
  globalThis.fetch = (async (_url, init) => {
    const env = JSON.parse(String(init!.body))
    expect(env.path).toBe("/api/v1/bot-routing/drive/mounts")
    return Response.json({ error: "Session is not yours", code: "not_your_session" }, { status: 403 })
  }) as typeof fetch
  await expect(new ProjectsClient(runtimeCall(selected())).context("unowned", "add", "m")).rejects.toMatchObject({ code: "not_your_session", status: 403 })
})

test("Drive citation opens original runtime and rejects changed text", async () => {
  const hash = createHash("sha256").update("original").digest("hex")
  globalThis.fetch = (async (_url, init) => {
    const env = JSON.parse(String(init!.body))
    expect(env.path).toBe("/api/v1/drive/mounts/m/files/f/text")
    return Response.json({ text: "changed", name: "file" })
  }) as typeof fetch
  await expect(readDriveCitation(`file:gdrive:runtime-A:m:f:${hash}`, async runtime => {
    expect(runtime).toBe("runtime-A")
    return new ProjectsClient(runtimeCall(selected()))
  })).rejects.toMatchObject({ code: "citation_changed" })
})

test("new owned CLI chat uses authenticated API creation with no supplied existing identity", async () => {
  process.env.ALLTERNIT_API_TOKEN = "test-owner-token"
  globalThis.fetch = (async (url, init) => {
    expect(String(url)).toEndWith("/api/v1/agent-sessions")
    expect(init!.method).toBe("POST")
    expect((init!.headers as Record<string, string>).Authorization).toBe("Bearer test-owner-token")
    expect(JSON.parse(String(init!.body))).toEqual({ name: "New CLI chat", origin_surface: "code", model: { providerID: "p", modelID: "m" } })
    return Response.json({ id: "canonical-owned" }, { status: 201 })
  }) as typeof fetch
  expect(await createOwnedCliSession("New CLI chat", { providerID: "p", modelID: "m" })).toBe("canonical-owned")
})

test("restore preserves backend paused routine result without issuing a resume", async () => {
  globalThis.fetch = (async (_url, init) => {
    const env = JSON.parse(String(init!.body))
    expect(env.method).toBe("POST")
    expect(env.path).toBe("/api/v1/trash/routine/r/restore")
    return Response.json({ id: "r", kind: "routine", status: "paused" })
  }) as typeof fetch
  expect(await new ProjectsClient(runtimeCall(selected())).restore("routine", "r")).toMatchObject({ status: "paused" })
})

test("runtime paths use loopback owner auth without Files v2 prefix or filesystem readers", async () => {
  const drive = new Drive("local", "This computer", { kind: "loopback", baseUrl: "http://runtime.invalid/api/v1/files/v2", token: "device-token", userId: "owner" }, device, false)
  globalThis.fetch = (async (url, init) => {
    expect(String(url)).toBe("http://runtime.invalid/api/v1/drive/mounts/m/files/f/text")
    expect((init!.headers as Record<string, string>).Authorization).toBe("Bearer device-token")
    expect((init!.headers as Record<string, string>)["x-allternit-user-id"]).toBe("owner")
    return Response.json({ name: "n", text: "utf8", truncated: false })
  }) as typeof fetch
  expect(await new ProjectsClient(runtimeCall(drive)).read("m", "f")).toMatchObject({ text: "utf8" })
})

test("an older cloud missing no-wake never falls back to the waking proxy", async () => {
  const urls: string[] = []
  globalThis.fetch = (async (url) => {
    urls.push(String(url))
    return Response.json({ error: { code: "not_found", message: "Unknown route" } }, { status: 404 })
  }) as typeof fetch
  await expect(new ProjectsClient(runtimeCall(selected())).trash()).rejects.toMatchObject({ status: 404 })
  expect(urls).toEqual(["https://relay.invalid/proxy/no-wake"])
})
