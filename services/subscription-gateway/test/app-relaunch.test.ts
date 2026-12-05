// app.relaunch: consent gate, quit-only-when-running-without-port, attached no-op, unsupported lanes. Offline fakes, no app.
import { describe, expect, it } from "vitest";
import { relaunchWithDebugPort as grokRelaunch, type RelaunchDeps as GrokDeps } from "../adapters/grok-bot/index.js";
import { relaunchWithDebugPort as claudeRelaunch, type RelaunchDeps as ClaudeDeps } from "../adapters/claude-desktop/index.js";
import { MemoryProvider } from "@allternit/agent-gateway";
import { AaiHost } from "../src/aai/registry.js";

const fake = (s: { running: boolean; attached: boolean }) => {
  const calls: string[] = [];
  const deps: GrokDeps & ClaudeDeps = {
    async isRunning() { return s.running; },
    async isAttached() { return s.attached; },
    async quit() { calls.push("quit"); s.running = false; },
    async launch(port) { calls.push(`launch:${port}`); },
  };
  return { deps, calls };
};
const AUTH = { authToken: "t", userDataDir: "/tmp/x" };

describe.each([
  ["grok-bot", (c: boolean | undefined, d: GrokDeps) => grokRelaunch({ consent: c, port: 9333 }, d)],
  ["claude-desktop", (c: boolean | undefined, d: ClaudeDeps) => claudeRelaunch({ consent: c, port: 9333, ...AUTH }, d)],
] as const)("%s relaunch", (_n, run) => {
  it("refuses without consent and touches nothing", async () => {
    const { deps, calls } = fake({ running: true, attached: false });
    const r = await run(undefined, deps);
    expect(r.ok).toBe(false);
    if (!r.ok) expect(r.error.humanMessage).toContain("consent_required");
    expect(calls).toEqual([]);
  });
  it("running without the port: quits, then relaunches", async () => {
    const { deps, calls } = fake({ running: true, attached: false });
    expect(await run(true, deps)).toEqual({ ok: true, value: { relaunched: true, port: 9333 } });
    expect(calls).toEqual(["quit", "launch:9333"]);
  });
  it("not running: just launches", async () => {
    const { deps, calls } = fake({ running: false, attached: false });
    expect(await run(true, deps)).toEqual({ ok: true, value: { relaunched: true, port: 9333 } });
    expect(calls).toEqual(["launch:9333"]);
  });
  it("already attached: no-op", async () => {
    const { deps, calls } = fake({ running: true, attached: true });
    expect(await run(true, deps)).toEqual({ ok: true, value: { relaunched: false, port: 9333 } });
    expect(calls).toEqual([]);
  });
});

it("claude without the signed token is blocked before anything is quit", async () => {
  const { deps, calls } = fake({ running: true, attached: false });
  const r = await claudeRelaunch({ consent: true, port: 9333 }, deps);
  expect(r.ok).toBe(false);
  expect(calls).toEqual([]);
});

describe("host dispatch", () => {
  const binding = (adapterId: string) => ({ id: "b", type: "vendor", botId: "x", mode: "hosted", state: "READY", adapterId }) as any;
  it("lane without a relaunch hook answers UNSUPPORTED", async () => {
    const host = new AaiHost().register({ provider: new MemoryProvider() });
    const r = await host.call("app.relaunch", binding("memory-test"), { consent: true });
    expect(r.ok).toBe(false);
    if (!r.ok) expect(r.error.code).toBe("UNSUPPORTED");
  });
  it("lane with a hook is served the input", async () => {
    const host = new AaiHost().register({ provider: new MemoryProvider(), relaunch: async (i) => ({ ok: true, value: { relaunched: false, port: 1, got: i.consent } }) });
    const r = await host.call("app.relaunch", binding("memory-test"), { consent: true });
    expect(r).toEqual({ ok: true, value: { relaunched: false, port: 1, got: true } });
  });
});
