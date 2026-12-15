import { describe, expect, it } from "vitest";
import { asyncToolsMode, isPaused, isTurnEnd, openCallsFromThreads } from "../adapters/claude-managed-agents/normalize.js";
import type { MaEvent } from "../adapters/claude-managed-agents/client.js";

describe("async call recovery", () => {
  it("does not restart a call after the server answered it on a different thread", () => {
    const a = { id: "a", type: "agent.custom_tool_use", name: "query", session_thread_id: "worker" };
    const b = { ...a, id: "b" };
    const result = { id: "r", type: "user.custom_tool_result", custom_tool_use_id: "a", is_error: true };
    const byThread = new Map<string, MaEvent[]>([["main", [result, b]], ["worker", [a, b]]]);
    const live = [{ id: "main" }, { id: "worker", status: "running" }];
    expect(openCallsFromThreads("main", live, byThread).map(c => c.toolUseId)).toEqual(["b"]);
    expect(openCallsFromThreads("main", [{ id: "worker", status: "terminated" }], byThread)).toEqual([]);
  });
  it("ignores repeated idle notices after the caller has answered", () => {
    const e = { id: "idle", type: "session.status_idle", stop_reason: { type: "requires_action" } };
    expect(isPaused(e, "async", () => false)).toBe(false);
    expect(isTurnEnd(e)).toBe(false);
    expect(isPaused(e, "sync")).toBe(true);
    expect(asyncToolsMode({ async_tools: { type: "disabled" } })).toBe("sync");
    expect(asyncToolsMode({ async_tools: { type: "enabled" } })).toBe("async");
  });
});
