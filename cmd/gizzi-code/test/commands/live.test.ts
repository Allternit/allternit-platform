import { describe, test, expect } from "bun:test"
import { formatRuns, liveStatusLine, findNeedsYou, type LiveRun } from "../../src/cli/ui/ink-app/commands/live/live-run"

const run: LiveRun = {
  v: 1,
  runId: "lrun_1",
  state: "needs_you",
  actors: [{ actorId: "a1", name: "Gizzi", display: "here", status: "waiting", task: "Writing the invite" }],
  needsYou: [{ id: "n1", actorId: "a1", kind: "send", title: "Send the invite?", actions: ["approve", "not_yet"], app: { name: "Mail" } }],
}

describe("allternit live cli", () => {
  test("status line puts the open ask first", () => {
    expect(liveStatusLine([run])).toBe("Live: Mail needs you")
    expect(liveStatusLine([])).toBeUndefined()
    expect(liveStatusLine([{ ...run, state: "working", needsYou: [], actors: [{ ...run.actors[0]!, status: "working" }] }])).toBe("Live: Gizzi working")
  })
  test("formatRuns lists actors and the approve hint", () => {
    const text = formatRuns([run])
    expect(text).toContain("Gizzi")
    expect(text).toContain("gizzi live approve n1")
    expect(formatRuns([])).toContain("No Allternit Live run")
  })
  test("findNeedsYou resolves across runs", () => {
    expect(findNeedsYou([run], "n1")?.run.runId).toBe("lrun_1")
    expect(findNeedsYou([run], "zz")).toBeUndefined()
  })
})
