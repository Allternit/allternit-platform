// LIVE driver: Playwright over a persistent Chrome profile that belongs to the user's Meta account. NOT exercised by any
// offline test: nothing here has run against Muse (OFFLINE ONLY, not checked live). It only ever:
//   - launches after explicit consent (userConsented), never on its own;
//   - navigates within the manifest's origins (navlock-style allowlist);
//   - reads page HTML and clicks/types like a person; it never reads cookies, storage or the profile's files.
// Window: claude.ai and Meta pages can show a challenge to headless Chrome, so the lane is a real window placed off screen
// (`--window-position` far off the displays), never headless. A challenge is never solved (the provider latches LANE_BLOCKED).
// Live window: `cdpSession()` hands the page's CDP session to the gateway's window machinery. Once PR #3617
// (adapters/_shared/screencast.ts `registerWindowSource`) is merged, the registration is
//   registerWindowSource(WINDOW_SOURCE_KEY, () => driver.cdpSession())
// done where the driver is created (aai.ts). It is NOT done here because those files do not exist on main yet.
import type { BrowserContext, Page } from "playwright";
import { DriverError, type ClickOptions, type MuseDriver } from "./driver.js";
import { META_MUSE_MANIFEST } from "./manifest.js";
import { ENTRY_URL, NAMES, SELECTORS } from "./selectors.js";

export interface PageHandle { page: Page; close(): Promise<void> }
export type OpenPage = () => Promise<PageHandle>;
/** The slice of a CDP session the window machinery needs (structurally the same as `CdpLike` in #3617's screencast.ts). */
export interface CdpLike {
  send(method: string, params?: Record<string, unknown>): Promise<any>;
  on(event: string, handler: (params: any) => void): void;
  off?(event: string, handler: (params: any) => void): void;
  detach?(): Promise<void>;
}
/** Key the Muse window source registers under once #3617 is merged. */
export const WINDOW_SOURCE_KEY = "meta-muse-web";

export interface BrowserMuseDriverOptions {
  /** Absolute Chrome user-data dir of the account's profile (never read by us; only handed to Chrome). */
  profileDir?: string;
  /** Else asked at connect time. */
  resolveProfileDir?: () => Promise<string | undefined>;
  /** Explicit user consent to open the browser window. Without it connect() throws consent_required. */
  userConsented?: boolean;
  /** Test/wiring seam: supply an already-open page instead of launching Chrome. */
  openPage?: OpenPage;
}

const ORIGINS = new Set(META_MUSE_MANIFEST.origins.map((o) => new URL(o).origin));
const nav = (url: string) => { if (!ORIGINS.has(new URL(url).origin)) throw new DriverError("unreachable", `navigation outside the Muse origins refused: ${new URL(url).origin}`); return url; };

async function launchChrome(profileDir: string): Promise<PageHandle> {
  const { chromium } = await import("playwright");
  let context: BrowserContext;
  try {
    // Real window, placed off screen: never headless (Cloudflare-style checks target headless Chrome).
    context = await chromium.launchPersistentContext(profileDir, { channel: "chrome", headless: false, args: ["--hide-crash-restore-bubble", "--window-position=-32000,-32000", "--window-size=1280,900"], viewport: null });
  } catch (e) {
    if (/ProcessSingleton|SingletonLock|profile.*(in use|locked)|already running/i.test((e as Error).message)) throw new DriverError("already_running", "That Muse browser profile is already open (another Allternit session or Chrome). Close it, then try again.");
    throw new DriverError("unreachable", `Could not open Chrome: ${(e as Error).message}`);
  }
  const page = context.pages()[0] ?? (await context.newPage());
  return { page, close: () => context.close() };
}

export class BrowserMuseDriver implements MuseDriver {
  private handle: PageHandle | undefined;
  constructor(private opts: BrowserMuseDriverOptions = {}) {}

  async connect() {
    if (this.handle) return;
    if (this.opts.openPage) { this.handle = await this.opts.openPage(); return; }
    if (!this.opts.userConsented) throw new DriverError("consent_required", "Allternit needs your OK before it opens the Muse browser window.");
    const profileDir = this.opts.profileDir ?? (await this.opts.resolveProfileDir?.());
    if (!profileDir) throw new DriverError("not_running", "Sign in to Muse in its dedicated browser profile first (Settings → Connections).");
    this.handle = await launchChrome(profileDir);
    await this.handle.page.goto(nav(ENTRY_URL), { waitUntil: "domcontentloaded" });
  }
  private get page(): Page { if (!this.handle) throw new DriverError("not_running", "Muse browser session is not open"); return this.handle.page; }
  async isAppRunning() { return !!this.handle && !this.handle.page.isClosed(); }
  async html() { try { return await this.page.content(); } catch (e) { if (e instanceof DriverError) throw e; throw new DriverError("unreachable", (e as Error).message); } }

  /** A CDP session on the lane's page, for the Live window (see the header comment). */
  async cdpSession(): Promise<CdpLike> {
    await this.connect();
    return (await this.page.context().newCDPSession(this.page)) as unknown as CdpLike;
  }

  async openThread() { await this.page.goto(nav(ENTRY_URL), { waitUntil: "domcontentloaded" }); return true; }
  async showGoals() {
    if (await this.page.locator(SELECTORS.goals.css.join(", ")).count()) return true;
    const b = this.page.getByRole("button", { name: new RegExp(NAMES.goals, "i") }).first();
    if (!(await b.count())) return false;
    await b.click({ timeout: 8000 });
    return true;
  }
  async typeText(text: string) {
    const composer = this.page.locator(SELECTORS.composer.css.join(", ")).first();
    if (!(await composer.count())) return false;
    await composer.click({ timeout: 8000 });
    await this.page.keyboard.press("ControlOrMeta+A");
    await this.page.keyboard.insertText(text);
    return true;
  }
  async clickButton(nameSource: string, o?: ClickOptions) {
    let scope = this.page.locator("body");
    if (o?.withinText) scope = this.page.locator("[role=group]").filter({ hasText: new RegExp(o.withinText, "i") }).first();
    const b = scope.getByRole("button", { name: new RegExp(nameSource, "i") }).first();
    if (!(await b.count())) return false;
    await b.click({ timeout: 8000 });
    return true;
  }
  async dispose() { const h = this.handle; this.handle = undefined; await h?.close().catch(() => {}); }
}
