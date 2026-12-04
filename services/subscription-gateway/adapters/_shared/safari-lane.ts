// Safari lane (vendor bot cards step 8f, contract Appendix A: window kind `capture`, input `apple_events`, best_effort).
//
// One dedicated Safari window per lane, reused, never one of the person's own. It is driven through `osascript`
// (AppleScript `do JavaScript` in that window's current tab, matched by a stored window id), the same pattern as
// ~/.claude/skills/chatgpt-image/safari_capture.py. Needs Safari -> Develop -> "Allow JavaScript from Apple Events".
//
// Hard rules, enforced here:
//   - Never touches another window: every script addresses `first window whose id is <stored id>`.
//   - Never brings Safari to the front: the window opens, is minimized, and focus goes back to the app that had it.
//     Only place("show") shows it (open_signin, when the person asks).
//   - Never reads cookies, history or profile data: the only page JS that runs is the lane's own send/read/click code.
//   - Challenges and password fields stop the lane: the shared checks in window-input.ts run through the CDP shim below.
//
// Frames: `screencapture -l <windowId> -x -t jpg`. macOS refuses to capture a minimized window and Safari cannot be
// placed off screen (it clamps windows back onto a display), so a parked lane reports frames unavailable
// (SafariLaneError "frames_unavailable") rather than moving onto the person's screen. place("show") makes it capturable.
//
// One caller at a time: a lock file (O_EXCL, with pid + age staleness) plus an in-process queue.
import { execFile } from "node:child_process";
import { closeSync, mkdirSync, openSync, readFileSync, rmSync, statSync, unlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { CdpLike } from "./screencast.js";

export interface RunResult { code: number; stdout: string; stderr: string }
/** The injected process seam: tests fake it, nothing else here spawns anything. */
export type Runner = (file: "osascript" | "screencapture", args: string[]) => Promise<RunResult>;

export const execRunner: Runner = (file, args) =>
  new Promise((resolve) => {
    execFile(file, args, { maxBuffer: 64 * 1024 * 1024, timeout: 60_000 }, (err, stdout, stderr) => {
      const code = err ? (typeof (err as { code?: unknown }).code === "number" ? ((err as { code: number }).code) : 1) : 0;
      resolve({ code, stdout: String(stdout ?? ""), stderr: String(stderr ?? err?.message ?? "") });
    });
  });

export type SafariLaneErrorCode = "safari_unavailable" | "js_not_allowed" | "no_window" | "frames_unavailable" | "lock_timeout";
export class SafariLaneError extends Error {
  constructor(readonly code: SafariLaneErrorCode, message?: string) {
    super(message ?? code);
    this.name = "SafariLaneError";
  }
}

// ---- lock ------------------------------------------------------------------------------------------------------

export interface LockOptions { timeoutMs?: number; staleMs?: number; pollMs?: number; now?: () => number; sleep?: (ms: number) => Promise<void> }

/** Cross-process lock file. `acquire` returns a release function. Two callers never hold it together. */
export class LaneLock {
  private tail: Promise<unknown> = Promise.resolve();
  constructor(private readonly path: string, private readonly o: LockOptions = {}) {}

  async acquire(): Promise<() => void> {
    // In-process first-come-first-served, so waiters do not all poll the file.
    let open!: () => void;
    const turn = new Promise<void>((r) => (open = r));
    const before = this.tail;
    this.tail = before.then(() => turn);
    await before;
    try {
      await this.takeFile();
    } catch (e) {
      open();
      throw e;
    }
    let released = false;
    return () => {
      if (released) return;
      released = true;
      try { unlinkSync(this.path); } catch { /* already gone */ }
      open();
    };
  }

  private async takeFile(): Promise<void> {
    const now = this.o.now ?? Date.now;
    const sleep = this.o.sleep ?? ((ms: number) => new Promise<void>((r) => setTimeout(r, ms)));
    const deadline = now() + (this.o.timeoutMs ?? 30_000);
    for (;;) {
      try {
        const fd = openSync(this.path, "wx");
        writeFileSync(fd, `${process.pid} ${now()}`);
        closeSync(fd);
        return;
      } catch (e) {
        if ((e as NodeJS.ErrnoException).code !== "EEXIST") throw e;
      }
      if (this.isStale(now())) {
        rmSync(this.path, { force: true });
        continue;
      }
      if (now() >= deadline) throw new SafariLaneError("lock_timeout", "Another caller is driving the Safari lane.");
      await sleep(this.o.pollMs ?? 50);
    }
  }

  private isStale(t: number): boolean {
    try {
      const [pidRaw, atRaw] = readFileSync(this.path, "utf8").trim().split(" ");
      const pid = Number(pidRaw);
      const at = Number(atRaw);
      if (Number.isFinite(at) && t - at > (this.o.staleMs ?? 120_000)) return true;
      if (Number.isInteger(pid) && pid > 0) {
        try { process.kill(pid, 0); } catch (e) { if ((e as NodeJS.ErrnoException).code === "ESRCH") return true; }
      }
      return false;
    } catch {
      return false; // vanished or half-written: the next loop sorts it out
    }
  }
}

// ---- the lane --------------------------------------------------------------------------------------------------

const TAG = "-- allternit-safari-lane op:";
const asScript = (op: string, body: string[]): string[] => ["-e", `${TAG}${op}`, ...body.flatMap((l) => ["-e", l])];
const isWinId = (s: string) => /^\d+$/.test(s);

export interface SafariLaneOptions {
  url: string;
  runner?: Runner;
  /** Where the window id and lock file live (per gateway state dir). */
  dir: string;
  lock?: LockOptions;
  sleep?: (ms: number) => Promise<void>;
  /** Directory for the temporary capture file (default os.tmpdir()). */
  tmpDir?: string;
}

const safe = (s: string) => s.replace(/[^A-Za-z0-9._-]/g, "_");

export class SafariLane {
  readonly lock: LaneLock;
  private readonly run: Runner;
  private readonly sleep: (ms: number) => Promise<void>;
  private readonly windowFile: string;
  /** null = never tried, true/false = the last capture. Shown by lane_status. */
  captureOk: boolean | null = null;

  constructor(readonly key: string, private readonly o: SafariLaneOptions) {
    mkdirSync(o.dir, { recursive: true });
    this.run = o.runner ?? execRunner;
    this.sleep = o.sleep ?? ((ms) => new Promise<void>((r) => setTimeout(r, ms)));
    this.windowFile = join(o.dir, `${safe(key)}.window`);
    this.lock = new LaneLock(join(o.dir, `${safe(key)}.lock`), o.lock);
  }

  /** One caller at a time across this process and others. */
  async exclusive<T>(fn: () => Promise<T>): Promise<T> {
    const release = await this.lock.acquire();
    try { return await fn(); } finally { release(); }
  }

  // ---- public operations (each takes the lock) ----

  /** Find or open the lane window at `url`; returns its window id. */
  open(url?: string): Promise<string> {
    return this.exclusive(() => this.ensureWindow(url));
  }

  /** The stored window id when that window still exists, else null. Opens nothing. */
  async existingWindow(): Promise<string | null> {
    const stored = this.storedId();
    if (!stored) return null;
    try { return (await this.listIds()).has(stored) ? stored : null; } catch { return null; }
  }

  /** Run page JS in the lane window's tab; returns the string the page returned ("" for undefined). */
  evaluate(js: string): Promise<string> {
    return this.exclusive(async () => this.js(await this.ensureWindow(), js));
  }

  /** Same as evaluate, JSON-encoded result parsed. */
  async evaluateJson<T = unknown>(expression: string): Promise<T | undefined> {
    const out = await this.evaluate(`JSON.stringify((${expression}))`);
    if (!out || out === "undefined") return undefined;
    try { return JSON.parse(out) as T; } catch { return undefined; }
  }

  /** Navigate the lane window's tab to `url` and wait until the old page is gone. */
  navigate(url: string): Promise<void> {
    return this.exclusive(async () => {
      const id = await this.ensureWindow(url);
      await this.js(id, "(() => { window.__stale = 1; return 'ok'; })()").catch(() => "");
      await this.must("navigate", [
        "on run argv", 'tell application "Safari" to set URL of current tab of (first window whose id is (item 1 of argv as integer)) to (item 2 of argv)', "end run",
      ], [id, url]);
      for (let i = 0; i < 40; i++) {
        await this.sleep(500);
        try {
          if ((await this.js(id, "String(!!window.__stale)")) === "false") return;
        } catch { /* page is loading */ }
      }
    });
  }

  /** The window as a JPEG (base64). Throws frames_unavailable for a minimized or missing window. */
  capture(): Promise<string> {
    return this.exclusive(async () => {
      const id = await this.ensureWindow();
      const file = join(this.o.tmpDir ?? tmpdir(), `allternit-safari-${safe(this.key)}-${process.pid}-${Date.now()}.jpg`);
      try {
        const r = await this.run("screencapture", ["-l", id, "-x", "-t", "jpg", file]);
        let size = 0;
        try { size = statSync(file).size; } catch { /* no file */ }
        if (r.code !== 0 || size < 200) {
          this.captureOk = false;
          throw new SafariLaneError("frames_unavailable", "Safari would not capture the lane window (it is parked minimized). Open it to look.");
        }
        this.captureOk = true;
        return readFileSync(file).toString("base64");
      } finally {
        rmSync(file, { force: true });
      }
    });
  }

  /** show: restore, size and raise the window (sign-in only). hide: minimize it again. */
  place(mode: "show" | "hide", bounds?: { left: number; top: number; width: number; height: number }): Promise<void> {
    return this.exclusive(async () => {
      const id = await this.ensureWindow();
      if (mode === "hide") {
        await this.must("hide", ["on run argv", 'tell application "Safari" to set miniaturized of (first window whose id is (item 1 of argv as integer)) to true', "end run"], [id]);
        return;
      }
      await this.must("show", [
        "on run argv",
        'tell application "Safari"',
        "set w to first window whose id is (item 1 of argv as integer)",
        "set miniaturized of w to false",
        ...(bounds ? [`set bounds of w to {${Math.round(bounds.left)}, ${Math.round(bounds.top)}, ${Math.round(bounds.left + bounds.width)}, ${Math.round(bounds.top + bounds.height)}}`] : []),
        "set index of w to 1",
        "activate",
        "end tell",
        "end run",
      ], [id]);
    });
  }

  /** Honest status for lane_status: nothing is opened or driven when the window is not there. */
  async status(): Promise<{ available: boolean; reason?: string; window: boolean; frames: boolean | null }> {
    let ids: Set<string>;
    try {
      ids = await this.listIds();
    } catch (e) {
      return { available: false, reason: e instanceof SafariLaneError ? e.code : "safari_unavailable", window: false, frames: null };
    }
    const stored = this.storedId();
    const window = !!stored && ids.has(stored);
    if (window) {
      try {
        await this.evaluate("1");
      } catch (e) {
        return { available: false, reason: e instanceof SafariLaneError ? e.code : "safari_unavailable", window, frames: this.captureOk };
      }
    }
    return { available: true, window, frames: this.captureOk };
  }

  // ---- internals (caller holds the lock) ----

  private storedId(): string | null {
    try { const v = readFileSync(this.windowFile, "utf8").trim(); return isWinId(v) ? v : null; } catch { return null; }
  }

  private async listIds(): Promise<Set<string>> {
    const r = await this.run("osascript", asScript("ids", ['tell application "Safari" to get id of every window']));
    if (r.code !== 0) throw this.classify(r.stderr);
    return new Set(r.stdout.replace(/\s/g, "").split(",").filter(isWinId));
  }

  private async ensureWindow(url?: string): Promise<string> {
    const stored = this.storedId();
    const ids = await this.listIds();
    if (stored && ids.has(stored)) return stored;
    const target = url ?? this.o.url;
    const prev = await this.frontPid();
    await this.must("open", ["on run argv", 'tell application "Safari" to make new document with properties {URL:(item 1 of argv)}', "end run"], [target]);
    let fresh: string | undefined;
    for (let i = 0; i < 20 && !fresh; i++) {
      fresh = [...(await this.listIds())].find((x) => !ids.has(x));
      if (!fresh) await this.sleep(250);
    }
    if (!fresh) throw new SafariLaneError("no_window", "Safari did not open a new window.");
    writeFileSync(this.windowFile, fresh);
    // Park it: minimized, and focus goes straight back to what the person was using.
    await this.must("park", ["on run argv", 'tell application "Safari" to set miniaturized of (first window whose id is (item 1 of argv as integer)) to true', "end run"], [fresh]).catch(() => undefined);
    await this.giveBackFocus(prev);
    return fresh;
  }

  private async js(winId: string, code: string): Promise<string> {
    const r = await this.run("osascript", [
      ...asScript("js", ["on run argv", 'tell application "Safari" to do JavaScript (item 2 of argv) in current tab of (first window whose id is (item 1 of argv as integer))', "end run"]),
      "--", winId, code,
    ]);
    if (r.code !== 0) throw this.classify(r.stderr);
    return r.stdout.replace(/\n$/, "");
  }

  private async must(op: string, lines: string[], argv: string[]): Promise<void> {
    const r = await this.run("osascript", [...asScript(op, lines), "--", ...argv]);
    if (r.code !== 0) throw this.classify(r.stderr);
  }

  private classify(stderr: string): SafariLaneError {
    if (/allow javascript from apple events|not allowed|JavaScript.*(disabled|turned off)/i.test(stderr)) {
      return new SafariLaneError("js_not_allowed", "Turn on Safari -> Develop -> Allow JavaScript from Apple Events.");
    }
    if (/can.?t get window|invalid index|no window/i.test(stderr)) return new SafariLaneError("no_window", stderr.trim());
    return new SafariLaneError("safari_unavailable", stderr.trim().slice(0, 200));
  }

  private async frontPid(): Promise<string> {
    const r = await this.run("osascript", ["-l", "JavaScript", "-e", `${"//"} allternit-safari-lane op:front`, "-e", 'ObjC.import("AppKit"); $.NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier']);
    return r.code === 0 ? r.stdout.trim() : "";
  }

  private async giveBackFocus(pid: string): Promise<void> {
    if (!/^\d+$/.test(pid)) return;
    for (const wait of [0, 800]) {
      if (wait) await this.sleep(wait);
      if ((await this.frontPid()) !== pid) {
        await this.run("osascript", ["-l", "JavaScript", "-e", `${"//"} allternit-safari-lane op:focus`, "-e", `ObjC.import("AppKit"); $.NSRunningApplication.runningApplicationWithProcessIdentifier(${pid}).activateWithOptions(2)`]);
      }
    }
  }
}

/** The Safari lane exists on macOS only. */
export const safariSupported = (): boolean => process.platform === "darwin";

// ---- registry --------------------------------------------------------------------------------------------------

interface Config { dir: string; runner?: Runner; lock?: LockOptions; sleep?: (ms: number) => Promise<void>; tmpDir?: string }
let config: Config = { dir: join(tmpdir(), "allternit-safari-lane") };
const lanes = new Map<string, SafariLane>();

/** The gateway sets its state dir at boot; tests inject a fake runner. Resets the lane cache. */
export function configureSafariLanes(c: Config): void {
  config = c;
  lanes.clear();
}

/** The one SafariLane object for a key (the account id): the window routes and the adapter driver share it, and its lock. */
export function safariLane(key: string, url = "https://chatgpt.com/"): SafariLane {
  let l = lanes.get(key);
  if (!l) {
    l = new SafariLane(key, { url, ...config });
    lanes.set(key, l);
  }
  return l;
}

// ---- CDP shim --------------------------------------------------------------------------------------------------

/** What window-input.ts checks for the viewport size (Runtime.evaluate of `[window.innerWidth, window.innerHeight]`). */
const isViewportProbe = (e: string) => e.length < 80 && e.includes("innerWidth") && e.includes("innerHeight");

const mouseScript = (action: string, x: number, y: number, button: string, dx: number, dy: number): string => `(() => {
  const x = ${x}, y = ${y} - Math.max(0, window.outerHeight - window.innerHeight);
  if (y < 0) return false;
  const btn = ${button === "right" ? 2 : button === "middle" ? 1 : 0};
  const el = document.elementFromPoint(x, y);
  if (!el) return false;
  const fire = (t) => el.dispatchEvent(new MouseEvent(t, { bubbles: true, cancelable: true, clientX: x, clientY: y, button: btn, view: window }));
  const act = ${JSON.stringify(action)};
  if (act === 'wheel') { window.scrollBy(${dx}, ${dy}); return true; }
  if (act === 'move') { fire('mousemove'); return true; }
  if (act === 'down') { fire('mousedown'); if (el.focus) el.focus(); return true; }
  if (act === 'up') { fire('mouseup'); return true; }
  fire('mousemove'); fire('mousedown'); if (el.focus) el.focus(); fire('mouseup'); fire('click');
  if (act === 'dblclick') { fire('mousedown'); fire('mouseup'); fire('click'); fire('dblclick'); }
  return true;
})()`;

const keyScript = (key: string, down: boolean): string => `(() => {
  const k = ${JSON.stringify(key)};
  const el = document.activeElement || document.body;
  const ev = new KeyboardEvent(${down ? "'keydown'" : "'keyup'"}, { key: k, bubbles: true, cancelable: true });
  const go = el.dispatchEvent(ev);
  if (${down ? "true" : "false"} && go) {
    if (k.length === 1) document.execCommand('insertText', false, k);
    else if (k === 'Backspace') document.execCommand('delete');
    else if (k === 'Delete') document.execCommand('forwardDelete');
  }
  return true;
})()`;

/**
 * A CdpLike over the Safari lane, so the window routes (frame, input, show, hide) and the lanes MCP work for it
 * unchanged. Only the methods those paths use are mapped; everything else answers an empty result.
 * Best effort: input is page JavaScript (dispatched events), not trusted OS input.
 */
export function safariCdp(lane: SafariLane): CdpLike & { inputVia: "apple_events" } {
  return {
    inputVia: "apple_events",
    on() { /* no push events from Safari */ },
    off() {},
    async detach() {},
    async send(method: string, params: Record<string, unknown> = {}) {
      switch (method) {
        case "Runtime.evaluate": {
          const expr = String(params.expression ?? "");
          const e = isViewportProbe(expr) ? "[window.outerWidth, window.outerHeight]" : expr;
          const value = await lane.evaluateJson(e);
          return { result: { value } };
        }
        case "Page.startScreencast":
          throw new Error("no screencast on Safari");
        case "Page.stopScreencast":
        case "Page.screencastFrameAck":
          return {};
        case "Page.captureScreenshot":
          return { data: await lane.capture() };
        case "Page.getLayoutMetrics": {
          const v = await lane.evaluateJson<number[]>("[window.outerWidth, window.outerHeight]");
          return { cssVisualViewport: { clientWidth: v?.[0] ?? 0, clientHeight: v?.[1] ?? 0 } };
        }
        case "Input.dispatchMouseEvent": {
          const t = String(params.type);
          const action = t === "mouseMoved" ? "move" : t === "mousePressed" ? "down" : t === "mouseReleased" ? "up" : t === "mouseWheel" ? "wheel" : "";
          if (!action) return {};
          // click/dblclick arrive as a move + press + release sequence: fold the release into one click.
          if (action === "move" || action === "wheel" || action === "down") {
            if (action === "down") return {}; // sent together with the release below
            await lane.evaluate(mouseScript(action, Number(params.x), Number(params.y), "left", Number(params.deltaX ?? 0), Number(params.deltaY ?? 0)));
            return {};
          }
          const clicks = Number(params.clickCount ?? 1);
          await lane.evaluate(mouseScript(clicks >= 2 ? "dblclick" : "click", Number(params.x), Number(params.y), String(params.button ?? "left"), 0, 0));
          return {};
        }
        case "Input.dispatchKeyEvent": {
          const down = params.type === "keyDown" || params.type === "rawKeyDown";
          await lane.evaluate(keyScript(String(params.key ?? ""), down));
          return {};
        }
        case "Input.insertText":
          await lane.evaluate(`(() => { document.execCommand('insertText', false, ${JSON.stringify(String(params.text ?? ""))}); return true; })()`);
          return {};
        case "Browser.getWindowForTarget":
          return { windowId: Number((await lane.open()) || 0) };
        case "Browser.setWindowBounds": {
          const b = (params.bounds ?? {}) as { left?: number; top?: number; width?: number; height?: number; windowState?: string };
          // The hide position (-32000) cannot exist on a Mac: minimize instead of moving onto the screen.
          if (typeof b.left === "number" && b.left <= -10_000) await lane.place("hide");
          else if (typeof b.width === "number" && typeof b.height === "number") await lane.place("show", { left: b.left ?? 0, top: b.top ?? 0, width: b.width, height: b.height });
          return {};
        }
        case "Page.bringToFront":
          return {};
        default:
          return {};
      }
    },
  };
}
