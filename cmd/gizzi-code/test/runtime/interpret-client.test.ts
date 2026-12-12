import { expect, spyOn, test } from "bun:test"
import { writeFile } from "node:fs/promises"
import { join } from "node:path"
import { upload, audioInput, prepareContext } from "../../src/runtime/interpret/media"
import { raw, request } from "../../src/runtime/interpret/client"
import { tmpdir } from "../fixture/fixture"

/** Only network, deadline clock and credential environment edges are replaced. */
async function withAccount(run: () => Promise<void>) {
  await using tmp = await tmpdir()
  const keys = ["GIZZI_CONFIG_DIR", "ALLTERNIT_CLOUD_URL", "ALLTERNIT_API_KEY", "ALLTERNIT_API_TOKEN"]
  const saved = keys.map((key) => process.env[key])
  process.env.GIZZI_CONFIG_DIR = tmp.path
  process.env.ALLTERNIT_CLOUD_URL = "https://api.allternit.com"
  process.env.ALLTERNIT_API_KEY = "interpret-test-inference-token"
  process.env.ALLTERNIT_API_TOKEN = "interpret-test-inference-token"
  try { await run() }
  finally { keys.forEach((key, index) => { if (saved[index] === undefined) delete process.env[key]; else process.env[key] = saved[index] }) }
}

function pendingUntilAbort(signal: AbortSignal): Promise<Response> {
  return new Promise((_resolve, reject) => {
    if (signal.aborted) reject(signal.reason)
    else signal.addEventListener("abort", () => reject(signal.reason), { once: true })
  })
}

test("a non-aborted caller signal cannot disable the GET deadline", async () => {
  await withAccount(async () => {
    const caller = new AbortController()
    const deadline = new AbortController()
    const timeout = spyOn(AbortSignal, "timeout").mockImplementation(() => deadline.signal)
    const network = spyOn(globalThis as { fetch: (url: Parameters<typeof fetch>[0], init?: RequestInit) => Promise<Response> }, "fetch").mockImplementation(async (_url, init) => {
      const result = pendingUntilAbort(init!.signal!)
      deadline.abort(new DOMException("Request deadline", "TimeoutError"))
      return result
    })
    try {
      const error = await raw("GET", "/interpret/capabilities", undefined, { signal: caller.signal }).catch((error) => error)
      expect(error).toMatchObject({ name: "TimeoutError" })
      expect(caller.signal.aborted).toBe(false)
    } finally { network.mockRestore(); timeout.mockRestore() }
  })
})

test("a caller cancellation during POST preserves its exact reason", async () => {
  await withAccount(async () => {
    const caller = new AbortController()
    const reason = new DOMException("User cancelled", "AbortError")
    const network = spyOn(globalThis as { fetch: (url: Parameters<typeof fetch>[0], init?: RequestInit) => Promise<Response> }, "fetch").mockImplementation(async (_url, init) => {
      const result = pendingUntilAbort(init!.signal!)
      caller.abort(reason)
      return result
    })
    try {
      const error = await raw("POST", "/interpret/sessions", {}, { signal: caller.signal }).catch((error) => error)
      expect(error).toBe(reason)
      expect(error.name).toBe("AbortError")
    } finally { network.mockRestore() }
  })
})

test("a caller's custom cancellation reason is preserved before dispatch", async () => {
  const caller = new AbortController()
  const reason = new Error("Caller stopped this operation")
  caller.abort(reason)
  expect(await raw("GET", "/interpret/capabilities", undefined, { signal: caller.signal }).catch((error) => error)).toBe(reason)
})

test("deadline during response-body decoding stays TimeoutError", async () => {
  await withAccount(async () => {
    const deadline = new AbortController()
    const timeout = spyOn(AbortSignal, "timeout").mockImplementation(() => deadline.signal)
    const network = spyOn(globalThis as { fetch: (url: Parameters<typeof fetch>[0], init?: RequestInit) => Promise<Response> }, "fetch").mockImplementation(async (_url, init) => {
      const stream = new ReadableStream<Uint8Array>({
        start(controller) {
          init!.signal!.addEventListener("abort", () => controller.error(init!.signal!.reason), { once: true })
        },
        pull() { deadline.abort(new DOMException("Body deadline", "TimeoutError")) },
      })
      return new Response(stream, { headers: { "Content-Type": "application/json" } })
    })
    try {
      const error = await request("GET", "/interpret/capabilities", undefined, { signal: new AbortController().signal }).catch((error) => error)
      expect(error).toMatchObject({ name: "TimeoutError" })
    } finally { network.mockRestore(); timeout.mockRestore() }
  })
})


const TRACKED_SESSION = "11111111-1111-4111-8111-111111111111"
const UPLOADED_FILE = "22222222-2222-4222-8222-222222222222"
for (const role of [undefined, "capture", "derivative"] as const) {
  test(`upload lifecycle headers: ${role ?? "independent original"}`, async () => {
    await withAccount(async () => {
      await using tmp = await tmpdir()
      const file = join(tmp.path, "source.wav")
      await writeFile(file, Buffer.from("bounded-upload-fixture"))
      const observed: Array<{ path: string; method: string; headers: Headers }> = []
      const network = spyOn(globalThis as { fetch: (url: Parameters<typeof fetch>[0], init?: RequestInit) => Promise<Response> }, "fetch").mockImplementation(async (url, init) => {
        const parsed = new URL(String(url))
        observed.push({ path: parsed.pathname, method: init!.method!, headers: new Headers(init!.headers) })
        if (parsed.pathname === "/api/v1/files/uploads") return Response.json({ fileId: UPLOADED_FILE, putUrl: "https://test-account.r2.cloudflarestorage.com/private-upload" })
        if (init!.method === "PUT") return new Response(null, { status: 200 })
        return Response.json({ id: UPLOADED_FILE })
      })
      try {
        const result = await upload(file, "audio/wav", 1024, role ? { sessionId: TRACKED_SESSION, role } : undefined)
        expect(result).toBe(UPLOADED_FILE)
        expect(observed.map(({ path, method }) => ({ path, method }))).toEqual([
          { path: "/api/v1/files/uploads", method: "POST" },
          { path: "/private-upload", method: "PUT" },
          { path: `/api/v1/files/${UPLOADED_FILE}/complete`, method: "POST" },
        ])
        expect(observed[0].headers.get("X-Allternit-Interpret-Session")).toBe(role ? TRACKED_SESSION : null)
        expect(observed[0].headers.get("X-Allternit-Interpret-Role")).toBe(role ?? null)
        expect([...observed[1].headers.entries()]).toEqual([["content-type", "audio/wav"]])
        expect(observed[2].headers.get("X-Allternit-Interpret-Session")).toBeNull()
        expect(observed[2].headers.get("X-Allternit-Interpret-Role")).toBeNull()
      } finally { network.mockRestore() }
    })
  })
}

test("missing session stops capture/context before file decoding or upload", async () => {
  await withAccount(async () => {
    const observed: string[] = []
    const network = spyOn(globalThis as { fetch: (url: Parameters<typeof fetch>[0], init?: RequestInit) => Promise<Response> }, "fetch").mockImplementation(async (url) => {
      observed.push(new URL(String(url)).pathname)
      return Response.json({ code: "not-found", message: "Session not found", requestId: UPLOADED_FILE, retryable: false }, { status: 404 })
    })
    try {
      const audioError = await audioInput(TRACKED_SESSION, "/missing-interpret-fixture.wav", "so").catch((error) => error)
      const contextError = await prepareContext(TRACKED_SESSION, "/missing-interpret-fixture.mp4", "video", "so").catch((error) => error)
      expect(audioError.failure.code).toBe("not-found")
      expect(contextError.failure.code).toBe("not-found")
      expect(observed).toEqual([`/api/v1/interpret/sessions/${TRACKED_SESSION}`, `/api/v1/interpret/sessions/${TRACKED_SESSION}`])
    } finally { network.mockRestore() }
  })
})
