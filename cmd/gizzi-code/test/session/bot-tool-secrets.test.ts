import { afterEach, describe, expect, test } from "bun:test"
import { existsSync } from "fs"
import os from "os"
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

  test("a command that reads a held key does not run, and the owner is asked once", async () => {
    const asked: any[] = []
    const server = Bun.serve({
      port: 0,
      fetch: async (request) => {
        const body = (await request.json()) as any
        asked.push({ path: new URL(request.url).pathname, ...body })
        return Response.json({ ready: [], held: body.refs.map((r: any) => ({ key: r.key, approval_id: "gap_1", state: "waiting" })) })
      },
    })
    const before = { url: process.env.ALLTERNIT_API_URL, token: process.env.ALLTERNIT_API_TOKEN }
    process.env.ALLTERNIT_API_URL = `http://127.0.0.1:${server.port}`
    process.env.ALLTERNIT_API_TOKEN = "made-up-token"
    try {
      BotToolSecrets.register(session, {}, { agentId: "b1", sessionId: "chat_1", keys: { DEMO_KEY: "ask", OLD_KEY: "no_rule" } })
      const marker = path.join(os.tmpdir(), `bot-key-${process.pid}`)
      for (const read of [`"$DEMO_KEY"`, "${DEMO_KEY}", `$(printenv DEMO_KEY)`, `$(node -p 'process.env.DEMO_KEY')`, `$(python3 -c 'import os; print(os.environ["DEMO_KEY"])')`]) {
        const { output } = await run(session, `touch ${marker}; echo ${read}`)
        expect(output).toContain("did not run")
        expect(output).toContain("DEMO_KEY: the owner")
      }
      expect(existsSync(marker)).toBe(false)
      expect(asked).toEqual([
        { path: "/api/v1/agents/b1/secrets/resolve", refs: [{ name: "DEMO_KEY", key: "DEMO_KEY" }], ask: true, session_id: "chat_1" },
      ])
      expect((await run(session, "echo $OLD_KEY")).output).toContain("choose a rule for it in Vault")
      // Naming a key without reading it, or a longer name, is an ordinary command.
      expect((await run(session, "echo DEMO_KEY $DEMO_KEY_2 is set")).output).toContain("DEMO_KEY is set")
      expect(asked.length).toBe(1)
    } finally {
      server.stop(true)
      for (const [name, value] of [["ALLTERNIT_API_URL", before.url], ["ALLTERNIT_API_TOKEN", before.token]] as const) {
        if (value === undefined) delete process.env[name]
        else process.env[name] = value
      }
    }
  })
})
