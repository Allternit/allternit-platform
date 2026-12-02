import { describe, expect, test } from "bun:test"
import * as React from "react"
import { renderToString } from "../../src/cli/ui/ink-app/utils/staticRender"
import { AnswerCardBox } from "../../src/cli/ui/ink-app/components/AnswerCardBox"
import {
  actionBarText,
  actionForKey,
  allowSummary,
  barLines,
  keyedActions,
  cardHint,
  mutationAsReply,
  newestActionCard,
  parseActionCard,
  transcriptKey,
  readyLine,
  shouldShowReady,
} from "../../src/cli/ui/ink-app/components/answerCardModel"

const apply = { id: "apply", label: "Apply", role: "primary", kind: "mutation", serverId: "linear", tool: "update_issue", args: { id: "ALT-218", owner: "dana" } } as const
const later = { id: "later", label: "Later", role: "later", kind: "inbox" } as const
const ask = { id: "ask", label: "Ask Dana", role: "edit", kind: "reply" } as const

describe("number keys", () => {
  test("primary first, keys 1..4, at most 4", () => {
    const keyed = keyedActions([later, ask, apply, { ...later, id: "d", role: "dismiss" }, { ...ask, id: "x" }] as any)
    expect(keyed.map(k => [k.key, k.action.id])).toEqual([["1", "apply"], ["2", "later"], ["3", "ask"], ["4", "d"]])
  })
  test("a key maps to its action, others to nothing", () => {
    const actions = [later, apply] as any
    expect(actionForKey(actions, "1")?.id).toBe("apply")
    expect(actionForKey(actions, "2")?.id).toBe("later")
    expect(actionForKey(actions, "3")).toBeUndefined()
    expect(actionForKey(undefined, "1")).toBeUndefined()
  })
  test("action bar adds [o] only with an app region", () => {
    expect(actionBarText([apply, later] as any, false)).toBe("[1] Apply  [2] Later")
    expect(actionBarText([apply, later] as any, true)).toBe("[1] Apply  [2] Later  [o] Open in Allternit")
  })
})

describe("y/n Allow", () => {
  test("the Allow line names the tool and an args summary", () => {
    expect(allowSummary(apply as any)).toBe("linear/update_issue (id=ALT-218, owner=dana)")
  })
})

describe("bar list", () => {
  test("the largest value fills the width, others scale, non-zero gets one cell", () => {
    const lines = barLines(["a", "b", "c"], [10, 5, 0.01], 10)
    expect(lines[0]).toBe("a ".padEnd(2) + "██████████ 10")
    expect(lines[1]!.match(/█/g)!.length).toBe(5)
    expect(lines[2]!.match(/█/g)!.length).toBe(1)
  })
  test("all zeros draw no bars; mismatched lengths stop at the shorter", () => {
    expect(barLines(["a", "b"], [0, 0], 8).every(l => !l.includes("█"))).toBe(true)
    expect(barLines(["a", "b", "c"], [1, 2], 8).length).toBe(2)
  })
})

describe("ready line", () => {
  test("shows only when count > 0 and newestSeq > seenSeq", () => {
    expect(readyLine({ count: 3, newestSeq: 9, seenSeq: 4 })).toBe("3 ready for you · /inbox to review")
    expect(readyLine({ count: 3, newestSeq: 9, seenSeq: 9 })).toBeNull()
    expect(readyLine({ count: 0, newestSeq: 9, seenSeq: 4 })).toBeNull()
    expect(readyLine(null)).toBeNull()
    expect(shouldShowReady(undefined)).toBe(false)
  })
})

describe("card", () => {
  const env = JSON.stringify({ version: 1, template: "quick-answer", title: "Pricing page owner", answerLine: "ALT-218 has no owner.", data: { text: "Dana has room." }, actions: [{ id: "apply", label: "Apply", role: "primary", kind: "reply" }], app: { serverId: "linear", resourceUri: "ui://x", title: "Board" } })
  test("an openui fence with actions is picked up; a plain one is not", () => {
    expect(parseActionCard("openui", env)?.title).toBe("Pricing page owner")
    expect(parseActionCard("openui", JSON.stringify({ version: 1, template: "quick-answer", title: "t", data: { text: "x" } }))).toBeUndefined()
    expect(parseActionCard("js", env)).toBeUndefined()
  })
  test("renders title, answer line and the action bar", async () => {
    const card = parseActionCard("openui", env)!
    const out = await renderToString(<AnswerCardBox card={card} interactive={false} />)
    expect(out).toContain("Pricing page owner")
    expect(out).toContain("ALT-218 has no owner.")
    expect(out).toContain("[1] Apply")
    expect(out).toContain("[o] Open in Allternit")
  })
})

describe("transcript keys", () => {
  const mk = (actions: unknown[], app?: unknown) =>
    parseActionCard("openui", JSON.stringify({ version: 1, template: "quick-answer", title: "t", data: { text: "x" }, actions, app }))!
  const msg = (card: string) => ({ type: "assistant", message: { content: [{ type: "text", text: "```openui\n" + card + "\n```" }] } })
  const reply = { id: "r", label: "Ask Dana", role: "edit", kind: "reply" }
  const mut = { id: "m", label: "Apply", role: "primary", kind: "mutation", serverId: "linear", tool: "update_issue" }
  const inbox = { id: "l", label: "Later", role: "later", kind: "inbox" }

  test("keys are ignored while the prompt has text", () => {
    const card = mk([mut, reply])
    expect(transcriptKey(card, "1", "hel", undefined).kind).toBe("ignore")
    expect(transcriptKey(card, "2", "x", undefined).kind).toBe("ignore")
    expect(transcriptKey(card, "1", "", undefined).kind).toBe("confirm")
  })
  test("reply submits the label; mutation asks y/n then submits mutationAsReply; n cancels", () => {
    const card = mk([mut, reply])
    expect(transcriptKey(card, "2", "", undefined)).toEqual({ kind: "submit", text: "Ask Dana" })
    const pending = (transcriptKey(card, "1", "", undefined) as any).action
    expect(transcriptKey(card, "y", "", pending)).toEqual({ kind: "submit", text: mutationAsReply(pending) })
    expect(transcriptKey(card, "n", "", pending).kind).toBe("cancel")
    expect(transcriptKey(card, "y", "typed", pending).kind).toBe("ignore")
  })
  test("o opens only with an app region; inbox actions are hidden from the transcript", () => {
    const withApp = mk([reply], { serverId: "linear", resourceUri: "ui://x", title: "B" })
    expect(transcriptKey(withApp, "o", "", undefined)).toEqual({ kind: "open", url: "https://ai.allternit.com" })
    expect(transcriptKey(mk([reply]), "o", "", undefined).kind).toBe("ignore")
    const card = newestActionCard([msg(JSON.stringify({ version: 1, template: "quick-answer", title: "t", data: { text: "x" }, actions: [inbox, reply] }))])!
    expect(card.actions!.map(a => a.id)).toEqual(["r"])
    expect(transcriptKey(card, "2", "", undefined).kind).toBe("ignore")
  })
  test("hint reads press 1–N (empty prompt)", () => {
    expect(cardHint(mk([mut, reply]))).toBe("press 1–2 (empty prompt)")
    expect(cardHint(mk([reply]))).toBe("press 1 (empty prompt)")
  })
})
