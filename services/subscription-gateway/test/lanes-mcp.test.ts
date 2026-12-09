// allternit-gateway lanes MCP server: tool list, one call per tool, blocked refusal, auth refusal.
// Offline: the AAI host runs a MemoryProvider and the lane window is a fake CDP.
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import request from "supertest";
import { MemoryProvider } from "@allternit/agent-gateway";
import { AaiHost } from "../src/aai/registry.js";
import { createServer } from "../src/http/server.js";
import { issueToken } from "../src/security/tokens.js";
import { getLaneContext, setAccountBrowser, upsertAccount } from "../src/store/queries.js";
import { configureSafariLanes } from "../adapters/_shared/safari-lane.js";
import { registerWindowSource, unregisterWindowSource, type CdpLike } from "../adapters/_shared/screencast.js";
import { cleanupDir, makeDeps, tmpStateDir, type TestDeps } from "./helpers.js";

function fakeCdp(page: { password?: boolean; challenge?: boolean } = {}) {
  const calls: Array<{ method: string; params?: Record<string, any> }> = [];
  const handlers = new Map<string, (p: any) => void>();
  const cdp: CdpLike = {
    async send(method, params) {
      calls.push({ method, params });
      if (method === "Runtime.evaluate") {
        const e = String(params?.expression);
        if (e.includes("innerWidth")) return { result: { value: [1000, 500] } };
        if (e.includes("focus:text")) return { result: { value: page.password ? "focus:password" : null } };
        if (e.includes("password")) return { result: { value: !!page.password } };
        return { result: { value: !!page.challenge } };
      }
      if (method === "Browser.getWindowForTarget") return { windowId: 3 };
      if (method === "Page.captureScreenshot") return { data: "SHOT" };
      return {};
    },
    on: (e, h) => void handlers.set(e, h),
    off: (e) => void handlers.delete(e),
  };
  return { cdp, calls, emit: (e: string, p: unknown) => handlers.get(e)?.(p) };
}

let dir: string;
let deps: TestDeps;
let app: ReturnType<typeof createServer>;
let aai: AaiHost;
const realPlatform = Object.getOwnPropertyDescriptor(process, "platform")!;
let tok: string;
const keys: string[] = [];

const account = (id: string, health: string, profile = "profile:x") =>
  upsertAccount(deps.db, { account_id: id, provider: "memory-test" as never, label: id, plan: null, plan_observed_at: null, profile_ref: profile, session_health: health as never, enabled: true });
const lane = (id: string, f = fakeCdp()) => {
  registerWindowSource(id, async () => f.cdp);
  keys.push(id);
  return f;
};

beforeEach(() => {
  dir = tmpStateDir();
  deps = makeDeps(dir);
  tok = issueToken(deps.db, "app", "test", ["accounts:manage"]).token;
  aai = new AaiHost().register({ provider: new MemoryProvider() });
  app = createServer({ ...deps, aai });
  Object.defineProperty(process, "platform", { value: "darwin" });
});
afterEach(() => {
  Object.defineProperty(process, "platform", realPlatform);
  for (const k of keys.splice(0)) unregisterWindowSource(k);
  deps.cleanup();
  cleanupDir(dir);
});

let n = 0;
const rpc = (method: string, params?: object, token: string | null = tok) => {
  const r = request(app).post("/mcp/lanes").send({ jsonrpc: "2.0", id: ++n, method, params });
  return token ? r.set("Authorization", `Bearer ${token}`) : r;
};
const tool = async (name: string, args: object = {}) => (await rpc("tools/call", { name, arguments: args }).expect(200)).body.result;

describe("transport + tool list", () => {
  it("initialize and tools/list answer the six tools with the right annotations", async () => {
    const init = await rpc("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "t", version: "1" } }).expect(200);
    expect(init.body.result.serverInfo.name).toBe("allternit-gateway");
    const list = (await rpc("tools/list").expect(200)).body.result.tools as Array<{ name: string; annotations: { readOnlyHint: boolean }; _meta?: unknown }>;
    expect(list.map((t) => t.name)).toEqual(["lane_status", "send", "read_latest", "window_frame", "window_input", "open_signin"]);
    const ro = Object.fromEntries(list.map((t) => [t.name, t.annotations.readOnlyHint]));
    expect(ro).toEqual({ lane_status: true, send: false, read_latest: true, window_frame: true, window_input: false, open_signin: false });
    expect(list.find((t) => t.name === "window_frame")?._meta).toEqual({ ui: { visibility: ["app"] } });
    expect(list.find((t) => t.name === "send")?._meta).toBeUndefined();
  });

  it("a notification gets 202, GET is 405", async () => {
    await request(app).post("/mcp/lanes").set("Authorization", `Bearer ${tok}`).send({ jsonrpc: "2.0", method: "notifications/initialized" }).expect(202);
    await request(app).get("/mcp/lanes").set("Authorization", `Bearer ${tok}`).expect(405);
  });
});

describe("auth", () => {
  it("refuses no token (401) and a token without accounts:manage (403)", async () => {
    await rpc("tools/list", undefined, null).expect(401);
    const weak = issueToken(deps.db, "x", "weak", ["tasks:read"]).token;
    await rpc("tools/list", undefined, weak).expect(403);
  });
});

describe("tools", () => {
  it("lane_status lists chrome, app and safari lanes (safari reports from the real window)", async () => {
    account("acc-ok", "ready");
    account("acc-out", "auth_required");
    account("acc-saf", "ready");
    setAccountBrowser(deps.db, "acc-saf", "safari");
    configureSafariLanes({ dir: join(dir, "safari"), runner: async () => ({ code: 1, stdout: "", stderr: "Safari got an error: Application isn't running" }) });
    lane("acc-ok");
    lane("memory-test");
    const r = await tool("lane_status");
    const by = Object.fromEntries((r.structuredContent.lanes as any[]).map((l) => [l.laneId, l]));
    expect(by["acc-ok"]).toMatchObject({ lane: "chrome_profile", signedIn: true, window: true, available: true });
    expect(by["acc-out"]).toMatchObject({ signedIn: false, window: false });
    expect(by["acc-saf"]).toMatchObject({ lane: "safari", available: false, window: false });
    expect(by["acc-saf"].reason).toBe("safari_unavailable");
    expect(by["memory-test"]).toMatchObject({ lane: "app", runtimeId: "memory-test" });
    expect((await tool("lane_status", { laneId: "acc-ok" })).structuredContent.lanes).toHaveLength(1);
  });

  it("send then read_latest: accepted, and vendor text comes back marked untrusted", async () => {
    account("acc-ok", "ready");
    lane("acc-ok");
    const sent = await tool("send", { laneId: "acc-ok", text: "You have task T-123 in Allternit" });
    expect(sent.isError).toBe(false);
    expect(sent.structuredContent).toMatchObject({ accepted: true });
    expect(sent.structuredContent.userMessageId).toBeTruthy();
    const read = await tool("read_latest", { laneId: "acc-ok" });
    expect(read.isError).toBe(false);
    expect(read._meta["allternit/untrusted"]).toBe(true);
    expect(read.content[0].text.startsWith("[untrusted vendor text")).toBe(true);
    expect(read.structuredContent.items.length).toBeGreaterThan(0);
    expect(read.structuredContent.items.every((i: any) => i.untrusted === true && i.source === "lane")).toBe(true);
  });

  it("a restart keeps the conversation id: a new server on the same store reads the conversation send opened", async () => {
    account("acc-ok", "ready");
    lane("acc-ok");
    const sent = await tool("send", { laneId: "acc-ok", text: "first" });
    const contextId = sent.structuredContent.contextId as string;
    expect(getLaneContext(deps.db, "acc-ok")).toEqual({ adapter_id: "memory-test", context_id: contextId });
    // "Restart": a fresh MCP server (no in-memory map) over the same database and AAI host.
    app = createServer({ ...deps, aai });
    const read = await tool("read_latest", { laneId: "acc-ok" });
    expect(read.isError).toBe(false);
    expect(read.structuredContent.items.length).toBeGreaterThan(0);
    // and send continues the same conversation
    expect((await tool("send", { laneId: "acc-ok", text: "second" })).structuredContent.contextId).toBe(contextId);
  });

  it("window_frame returns an image block, then no content when nothing is newer", async () => {
    account("acc-ok", "ready");
    const f = lane("acc-ok");
    expect((await tool("window_frame", { laneId: "acc-ok" })).structuredContent).toEqual({ noContent: true });
    f.emit("Page.screencastFrame", { data: "FRAME", sessionId: 1, metadata: { deviceWidth: 1280, deviceHeight: 800 } });
    const r = await tool("window_frame", { laneId: "acc-ok", after: 0 });
    expect(r.content[0]).toMatchObject({ type: "image", data: "FRAME", mimeType: "image/jpeg" });
    expect(r.structuredContent.rev).toBe(1);
    expect(r.structuredContent.data).toBeUndefined();
    expect((await tool("window_frame", { laneId: "acc-ok", after: 1 })).structuredContent).toEqual({ noContent: true });
  });

  it("window_input types while watched, refuses when not interacting and at a password field", async () => {
    account("acc-ok", "ready");
    const f = lane("acc-ok");
    const click = { rev: 1, interacting: true, events: [{ type: "mouse", action: "click", x: 0.5, y: 0.5 }, { type: "text", text: "hi" }] };
    expect((await tool("window_input", { laneId: "acc-ok", ...click })).structuredContent.error).toBe("not_interacting");
    await tool("window_frame", { laneId: "acc-ok" });
    f.emit("Page.screencastFrame", { data: "F", sessionId: 1, metadata: { deviceWidth: 1280, deviceHeight: 800 } });
    await tool("window_frame", { laneId: "acc-ok" });
    const ok = await tool("window_input", { laneId: "acc-ok", ...click });
    expect(ok.isError).toBe(false);
    expect(ok.structuredContent).toMatchObject({ accepted: 2, rejected: 0 });
    expect(f.calls.some((c) => c.method === "Input.insertText")).toBe(true);

    account("acc-pw", "ready");
    const pw = lane("acc-pw", fakeCdp({ password: true }));
    await tool("window_frame", { laneId: "acc-pw" });
    pw.emit("Page.screencastFrame", { data: "F", sessionId: 1, metadata: { deviceWidth: 1280, deviceHeight: 800 } });
    await tool("window_frame", { laneId: "acc-pw" });
    const refused = await tool("window_input", { laneId: "acc-pw", rev: 1, interacting: true, events: [{ type: "text", text: "secret" }] });
    expect(refused.isError).toBe(true);
    expect(refused.structuredContent.error).toBe("sign_in_elsewhere");
    expect(pw.calls.some((c) => c.method === "Input.insertText")).toBe(false);
  });

  it("open_signin brings the lane window forward", async () => {
    account("acc-out", "auth_required");
    const f = lane("acc-out");
    const r = await tool("open_signin", { laneId: "acc-out" });
    expect(r.structuredContent).toEqual({ opened: "this_device" });
    expect(f.calls.at(-1)?.method).toBe("Page.bringToFront");
  });
});

describe("refusals", () => {
  it("send and window_input refuse a blocked lane and touch nothing", async () => {
    account("acc-blk", "challenge_presented");
    const f = lane("acc-blk");
    const s = await tool("send", { laneId: "acc-blk", text: "hello" });
    expect(s.isError).toBe(true);
    expect(s.structuredContent.error).toBe("lane_blocked");
    const w = await tool("window_input", { laneId: "acc-blk", rev: 1, interacting: true, events: [{ type: "text", text: "x" }] });
    expect(w.structuredContent.error).toBe("lane_blocked");
    expect(f.calls.some((c) => c.method.startsWith("Input."))).toBe(false);
  });

  it("send refuses a challenge on screen with sign_in_elsewhere", async () => {
    account("acc-ch", "ready");
    lane("acc-ch", fakeCdp({ challenge: true }));
    const s = await tool("send", { laneId: "acc-ch", text: "hello" });
    expect(s.structuredContent.error).toBe("sign_in_elsewhere");
  });

  it("an unknown lane answers lane_not_found", async () => {
    expect((await tool("open_signin", { laneId: "nope" })).structuredContent.error).toBe("lane_not_found");
  });

  it("an unknown tool is a JSON-RPC error", async () => {
    const r = await rpc("tools/call", { name: "nope", arguments: {} }).expect(200);
    expect(r.body.error.code).toBe(-32602);
  });
});

describe("window frame when the lane cannot capture yet", () => {
  it("a parked Safari-style window answers 409 frames_unavailable (show_window), not a 502", async () => {
    account("acc-park", "healthy");
    registerWindowSource("acc-park", async () => {
      throw Object.assign(new Error("parked minimized"), { code: "frames_unavailable" });
    });
    keys.push("acc-park");
    const r = await request(app).get("/v1/accounts/acc-park/window/frame?after=0&wait=0").set("Authorization", `Bearer ${tok}`).expect(409);
    expect(r.body).toEqual({ error: "frames_unavailable", hint: "show_window" });
  });
  it("any other capture failure stays 502 window_unavailable", async () => {
    account("acc-broke", "healthy");
    registerWindowSource("acc-broke", async () => {
      throw new Error("cdp gone");
    });
    keys.push("acc-broke");
    const r = await request(app).get("/v1/accounts/acc-broke/window/frame?after=0&wait=0").set("Authorization", `Bearer ${tok}`).expect(502);
    expect(r.body).toEqual({ error: "window_unavailable" });
  });
});
