import { afterEach, describe, expect, test } from "bun:test"
import path from "node:path"
import { COMMANDS } from "../src/cli/commands/registry"
import { AutomationTasks } from "../src/runtime/primitives/automation-tasks"
import { reviewBlocked, reviewLines, taskApprovalOf } from "../src/runtime/services/api/automation-review"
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

  test("only a task's inbox row opens it", () => {
    const detail = { flow: { approvalId: "apv_1" } }
    expect(taskApprovalOf({ subkind: "flow_step", detail })).toBe("apv_1")
    expect(taskApprovalOf({ subkind: "text_send", detail })).toBeUndefined()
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
  })
})

test("no two commands share a name", () => {
  const names = COMMANDS.map((c) => (Array.isArray(c.command) ? c.command[0] : c.command) as string).map((c) => c.split(/\s+/)[0]).filter((n) => n !== "$0")
  expect(names.filter((n, i) => names.indexOf(n) !== i)).toEqual([])
  for (const name of ["automations", "workflows", "workspace"]) expect(names).toContain(name)
})
