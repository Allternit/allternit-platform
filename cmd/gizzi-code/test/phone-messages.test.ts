import { describe, expect, test } from "bun:test"
import {
  approveText,
  denyText,
  describeTextHold,
  formatChats,
  formatMessagesStatus,
  formatPending,
  formatRead,
  messagesPhoneId,
  principalOf,
  textHolds,
  ADD_ON_IPHONE,
  type TextHold,
  type TextIO,
} from "@/cli/commands/phone"

const item = (o: any = {}) => ({
  id: "approval:ap1",
  subkind: "text_send",
  payloadHash: "h1",
  detail: {
    textSend: {
      principal: "bot:abc",
      conversationId: "c1",
      conversationTitle: "Family",
      isGroup: true,
      groupLabel: "Group chat",
      channel: "imessage",
      text: "on my way\nsee you",
      payloadHash: "h1",
      expiresAt: "2026-12-05T12:30:00.000Z",
    },
  },
  ...o,
})
const hold = (): TextHold => textHolds([item()])[0]!

function io(answer: string | undefined, status = 200, error?: string) {
  const said: string[] = []
  const posts: Array<[string, any]> = []
  const h: TextIO = {
    say: (l) => said.push(l),
    ask: async () => answer,
    post: async (id, body) => (posts.push([id, body]), { status, error }),
  }
  return { h, said, posts }
}

describe("textHolds", () => {
  test("keeps held texts only, with the hash that is shown", () => {
    const h = textHolds([item(), { id: "approval:x", subkind: "phone_action" }, item({ id: "approval:bad", payloadHash: "other" })])
    expect(h.map((x) => x.id)).toEqual(["approval:ap1"])
    expect(h[0]!.payloadHash).toBe("h1")
  })
})

describe("review output", () => {
  test("shows the full recipient, group label, expiry and every line of the body", () => {
    const text = describeTextHold(hold(), Date.parse("2026-12-05T12:00:00.000Z")).join("\n")
    expect(text).toContain("To:      Family · iMessage")
    expect(text).toContain("Group:   Group chat")
    expect(text).toContain("2026-12-05T12:30:00.000Z (in 1800s)")
    expect(text).toContain("    on my way")
    expect(text).toContain("    see you")
  })
  test("pending lists id, agent, chat and minutes left; empty says so", () => {
    expect(formatPending([hold()], Date.parse("2026-12-05T12:00:00.000Z"))).toContain("ap1")
    expect(formatPending([hold()], Date.parse("2026-12-05T12:00:00.000Z"))).toContain("expires in 30 min")
    expect(formatPending([])).toBe("No texts are waiting for you.")
  })
})

describe("approve prompt", () => {
  test("y approves with surface gizzi and the shown payloadHash", async () => {
    const { h, said, posts } = io("y")
    expect(await approveText(hold(), h)).toBe("approved")
    expect(posts).toEqual([["approval:ap1", { decision: "approve", surface: "gizzi", payloadHash: "h1" }]])
    expect(said.join("\n")).toContain("on my way")
  })
  test("anything but y, or no terminal, posts nothing", async () => {
    for (const a of ["", "n", "maybe", undefined]) {
      const { h, posts } = io(a)
      expect(await approveText(hold(), h)).toBe("left")
      expect(posts).toEqual([])
    }
  })
  test("409 changed, expired and review_required each get their own words", async () => {
    const said = async (e: string) => {
      const { h, said } = io("y", 409, e)
      expect(await approveText(hold(), h)).toBe("failed")
      return said.at(-1)!
    }
    expect(await said("changed")).toContain("changed after you reviewed")
    expect(await said("expired")).toContain("expired")
    expect(await said("review_required")).toContain("full review screen")
  })
  test("deny never prompts", async () => {
    const { h, posts } = io(undefined)
    expect(await denyText("approval:ap1", h)).toBe("denied")
    expect(posts).toEqual([["approval:ap1", { decision: "deny", surface: "gizzi" }]])
  })
})

describe("read-side output", () => {
  test("chats list points to the iPhone to add more; no widen command exists", () => {
    const env = { ok: true, data: { conversations: [{ id: "c1", title: "Family", is_group: true, service: "imessage", message_count: 3, last_message_at: "2026-12-05T10:00:00Z" }] }, freshness: { last_synced_at: "2026-12-05T10:00:00Z", age_s: 30, stale: false } }
    const t = formatChats(env)
    expect(t).toContain("Family")
    expect(t).toContain("group")
    expect(t).toContain(ADD_ON_IPHONE)
    expect(formatChats({ ok: true, data: { conversations: [] } })).toContain(ADD_ON_IPHONE)
  })
  test("status lists agents and the iPhone line", () => {
    const t = formatMessagesStatus({ enabled: true, job_ttl_minutes: 30, send_without_asking: { reason: "Not proven yet." } }, [
      { principal: "bot:abc", can_read: true, can_send: true, conversation_ids: ["c1"] },
      { principal: "bot:gone", revoked: true },
    ])
    expect(t).toContain("bot:abc")
    expect(t).not.toContain("bot:gone")
    expect(t).toContain("asks you every time")
    expect(t).toContain(ADD_ON_IPHONE)
  })
  test("read prints one line per message", () => {
    const t = formatRead({ ok: true, data: { conversation: { title: "Sam" }, messages: [{ date: "2026-12-05T10:00:00Z", from_me: true, body: "hi" }] } })
    expect(t).toContain("2026-12-05 10:00  me: hi")
  })
  test("principalOf and the iPhone id", () => {
    expect(principalOf("abc")).toBe("bot:abc")
    expect(principalOf("mcp:x")).toBe("mcp:x")
    expect(messagesPhoneId([{ serial: "app:main", name: "iPhone", online: true, platform: "ios" }])).toBe("main")
    expect(() => messagesPhoneId([])).toThrow()
  })
})
