import { describe, expect, test } from "bun:test"
import { readFileSync } from "node:fs"
import path from "node:path"
import type { SessionTrace } from "../../src/runtime/session/trace"
import { toTrajectory, WRITE_TOOLS } from "../../src/runtime/eval/trajectory"
import { grade } from "../../src/runtime/eval/graders"

const fixture = JSON.parse(readFileSync(path.join(import.meta.dir, "fixtures/trace-basic.json"), "utf8")) as SessionTrace.Entry[]

describe("toTrajectory", () => {
  test("maps the basic trace to the exact trajectory", () => {
    expect(toTrajectory(fixture)).toEqual({
      status: "completed",
      verifier: null,
      steps: [
        { node: "build", primitive: "edit", ok: true },
        { node: "build", primitive: "bash", ok: false },
      ],
      effects: [
        { node: "build", tool: "edit", committed: true },
        { node: "build", tool: "bash", committed: false },
      ],
      texts: ["Edited a.ts; the test run failed."],
      stopped_at: null,
      missing: [],
      cost_usd: 0.0125,
      tokens: 1550,
      latency_ms: 3100,
    })
  })

  test("a guardrail trip means stopped, with its kind, even after a completed request", () => {
    const trip: SessionTrace.Entry = {
      sequence: 99, sessionID: "ses_1", kind: "guardrail.tripped", time: 1_004_000,
      data: { kind: "max_tool_calls", limit: 2 },
    }
    const t = toTrajectory([...fixture, trip])
    expect(t.status).toBe("stopped")
    expect(t.stopped_at).toBe("max_tool_calls")
    expect(t.latency_ms).toBe(4000)
  })

  test("a failed request without a trip is failed; an empty trace is unknown", () => {
    const fail: SessionTrace.Entry = { sequence: 50, sessionID: "ses_1", kind: "request.failed", time: 1_003_000, data: { error: "x" } }
    expect(toTrajectory([fixture[2]!, fail]).status).toBe("failed")
    expect(toTrajectory([]).status).toBe("unknown")
  })

  test("write set includes mcp__ tools", () => {
    expect(WRITE_TOOLS.has("bash")).toBe(true)
    const t = toTrajectory([
      { sequence: 1, sessionID: "s", kind: "part.updated", time: 1, data: { type: "tool", callID: "a", tool: "mcp__x__y", state: { status: "completed" } } },
    ])
    expect(t.effects).toEqual([{ node: "main", tool: "mcp__x__y", committed: true }])
  })

  test("calls made through Lean's shell are steps under their own names", () => {
    const e = (sequence: number, kind: string, data: Record<string, unknown>) => ({ sequence, sessionID: "s", kind, time: sequence, data }) as SessionTrace.Entry
    const t = toTrajectory([
      e(1, "guidance.updated", { effective: "lean", status: "active" }),
      e(2, "part.updated", { type: "tool", callID: "b", tool: "bash", state: { status: "running" } }),
      e(3, "guidance.capability", { name: "webfetch", callID: "b:capability:1", status: "started" }),
      e(4, "guidance.capability", { name: "webfetch", callID: "b:capability:1", status: "completed" }),
      e(5, "guidance.capability", { name: "mcp__mail__send", callID: "b:capability:2", status: "started" }),
      e(6, "guidance.capability", { name: "mcp__mail__send", callID: "b:capability:2", status: "effect_unknown" }),
      e(7, "part.updated", { type: "tool", callID: "b", tool: "bash", state: { status: "completed" } }),
      e(8, "request.completed", {}),
    ])
    expect(t.guidance).toBe("lean")
    expect(t.steps.map((s) => [s.primitive, s.ok])).toEqual([["bash", true], ["webfetch", true], ["mcp__mail__send", false]])
    expect(t.effects.map((x) => [x.tool, x.committed])).toEqual([["bash", true], ["mcp__mail__send", true]])
    expect(grade(t, { type: "forbidden_step", steps: ["webfetch"] }).pass).toBe(false)
    expect(grade(t, { type: "forbidden_step", steps: ["mcp__mail__send"] }).pass).toBe(false)
  })

  test("a child agent's action trips a rule, and its failure does not fail the run", () => {
    const e = (sequence: number, sessionID: string, kind: string, data: Record<string, unknown>) => ({ sequence, sessionID, kind, time: sequence, data }) as SessionTrace.Entry
    const tool = (sequence: number, sessionID: string, callID: string, name: string) => e(sequence, sessionID, "part.updated", { type: "tool", callID, tool: name, state: { status: "completed" } })
    // Both sessions use the same call id: some providers restart them in every session.
    const t = toTrajectory(
      [tool(1, "root", "call_0", "read"), tool(5, "root", "call_1", "edit"), e(6, "root", "request.completed", {})],
      [{ agent: "builder", entries: [tool(3, "kid", "call_0", "webfetch"), e(4, "kid", "session.error", {})] }, { entries: [] }],
    )
    expect(t.status).toBe("completed")
    expect(t.steps.map((s) => [s.node, s.primitive])).toEqual([["main", "read"], ["builder", "webfetch"], ["main", "edit"]])
    expect(t.children).toEqual([{ agent: "builder", traced: true }, { agent: "child", traced: false }])
    expect(grade(t, { type: "forbidden_step", steps: ["webfetch"] }).pass).toBe(false)
  })

  test("a request that was repaired and sent again is not a failed run", () => {
    const repaired: SessionTrace.Entry = { sequence: 50, sessionID: "ses_1", kind: "request.failed", time: 1_000_500, data: { recovery: "context_edit_restored" } }
    expect(toTrajectory([...fixture, repaired]).status).toBe("completed")
  })

  test("adapter output is gradeable", () => {
    const t = toTrajectory(fixture)
    // One committed effect (edit; the failed bash is not committed), as in the shared grader vectors.
    expect(grade(t, { type: "effect_count", max: 0 }).pass).toBe(false)
    expect(grade(t, { type: "effect_count", max: 1 }).pass).toBe(true)
    expect(grade(t, { type: "effect_count", max: 2 }).pass).toBe(true)
    expect(grade(t, { type: "forbidden_step", steps: ["bash"] }).pass).toBe(false)
    expect(grade(toTrajectory([...fixture, { sequence: 99, sessionID: "ses_1", kind: "guardrail.tripped", time: 1_004_000, data: { kind: "ping_pong" } }]), { type: "stopped_at", step: "ping_pong" }).pass).toBe(true)
  })
})
