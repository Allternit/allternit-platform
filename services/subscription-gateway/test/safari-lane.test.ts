// Safari lane (step 8f): the osascript and screencapture runner is the only thing faked.
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { LaneLock, SafariLane, SafariLaneError, safariCdp, type Runner } from "../adapters/_shared/safari-lane.js";
import { applyWindowInput, RateWindow } from "../adapters/_shared/window-input.js";
import { SafariDotsDriver } from "../adapters/chatgpt-dots/safari-driver.js";

interface Page { password?: boolean; challenge?: boolean; capture?: boolean }
function fake(page: Page = { capture: true }) {
  const windows: string[] = ["7"]; // 7 = one of the person's own windows: it must never be touched
  const log: string[] = [];
  const typed: string[] = [];
  let next = 100;
  let inFlight = 0;
  let maxInFlight = 0;
  const run: Runner = async (file, args) => {
    inFlight += 1;
    maxInFlight = Math.max(maxInFlight, inFlight);
    await new Promise((r) => setTimeout(r, 2));
    try {
      if (file === "screencapture") {
        log.push(`capture ${args[1]}`);
        if (!page.capture) return { code: 1, stdout: "", stderr: "could not create image from window" };
        writeFileSync(args[args.length - 1], Buffer.alloc(400, 1));
        return { code: 0, stdout: "", stderr: "" };
      }
      const text = args.join("\n");
      const op = /op:(\w+)/.exec(text)?.[1] ?? "?";
      const argv = args.slice(args.indexOf("--") + 1);
      log.push(op + (op === "js" ? ` win=${argv[0]}` : ""));
      switch (op) {
        case "ids": return { code: 0, stdout: windows.join(", "), stderr: "" };
        case "open": windows.push(String(next++)); return { code: 0, stdout: "", stderr: "" };
        case "front": return { code: 0, stdout: "55", stderr: "" };
        case "js": {
          const code = argv[1];
          if (argv[0] === "7") throw new Error("touched the person's own window");
          if (code.includes("cf-turnstile")) return { code: 0, stdout: JSON.stringify(!!page.challenge), stderr: "" };
          if (code.includes("focus:text")) return { code: 0, stdout: JSON.stringify(page.password ? "focus:password" : null), stderr: "" };
          if (code.includes("password")) return { code: 0, stdout: JSON.stringify(!!page.password), stderr: "" };
          if (code.includes("outerWidth")) return { code: 0, stdout: "[1000,500]", stderr: "" };
          if (code.includes("outerHTML")) return { code: 0, stdout: "<html><div aria-label='Message'></div></html>", stderr: "" };
          if (code.includes("insertText")) { typed.push(code); return { code: 0, stdout: "true", stderr: "" }; }
          if (code.includes("click()")) return { code: 0, stdout: "true", stderr: "" };
          if (code.includes("elementFromPoint")) return { code: 0, stdout: "true", stderr: "" };
          return { code: 0, stdout: "1", stderr: "" };
        }
        default: return { code: 0, stdout: "", stderr: "" };
      }
    } finally {
      inFlight -= 1;
    }
  };
  return { run, windows, log, typed, maxInFlight: () => maxInFlight };
}

let dir: string;
const mk = (f: ReturnType<typeof fake>, key = "acc") =>
  new SafariLane(key, { url: "https://chatgpt.com/", dir, runner: f.run, tmpDir: dir, sleep: async () => {}, lock: { pollMs: 1 } });

beforeEach(() => { dir = mkdtempSync(join(tmpdir(), "safari-lane-")); });
afterEach(() => rmSync(dir, { recursive: true, force: true }));

describe("safari lane", () => {
  it("opens its own window once, then send and read go through that window only, never to the front", async () => {
    const f = fake();
    const lane = mk(f);
    const driver = new SafariDotsDriver({ lane, userConsented: true });
    await driver.connect();
    expect(await driver.typeText("hello dot")).toBe(true);
    expect(await driver.clickButton("^send$")).toBe(true);
    expect(await driver.html()).toContain("aria-label='Message'");
    expect(f.windows).toEqual(["7", "100"]); // one new window, opened once
    expect(f.log.filter((l) => l === "open")).toHaveLength(1);
    expect(f.log.filter((l) => l.startsWith("js")).every((l) => l === "js win=100")).toBe(true);
    expect(f.log).not.toContain("show"); // only place("show") may raise the window
    expect(f.typed[0]).toContain("hello dot");
    // a second lane object on the same key (as after a gateway restart) finds the stored window instead of opening one
    const again = mk(f);
    await again.open();
    expect(f.log.filter((l) => l === "open")).toHaveLength(1);
  });

  it("refuses without consent and says so when Apple Events JavaScript is off", async () => {
    const f = fake();
    await expect(new SafariDotsDriver({ lane: mk(f) }).connect()).rejects.toMatchObject({ fault: "consent_required" });
    const off: Runner = async (file, args) =>
      args.join(" ").includes("op:js") ? { code: 1, stdout: "", stderr: "You must enable 'Allow JavaScript from Apple Events' in the Develop menu" } : f.run(file, args);
    await expect(new SafariDotsDriver({ lane: mk({ ...f, run: off } as never), userConsented: true }).connect()).rejects.toMatchObject({ fault: "not_running" });
  });

  it("captures a frame as base64 JPEG, and reports frames unavailable for a parked window", async () => {
    const ok = fake({ capture: true });
    const lane = mk(ok);
    expect(Buffer.from(await lane.capture(), "base64")).toHaveLength(400);
    expect(ok.log).toContain("capture 100");
    expect(lane.captureOk).toBe(true);
    const parked = fake({ capture: false });
    const l2 = mk(parked, "other");
    await expect(l2.capture()).rejects.toMatchObject({ code: "frames_unavailable" });
    expect(l2.captureOk).toBe(false);
    expect((await l2.status()).frames).toBe(false);
  });

  it("refuses typing at a password field and at a challenge (sign_in_elsewhere), and clicks when clear", async () => {
    const pw = fake({ password: true });
    const cdp = safariCdp(mk(pw));
    const r = await applyWindowInput(cdp, [{ type: "mouse", action: "click", x: 0.5, y: 0.5 }, { type: "text", text: "hunter2" }], new RateWindow());
    expect(r).toMatchObject({ accepted: 1, error: "sign_in_elsewhere" });
    expect(pw.typed).toHaveLength(0);
    const ch = fake({ challenge: true });
    expect(await applyWindowInput(safariCdp(mk(ch)), [{ type: "text", text: "x" }], new RateWindow())).toMatchObject({ accepted: 0, error: "sign_in_elsewhere" });
    const clear = fake();
    expect(await applyWindowInput(safariCdp(mk(clear)), [{ type: "text", text: "hi" }], new RateWindow())).toMatchObject({ accepted: 1, rejected: 0 });
    expect(clear.typed[0]).toContain("hi");
  });
});

describe("lane lock", () => {
  it("lets one caller drive the window at a time, across lane objects sharing the lock file", async () => {
    const f = fake();
    const a = mk(f);
    const b = mk(f);
    await Promise.all([a.evaluate("1"), b.evaluate("2"), a.evaluate("3"), b.evaluate("4")]);
    expect(f.maxInFlight()).toBe(1);
  });

  it("times out while another holds it, and takes over a lock left by a dead process", async () => {
    const path = join(dir, "x.lock");
    const held = await new LaneLock(path).acquire();
    await expect(new LaneLock(path, { timeoutMs: 30, pollMs: 5 }).acquire()).rejects.toBeInstanceOf(SafariLaneError);
    held();
    mkdirSync(dir, { recursive: true });
    writeFileSync(path, `2147483646 ${Date.now()}`);
    const release = await new LaneLock(path, { timeoutMs: 200, pollMs: 5 }).acquire();
    release();
  });
});
