// Safari lane driver for ChatGPT dots (vendor bot cards step 8f; live 12-04: Eoj's ChatGPT account lives in Safari).
// Same DotsDriver seam as BrowserDotsDriver, but every step is page JavaScript in the lane's ONE dedicated Safari
// window (adapters/_shared/safari-lane.ts: Apple Events, never his own tabs, never in front, one caller at a time).
// It reads the page like a person (outerHTML, clicks, typing). It never reads cookies, storage or history, and a
// sign-in challenge is left to the provider's page classification (LANE_BLOCKED), never solved here.
import { SafariLaneError, type SafariLane } from "../_shared/safari-lane.js";
import { DriverError, type ClickOptions, type DotsDriver } from "./driver.js";
import { CHATGPT_DOTS_MANIFEST } from "./manifest.js";
import { DOTS_LIST_URL, DOT_URL, NAMES, SELECTORS } from "./selectors.js";

export interface SafariDotsDriverOptions {
  lane: SafariLane;
  /** Explicit consent to drive Safari (same gate as the Chrome path). */
  userConsented?: boolean;
}

const ORIGINS = new Set(CHATGPT_DOTS_MANIFEST.origins.map((o) => new URL(o).origin));
const nav = (url: string) => {
  if (!ORIGINS.has(new URL(url).origin)) throw new DriverError("unreachable", `navigation outside the ChatGPT origins refused: ${new URL(url).origin}`);
  return url;
};
const j = JSON.stringify;

function asDriverError(e: unknown): DriverError {
  if (e instanceof DriverError) return e;
  if (e instanceof SafariLaneError) {
    if (e.code === "js_not_allowed") return new DriverError("not_running", "Turn on Safari, Develop, Allow JavaScript from Apple Events, so Allternit can use your dot there.");
    if (e.code === "lock_timeout") return new DriverError("already_running", "Another Allternit call is using the Safari window. Try again in a moment.");
    return new DriverError("unreachable", e.message);
  }
  return new DriverError("unreachable", (e as Error).message);
}

export class SafariDotsDriver implements DotsDriver {
  private connected = false;
  constructor(private o: SafariDotsDriverOptions) {}

  private async guard<T>(fn: () => Promise<T>): Promise<T> {
    try { return await fn(); } catch (e) { throw asDriverError(e); }
  }

  async connect() {
    if (this.connected) return;
    if (!this.o.userConsented) throw new DriverError("consent_required", "Allternit needs your OK before it opens the ChatGPT window in Safari for your dots.");
    await this.guard(async () => {
      await this.o.lane.open(nav(DOTS_LIST_URL));
      await this.o.lane.evaluate("1"); // proves Apple Events JavaScript is allowed
    });
    this.connected = true;
  }
  async isAppRunning() { return this.connected && (await this.o.lane.existingWindow()) !== null; }
  async html() { return this.guard(() => this.o.lane.evaluate("document.documentElement.outerHTML")); }

  async showDotList() { await this.guard(() => this.o.lane.navigate(nav(DOTS_LIST_URL))); return true; }
  async openDot(id: string) {
    return this.guard(async () => {
      const clicked = await this.o.lane.evaluateJson<boolean>(`(() => {
        const a = document.querySelector(${j(`a[href*="/dots/${id}"]`)}) || document.querySelector(${j(`a[href*="/dots/${encodeURIComponent(id)}"]`)});
        if (!a) return false; a.click(); return true; })()`);
      if (!clicked) await this.o.lane.navigate(nav(DOT_URL(id)));
      return true;
    });
  }
  async showTasks() {
    return this.guard(async () => {
      const css = SELECTORS.tasksPanel.css.join(", ");
      return (await this.o.lane.evaluateJson<boolean>(`(() => {
        if (document.querySelector(${j(css)})) return true;
        const re = new RegExp(${j(NAMES.tasks)}, 'i');
        const b = [...document.querySelectorAll('button,[role=button]')].find((x) => re.test((x.getAttribute('aria-label') || x.textContent || '').trim()));
        if (!b) return false; b.click(); return true; })()`)) === true;
    });
  }
  async typeText(text: string) {
    return this.guard(async () => {
      const css = SELECTORS.composer.css.join(", ");
      return (await this.o.lane.evaluateJson<boolean>(`(() => {
        const c = document.querySelector(${j(css)});
        if (!c) return false;
        c.focus(); document.execCommand('selectAll', false); document.execCommand('insertText', false, ${j(text)});
        return true; })()`)) === true;
    });
  }
  async clickButton(nameSource: string, o?: ClickOptions) {
    return this.guard(async () =>
      (await this.o.lane.evaluateJson<boolean>(`(() => {
        let scope = document.body;
        ${o?.withinText ? `const re0 = new RegExp(${j(o.withinText)}, 'i'); scope = [...document.querySelectorAll('[role=group]')].find((g) => re0.test(g.textContent || '')); if (!scope) return false;` : ""}
        const re = new RegExp(${j(nameSource)}, 'i');
        const b = [...scope.querySelectorAll('button,[role=button]')].find((x) => re.test((x.getAttribute('aria-label') || x.textContent || '').trim()));
        if (!b) return false; b.click(); return true; })()`)) === true);
  }
  /** The window is parked, never closed (it holds the signed-in page); only our state is released. */
  async dispose() { this.connected = false; }
}
