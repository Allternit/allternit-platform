import { afterEach, expect, test } from "bun:test"
import { speechLanguage, transcribePcm } from "../../src/cli/ui/ink-app/services/localVoiceSTT"

const realFetch = globalThis.fetch
const realUrl = process.env.ALLTERNIT_VOICE_URL
afterEach(() => {
  globalThis.fetch = realFetch
  if (realUrl === undefined) delete process.env.ALLTERNIT_VOICE_URL
  else process.env.ALLTERNIT_VOICE_URL = realUrl
})

function answer(...responses: Response[]) {
  delete process.env.ALLTERNIT_VOICE_URL
  const languages: unknown[] = []
  globalThis.fetch = (async (_url: unknown, init: { body: FormData }) => {
    languages.push(init.body.get("language"))
    return responses.shift()!
  }) as unknown as typeof fetch
  return languages
}

const downloading = (extra: object) =>
  Response.json({ code: "voice_pack_downloading", retry_after_secs: 0, ...extra }, { status: 503 })
const audio = Buffer.alloc(3200)

test("speech language comes from the setting, else the reduced system locale", () => {
  expect(speechLanguage("spanish", "en-US")).toBe("es")
  expect(speechLanguage("Español", "en-US")).toBe("es")
  expect(speechLanguage("Brazilian Portuguese", "en-US")).toBe("pt")
  expect(speechLanguage("ar-EG", "en-US")).toBe("ar-EG")
  expect(speechLanguage("somali", "en-US")).toBe("so")
  expect(speechLanguage(undefined, "ar-EG")).toBe("ar")
  expect(speechLanguage(undefined, "zh-Hant-TW")).toBe("zh-Hant")
  expect(speechLanguage("  ", "nb-NO")).toBe("no-Bokmål")
})

test("a downloading pack reports size and progress from the service, then listens", async () => {
  const languages = answer(
    downloading({ pack: "tinyasr-en-es-it-pt", size_bytes: 32201841, pct: 0.41 }),
    downloading({ pack: "tinyasr-en-es-it-pt", size_bytes: null, pct: null }),
    Response.json({ text: " hello " }),
  )
  const status: string[] = []
  expect(await transcribePcm(audio, "en", { onStatus: (message) => status.push(message) })).toBe("hello")
  expect(status).toEqual([
    "Getting English speech  32 MB  41%",
    "Getting English speech",
    "Listening on this computer (English)",
  ])
  expect(languages).toEqual(["en", "en", "en"])
})

test("today's Moonshine pack is named English whatever was asked", async () => {
  answer(downloading({ pack: "small", size_bytes: 39000000, pct: 0 }), Response.json({ text: "hi" }))
  const status: string[] = []
  await transcribePcm(audio, "es", { onStatus: (message) => status.push(message) })
  expect(status).toEqual(["Getting English speech  39 MB  0%", "Listening on this computer (English)"])
})

test("language errors are plain and nothing is sent elsewhere", async () => {
  const languages = answer(
    Response.json({ code: "language_unavailable", language: "so", managed_route: "azure" }, { status: 422 }),
  )
  await expect(transcribePcm(audio, "so")).rejects.toThrow(
    "Somali speech is not available on this computer. Your audio was not sent anywhere else.",
  )
  expect(languages).toEqual(["so"])
  answer(Response.json({ code: "language_unknown", language: "auto" }, { status: 422 }))
  await expect(transcribePcm(audio, "auto")).rejects.toThrow("Could not tell which language you spoke.")
})

test("cancelling stops waiting for a download", async () => {
  answer(downloading({ pack: "small", retry_after_secs: 60 }))
  const abort = new AbortController()
  await expect(
    transcribePcm(audio, "en", { signal: abort.signal, onStatus: () => abort.abort() }),
  ).rejects.toThrow()
})
