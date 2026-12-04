// Offline driver: a scripted Muse UI built from fixtures/markup.ts (INFERRED markup). Implements MuseDriver so the provider +
// runConformance run with no browser, no network, no Muse account.
import { DriverError, type ClickOptions, type MuseDriver } from "./driver.js";
import { NAMES } from "./selectors.js";
import { classify } from "./observe.js";
import { renderPage, type Scenario } from "./fixtures/markup.js";

export type ReplayMode = "normal" | "down" | "rate_limited" | "blocked" | "logged_out" | "drift" | "unavailable";
export interface ReplayOptions {
  mode?: ReplayMode;
  reply?: (userText: string) => string;
  /** Render frames per reply (streaming for frames-1 html() reads). */
  frames?: number;
  /** An approval card that stays until answered (approve) or forever (takeover). */
  approval?: { kind: "approve" | "takeover"; text: string };
  /** Activity log entries shown while a reply streams, then kept as done. */
  activity?: Array<{ text: string }>;
  goals?: Array<{ title: string; state: "in_progress" | "done"; progress?: string }>;
}
type Turn = { role: "user" | "assistant"; text: string };

export class ReplayMuseDriver implements MuseDriver {
  mode: ReplayMode;
  approval: ReplayOptions["approval"];
  approvalResolution: "approved" | "denied" | undefined;
  sends = 0;
  private turns: Turn[] = [];
  private goalsShown = false;
  private composer = "";
  private phase = 0; private full = ""; private active = false; private stopped = false; private visibleLen = 0;
  private logCount = 0;
  constructor(private opts: ReplayOptions = {}) { this.mode = opts.mode ?? "normal"; this.approval = opts.approval; }

  /** The id the provider will derive for the on-screen approval (same observation path). */
  get approvalId() { return this.approval ? classify(renderPage({ approval: this.approval })).approvals[0]?.id : undefined; }
  async connect() { if (this.mode === "down") throw new DriverError("unreachable", "replay: browser unreachable"); }
  async isAppRunning() { return this.mode !== "down"; }
  async openThread() { this.composer = ""; this.active = false; return true; }
  async showGoals() { this.goalsShown = true; return true; }
  async typeText(t: string) { this.composer = t; return true; }

  private scenario(): Scenario {
    const frames = this.opts.frames ?? 3;
    let turns = [...this.turns];
    let streaming = false;
    if (this.active) {
      if (!this.stopped && this.phase < frames) this.phase += 1;
      streaming = !this.stopped && this.phase < frames;
      this.visibleLen = this.stopped ? this.visibleLen : Math.ceil((this.full.length * Math.min(this.phase, frames)) / frames);
      turns = [...turns, { role: "assistant", text: this.full.slice(0, this.visibleLen) }];
      if (!streaming) { this.turns = turns; this.active = false; }
    }
    const log = (this.opts.activity ?? []).slice(0, this.logCount);
    const s: Scenario = {
      turns, streaming, composerText: this.composer, approval: this.approval, working: streaming ? "Working" : undefined,
      activity: log.length ? log.map((a, i) => ({ text: a.text, status: streaming && i === log.length - 1 ? "running" : "done" })) : undefined,
      goals: this.goalsShown ? this.opts.goals ?? [] : undefined, drift: this.mode === "drift" ? "composer" : undefined,
    };
    if (this.active || this.logCount) this.logCount = Math.min((this.opts.activity ?? []).length, this.logCount + 1);
    if (this.mode === "rate_limited") s.banner = "You've used all of your free allowance. It resets in 2 hours.";
    if (this.mode === "blocked") s.challenge = true;
    if (this.mode === "logged_out") s.loggedOut = true;
    if (this.mode === "unavailable") s.unavailable = true;
    return s;
  }
  async html() {
    if (this.mode === "down") throw new DriverError("unreachable", "replay: browser unreachable");
    return renderPage(this.scenario());
  }
  async clickButton(nameSource: string, o?: ClickOptions) {
    void o;
    if (nameSource === NAMES.send) {
      if (!this.composer.trim() || this.active) return false;
      const text = this.composer; this.composer = ""; this.sends += 1;
      this.turns.push({ role: "user", text });
      this.full = (this.opts.reply ?? ((u) => `Echo: ${u}`))(text); this.phase = 0; this.visibleLen = 0; this.active = true; this.stopped = false;
      this.logCount = this.opts.activity?.length ? 1 : 0;
      return true;
    }
    if (nameSource === NAMES.stop) { if (!this.active || this.stopped) return false; this.stopped = true; return true; }
    if (nameSource === NAMES.approve || nameSource === NAMES.deny) {
      if (!this.approval || this.approval.kind !== "approve") return false; // takeover has no approve button
      this.approvalResolution = nameSource === NAMES.approve ? "approved" : "denied"; this.approval = undefined; return true;
    }
    return false;
  }
  async dispose() {}
}
