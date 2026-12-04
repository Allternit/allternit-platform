// Transport seam between the AAI provider and the Muse web UI. Two implementations:
// BrowserMuseDriver (live Playwright, browser-driver.ts) and ReplayMuseDriver (offline fixtures, replay-driver.ts).
export type DriverFault = "unreachable" | "not_running" | "consent_required" | "already_running" | "not_trusted";
export class DriverError extends Error {
  constructor(readonly fault: DriverFault, message: string) { super(message); this.name = "DriverError"; }
}
export interface ClickOptions {
  /** Only click a button inside a card whose visible text matches this regex source (scopes to one approval). */
  withinText?: string;
}
export interface MuseDriver {
  /** Attach (idempotent). Throws DriverError. */
  connect(): Promise<void>;
  /** Browser session is alive. */
  isAppRunning(): Promise<boolean>;
  /** Page document outerHTML. */
  html(): Promise<string>;
  /** Navigate to Muse's chat (the thread). */
  openThread(): Promise<boolean>;
  /** Reveal the goals panel. */
  showGoals(): Promise<boolean>;
  /** Insert text into the composer (focus + insertText; no send). */
  typeText(text: string): Promise<boolean>;
  clickButton(nameSource: string, opts?: ClickOptions): Promise<boolean>;
  dispose(): Promise<void>;
}
