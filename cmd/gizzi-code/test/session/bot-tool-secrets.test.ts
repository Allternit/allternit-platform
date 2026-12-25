import { afterEach, describe, expect, test } from "bun:test"
import path from "path"
import { BashTool } from "../../src/runtime/tools/builtins/bash"
import { BotToolSecrets } from "../../src/runtime/session/bot-tool-secrets"
import { SecretRedactor } from "../../src/runtime/session/environment/redactor"
import { Instance } from "../../src/project/instance"

const VALUE = "made-up-value-1234"
const session = "ses_bot_keys"
const context = (sessionID: string) =>
  ({
    sessionID,
    messageID: "",
    callID: "",
    agent: "build",
    abort: AbortSignal.any([]),
    messages: [],
    metadata: () => {},
    ask: async () => {},
  }) as any

const run = (sessionID: string, command: string) =>
  Instance.provide({
    directory: path.join(__dirname, "../.."),
    fn: async () => (await BashTool.init()).execute({ command, description: "Check a key" }, context(sessionID)),
  })

afterEach(() => {
  BotToolSecrets.dispose(session)
  BotToolSecrets.dispose("ses_other")
})

describe("BotToolSecrets", () => {
  // A name that does not look like a credential must be masked too.
  test("a command gets the key and its output is masked", async () => {
    const release = BotToolSecrets.register(session, { DEMO_LOGIN: VALUE })
    const result = await run(session, `printf %s "$DEMO_LOGIN" | wc -c; echo "$DEMO_LOGIN"`)
    expect(result.output).toContain(String(VALUE.length))
    expect(JSON.stringify(result)).not.toContain(VALUE)
    release()
  })

  test("other sessions and later turns get nothing; the mask stays until the session is removed", async () => {
    const release = BotToolSecrets.register(session, { DEMO_LOGIN: VALUE })
    expect(BotToolSecrets.env("ses_other")).toEqual({})
    release()
    expect(BotToolSecrets.env(session)).toEqual({})
    expect(SecretRedactor.text(`saved ${VALUE}`)).not.toContain(VALUE)
    BotToolSecrets.dispose(session)
    expect(SecretRedactor.text(`saved ${VALUE}`)).toContain(VALUE)
  })

  test("an earlier turn ending does not drop a newer turn's keys", () => {
    const first = BotToolSecrets.register(session, { DEMO_LOGIN: VALUE })
    const second = BotToolSecrets.register(session, { DEMO_LOGIN: "made-up-value-5678" })
    first()
    expect(BotToolSecrets.env(session)).toEqual({ DEMO_LOGIN: "made-up-value-5678" })
    second()
  })

  test("names that change how commands run, bad names and non-strings are ignored", () => {
    BotToolSecrets.register(session, { PATH: "/x", LD_PRELOAD: "/x", BASH_ENV: "/x", "BAD-NAME": "x", COUNT: 3, OK_KEY: VALUE })
    expect(BotToolSecrets.env(session)).toEqual({ OK_KEY: VALUE })
    BotToolSecrets.register("ses_other", "not an object")
    expect(BotToolSecrets.env("ses_other")).toEqual({})
  })
})
