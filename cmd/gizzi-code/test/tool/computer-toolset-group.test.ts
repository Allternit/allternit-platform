import { describe, expect, test } from "bun:test"
import { Instance } from "../../src/project/instance"
import { Session } from "../../src/runtime/session"
import { Identifier } from "../../src/shared/id/id"
import { tmpdir } from "../fixture/fixture"
import { runToolsetCall } from "../../src/runtime/tools/computer-toolset"
import { PermissionNext } from "../../src/runtime/tools/guard/permission/next"

/**
 * Agents wall G2: the root-session walk behind `session_id`, the new run
 * generation after a stop, and a turn's
 * grouped approval redeemed with the identical input. Real session store and
 * real tool code; only the executor (allternit-api, the network edge) is a
 * scripted fake.
 */

const screen = { width: 1440, height: 900, scale: 1 }
const ok = (text: string) => ({ status: 200, body: { is_error: false, content: [{ type: "text", text }], screen } })

function makeCtx(sessionID: string, messageID = Identifier.ascending("message")) {
  const asks: any[] = []
  const ctx = {
    sessionID,
    messageID,
    callID: "",
    agent: "build",
    abort: AbortSignal.any([]),
    messages: [],
    metadata: () => {},
    ask: async (req: any) => {
      asks.push(req)
    },
  }
  return { ctx, asks }
}

function executor(extra: Record<string, unknown> = {}) {
  const runs: any[] = []
  const preflights: any[] = []
  const approvals: Array<{ id: string; scope: string }> = []
  return {
    runs,
    preflights,
    approvals,
    client: {
      async run(_id: string, req: any) {
        runs.push(req)
        return ok(`${req.member} done`)
      },
      async schema() {
        return undefined
      },
      async approve(id: string) {
        approvals.push({ id, scope: "once" })
        return true
      },
      ...extra,
    } as any,
  }
}

describe("computer toolset G2", () => {
  test("an ask answered somewhere else takes its prompt back and sends no human-done", async () => {
    await using tmp = await tmpdir({ git: true })
    await Instance.provide({
      directory: tmp.path,
      fn: async () => {
        const session = await Session.create({})
        const asked = Promise.withResolvers<void>()
        const withdrawn = Promise.withResolvers<void>()
        let done = 0
        const fake = executor({
          async run() {
            await withdrawn.promise
            return ok("resumed")
          },
          async *events() {
            const data = { run_id: session.id, ask_id: "ask_1", reason: "sign in", app: { name: "Safari" } }
            yield { type: "computer.human_requested", ts: "1", data }
            await asked.promise
            yield { type: "computer.human_resumed", ts: "2", data }
            await new Promise(() => {})
          },
          async humanDone() {
            done++
            return "ok" as const
          },
        })
        let summary = ""
        const { ctx } = makeCtx(session.id)
        ctx.ask = async (req: any) => {
          summary = req.metadata.summary
          const reply = PermissionNext.ask({
            ...req,
            sessionID: session.id,
            ruleset: [{ permission: req.permission, pattern: "*", action: "ask" }],
          })
          reply.catch(() => withdrawn.resolve())
          setTimeout(() => asked.resolve(), 50)
          await reply
        }
        const deps = { executor: fake.client, computerId: "elsewhere", grid: false }
        const out = await runToolsetCall("computer", { action: "request_human", reason: "sign in" }, ctx as any, deps)
        expect(out.output).toContain("resumed")
        expect(summary).toBe("Safari needs you: sign in")
        expect(done).toBe(0)
      },
    })
  })

  test("a call from a grandchild session sends the root session as session_id and keeps its own run_id", async () => {
    await using tmp = await tmpdir({ git: true })
    await Instance.provide({
      directory: tmp.path,
      fn: async () => {
        const root = await Session.create({})
        const child = await Session.create({ parentID: root.id })
        const grandchild = await Session.create({ parentID: child.id })
        const fake = executor()
        const { ctx } = makeCtx(grandchild.id)
        await runToolsetCall("computer", { action: "screenshot" }, ctx as any, {
          executor: fake.client,
          computerId: "this-device",
          grid: false,
        })
        expect(fake.runs).toHaveLength(1)
        expect(fake.runs[0].session_id).toBe(root.id)
        expect(fake.runs[0].run_id).toBe(grandchild.id)
      },
    })
  })

  test("after a stop the same turn stays stopped and the person's next message gets a new run id", async () => {
    await using tmp = await tmpdir({ git: true })
    await Instance.provide({
      directory: tmp.path,
      fn: async () => {
        const session = await Session.create({})
        const stoppedRun = session.id
        const fake = executor({
          // The server refuses the stopped run for good; any other run works.
          async run(_id: string, req: any) {
            fake.runs.push(req)
            if (req.run_id === stoppedRun) {
              return {
                status: 409,
                body: { is_error: true, error: "run_stopped", content: [{ type: "text", text: "This run was stopped. Stop now and do not retry." }], screen },
              }
            }
            return ok(`${req.member} done`)
          },
        })
        const deps = { executor: fake.client, computerId: "this-device", grid: false }
        const user1 = { info: { id: Identifier.ascending("message"), role: "user" }, parts: [] }
        const turn1 = { ...makeCtx(session.id).ctx, messages: [user1] }
        // A later step of the same turn: a new assistant message, same user message.
        const turn1Later = { ...makeCtx(session.id).ctx, messages: [user1] }
        const user2 = { info: { id: Identifier.ascending("message"), role: "user" }, parts: [] }
        const turn2 = { ...makeCtx(session.id).ctx, messages: [user1, user2] }

        const first = await runToolsetCall("computer", { action: "screenshot" }, turn1 as any, deps).catch((e) => e)
        expect(first.message).toBe("The agent was stopped.")
        const again = await runToolsetCall("computer", { action: "screenshot" }, turn1Later as any, deps).catch((e) => e)
        expect(again.message).toBe("The agent was stopped.")
        const next = await runToolsetCall("computer", { action: "screenshot" }, turn2 as any, deps)
        expect(next.output).toBe("screenshot done")

        expect(fake.runs.map((r: any) => r.run_id)).toEqual([session.id, session.id, `${session.id}:g1`])
        expect(fake.runs.every((r: any) => r.session_id === session.id)).toBe(true)
      },
    })
  })

  test("two sibling calls ask once, then each is sent with the grant and the identical input", async () => {
    await using tmp = await tmpdir({ git: true })
    await Instance.provide({
      directory: tmp.path,
      fn: async () => {
        const session = await Session.create({})
        const fake = executor({
          async preflight(_id: string, body: any) {
            fake.preflights.push(body)
            return {
              status: 200,
              body: {
                calls: body.calls.map((c: any, index: number) => ({
                  index,
                  call_index: c.call_index,
                  member: c.member,
                  status: "grouped",
                  approval_id: "ap_batch",
                  action_hash: `h${index}`,
                })),
                approval: {
                  approval_id: "ap_batch",
                  kind: "batch",
                  count: 2,
                  title: "Ada wants to type 2 things in Notes",
                  items: [
                    { label: "Type into Title", action_hash: "h0", label_source: "screen" },
                    { label: "Type into Body", action_hash: "h1", label_source: "screen" },
                  ],
                  action_class: "computer.type@com.apple.Notes",
                  task_grant_offered: true,
                },
              },
            }
          },
          async approveWith(id: string, scope: string) {
            fake.approvals.push({ id, scope })
            return { ok: true, status: 200, scope }
          },
        })
        const { ctx, asks } = makeCtx(session.id)
        const deps = { executor: fake.client, computerId: "this-device", grid: false }
        const [a, b] = await Promise.all([
          runToolsetCall("computer", { action: "type", text: "Groceries", step: "type the title" }, ctx as any, deps),
          runToolsetCall("computer", { action: "type", text: "milk, eggs", step: "type the body" }, ctx as any, deps),
        ])
        expect([a.output, b.output]).toEqual(["type done", "type done"])

        // One preflight listing both calls, one prompt, one approval.
        expect(fake.preflights).toHaveLength(1)
        expect(fake.preflights[0].calls.map((c: any) => c.input.text)).toEqual(["Groceries", "milk, eggs"])
        expect(asks).toHaveLength(1)
        expect(asks[0].metadata.kind).toBe("batch")
        expect(asks[0].metadata.summary).toBe("Ada wants to type 2 things in Notes\n1. Type into Title\n2. Type into Body")
        expect(asks[0].metadata.options.map((o: any) => o.label)).toEqual(["Approve 2", "For this task", "Deny"])
        expect(fake.approvals).toEqual([{ id: "ap_batch", scope: "once" }])

        // Each real call redeems the grant with exactly the input it was listed with.
        expect(fake.runs).toHaveLength(2)
        for (const [i, listed] of fake.preflights[0].calls.entries()) {
          const sent = fake.runs.find((r: any) => r.call_index === listed.call_index)
          expect(sent.approval_grant).toBe("ap_batch")
          expect(sent.input).toEqual(listed.input)
          expect(JSON.stringify(sent.input)).toBe(JSON.stringify(listed.input))
          expect(Object.keys(sent.input)).toEqual(Object.keys(fake.preflights[0].calls[i].input))
        }
      },
    })
  })

  test("a yes typed in the terminal fills a login only after the person approves it in the app", async () => {
    await using tmp = await tmpdir({ git: true })
    await Instance.provide({
      directory: tmp.path,
      fn: async () => {
        const session = await Session.create({})
        for (const [answer, filled] of [["approved", true], ["denied", false], ["expired", false]] as const) {
          const fake = executor({
            async run(_id: string, req: any) {
              if (req.approval_grant) {
                fake.runs.push(req)
                return ok("filled")
              }
              return {
                status: 409,
                body: { is_error: true, error: "approval_required", approval_id: "ap_login", kind: "credential", credential: { name: "bank", domain: "bank.example" }, content: [], screen },
              }
            },
            // The server refuses this runtime's own approve: it carries no person.
            approve: async () => false,
            approvalStatus: async () => answer,
          })
          const { ctx, asks } = makeCtx(session.id)
          const deps = { executor: fake.client, computerId: "this-device", grid: false }
          const call = runToolsetCall("computer", { action: "use_credential", name: "bank" }, ctx as any, deps)
          if (filled) expect((await call).output).toContain("filled")
          else await expect(call).rejects.toThrow("not approved")
          expect(asks).toHaveLength(1)
          expect(fake.runs).toHaveLength(filled ? 1 : 0)
        }
      },
    })
  })
})
