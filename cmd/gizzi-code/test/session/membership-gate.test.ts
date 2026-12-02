// Project attach/detach (allternit-api) vs turns started in the engine itself
// (TUI, routines, bots, remote control). Regression for the race where an
// attach passed a status snapshot and then a direct engine turn started under
// it (Unified Projects, dag_198420).
import { afterEach, describe, expect, test } from "bun:test"
import { Instance } from "../../src/runtime/context/project/instance"
import { Server } from "../../src/runtime/server/server"
import { MembershipGate } from "../../src/runtime/session/membership-gate"
import { SessionPrompt } from "../../src/runtime/session/prompt"
import { SessionStatus } from "../../src/runtime/session/status"
import { tmpdir } from "../fixture/fixture"

afterEach(() => MembershipGate.reset())

describe("membership gate", () => {
  test("attach is refused while an engine turn runs, and every turn exit frees it", async () => {
    await using tmp = await tmpdir()
    await Instance.provide({
      directory: tmp.path,
      fn: async () => {
        MembershipGate.begin("ses_running")
        expect(MembershipGate.hold("ses_running", false)).toBeUndefined()
        // cancel() is the single exit for finish, error, abort and Stop.
        SessionPrompt.cancel("ses_running")
        expect(MembershipGate.hold("ses_running", false)?.token).toBeString()
      },
    })
  })

  test("a turn arriving mid-attach waits for the release, then starts", async () => {
    const hold = MembershipGate.hold("ses_attach", false)!
    let started = false
    const turn = MembershipGate.whenOpen("ses_attach").then(() => {
      MembershipGate.begin("ses_attach")
      started = true
    })
    await Bun.sleep(20)
    expect(started).toBe(false)
    expect(MembershipGate.hold("ses_attach", false)).toBeUndefined()
    expect(MembershipGate.release("ses_attach", "not-the-token")).toBe(false)
    expect(started).toBe(false)
    expect(MembershipGate.release("ses_attach", hold.token)).toBe(true)
    await turn
    expect(started).toBe(true)
    // The turn that won now refuses the next attach.
    expect(MembershipGate.hold("ses_attach", false)).toBeUndefined()
  })

  test("a stale hold from a crashed caller expires instead of wedging the session", async () => {
    MembershipGate.hold("ses_stale", false, 1) // clamped to the 1 s minimum
    expect(MembershipGate.held("ses_stale")).toBe(true)
    const waited = Date.now()
    await MembershipGate.whenOpen("ses_stale")
    expect(Date.now() - waited).toBeLessThan(5_000)
    expect(MembershipGate.held("ses_stale")).toBe(false)
  })

  test("the HTTP hold allternit-api takes honours busy status and its own token", async () => {
    await using tmp = await tmpdir()
    const call = (method: string, path: string, body?: unknown) => {
      const url = new URL(`http://gizzi.internal/v1/session/${path}`)
      url.searchParams.set("directory", tmp.path)
      return Server.App().fetch(
        new Request(url.toString(), {
          method,
          headers: { "content-type": "application/json" },
          body: body === undefined ? undefined : JSON.stringify(body),
        }),
      )
    }
    const first = await call("POST", "ses_http/membership-hold", { ttlMs: 15_000 })
    expect(first.status).toBe(200)
    const { token } = (await first.json()) as { token: string }
    expect((await call("POST", "ses_http/membership-hold", {})).status).toBe(409)
    expect(await (await call("DELETE", "ses_http/membership-hold/stale")).json()).toBe(false)
    expect(await (await call("DELETE", `ses_http/membership-hold/${token}`)).json()).toBe(true)

    // A turn the session reports busy (a terminal-live turn, environment
    // setup) refuses the hold even with no SessionPrompt state in this process.
    await Instance.provide({ directory: tmp.path, fn: () => SessionStatus.set("ses_busy", { type: "busy" }) })
    expect((await call("POST", "ses_busy/membership-hold", {})).status).toBe(409)
  })
})
