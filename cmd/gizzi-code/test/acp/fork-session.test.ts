import { afterEach, describe, expect, test } from "bun:test"
import { ACP } from "@/runtime/integrations/acp/agent"
import { Instance } from "../../src/runtime/context/project/instance"
import { Session } from "../../src/runtime/session"
import { tmpdir } from "../fixture/fixture"

/**
 * The real ACP agent and real sessions. Only the edges are faked: the SDK client
 * (HTTP to the server) and the ACP connection (stdio to the editor).
 */

function setup() {
  const updates: any[] = []
  let forkedID = ""
  const history = () => [
    {
      info: { id: "msg_fork_1", role: "user", sessionID: forkedID },
      parts: [{ id: "prt_fork_1", type: "text", text: "earlier question", sessionID: forkedID }],
    },
  ]
  const sdk: any = {
    globalEvents: async function* ({ signal }: { signal: AbortSignal }) {
      await new Promise((resolve) => signal.addEventListener("abort", resolve, { once: true }))
    },
    config: {
      get: async () => ({ data: {} }),
      providers: async () => ({ data: { providers: [] } }),
    },
    agent: { list: async () => ({ data: [{ name: "build", description: "Build", mode: "primary" }] }) },
    session: {
      fork: async () => {
        forkedID = (await Session.create({ title: "forked" })).id
        return { data: { id: forkedID } }
      },
      messages: async () => ({ data: history() }),
    },
  }
  const connection: any = {
    sessionUpdate: async (note: any) => {
      updates.push(note)
    },
  }
  const agent = new ACP.Agent(connection, { sdk, defaultModel: { providerID: "p", modelID: "m" } })
  const kinds = () => updates.map((u) => u.update?.sessionUpdate)
  return { agent, kinds }
}

const savedFlag = process.env.GIZZI_ACP_FORK_REPLAY
afterEach(() => {
  if (savedFlag === undefined) delete process.env.GIZZI_ACP_FORK_REPLAY
  else process.env.GIZZI_ACP_FORK_REPLAY = savedFlag
})

describe("ACP fork", () => {
  test("fork returns the new session id and sends no history updates; with the replay flag it sends them", async () => {
    delete process.env.GIZZI_ACP_FORK_REPLAY
    await using tmp = await tmpdir({ git: true })
    await Instance.provide({
      directory: tmp.path,
      fn: async () => {
        const plain = setup()
        const res = await plain.agent.unstable_forkSession({ sessionId: "ses_parent", cwd: tmp.path, mcpServers: [] })
        expect(res.sessionId).toMatch(/^ses_/)
        expect(plain.kinds()).not.toContain("user_message_chunk")
        expect(plain.kinds()).not.toContain("agent_message_chunk")

        const viaMeta = setup()
        await viaMeta.agent.unstable_forkSession({
          sessionId: "ses_parent",
          cwd: tmp.path,
          mcpServers: [],
          _meta: { "allternit.dev/replay": true },
        })
        expect(viaMeta.kinds()).toContain("user_message_chunk")

        process.env.GIZZI_ACP_FORK_REPLAY = "1"
        const viaEnv = setup()
        await viaEnv.agent.unstable_forkSession({ sessionId: "ses_parent", cwd: tmp.path, mcpServers: [] })
        expect(viaEnv.kinds()).toContain("user_message_chunk")
      },
    })
  })
})
