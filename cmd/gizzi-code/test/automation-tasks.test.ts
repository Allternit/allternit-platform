import { afterEach, describe, expect, test } from "bun:test"
import path from "node:path"
import { COMMANDS } from "../src/cli/commands/registry"
import { Instance } from "../src/runtime/context/project/instance"
import { AutomationTasks } from "../src/runtime/primitives/automation-tasks"
import { GrepTool, isEnvFile } from "../src/runtime/tools/builtins/grep"
import { PermissionNext } from "../src/runtime/tools/guard/permission/next"
import { tmpdir } from "./fixture/fixture"
import { answered, approvalLink, approveBlocked, reviewBlocked, reviewLines, taskApprovalOf, waitForAnswer } from "../src/runtime/services/api/automation-review"
import { answerReadyApprove } from "../src/runtime/services/api/inbox-ready"
import type { Approval } from "../src/runtime/services/api/automations"

const fixture = async (name: string) =>
  (await Bun.file(path.join(import.meta.dir, "../../../docs/contracts/automation-tasks/fixtures", name)).json()).approval as Approval

describe("a review in the terminal", () => {
  test("shows every person, every text and the notices as sent", async () => {
    const approval = await fixture("approval-text-3.json")
    const shown = reviewLines(approval).join("\n")
    expect(reviewBlocked(approval)).toBeNull()
    for (const item of approval.items) {
      expect(shown).toContain(String(item.action.to))
      expect(shown).toContain(String(item.action.body))
      expect(shown).toContain(item.display.fromLabel!)
    }
    for (const notice of approval.notices) expect(shown).toContain(notice)
  })

  test("a call says who, why, how long and how often", async () => {
    const approval = await fixture("approval-call-2-tries.json")
    const shown = reviewLines(approval).join("\n")
    for (const said of ["+16125550142", "Ask when the open invoice will be paid.", "5 minutes", "up to 2", ...approval.notices]) expect(shown).toContain(said)
  })

  test("an address the label leaves out is shown, and what can't be shown can't be answered", async () => {
    const approval = await fixture("approval-text-3.json")
    const hidden = structuredClone(approval)
    hidden.items[0]!.action.to = "+19005550199"
    expect(reviewLines(hidden).join("\n")).toContain("+19005550199")
    const odd = structuredClone(approval)
    odd.items[0]!.kind = "fax"
    expect(reviewBlocked(odd)).not.toBeNull()
    const said = structuredClone(approval)
    said.items[0]!.action.body = "ok\u001b[2K\u202egnp"
    expect(reviewLines(said).join("\n")).toContain("ok<U+001B>[2K<U+202E>gnp")
  })

  test("a chat without a name can be turned down but not approved", async () => {
    const chat = structuredClone(await fixture("approval-text-3.json"))
    chat.items[0]!.action.chatId = "chat-77"
    delete chat.items[0]!.action.to
    chat.items[0]!.display.recipients = [{ address: "chat-77" }]
    expect(reviewBlocked(chat)).toBeNull()
    expect(approveBlocked(chat)).toContain("has no name")
    chat.items[0]!.display.recipients = [{ name: "Sam", address: "chat-77" }]
    expect(approveBlocked(chat)).toBeNull()
  })

  test("a recorded task shows the profile values, never hashes, and a changed one takes no yes", async () => {
    const approval = structuredClone(await fixture("approval-text-3.json"))
    const args = { title: "File the report", profile: { ein: "hmac-sha256:aaa" }, content: "sha256:bbb" }
    const item = { ...approval.items[0]!, kind: "app", display: {} as any, action: { type: "app", connectorId: "replay", tool: "sk_1", args } }
    approval.items = [item]
    const seen = () => reviewLines(approval).join("\n")
    expect(seen()).toContain("recorded task: File the report")
    expect(seen()).toContain("when the computer that runs this is on")
    expect(approveBlocked(approval)).toBeNull()
    item.display = { profile: [{ name: "ein", value: "12-3456789" }] }
    expect(seen()).toContain("ein: 12-3456789")
    expect(seen()).not.toContain("sha256")
    expect(approveBlocked(approval)).toBeNull()
    item.display = { profile: [{ name: "ein" }] }
    expect(seen()).toContain("ein: changed since this was asked")
    expect(approveBlocked(approval)).not.toBeNull()
  })

  test("an email reply shows who gets it and what it says, and a missing part takes no yes", async () => {
    const approval = structuredClone(await fixture("approval-text-3.json"))
    const approvedReply = {
      to: [{ address: "sam@example.com", name: "Sam" }],
      cc: [],
      bcc: [{ address: "boss@example.com" }],
      subject: "Re: invoice",
      body: "Paid today.\nThanks",
      files: [{ name: "receipt.pdf", sha256: "abc123" }],
      threadId: "th_9",
      contentSha256: "def456",
      replyTo: "other@example.com",
    }
    approval.items = [{ ...approval.items[0]!, kind: "app", display: {}, action: { type: "app", tool: "reply_to_thread", args: { approvedReply, threadId: "th_9" } } }]
    const shown = reviewLines(approval).join("\n")
    for (const said of ["Sam <sam@example.com>", "boss@example.com", "Re: invoice", "Paid today.\nThanks", "receipt.pdf", "other@example.com"]) expect(shown).toContain(said)
    for (const id of ["th_9", "def456", "abc123"]) expect(shown).not.toContain(id)
    expect(approveBlocked(approval)).toBeNull()
    delete (approvedReply as Partial<typeof approvedReply>).body
    expect(approveBlocked(approval)).not.toBeNull()
    expect(reviewLines(approval).join("\n")).not.toContain("def456")
  })

  test("the browser link names the approval and nothing in it", () => {
    expect(approvalLink("apv_1")).toBe("https://ai.allternit.com/?allternit_approval=apv_1")
  })

  test("waiting reports the answer, also after a look that failed, and says when there is none", async () => {
    const looks = [() => Promise.reject(new Error("offline")), async () => [{ id: "apv_1", state: "sent_back" }]]
    expect(await waitForAnswer("apv_1", () => looks.shift()!(), { everyMs: 1 })).toBe("sent_back")
    expect(await waitForAnswer("apv_1", async () => [{ id: "apv_1", state: "pending" }], { everyMs: 1, forMs: 5 })).toBeNull()
    expect(answered({ state: "pending", expiresAt: "2020-01-01T00:00:00Z" })).toBe("expired")
  })

  test("only a task's inbox row opens it", () => {
    const detail = { flow: { approvalId: "apv_1" } }
    expect(taskApprovalOf({ subkind: "flow_step", detail })).toBe("apv_1")
    expect(taskApprovalOf({ subkind: "text_send", detail })).toBeUndefined()
  })

  test("a card or a row never takes a task's yes, also without its approval id", async () => {
    const real = globalThis.fetch
    let calls = 0
    globalThis.fetch = (async () => (calls++, new Response("{}"))) as unknown as typeof fetch
    try {
      for (const detail of [{ flow: { approvalId: "apv_1" } }, undefined]) {
        await expect(answerReadyApprove({ id: "approval:apv_1", subkind: "flow_step", contentHash: "h", detail }, "approve")).rejects.toThrow("Read all of it first")
      }
      expect(calls).toBe(0)
    } finally {
      globalThis.fetch = real
    }
  })
})

describe("the automation tool on tasks", () => {
  const real = globalThis.fetch
  afterEach(() => {
    globalThis.fetch = real
  })

  test("a run can't start a task, and nothing is sent", async () => {
    let calls = 0
    globalThis.fetch = (async () => (calls++, new Response("{}"))) as unknown as typeof fetch
    const start = AutomationTasks.send({ action: "start_task", task: "atm_chaseinv01" }, { sessionID: "ses_1", fromAutomation: true })
    await expect(start).rejects.toThrow("can't start")
    expect(calls).toBe(0)
  })

  test("a start names its session", async () => {
    const seen: Headers[] = []
    globalThis.fetch = (async (_url: string, init: RequestInit) => {
      seen.push(new Headers(init.headers))
      return Response.json({ run: { id: "run_1", automationName: "A", state: "queued", test: false, createdAt: "2026-12-26T15:00:00Z", steps: [] } }, { status: 201 })
    }) as unknown as typeof fetch
    await AutomationTasks.send({ action: "start_task", task: "atm_chaseinv01" }, { sessionID: "ses_1", callID: "c1", fromAutomation: false })
    expect(seen[0]!.get("x-allternit-session-id")).toBe("ses_1")
    expect(seen[0]!.get("idempotency-key")).toMatch(/^tool-[0-9a-f]{64}$/)
    // A terminal the engine doesn't know: its own id would be refused.
    await AutomationTasks.send({ action: "start_task", task: "atm_chaseinv01" }, { sessionID: "0b8f8a52-6a7e-4a2e-9a55-0d6f3a7c1b11", callID: "c1", fromAutomation: false })
    expect(seen[1]!.get("x-allternit-session-id")).toBeNull()
  })
})

describe("grep and .env files", () => {
  const search = (directory: string, target: string | undefined, rules: Record<string, unknown> = {}) =>
    Instance.provide({
      directory,
      fn: async () => {
        const tool = await GrepTool.init()
        const set = PermissionNext.fromConfig(rules as any)
        const ctx = {
          sessionID: "ses_grep",
          messageID: "msg_grep",
          agent: "build",
          abort: new AbortController().signal,
          messages: [],
          metadata: () => {},
          ask: async (req: { permission: string; patterns: string[] }) => {
            if (req.permission === "read" && PermissionNext.evaluate("read", req.patterns[0]!, set).action === "deny") {
              throw new PermissionNext.DeniedError(set)
            }
          },
        }
        return (await tool.execute({ pattern: "TOKEN", path: target }, ctx as any)).output
      },
    })
  const files = async (dir: string) => {
    await Bun.write(path.join(dir, ".env"), "API_TOKEN=hunter2-very-secret\n")
    await Bun.write(path.join(dir, ".env.example"), "API_TOKEN=put-yours-here\n")
  }

  test("a folder search leaves .env out, and a denied one can't be named", async () => {
    await using tmp = await tmpdir({ init: files })
    const all = await search(tmp.path, undefined)
    expect(all).toContain(".env.example")
    expect(all).not.toContain("hunter2")
    await expect(search(tmp.path, path.join(tmp.path, ".env"), { read: { "*": "allow", "*.env": "deny" } })).rejects.toThrow()
  })

  test("a named .env that read may open shows names, never values", async () => {
    await using tmp = await tmpdir({ init: files })
    const one = await search(tmp.path, path.join(tmp.path, ".env"))
    expect(one).toContain("API_TOKEN")
    expect(one).not.toContain("hunter2")
  })

  test("which files count", () => {
    for (const name of [".env", "prod.env", ".env.local"]) expect(isEnvFile(`/a/${name}`)).toBe(true)
    for (const name of [".env.example", ".env.sample", "next.env.d.ts", "env.ts"]) expect(isEnvFile(`/a/${name}`)).toBe(false)
  })
})

test("no two commands share a name", () => {
  const names = COMMANDS.map((c) => (Array.isArray(c.command) ? c.command[0] : c.command) as string).map((c) => c.split(/\s+/)[0]).filter((n) => n !== "$0")
  expect(names.filter((n, i) => names.indexOf(n) !== i)).toEqual([])
  for (const name of ["automations", "workflows", "workspace"]) expect(names).toContain(name)
})
