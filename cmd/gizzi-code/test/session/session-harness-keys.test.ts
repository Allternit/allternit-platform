import { expect, test } from "bun:test"
import { Session } from "../../src/runtime/session"

test("a session keeps the harness mode and command, never a key", () => {
  const value = "made-up-provider-value"
  const kept = Session.harnessWithoutKeys({
    mode: "subprocess",
    byok: { openai: { apiKey: value, baseURL: "https://x.example" } },
    cloud: { baseURL: "https://cloud.example", accessToken: value, refreshToken: value },
    subprocess: { command: "python bot.py", cwd: "/work", env: { DEMO: value } },
  })
  expect(kept).toEqual({ mode: "subprocess", subprocess: { command: "python bot.py", cwd: "/work" } })
  expect(Session.harnessWithoutKeys(null)).toBeUndefined()
})
