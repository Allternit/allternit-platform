// Live window frames for a browser lane (vendor bot cards, contract 4c).
//
// Frames come from CDP Page.startScreencast (JPEG, every frame acked). A window
// placed off screen (worker/hidden_chrome.ts) or an occluded one can stop
// producing screencast frames, so when none arrive for a while the capture
// falls back to Page.captureScreenshot at a lower rate.
//
// Frames are sent only while a viewer is reading: every read() marks the
// session "watched", and capture stops 5 s after the last read. Only the newest
// frame is kept, in memory, never stored or logged.

/** The slice of a CDP session this module uses (Playwright's CDPSession and the Grok Bot websocket both fit). */
export interface CdpLike {
  send(method: string, params?: Record<string, unknown>): Promise<any>;
  on(event: string, handler: (params: any) => void): void;
  off?(event: string, handler: (params: any) => void): void;
  detach?(): Promise<void>;
  /** How input reaches the page: CDP (default) or Apple Events JavaScript (the Safari lane, best effort). */
  inputVia?: "cdp_input" | "apple_events";
}

export type CdpSource = () => Promise<CdpLike>;

/**
 * Windows that are not an account's browser lane (the Grok Bot renderer):
 * the adapter registers a source under a key, routes/window.ts serves it at
 * /v1/accounts/<key>/window/*.
 */
export const windowSources = new Map<string, CdpSource>();
export const registerWindowSource = (key: string, source: CdpSource): void => void windowSources.set(key, source);
export const unregisterWindowSource = (key: string): void => void windowSources.delete(key);

export interface WindowFrame {
  rev: number;
  mime: "image/jpeg";
  /** base64 */
  data: string;
  width: number;
  height: number;
  at: string;
  input: { supported: true; via: "cdp_input" | "apple_events"; scale: number };
}

export interface ScreencastOptions {
  jpegQuality?: number; // default 60
  maxWidth?: number; // default 1280
  maxHeight?: number; // default 1000
  /** Stop capture this long after the last read (default 5000). */
  idleStopMs?: number;
  /** No screencast frame for this long switches to screenshots (default 1500). */
  fallbackAfterMs?: number;
  /** Screenshot rate while in fallback (default every 1000 ms). */
  fallbackEveryMs?: number;
  /** Watchdog tick (default 500 ms). */
  tickMs?: number;
  now?: () => number;
}

export class ScreencastSession {
  private frame: WindowFrame | null = null;
  private rev = 0;
  private running = false;
  private starting: Promise<void> | null = null;
  private lastRead = 0;
  private lastFrameAt = 0;
  private lastShotAt = 0;
  private shooting = false;
  private timer: ReturnType<typeof setInterval> | null = null;
  private waiters = new Set<() => void>();
  private readonly onFrame = (p: { data: string; sessionId: number; metadata?: { deviceWidth?: number; deviceHeight?: number } }) => {
    // Ack first: Chrome sends no further frame until this one is acked.
    void this.cdp.send("Page.screencastFrameAck", { sessionId: p.sessionId }).catch(() => {});
    this.lastFrameAt = this.now();
    this.publish(p.data, p.metadata?.deviceWidth ?? 0, p.metadata?.deviceHeight ?? 0);
  };
  private readonly quality: number;
  private readonly maxWidth: number;
  private readonly maxHeight: number;
  private readonly idleStopMs: number;
  private readonly fallbackAfterMs: number;
  private readonly fallbackEveryMs: number;
  private readonly tickMs: number;
  private readonly now: () => number;

  constructor(private readonly cdp: CdpLike, o: ScreencastOptions = {}) {
    this.quality = o.jpegQuality ?? 60;
    this.maxWidth = o.maxWidth ?? 1280;
    this.maxHeight = o.maxHeight ?? 1000;
    this.idleStopMs = o.idleStopMs ?? 5000;
    this.fallbackAfterMs = o.fallbackAfterMs ?? 1500;
    this.fallbackEveryMs = o.fallbackEveryMs ?? 1000;
    this.tickMs = o.tickMs ?? 500;
    this.now = o.now ?? Date.now;
  }

  get currentRev(): number {
    return this.rev;
  }
  get capturing(): boolean {
    return this.running;
  }
  /** True when a viewer read within the idle window (input is only allowed then, contract rule 2). */
  get watched(): boolean {
    return this.now() - this.lastRead < this.idleStopMs && this.lastRead > 0;
  }
  /** Newest frame, without marking a read. */
  peek(): WindowFrame | null {
    return this.frame;
  }

  /**
   * A viewer read. Returns the newest frame when it is newer than `after`,
   * else waits up to waitMs (cap 20 000) for one, else null (204).
   */
  async read(after = 0, waitMs = 0): Promise<WindowFrame | null> {
    this.lastRead = this.now();
    await this.ensureRunning();
    if (this.frame && this.frame.rev > after) return this.frame;
    const wait = Math.min(Math.max(waitMs, 0), 20_000);
    if (wait === 0) return null;
    await new Promise<void>((resolve) => {
      const done = () => {
        clearTimeout(t);
        this.waiters.delete(done);
        resolve();
      };
      const t = setTimeout(done, wait);
      this.waiters.add(done);
    });
    this.lastRead = this.now(); // the viewer was still there while it waited
    return this.frame && this.frame.rev > after ? this.frame : null;
  }

  /** Mark a read without returning a frame (input path keeps the window "watched"). */
  touch(): void {
    this.lastRead = this.now();
  }

  async stop(): Promise<void> {
    if (this.timer) clearInterval(this.timer);
    this.timer = null;
    for (const w of [...this.waiters]) w();
    if (!this.running) return;
    this.running = false;
    this.cdp.off?.("Page.screencastFrame", this.onFrame);
    await this.cdp.send("Page.stopScreencast").catch(() => {});
  }

  private async ensureRunning(): Promise<void> {
    if (this.running) return;
    this.starting ??= (async () => {
      this.cdp.on("Page.screencastFrame", this.onFrame);
      this.lastFrameAt = this.now();
      this.lastShotAt = 0;
      try {
        await this.cdp.send("Page.startScreencast", {
          format: "jpeg",
          quality: this.quality,
          maxWidth: this.maxWidth,
          maxHeight: this.maxHeight,
          everyNthFrame: 1,
        });
      } catch {
        // No screencast on this target: the screenshot fallback below still runs.
      }
      this.running = true;
      this.timer = setInterval(() => void this.tick(), this.tickMs);
      this.timer.unref?.();
    })().finally(() => {
      this.starting = null;
    });
    await this.starting;
    // First frame fast: a hidden window may need one screenshot to get going.
    void this.tick();
  }

  private async tick(): Promise<void> {
    if (!this.running) return;
    const t = this.now();
    if (t - this.lastRead >= this.idleStopMs) {
      await this.stop();
      return;
    }
    const quiet = t - this.lastFrameAt >= this.fallbackAfterMs;
    if (!quiet || this.shooting || t - this.lastShotAt < this.fallbackEveryMs) return;
    this.shooting = true;
    this.lastShotAt = t;
    try {
      const shot = await this.cdp.send("Page.captureScreenshot", {
        format: "jpeg",
        quality: this.quality,
        optimizeForSpeed: true,
      });
      const m = await this.cdp.send("Page.getLayoutMetrics").catch(() => null);
      const vp = m?.cssVisualViewport ?? m?.visualViewport;
      this.publish(shot.data, Math.round(vp?.clientWidth ?? 0), Math.round(vp?.clientHeight ?? 0));
    } catch {
      // page closed or navigating; the next tick tries again
    } finally {
      this.shooting = false;
    }
  }

  private publish(data: string, width: number, height: number): void {
    this.rev += 1;
    this.frame = {
      rev: this.rev,
      mime: "image/jpeg",
      data,
      width,
      height,
      at: new Date(this.now()).toISOString(),
      input: { supported: true, via: this.cdp.inputVia ?? "cdp_input", scale: 1 },
    };
    for (const w of [...this.waiters]) w();
  }
}
