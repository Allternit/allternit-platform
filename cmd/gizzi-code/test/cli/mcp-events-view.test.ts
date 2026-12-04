import { describe, expect, test } from "bun:test"
import { statusRow, sortTemplates, templateLines, watchLine, type EventTemplate } from "../../src/runtime/services/mcp/events-view"
import { EventsRowView } from "../../src/cli/ui/ink-app/components/PromptInput/EventsStatusRow"
import { DEFAULT_BINDINGS } from "../../src/cli/ui/tui/keybindings/defaultBindings"
import { parseBindings } from "../../src/cli/ui/tui/keybindings/parser"
import { resolveKeyWithChordState } from "../../src/cli/ui/tui/keybindings/resolver"
import type { Watch } from "../../src/runtime/services/mcp/events-listener"

const now = Date.parse("2026-12-04T12:00:00Z")
const watch = (over: Partial<Watch>): Watch => ({
  id: "linear:Issue moved to Done:1",
  server: "linear",
  event: "Issue moved to Done",
  cursor: null,
  state: "active",
  day: "2026-12-04",
  deliveredToday: 0,
  perDay: 20,
  seen: [],
  ...over,
})

describe("MCP events status row", () => {
  test("hidden when nothing is watched", () => {
    expect(statusRow([], new Set(), now)).toBeNull()
    expect(EventsRowView({ row: null, lines: [], open: true, shortcut: "ctrl+x e" })).toBeNull()
  })

  test("shows the counts and the last event", () => {
    const row = statusRow(
      [
        watch({ lastEventAt: "2026-12-04T11:56:00Z" }),
        watch({ id: "stripe:Payment failed:2", server: "stripe", event: "Payment failed" }),
        watch({ id: "github:PR:3", server: "github", event: "New pull request" }),
      ],
      new Set(["github"]),
      now,
    )
    expect(row).toEqual({ watching: 2, signIn: 1, last: "linear Issue moved to Done, 4 min ago" })
  })

  test("a watch on a server that needs sign-in is listed with a warning", () => {
    expect(watchLine(watch({ server: "github", event: "New pull request" }), new Set(["github"])).icon).toBe("⚠")
    expect(watchLine(watch({}), new Set()).icon).toBe("●")
  })
})

describe("MCP events templates", () => {
  const t = (id: string, origin: string): EventTemplate => ({
    id,
    origin,
    author: origin === "allternit" ? undefined : "sam",
    title: id,
    description: "",
    source: { kind: "connector", connector: "linear" },
    event: "issue.assigned",
    mode: "wake",
  })

  test("official templates print first", () => {
    const sorted = sortTemplates([t("c1", "community"), t("o1", "allternit"), t("o2", "allternit")])
    expect(sorted.map((x) => x.id)).toEqual(["o1", "o2", "c1"])
    const lines = templateLines([t("c1", "community"), t("o1", "allternit")])
    expect(lines[0]).toBe("Official")
    expect(lines.findIndex((l) => l === "Community")).toBeGreaterThan(0)
  })
})

describe("ctrl+x e", () => {
  const bindings = parseBindings(DEFAULT_BINDINGS as never)
  const k = (over: Record<string, boolean> = {}) =>
    ({ ctrl: false, meta: false, shift: false, super: false, escape: false, ...over }) as never

  test("opens the events list at the prompt", () => {
    const first = resolveKeyWithChordState("x", k({ ctrl: true }), ["Chat", "Global"] as never, bindings, null)
    expect(first.type).toBe("chord_started")
    const second = resolveKeyWithChordState("e", k(), ["Chat", "Global"] as never, bindings, (first as any).pending)
    expect(second).toMatchObject({ type: "match", action: "chat:eventsList" })
  })
})
