import { describe, expect, test } from "bun:test"
import { compileChannelLang, buttonsFor } from "./compile"
import { CHANNEL_PROVIDERS, type AnswerEnvelope } from "../artifacts/answer-contract"

const actions = [
  { id: "apply", label: "Apply changes to the ticket now", role: "primary", kind: "mutation", serverId: "linear", tool: "update" },
  { id: "edit", label: "Edit", role: "edit", kind: "reply" },
  { id: "later", label: "Later", role: "later", kind: "inbox" },
  { id: "drop", label: "Dismiss", role: "dismiss", kind: "inbox" },
] as const

const env = {
  version: 1,
  template: "status-report",
  title: "ALT-218 needs an owner",
  answerLine: "Apply the new owner?",
  data: { done: ["Triaged"], inProgress: [], blocked: [], next: ["Apply"] },
  actions,
} as unknown as AnswerEnvelope

const STANDARD = ["slack", "teams", "discord", "telegram"] as const

describe("standard providers", () => {
  for (const p of STANDARD) {
    test(`${p} source uses Root/Header/Fields/Actions with named buttons`, () => {
      const src = compileChannelLang(p, env)
      expect(src).toContain("root = Root([title, fields0")
      expect(src).toContain('title = Header("ALT-218 needs an owner")')
      expect(src).toContain('f1 = Field("Done", "• Triaged")')
      expect(src).toContain('a0 = Button("Apply changes to the ticket now", Action([@Set($ca_pending, "apply")]), "primary")')
      expect(src).toContain('a1 = Button("Edit"')
      expect(src).toContain("actions = Actions([a0, a1, a2, a3])")
    })
  }
  test("app becomes an Open in Allternit link button with no state callback", () => {
    const src = compileChannelLang("slack", { ...env, app: { serverId: "s", resourceUri: "ui://s/x", title: "T" } } as AnswerEnvelope, undefined, "https://ai.example/c/1")
    expect(src).toContain('open = Button("Open in Allternit", Action([@OpenUrl("https://ai.example/c/1")]))')
  })
  test("chart carries labels and values, table carries rows", () => {
    const chart = compileChannelLang("slack", { version: 1, template: "chart", title: "S", data: { kind: "bar", labels: ["a"], values: [1], source: "CRM" } } as AnswerEnvelope)
    expect(chart).toContain('Chart("bar", ["a"], [1], "S")')
    const table = compileChannelLang("slack", { version: 1, template: "table", title: "T", data: { headers: ["x"], rows: [["1"]], source: "s" } } as AnswerEnvelope)
    expect(table).toContain('Table(["x"], [["1"]])')
  })
})

describe("Allow step", () => {
  test("confirm swaps the buttons for allow and cancel", () => {
    const src = compileChannelLang("slack", env, { $ca_stage: "confirm", $ca_pending: "apply" })
    expect(src).toContain("actions = Actions([allow, cancel])")
    expect(src).toContain('allow = Button("Allow"')
    expect(src).toContain('cancel = Button("Cancel"')
    expect(src).not.toContain("a0 =")
  })
  test("done shows the note and no buttons", () => {
    const src = compileChannelLang("telegram", env, { $ca_stage: "done", $ca_note: "Ticket updated" })
    expect(src).toContain("Done: Ticket updated")
    expect(src).not.toContain("Actions(")
  })
})

describe("whatsapp", () => {
  const wa = compileChannelLang("whatsapp", env)
  test("uses Card with at most 3 named buttons, edit dropped first", () => {
    expect(wa).toContain("root = Card(")
    expect(wa).toContain("[a0, a2, a3])")
    expect(wa).not.toContain('Button("Edit"')
  })
  test("labels clip to 20 characters", () => {
    const label = /a0 = Button\("([^"]*)"/.exec(wa)![1]
    expect([...label].length).toBeLessThanOrEqual(20)
    expect(label.endsWith("…")).toBe(true)
  })
  test("app goes into the text, not a button", () => {
    const src = compileChannelLang("whatsapp", { ...env, app: { serverId: "s", resourceUri: "ui://s/x", title: "T" } } as AnswerEnvelope, undefined, "https://ai.example/c/1")
    expect(src).toContain("Open in Allternit: https://ai.example/c/1")
    expect(src).not.toContain("OpenUrl")
  })
})

describe("button naming", () => {
  test("keys follow the envelope index even when WhatsApp drops some", () => {
    expect(buttonsFor(env, undefined, "whatsapp", "u").map((b) => b.key)).toEqual(["a0", "a2", "a3"])
    expect(buttonsFor(env, undefined, "slack", "u").map((b) => b.key)).toEqual(["a0", "a1", "a2", "a3"])
  })
  test("every provider is covered", () => {
    expect(new Set([...STANDARD, "whatsapp"])).toEqual(new Set(CHANNEL_PROVIDERS))
  })
})
