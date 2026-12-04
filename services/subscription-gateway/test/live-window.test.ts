// Live window (vendor bot cards, contract 4c): frames only while read, input refusals.
// The CDP session is the edge, so it is the only thing faked.
import { describe, expect, it } from "vitest";
import { ScreencastSession, type CdpLike } from "../adapters/_shared/screencast.js";
import { applyWindowInput, parseEvents, RateWindow, windowHint } from "../adapters/_shared/window-input.js";
import { placeWindow } from "../src/routes/window.js";
import { headlessAllowed, hasDisplay } from "../src/worker/hidden_chrome.js";

function fakeCdp(page: { password?: boolean; challenge?: boolean; text?: boolean } = {}) {
  const calls: Array<{ method: string; params?: Record<string, unknown> }> = [];
  const handlers = new Map<string, (p: any) => void>();
  const cdp: CdpLike = {
    async send(method, params) {
      calls.push({ method, params });
      if (method === "Runtime.evaluate") {
        const e = String(params?.expression);
        if (e.includes("innerWidth")) return { result: { value: [1000, 500] } };
        if (e.includes("focus:text")) return { result: { value: page.password ? "focus:password" : page.text ? "focus:text" : null } };
        if (e.includes("password")) return { result: { value: !!page.password } };
        return { result: { value: !!page.challenge } };
      }
      if (method === "Page.captureScreenshot") return { data: "SHOT" };
      if (method === "Page.getLayoutMetrics") return { cssVisualViewport: { clientWidth: 1000, clientHeight: 500 } };
      return {};
    },
    on: (e, h) => void handlers.set(e, h),
    off: (e) => void handlers.delete(e),
  };
  return { cdp, calls, emit: (e: string, p: unknown) => handlers.get(e)?.(p) };
}

describe("screencast", () => {
  it("acks each frame, serves only the newest, and stops 5 s after the last read", async () => {
    let t = 1000;
    const f = fakeCdp();
    const s = new ScreencastSession(f.cdp, { now: () => t, tickMs: 60_000, fallbackAfterMs: 10_000_000 });
    expect(await s.read(0, 0)).toBeNull();
    expect(f.calls.some((c) => c.method === "Page.startScreencast" && c.params?.format === "jpeg")).toBe(true);
    f.emit("Page.screencastFrame", { data: "A", sessionId: 7, metadata: { deviceWidth: 1280, deviceHeight: 800 } });
    f.emit("Page.screencastFrame", { data: "B", sessionId: 8, metadata: { deviceWidth: 1280, deviceHeight: 800 } });
    expect(f.calls.filter((c) => c.method === "Page.screencastFrameAck").map((c) => c.params?.sessionId)).toEqual([7, 8]);
    const frame = await s.read(0, 0);
    expect(frame).toMatchObject({ data: "B", rev: 2, width: 1280, height: 800 });
    expect(await s.read(2, 0)).toBeNull();
    expect(s.watched).toBe(true);
    t += 5001;
    expect(s.watched).toBe(false);
    await s.stop();
    expect(f.calls.some((c) => c.method === "Page.stopScreencast")).toBe(true);
  });

  it("falls back to screenshots when a hidden window sends no frames", async () => {
    const f = fakeCdp();
    const s = new ScreencastSession(f.cdp, { fallbackAfterMs: 0, fallbackEveryMs: 0, tickMs: 60_000 });
    const frame = await s.read(0, 400);
    expect(frame?.data).toBe("SHOT");
    expect(frame?.width).toBe(1000);
    await s.stop();
  });
});

describe("window input", () => {
  it("maps frame-relative mouse and text to CDP input", async () => {
    const f = fakeCdp();
    const ev = parseEvents([
      { type: "mouse", action: "click", x: 0.5, y: 0.2 },
      { type: "text", text: "Hi Joe" },
      { type: "key", action: "down", key: "Enter", code: "Enter" },
    ])!;
    const r = await applyWindowInput(f.cdp, ev, new RateWindow());
    expect(r).toEqual({ accepted: 3, rejected: 0 });
    const press = f.calls.find((c) => c.params?.type === "mousePressed")!;
    expect(press.params).toMatchObject({ x: 500, y: 100, button: "left", clickCount: 1 });
    expect(f.calls.find((c) => c.method === "Input.insertText")?.params).toEqual({ text: "Hi Joe" });
    expect(f.calls.find((c) => c.method === "Input.dispatchKeyEvent")?.params).toMatchObject({ key: "Enter", text: "\r" });
  });

  it("refuses typing into a password field and any input over a challenge, with sign_in_elsewhere", async () => {
    const pw = fakeCdp({ password: true });
    const typed = await applyWindowInput(pw.cdp, parseEvents([{ type: "text", text: "hunter2" }])!, new RateWindow());
    expect(typed).toMatchObject({ accepted: 0, error: "sign_in_elsewhere" });
    expect(pw.calls.some((c) => c.method === "Input.insertText")).toBe(false);
    const ch = fakeCdp({ challenge: true });
    const clicked = await applyWindowInput(ch.cdp, parseEvents([{ type: "mouse", action: "click", x: 0.1, y: 0.1 }])!, new RateWindow());
    expect(clicked.error).toBe("sign_in_elsewhere");
    expect(ch.calls.some((c) => c.method === "Input.dispatchMouseEvent")).toBe(false);
  });

  it("reports focus and challenge hints with the same checks that refuse input", async () => {
    expect(await windowHint(fakeCdp({ password: true }).cdp)).toEqual({ focus: "password", challenge: false });
    expect(await windowHint(fakeCdp({ text: true }).cdp)).toEqual({ focus: "text", challenge: false });
    expect(await windowHint(fakeCdp({ challenge: true }).cdp)).toEqual({ focus: null, challenge: true });
  });

  it("rejects extra keys, oversize calls and over-rate bursts", async () => {
    expect(parseEvents([{ type: "text", text: "x", extra: 1 }])).toBeNull();
    expect(parseEvents(Array.from({ length: 65 }, () => ({ type: "text", text: "x" })))).toBeNull();
    expect(parseEvents([{ type: "text", text: "x".repeat(2001) }])).toBeNull();
    expect(parseEvents([{ type: "mouse", action: "click", x: 2, y: 0 }])).toBeNull();
    const f = fakeCdp();
    const rate = new RateWindow(120, () => 0);
    const one = parseEvents(Array.from({ length: 64 }, () => ({ type: "text", text: "x" })))!;
    expect((await applyWindowInput(f.cdp, one, rate)).accepted).toBe(64);
    expect((await applyWindowInput(f.cdp, one, rate)).error).toBe("rate_limited");
  });
});

describe("window launch policy", () => {
  it("headless only for a vendor on the allow list, and only a display-less host forces it", () => {
    expect(headlessAllowed("claude-duet", {})).toBe(false);
    expect(headlessAllowed("gemini", { SUBS_GATEWAY_HEADLESS_VENDORS: "kimi, Gemini" })).toBe(true);
    expect(hasDisplay("darwin", {})).toBe(true);
    expect(hasDisplay("linux", {})).toBe(false);
    expect(hasDisplay("linux", { DISPLAY: ":0" })).toBe(true);
  });
});

describe("window show / hide", () => {
  it("centers the window on the display and brings it forward, then returns it off screen", async () => {
    const calls: Array<{ method: string; params?: Record<string, any> }> = [];
    const cdp: CdpLike = {
      async send(method, params) {
        calls.push({ method, params });
        if (method === "Browser.getWindowForTarget") return { windowId: 9 };
        if (method === "Runtime.evaluate") return { result: { value: [1600, 1000] } };
        return {};
      },
      on() {},
    };
    await placeWindow(cdp, "show");
    const bounds = calls.filter((c) => c.method === "Browser.setWindowBounds");
    expect(bounds[0].params).toMatchObject({ windowId: 9, bounds: { windowState: "normal" } });
    expect(bounds[1].params?.bounds).toEqual({ left: 250, top: 100, width: 1100, height: 800 });
    expect(calls.at(-1)?.method).toBe("Page.bringToFront");
    expect(calls.some((c) => c.method.startsWith("Network.") || c.method.startsWith("Storage."))).toBe(false);

    calls.length = 0;
    await placeWindow(cdp, "hide");
    const hb = calls.filter((c) => c.method === "Browser.setWindowBounds");
    expect(hb.at(-1)?.params?.bounds).toEqual({ left: -32000, top: -32000 });
    expect(calls.some((c) => c.method === "Page.bringToFront")).toBe(false);
  });
});
