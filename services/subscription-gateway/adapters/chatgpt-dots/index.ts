// Public entry: manifest + factory. Registration is aai.ts (loaded by registerVendorAdapters).
import { AxBridgeDriver, type AxDriver } from "../_shared/ax/index.js";
import { AxChatGptAppDriver } from "./ax/driver.js";
import { BrowserDotsDriver, type BrowserDotsDriverOptions } from "./browser-driver.js";
import { SafariDotsDriver } from "./safari-driver.js";
import { safariLane } from "../_shared/safari-lane.js";
import { DOTS_LIST_URL } from "./selectors.js";
import { DriverError, type ClickOptions, type DotsDriver } from "./driver.js";
import { ADAPTER_ID, CHATGPT_DOTS_MANIFEST } from "./manifest.js";
import { ChatGPTDotsProvider, type ChatGPTDotsProviderOptions } from "./provider.js";

export * from "./manifest.js";
export { ChatGPTDotsProvider, type ChatGPTDotsProviderOptions } from "./provider.js";
export { BrowserDotsDriver, type BrowserDotsDriverOptions, type OpenPage, type PageHandle } from "./browser-driver.js";
export { ReplayDotsDriver, type ReplayOptions, type ReplayMode } from "./replay-driver.js";
export { DriverError, type DotsDriver } from "./driver.js";
export { SafariDotsDriver, type SafariDotsDriverOptions } from "./safari-driver.js";

export { AxChatGptAppDriver, dotSlug } from "./ax/driver.js";
export { CHATGPT_APP_AX_PACK, CHATGPT_APP_BUNDLE_ID } from "./ax/selectors.js";

export type DotsTransport = "browser" | "chatgpt-app";
export interface CreateOptions extends Partial<ChatGPTDotsProviderOptions>, BrowserDotsDriverOptions {
  /** Per binding/lane config. Default "browser" (unchanged). "chatgpt-app" drives native ChatGPT.app (com.openai.chat) through macOS Accessibility. */
  transport?: DotsTransport;
  ax?: AxDriver;
  axBinPath?: string;
  /** Explicit per-app OK to drive the app through Accessibility (default false: calls answer LANE_BLOCKED). */
  axConsented?: boolean;
  /**
   * Which browser holds the signed-in ChatGPT account, asked at connect time: "safari" runs on the Safari lane (one
   * dedicated window, keyed by `laneKey` = the account id so the window routes show the same window); anything else
   * keeps the Chrome profile path unchanged.
   */
  resolveBrowser?: () => Promise<{ browser: "chrome" | "safari"; laneKey?: string } | null>;
}

/** Picks the Chrome or Safari driver when the lane connects; every later call goes to the one picked. */
class BrowserChoiceDriver implements DotsDriver {
  private inner: DotsDriver | undefined;
  constructor(private chrome: DotsDriver, private pick: () => Promise<{ browser: "chrome" | "safari"; laneKey?: string } | null>, private userConsented?: boolean) {}
  private get d(): DotsDriver { if (!this.inner) throw new DriverError("not_running", "ChatGPT browser session is not open"); return this.inner; }
  async connect() {
    if (!this.inner) {
      const p = await this.pick().catch(() => null);
      this.inner = p?.browser === "safari" ? new SafariDotsDriver({ lane: safariLane(p.laneKey ?? "chatgpt-dots", DOTS_LIST_URL), userConsented: this.userConsented }) : this.chrome;
    }
    await this.inner.connect();
  }
  isAppRunning() { return this.inner ? this.inner.isAppRunning() : Promise.resolve(false); }
  html() { return this.d.html(); }
  showDotList() { return this.d.showDotList(); }
  openDot(id: string) { return this.d.openDot(id); }
  showTasks() { return this.d.showTasks(); }
  typeText(t: string) { return this.d.typeText(t); }
  clickButton(n: string, o?: ClickOptions) { return this.d.clickButton(n, o); }
  async dispose() { const d = this.inner; this.inner = undefined; await d?.dispose(); }
}
/** Factory: live browser driver unless a driver is supplied (tests/replay). Nothing launches until first use + consent. */
export function createChatGPTDotsProvider(opts: CreateOptions = {}): ChatGPTDotsProvider {
  const { profileDir, resolveProfileDir, userConsented, openPage, driver, transport, ax, axBinPath, axConsented, resolveBrowser, ...rest } = opts;
  if (!driver && transport === "chatgpt-app") {
    if (!ax && !axBinPath) throw new Error("chatgpt-dots transport \"chatgpt-app\" needs `ax` or `axBinPath`");
    return new ChatGPTDotsProvider({ ...rest, driver: new AxChatGptAppDriver(ax ?? new AxBridgeDriver({ binPath: axBinPath! }), axConsented === true) });
  }
  if (!driver && resolveBrowser) {
    return new ChatGPTDotsProvider({ ...rest, driver: new BrowserChoiceDriver(new BrowserDotsDriver({ profileDir, resolveProfileDir, userConsented, openPage }), resolveBrowser, userConsented) });
  }
  return new ChatGPTDotsProvider({ ...rest, driver: driver ?? new BrowserDotsDriver({ profileDir, resolveProfileDir, userConsented, openPage }) });
}
export const chatgptDots = { adapterId: ADAPTER_ID, manifest: CHATGPT_DOTS_MANIFEST, create: createChatGPTDotsProvider } as const;
