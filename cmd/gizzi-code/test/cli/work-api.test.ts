// @ts-nocheck
/**
 * Work views (gizzi computers, run --on, /decisions, /pr, /projects,
 * /routines, artifact share). The network is the only thing mocked: each test
 * answers fetch the way the real route does and checks what the caller gets
 * and which route + body went out (the contract with allternit-api, the
 * engine and the cloud relay).
 */
import { afterEach, beforeEach, describe, expect, test } from "bun:test"

const realFetch = globalThis.fetch
let calls: Array<{ url: string; method: string; body?: any; auth?: string }>
let reply: (url: string, init: RequestInit) => Response

beforeEach(() => {
  calls = []
  process.env.ALLTERNIT_API_URL = "http://gw.test"
  process.env.GIZZI_ENGINE_URL = "http://engine.test"
  process.env.ALLTERNIT_CLOUD_URL = "http://cloud.test"
  globalThis.fetch = (async (input: any, init: RequestInit = {}) => {
    const url = String(input)
    const headers = (init.headers ?? {}) as Record<string, string>
    calls.push({
      url,
      method: init.method ?? "GET",
      body: typeof init.body === "string" && init.body ? JSON.parse(init.body) : undefined,
      auth: headers.Authorization,
    })
    return reply(url, init)
  }) as typeof fetch
})

afterEach(() => {
  globalThis.fetch = realFetch
  delete process.env.ALLTERNIT_API_TOKEN
})

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } })

const api = () => import("../../src/cli/work/api")

describe("decisions", () => {
  test("merges engine questions and approvals with the asking session's title", async () => {
    reply = (url) => {
      if (url.endsWith("/v1/question"))
        return json([{ id: "que_1", sessionID: "ses_a", questions: [{ question: "Which db?", options: [{ label: "pg" }] }] }])
      if (url.endsWith("/v1/permission"))
        return json([{ id: "per_1", sessionID: "ses_b", permission: "bash", patterns: ["rm -rf build"], metadata: { command: "rm -rf build" } }])
      if (url.endsWith("/session/ses_a")) return json({ title: "Bot: Ledger" })
      return json({}, 404)
    }
    const { listDecisions, approvalTarget, countDecisions } = await api()
    const list = await listDecisions()
    expect(list.map((d) => [d.kind, d.id, d.session ?? d.sessionID])).toEqual([
      ["question", "que_1", "Bot: Ledger"],
      ["approval", "per_1", "ses_b"],
    ])
    expect(approvalTarget(list[1])).toBe("rm -rf build")
    expect(await countDecisions()).toBe(2)
  })

  test("answers go to the engine reply routes in the engine's shapes", async () => {
    reply = () => json(true)
    const { answerQuestion, answerApproval } = await api()
    await answerQuestion("que_1", [["pg"], ["yes"]])
    await answerApproval("per_1", "always")
    expect(calls.map((c) => [c.method, c.url, c.body])).toEqual([
      ["POST", "http://engine.test/v1/question/que_1/reply", { answers: [["pg"], ["yes"]] }],
      ["POST", "http://engine.test/v1/permission/per_1/reply", { reply: "always" }],
    ])
  })

  test("count is undefined (badge hidden) when the engine is down", async () => {
    reply = () => {
      throw new TypeError("fetch failed")
    }
    const { countDecisions } = await api()
    expect(await countDecisions()).toBeUndefined()
  })
})

describe("computers", () => {
  test("start and stop post to the computer's lifecycle routes", async () => {
    reply = (url) => json({ id: "cmp_1", status: url.endsWith("/start") ? "running" : "stopped" })
    const { startComputer, stopComputer } = await api()
    expect((await startComputer("cmp_1")).status).toBe("running")
    expect((await stopComputer("cmp_1")).status).toBe("stopped")
    expect(calls.map((c) => `${c.method} ${c.url}`)).toEqual([
      "POST http://gw.test/api/v1/computers/cmp_1/start",
      "POST http://gw.test/api/v1/computers/cmp_1/stop",
    ])
  })

  test("pick matches an id first, then a name in any case", async () => {
    const { pick } = await api()
    const list = [
      { id: "rt_1", name: "Cloud" },
      { id: "Cloud", name: "other" },
    ]
    expect(pick(list, "Cloud")?.id).toBe("Cloud")
    expect(pick(list, "cloud")?.id).toBe("rt_1")
    expect(pick(list, "nope")).toBeUndefined()
  })

  test("run --on without an API key explains what is needed and sends nothing", async () => {
    reply = () => json({})
    const { runOnRuntime } = await api()
    await expect(runOnRuntime("rt_1", "hi")).rejects.toThrow(/ALLTERNIT_API_TOKEN/)
    expect(calls).toHaveLength(0)
  })

  test("run --on creates the session then sends the message through the relay", async () => {
    process.env.ALLTERNIT_API_TOKEN = "allternit_key"
    reply = (_url, init) => {
      const path = JSON.parse(String(init.body)).path
      return path === "/api/v1/agent-sessions" ? json({ id: "ses_r" }) : json({ ok: true })
    }
    const { runOnRuntime } = await api()
    const run = await runOnRuntime("rt_9", "fix the test", { model: { providerID: "claude-cli", modelID: "sonnet" } })
    expect(run.sessionID).toBe("ses_r")
    expect(run.web).toBe("https://ai.allternit.com/?runtime=rt_9&session=ses_r")
    expect(calls.every((c) => c.url === "http://cloud.test/api/v1/runtime-devices/rt_9/proxy")).toBe(true)
    expect(calls.every((c) => c.auth === "Bearer allternit_key")).toBe(true)
    expect(calls.map((c) => c.body.path)).toEqual(["/api/v1/agent-sessions", "/api/v1/agent-sessions/ses_r/messages"])
    expect(JSON.parse(calls[0].body.body).model).toEqual({ providerID: "claude-cli", modelID: "sonnet" })
    expect(JSON.parse(calls[1].body.body)).toEqual({ text: "fix the test" })
  })
})

describe("projects and routines", () => {
  test("project status chips come from metadata.status, which may be a JSON string", async () => {
    const { toProject } = await api()
    const p = toProject({
      id: "p1",
      title: "Launch",
      metadata: JSON.stringify({ kind: "bots", status: { lifecycle: "active", state: "at_risk", next_action: "Ship docs" } }),
    })
    expect(p).toMatchObject({ title: "Launch", kind: "bots", state: "at_risk", nextAction: "Ship docs", lifecycle: "active" })
    expect(toProject({ id: "p2", title: "x", metadata: "not json" }).state).toBeUndefined()
  })

  test("routines sort by next run with paused ones last, and pause is PUT { status }", async () => {
    reply = (_url, init) =>
      init.method === "PUT"
        ? json({ id: "r2", status: "paused" })
        : json([
            { id: "r1", name: "paused one", status: "paused", next_run_at: null },
            { id: "r2", name: "later", status: "active", next_run_at: "2026-11-11T00:00:00Z" },
            { id: "r3", name: "sooner", status: "active", next_run_at: "2026-11-10T00:00:00Z" },
          ])
    const { listRoutines, setRoutinePaused } = await api()
    expect((await listRoutines()).map((r) => r.id)).toEqual(["r3", "r2", "r1"])
    await setRoutinePaused("r2", true)
    expect(calls.at(-1)).toMatchObject({ method: "PUT", url: "http://gw.test/api/v1/automation/routines/r2", body: { status: "paused" } })
  })
})

describe("PR checks", () => {
  test("gh statusCheckRollup maps to pass/fail/pending and the footer chip", async () => {
    const { toBranchPR, prChip } = await api()
    const pr = toBranchPR({
      number: 123,
      title: "t",
      url: "u",
      state: "OPEN",
      isDraft: false,
      headRefName: "feat/x",
      statusCheckRollup: [
        { name: "build", conclusion: "SUCCESS", status: "COMPLETED" },
        { name: "lint", conclusion: "FAILURE", status: "COMPLETED" },
        { name: "e2e", conclusion: "", status: "IN_PROGRESS" },
        { context: "vercel", state: "SUCCESS" },
        { name: "skip", conclusion: "SKIPPED" },
      ],
    })
    expect(pr.checks.map((c) => c.state)).toEqual(["pass", "fail", "pending", "pass", "skip"])
    expect(prChip(pr)).toBe("PR #123 ✓2 ✗1 ●1")
  })
})

describe("artifact share", () => {
  test("share publishes the given version and returns the link", async () => {
    reply = () => json({ published: true, url: "https://a.allternit.app/x", version: 3 })
    const { shareArtifact } = await api()
    expect((await shareArtifact("art_1", 3)).url).toBe("https://a.allternit.app/x")
    expect(calls[0]).toMatchObject({ method: "POST", url: "http://gw.test/api/v1/content-artifacts/art_1/publish", body: { version: 3 } })
  })
})

describe("bots pause", () => {
  test("pause and resume PUT the switch as gizzi; get reads it", async () => {
    reply = (url, init) =>
      init.method === "PUT"
        ? json({ paused: JSON.parse(String(init.body)).paused, since: 1762700000, by: "gizzi" })
        : json({ paused: true, since: 1762700000, by: "gizzi" })
    const { setBotPause, getBotPause, describeBotPause } = await api()
    expect((await setBotPause(true)).paused).toBe(true)
    expect((await setBotPause(false)).paused).toBe(false)
    expect(calls.map((c) => [c.method, c.url, c.body])).toEqual([
      ["PUT", "http://gw.test/api/v1/bots/pause", { paused: true, by: "gizzi" }],
      ["PUT", "http://gw.test/api/v1/bots/pause", { paused: false, by: "gizzi" }],
    ])
    const state = await getBotPause()
    expect(describeBotPause(state)).toContain("All bots are paused since")
    expect(describeBotPause(state)).toContain("by gizzi")
    expect(describeBotPause({ paused: false, since: null, by: null })).toBe("Bots are running.")
  })

  test("an older runtime's 404 becomes the update message", async () => {
    reply = () => json({}, 404)
    const { getBotPause, setBotPause } = await api()
    await expect(getBotPause()).rejects.toThrow("too old for pause. Update it.")
    await expect(setBotPause(true)).rejects.toThrow("too old for pause. Update it.")
  })
})

describe("computers add", () => {
  const add = () => import("../../src/cli/work/add-computer")

  test("parse follows the six shared vectors", async () => {
    const { parseHost, HOST_PARSE_VECTORS } = await add()
    for (const v of HOST_PARSE_VECTORS) expect(parseHost(v.input)).toEqual(v.expected)
  })

  test("parse refuses a port out of range and says why", async () => {
    const { parseHost, parseHostOrThrow } = await add()
    expect(parseHost("box:0")).toBeNull()
    expect(parseHost("box:65536")).toBeNull()
    expect(() => parseHostOrThrow("box:70000")).toThrow(/port must be between 1 and 65535/)
    expect(() => parseHostOrThrow("not a host")).toThrow(/user@host/)
  })

  test("hostForApi drops IPv6 brackets and formatHost omits defaults", async () => {
    const { hostForApi, formatHost } = await add()
    expect(hostForApi("[fe80::1]")).toBe("fe80::1")
    expect(hostForApi("box.local")).toBe("box.local")
    expect(formatHost({ user: "root", host: "box", port: 22 })).toBe("root@box")
    expect(formatHost({ user: "ops", host: "fe80::1", port: 2222 })).toBe("ops@[fe80::1]:2222")
  })

  test("connect answers map to one state each, unknown is an error", async () => {
    const { mapConnectAnswer, describeResult } = await add()
    expect(mapConnectAnswer({ id: "c1", status: "connected", success: true, key_installed: true }).state).toBe("connected")
    expect(mapConnectAnswer({ status: "auth_failed", message: "Permission denied" }).state).toBe("auth_failed")
    expect(mapConnectAnswer({ status: "unreachable" }).state).toBe("unreachable")
    expect(mapConnectAnswer({ status: "disconnected" }).state).toBe("error")
    expect(mapConnectAnswer({ status: "connected", success: false }).state).toBe("error")
    const changed = mapConnectAnswer({ status: "host_key_changed", fingerprint: "SHA256:new", expected_fingerprint: "SHA256:old" })
    const text = describeResult(changed, "root@box").join("\n")
    expect(text).toContain("SHA256:new")
    expect(text).toContain("SHA256:old")
  })

  test("add saves the host with the only vault key, then connects", async () => {
    reply = (url) => {
      if (url.endsWith("/api/v1/ssh-keys")) return json([{ id: "key_1", name: "Gizzi", public_key: "ssh-ed25519 AAA" }])
      if (url.endsWith("/api/v1/ssh-connections")) return json({ id: "ssh_1" }, 201)
      return json({ id: "ssh_1", status: "connected", success: true, computer_id: "cmp_9" })
    }
    const { addComputer, parseHost } = await add()
    const r = await addComputer(parseHost("deploy@[fe80::1]:2200")!, {})
    expect(r.state).toBe("connected")
    expect(r.computerId).toBe("cmp_9")
    expect(calls.map((c) => `${c.method} ${c.url}`)).toEqual([
      "GET http://gw.test/api/v1/ssh-keys",
      "POST http://gw.test/api/v1/ssh-connections",
      "POST http://gw.test/api/v1/ssh-connections/ssh_1/connect",
    ])
    expect(calls[1].body).toMatchObject({ host: "fe80::1", port: 2200, username: "deploy", auth_type: "key", key_id: "key_1" })
  })

  test("--trust-new-key connects first, trusts only the key the server shows, prints both fingerprints", async () => {
    const saved = [{ id: "ssh_1", host: "box", port: 22, username: "root", key_id: "key_1", host_key_fingerprint: "SHA256:old" }]
    const changed = { id: "ssh_1", status: "host_key_changed", fingerprint: "SHA256:new", expected_fingerprint: "SHA256:old" }
    reply = (url) => {
      if (url.endsWith("/api/v1/ssh-connections")) return json(saved)
      if (url.endsWith("/connect")) return json(changed)
      return json({ id: "ssh_1", status: "connected", success: true, fingerprint: "SHA256:new" })
    }
    const { trustNewKey, describeTrust, parseHost } = await add()
    const ok = await trustNewKey(parseHost("root@box")!, " SHA256:new ")
    expect(ok.state).toBe("connected")
    expect(calls.map((c) => `${c.method} ${c.url}`)).toEqual([
      "GET http://gw.test/api/v1/ssh-connections",
      "POST http://gw.test/api/v1/ssh-connections/ssh_1/connect",
      "POST http://gw.test/api/v1/ssh-connections/ssh_1/trust-host-key",
    ])
    expect(calls[2].body).toEqual({ fingerprint: "SHA256:new" })
    expect(describeTrust(ok, "root@box").join("\n")).toContain("SHA256:new")

    // A different fingerprint is never sent to trust-host-key.
    calls.length = 0
    const wrong = await trustNewKey(parseHost("root@box")!, "SHA256:evil")
    expect(wrong.trustRefused).toMatchObject({ code: "fingerprint_mismatch", seenFingerprint: "SHA256:new", givenFingerprint: "SHA256:evil" })
    expect(calls.some((c) => c.url.endsWith("/trust-host-key"))).toBe(false)
    const text = describeTrust(wrong, "root@box").join("\n")
    expect(text).toContain("SHA256:new")
    expect(text).toContain("SHA256:evil")

    // The runtime's 409 is a refusal with its fingerprints.
    calls.length = 0
    reply = (url) => {
      if (url.endsWith("/api/v1/ssh-connections")) return json(saved)
      if (url.endsWith("/connect")) return json(changed)
      return json({ error: "host_key_not_seen", message: "Connect again first.", seen_fingerprint: null, given_fingerprint: "SHA256:new", trusted_fingerprint: "SHA256:old" }, 409)
    }
    const refused = await trustNewKey(parseHost("root@box")!, "SHA256:new")
    expect(refused.trustRefused).toMatchObject({ code: "host_key_not_seen", givenFingerprint: "SHA256:new", trustedFingerprint: "SHA256:old" })

    // No pinned saved server: a plain reason.
    reply = () => json([{ ...saved[0], host_key_fingerprint: null }])
    await expect(trustNewKey(parseHost("root@box")!, "SHA256:new")).rejects.toThrow(/no trusted key yet/)
  })

  test("one-time password goes only in the connect body", async () => {
    reply = () => json({ id: "ssh_1", status: "connected", success: true, key_installed: true })
    const { connectConnection } = await add()
    const r = await connectConnection("ssh_1", "key_1", "hunter2")
    expect(r.keyInstalled).toBe(true)
    expect(calls[0].body).toEqual({ one_time_password: "hunter2" })
    expect(JSON.stringify(r)).not.toContain("hunter2")
  })

  test("a gated or missing route gives a reason, never success", async () => {
    reply = () => json({ code: "local_runtime_only", message: "Only the Allternit runtime on your own computer can read its SSH config." }, 404)
    const { listConfigHosts, discoverHosts } = await add()
    await expect(listConfigHosts()).rejects.toThrow(/own computer/)
    reply = () => new Response("", { status: 404 })
    await expect(discoverHosts()).rejects.toThrow(/not available on this runtime/)
  })

  test("no vault key or several keys ask for --key or --new-key", async () => {
    const { resolveKey } = await add()
    reply = () => json([])
    await expect(resolveKey({})).rejects.toThrow(/--new-key/)
    reply = () => json([{ id: "a", name: "A" }, { id: "b", name: "B" }])
    await expect(resolveKey({})).rejects.toThrow(/--key/)
    expect((await resolveKey({ key: "b" })).id).toBe("b")
  })

  test("selection accepts lists, ranges and all", async () => {
    const { parseSelection } = await add()
    expect(parseSelection("1,3", 4)).toEqual([0, 2])
    expect(parseSelection("2-4", 4)).toEqual([1, 2, 3])
    expect(parseSelection("all", 2)).toEqual([0, 1])
    expect(() => parseSelection("9", 4)).toThrow(/outside/)
  })
})
