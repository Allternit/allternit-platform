// meta-muse-web adapter: OFFLINE ONLY (replay driver over INFERRED fixture markup). No browser, no network, no Muse account.
// Covers send, stream, human-only approval, activity, limit cooldown, drift latch and challenge latch.
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { runConformance } from "@allternit/agent-gateway";
import { META_MUSE_MANIFEST, ADAPTER_ID, PACING } from "../adapters/meta-muse-web/manifest.js";
import { MetaMuseProvider, MAIN_AGENT, ReplayMuseDriver, BrowserMuseDriver, metaMuse, WINDOW_SOURCE_KEY } from "../adapters/meta-muse-web/index.js";
import type { ReplayMode, ReplayOptions } from "../adapters/meta-muse-web/index.js";
import { classify } from "../adapters/meta-muse-web/observe.js";
import { ENTRY_URL, SELECTORS, SELECTORS_VERSION } from "../adapters/meta-muse-web/selectors.js";
import { SCENARIOS, renderPage } from "../adapters/meta-muse-web/fixtures/markup.js";
import { createAaiRegistration } from "../adapters/meta-muse-web/aai.js";

const fixture = (n: string) => readFileSync(fileURLToPath(new URL(`../adapters/meta-muse-web/fixtures/${n}.html`, import.meta.url)), "utf8");
const CARD = { kind: "approve" as const, text: "Send email to sam@example.com" };
const mk = (mode: ReplayMode = "normal", extra: ReplayOptions = {}) => {
  const driver = new ReplayMuseDriver({ mode, ...extra });
  return { driver, p: new MetaMuseProvider({ driver, pacing: false, pollMs: 1, replyTimeoutMs: 2000 }) };
};
const open = async (p: MetaMuseProvider) => { const c = await p.contextOpen({ agentId: MAIN_AGENT, threadId: "t1" }); if (!c.ok) throw new Error(JSON.stringify(c.error)); return c.value.contextId; };

describe("fixtures (inferred)", () => {
  it("static html fixtures match markup.ts and carry the inferred marker", () => {
    for (const [n, s] of Object.entries(SCENARIOS)) { expect(fixture(n).trim()).toBe(renderPage(s).trim()); expect(fixture(n)).toContain("INFERRED fixture"); }
  });
  it("classifies each fixture", () => {
    const k = (n: string) => classify(fixture(n));
    expect(k("idle")).toMatchObject({ kind: "ok", composer: true, streaming: false, turns: [] });
    expect(k("streaming")).toMatchObject({ kind: "ok", streaming: true, working: "Working" });
    expect(k("complete").turns.map((t) => t.role)).toEqual(["user", "assistant"]);
    expect(k("activity").activity.map((a) => [a.tool, a.arg, a.status])).toEqual([["Browsing", "example.com", "done"], ["Searching", "flights to Denver", "running"]]);
    expect(k("approval").approvals).toMatchObject([{ policy: "approve", text: "Send email to sam@example.com" }]);
    expect(k("takeover").approvals).toMatchObject([{ policy: "hand_off" }]);
    expect(k("goals").goals.map((g) => [g.title, g.state, g.progress])).toEqual([["Compile vendor notes", "in_progress", [2, 5]], ["Book travel research", "completed", undefined]]);
    expect(k("rate-limit")).toMatchObject({ kind: "rate_limited", retryAfterMs: 3_600_000 });
    expect(k("challenge").kind).toBe("blocked");
    expect(k("logged-out").kind).toBe("logged_out");
    expect(k("unavailable").kind).toBe("unavailable");
    expect(k("drift")).toMatchObject({ kind: "drift", missing: ["composer"] });
    expect(classify("").kind).toBe("unreachable");
  });
});

describe("manifest and selectors (nothing live)", () => {
  it("matches the catalog profile meta-web: id meta-muse-web, ui_bridge / best_effort / browser_session, honest parallelism", () => {
    expect(ADAPTER_ID).toBe("meta-muse-web");
    const a = META_MUSE_MANIFEST.agent!;
    expect(a.capabilities).toMatchObject({ lane: "ui_bridge", guarantee: "best_effort", vendor: "meta", context: { maxParallel: 1, parallel: false, isolation: "shared" }, tasks: { list: true, schedule: false, cancel: false } });
    expect(a.authDescriptors[0]).toMatchObject({ authType: "browser_session", lane: "ui_bridge", loginUrl: ENTRY_URL, requiresUserOwnedSubscription: true });
    expect(a.authDescriptors[0].termsWarning).toMatch(/not an official API/);
    expect(a.authDescriptors[0].permissionDescription.join(" ")).toMatch(/never asks for or stores your password or cookies/);
    expect(META_MUSE_MANIFEST.interface).toBe("ui_bridge_web");
  });
  it("entry URL is the unverified constant; every selector key is inferred or guess, none live", () => {
    expect(ENTRY_URL).toBe("https://ai.meta.com/muse/");
    expect(META_MUSE_MANIFEST.origins).toContain("https://muse.ai");
    for (const k of Object.keys(SELECTORS)) expect(["inferred", "guess"]).toContain(SELECTORS[k].confidence);
    expect(SELECTORS_VERSION).toBe("muse-v1");
  });
  it("README states OFFLINE ONLY: not checked live", () => {
    expect(readFileSync(fileURLToPath(new URL("../adapters/meta-muse-web/README.md", import.meta.url)), "utf8")).toContain("OFFLINE ONLY: not checked live");
  });
});

describe("conformance (offline replay)", () => {
  it("passes every declared area; undeclared areas are UNSUPPORTED", async () => {
    const { driver, p } = mk("normal", { approval: CARD, goals: [{ title: "Compile vendor notes", state: "in_progress" }] });
    const report = await runConformance(p, {
      agentId: MAIN_AGENT, approvalId: driver.approvalId, settleMs: 10,
      faulty: {
        vendor_down: () => mk("down").p, rate_limited: () => mk("rate_limited").p, auth_revoked: () => mk("logged_out").p,
        account_banned: () => mk("blocked").p, ui_changed: () => mk("drift").p,
      },
    });
    const by = Object.fromEntries(report.areas.map((a) => [a.area, a.status]));
    expect(report.areas.flatMap((a) => a.checks.filter((c) => c.status === "fail").map((c) => `${a.area}: ${c.name}: ${c.reason}`))).toEqual([]);
    expect(report.ok).toBe(true);
    for (const a of ["identity", "context", "parallelism", "events", "approvals", "failure", "idempotency", "cancellation"]) expect(by[a]).toBe("pass");
    expect(by.isolation).toBe("skipped-unsupported");
    expect(driver.approvalResolution).toBe("approved");
  });
});

describe("agent identity", () => {
  it("one agent, Muse, vendor meta, look pack muse; other agents are rejected", async () => {
    const { p } = mk();
    const l = await p.list(); if (!l.ok) throw new Error();
    expect(l.value.map((a) => [a.agentId, a.displayName, a.vendor])).toEqual([[MAIN_AGENT, "Muse", "meta"]]);
    expect(await p.identity(MAIN_AGENT)).toMatchObject({ ok: true, value: { displayName: "Muse", vendor: "meta", lookPack: "muse" } });
    expect((await p.contextOpen({ agentId: "meta-muse" })).ok).toBe(true);
    expect(await mk().p.contextOpen({ agentId: "someone-else:x" })).toMatchObject({ ok: false, error: { code: "CONTEXT_NOT_FOUND" } });
    expect(await mk().p.contextOpen({ agentId: MAIN_AGENT, adoptContextId: "z" })).toMatchObject({ ok: false, error: { code: "UNSUPPORTED" } });
  });
});

describe("send and stream", () => {
  it("streams deltas then completes; events never claim exact and carry vendor meta", async () => {
    const { p } = mk();
    const id = await open(p);
    const r = await p.contextMessage({ contextId: id, correlationId: "c1", text: "hello" });
    expect(r).toMatchObject({ ok: true, value: { reply: "Echo: hello", guarantee: "best_effort" } });
    const ev = await p.events({ contextId: id }); if (!ev.ok) throw new Error();
    const types = ev.value.events.map((e) => e.event.type);
    expect(types.filter((t) => t === "agent.message.delta").length).toBeGreaterThan(1);
    expect(types.filter((t) => t === "agent.message.completed")).toHaveLength(1);
    expect(ev.value.events.every((e) => e.event.guarantee !== "exact" && e.event.threadId === "t1" && e.event.botId === MAIN_AGENT && e.event.vendor === "meta")).toBe(true);
  });
  it("idempotent by correlation id (one UI send); a busy thread answers CONTEXT_BUSY", async () => {
    const { p, driver } = mk();
    const id = await open(p);
    const [a, b] = await Promise.all([1, 2].map(() => p.contextMessage({ contextId: id, correlationId: "same", text: "x" })));
    expect(a).toEqual(b); expect(driver.sends).toBe(1);
    const sending = p.contextMessage({ contextId: id, correlationId: "busy-1", text: "y" });
    expect(await p.contextOpen({ agentId: MAIN_AGENT, threadId: "t2" })).toMatchObject({ ok: false, error: { code: "CONTEXT_BUSY" } });
    await sending;
  });
  it("Allternit's own pacing caps apply (SDK Pacer): hourly cap => RATE_LIMITED", async () => {
    const { p } = mk();
    const id = await open(p);
    let last: unknown;
    for (let i = 0; i <= PACING.max_tasks_per_hour; i++) last = await p.contextMessage({ contextId: id, correlationId: `m${i}`, text: "x" });
    expect(last).toMatchObject({ ok: false, error: { code: "RATE_LIMITED" } });
  });
});

describe("activity log and goals", () => {
  it("each Activity entry becomes a step (agent.tool.called) that ends done; goals emit agent.task.updated once", async () => {
    const goals = [{ title: "Compile vendor notes", state: "in_progress" as const, progress: "2/5" }, { title: "Book travel research", state: "done" as const }];
    const { p } = mk("normal", { activity: [{ text: "Browsing — example.com" }, { text: "Searching — flights to Denver" }], goals });
    const id = await open(p);
    await p.contextMessage({ contextId: id, correlationId: "a1", text: "Find flights" });
    const t = await p.tasks({ agentId: MAIN_AGENT }); if (!t.ok) throw new Error();
    expect(t.value.map((x) => [x.title, x.state])).toEqual([["Compile vendor notes", "in_progress"], ["Book travel research", "completed"]]);
    const ev = await p.events({ contextId: id }); if (!ev.ok) throw new Error();
    const steps = ev.value.events.filter((e) => e.event.type === "agent.tool.called").map((e) => e.event.payload as { entryId: string; tool: string; arg: string; status: string });
    expect([...new Set(steps.map((s) => s.tool))]).toEqual(["Browsing", "Searching"]);
    for (const tool of ["Browsing", "Searching"]) expect(steps.filter((s) => s.tool === tool).at(-1)!.status).toBe("done");
    expect(ev.value.events.filter((e) => e.event.type === "agent.task.updated")).toHaveLength(2);
    const again = await p.events({ contextId: id, cursor: ev.value.nextCursor }); if (!again.ok) throw new Error();
    expect(again.value.events).toHaveLength(0);
  });
});

describe("approvals are human-only", () => {
  it("approval => vendor approval.requested (variant approve); a robot is refused; a human answers inside the card only", async () => {
    const { p, driver } = mk("normal", { approval: CARD });
    const id = await open(p);
    const ev = await p.events({ contextId: id }); if (!ev.ok) throw new Error();
    const req = ev.value.events.find((e) => e.event.type === "agent.approval.requested")!;
    expect(req.event).toMatchObject({ source: "vendor", payload: { policy: "approve", variant: "approve", needsYou: false } });
    const ref = (req.event.payload as { approvalId: string }).approvalId;
    for (const actor of [{ type: "system" as const, id: "bot" }, { type: "agent" as never, id: "claude" }]) {
      expect(await p.approvals({ op: "respond", approvalId: ref, decision: "approve", actor })).toMatchObject({ ok: false, error: { code: "APPROVAL_REQUIRED" } });
    }
    expect(driver.approvalResolution).toBeUndefined();
    expect(await p.approvals({ op: "respond", approvalId: ref, decision: "deny", actor: { type: "human", id: "eoj" } })).toMatchObject({ ok: true, value: { resolved: { state: "denied" } } });
    expect(driver.approvalResolution).toBe("denied");
  });
  it("takeover => needs-you handoff event; even a human cannot answer it from Allternit", async () => {
    const { p, driver } = mk("normal", { approval: { kind: "takeover", text: "Enter the new password for the hosting account yourself" } });
    const id = await open(p);
    const ev = await p.events({ contextId: id }); if (!ev.ok) throw new Error();
    const req = ev.value.events.find((e) => e.event.type === "agent.approval.requested")!;
    expect(req.event.payload).toMatchObject({ policy: "hand_off", variant: "handoff", needsYou: true });
    const ref = (req.event.payload as { approvalId: string }).approvalId;
    expect(await p.approvals({ op: "respond", approvalId: ref, decision: "approve", actor: { type: "human", id: "eoj" } })).toMatchObject({ ok: false, error: { code: "POLICY_DENIED" } });
    expect(driver.approvalResolution).toBeUndefined();
  });
  it("request answered inside Muse => approval.resolved outcome unknown", async () => {
    const { p, driver } = mk("normal", { approval: CARD });
    const id = await open(p);
    await p.events({ contextId: id });
    driver.approval = undefined;
    const ev = await p.events({ contextId: id }); if (!ev.ok) throw new Error();
    expect(ev.value.events.find((e) => e.event.type === "agent.approval.resolved")?.event.payload).toMatchObject({ outcome: "unknown", where: "in_app" });
  });
});

describe("failures: limit cooldown, drift latch, challenge latch", () => {
  it("usage allowance sets a cooldown that outlives the banner; logged out is AUTH_REQUIRED; region block is VENDOR_UNAVAILABLE", async () => {
    const r = mk("rate_limited");
    expect(await r.p.contextOpen({ agentId: MAIN_AGENT })).toMatchObject({ ok: false, error: { code: "RATE_LIMITED", retryable: true } });
    r.driver.mode = "normal";
    expect(await r.p.contextOpen({ agentId: MAIN_AGENT })).toMatchObject({ ok: false, error: { code: "RATE_LIMITED" } });
    expect(await mk("logged_out").p.contextOpen({ agentId: MAIN_AGENT })).toMatchObject({ ok: false, error: { code: "AUTH_REQUIRED" } });
    expect(await mk("unavailable").p.contextOpen({ agentId: MAIN_AGENT })).toMatchObject({ ok: false, error: { code: "VENDOR_UNAVAILABLE" } });
  });
  it("drift stops the provider (ADAPTER_DRIFT) until cleared", async () => {
    const { p, driver } = mk();
    const id = await open(p);
    driver.mode = "drift";
    expect(await p.contextMessage({ contextId: id, correlationId: "d1", text: "x" })).toMatchObject({ ok: false, error: { code: "ADAPTER_DRIFT", retryable: false } });
    driver.mode = "normal";
    expect(await p.events({ contextId: id })).toMatchObject({ ok: false, error: { code: "ADAPTER_DRIFT" } });
    p.clearHalt();
    expect((await p.events({ contextId: id })).ok).toBe(true);
  });
  it("a challenge latches LANE_BLOCKED, is never retried or solved, and sends nothing", async () => {
    const b = mk("blocked");
    expect(await b.p.contextOpen({ agentId: MAIN_AGENT })).toMatchObject({ ok: false, error: { code: "LANE_BLOCKED", retryable: false } });
    b.driver.mode = "normal"; // the page is fine again, but the latch holds until a person clears it
    expect(await b.p.contextOpen({ agentId: MAIN_AGENT })).toMatchObject({ ok: false, error: { code: "LANE_BLOCKED" } });
    expect(await b.p.list()).toMatchObject({ ok: true, value: [{ state: "blocked" }] });
    expect(b.driver.sends).toBe(0);
    b.p.clearHalt();
    expect((await b.p.contextOpen({ agentId: MAIN_AGENT })).ok).toBe(true);
  });
  it("a challenge appearing mid-conversation latches too", async () => {
    const { p, driver } = mk();
    const id = await open(p);
    driver.mode = "blocked";
    expect(await p.contextMessage({ contextId: id, correlationId: "k1", text: "x" })).toMatchObject({ ok: false, error: { code: "LANE_BLOCKED" } });
    driver.mode = "normal";
    expect(await p.events({ contextId: id })).toMatchObject({ ok: false, error: { code: "LANE_BLOCKED" } });
  });
});

describe("undeclared ops, factory, live driver consent gate (no browser is ever launched here)", () => {
  it("undeclared ops are UNSUPPORTED", async () => {
    const { p } = mk();
    for (const r of [await p.memory({ op: "snapshot" }), await p.contextSteer({ contextId: "x", text: "y" })]) expect(r).toMatchObject({ ok: false, error: { code: "UNSUPPORTED" } });
  });
  it("factory + registration shape; the window source key is the adapter id", () => {
    expect(metaMuse.adapterId).toBe("meta-muse-web"); expect(typeof metaMuse.create).toBe("function");
    expect(WINDOW_SOURCE_KEY).toBe(ADAPTER_ID);
    const reg = createAaiRegistration({});
    expect(reg.provider.adapterId).toBe("meta-muse-web");
    expect(reg.pacing.minGapMs).toBe(PACING.min_task_gap_s * 1000);
  });
  it("refuses to open a browser without explicit consent, and without a configured profile", async () => {
    await expect(new BrowserMuseDriver({ profileDir: "/nonexistent" }).connect()).rejects.toMatchObject({ fault: "consent_required" });
    await expect(new BrowserMuseDriver({ userConsented: true }).connect()).rejects.toMatchObject({ fault: "not_running" });
    expect(await createAaiRegistration({}).provider.contextOpen({ agentId: MAIN_AGENT })).toMatchObject({ ok: false, error: { code: "LANE_BLOCKED" } });
  });
});
