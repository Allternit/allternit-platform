/**
 * Island pill window (program "Island bar + Team map", lane 29, PLAN D13).
 *
 * A small transparent, frameless, always-on-top, non-focusable window that
 * loads the ai pill route (`/bar/pill`, ai `src/pages/PillWindowPage.tsx`,
 * lane 30). It shows only while a bar job is live and hides RECEIPT_MS after
 * the last live job ends (the receipt stays on screen that long). Clicking the
 * pill opens the bar: the page calls `window.allternit.islandBar.open()`.
 *
 * Job state comes from the renderers, not the runtime: the main process does
 * not hold the bar job stream. Each ai window that follows bar jobs (main
 * window, bar window, the pill page itself) sends its current list through
 * `islandBar.reportJobs(jobs)` (IPC `island-bar:jobs`); this module unions
 * them per sender and drops a sender's list when its page goes away.
 *
 * Allternit Live (PLAN step 7): the Island hotkey opens Live in the pill
 * (`openLive`, firing the page's LIVE_ASK_EVENT so it shows Listening), which
 * keeps the pill up with no job; ⌘D switches talking and typing (`setTyping`).
 * The pill accepts focus only while Live is open and expanded, so the
 * Listening card's field can take typing; Esc there ends typing (the page
 * closes its ask; Esc twice still stops every agent). Closed or collapsed to
 * the capsule, it never takes focus and lets clicks through. The page
 * grows the window for its drop-down (Their screen live, needs-you) through
 * `setSize` and names the parts that take clicks through `setHitRegions`;
 * everywhere else the window lets clicks through to the app below.
 *
 * Placement is per OS (platform-macos.ts, platform-windows.ts,
 * platform-linux.ts). On native Wayland there is no pill window at all: the
 * job shows as a dot in the tray menu with "Open Island bar" (PLAN D14).
 */
import { BrowserWindow, screen, type Rectangle, type WebContents } from 'electron';
import { ISLAND_PILL_ROUTE, floatingPanelWindowOptions, pinAboveEverything } from './island-bar-window.js';
import { macIslandPillBounds } from './platform-macos.js';
import { windowsIslandPillBounds } from './platform-windows.js';
import { linuxIslandPillBounds, linuxIslandPillMode } from './platform-linux.js';

/** Mockup A-pill-options.jsx option A: the capsule is 190–320 px wide; the needs-input state is the tallest. */
export const ISLAND_PILL_WIDTH = 360;
export const ISLAND_PILL_HEIGHT = 168;
const PILL_MIN = { width: 120, height: 32 };
/** Live's drop-down (Their screen live + needs-you tray) is the largest state. */
const PILL_MAX = { width: 460, height: 560 };
/** At most this many click-taking rectangles (capsule, drop-down card, buttons). */
const PILL_MAX_REGIONS = 8;
/** ai #1818 `live-run-client.ts` LIVE_ASK_EVENT: opens the Island in Live (`detail: {mode: 'voice' | 'type'}`). */
export const LIVE_ASK_EVENT = 'allternit:live-ask';
/**
 * Fallback only (an ai build that never calls `allternitIslandPill.setLiveOpen`):
 * at or under this height the pill is the bare capsule, so Live counts as collapsed.
 */
export const ISLAND_PILL_COLLAPSED_MAX_H = 64;
/** How often the pointer is checked against the click-taking parts while the window lets clicks through. */
export const ISLAND_PILL_HIT_POLL_MS = 50;
/** How long the receipt stays after the last live job ends. */
export const ISLAND_PILL_RECEIPT_MS = 4000;

/** ai `src/lib/bar/types.ts` BarJobState. */
export type IslandBarJobState =
  | 'review'
  | 'waiting_approval'
  | 'working'
  | 'input_required'
  | 'completed'
  | 'failed'
  | 'cancelled';

export interface IslandBarJobReport {
  id: string;
  state: IslandBarJobState;
  /** Short line for the tray menu ("Refunding €320"). */
  title: string;
}

const JOB_STATES: ReadonlySet<string> = new Set<IslandBarJobState>([
  'review', 'waiting_approval', 'working', 'input_required', 'completed', 'failed', 'cancelled',
]);
/** The states that keep the pill up. `review` is still the bar's own card. */
const LIVE_STATES: ReadonlySet<IslandBarJobState> = new Set<IslandBarJobState>([
  'waiting_approval', 'working', 'input_required',
]);

export function isLiveBarJob(job: IslandBarJobReport): boolean {
  return LIVE_STATES.has(job.state);
}

/** A renderer's list reduced to known states and short text (at most 10 jobs). */
export function sanitizeBarJobs(value: unknown): IslandBarJobReport[] {
  if (!Array.isArray(value)) return [];
  const out: IslandBarJobReport[] = [];
  for (const raw of value.slice(0, 10)) {
    const job = raw as { id?: unknown; state?: unknown; title?: unknown } | null;
    if (typeof job?.id !== 'string' || !/^[A-Za-z0-9_-]{1,80}$/.test(job.id)) continue;
    if (typeof job.state !== 'string' || !JOB_STATES.has(job.state)) continue;
    const title = typeof job.title === 'string' ? job.title.replace(/\s+/g, ' ').trim().slice(0, 60) : '';
    out.push({ id: job.id, state: job.state as IslandBarJobState, title });
  }
  return out;
}

/** Tray menu line for a live job, with a coloured dot like the Meetings rows. */
export function barJobTrayLabel(job: IslandBarJobReport): string {
  const dot = job.state === 'working' ? '🟣' : '🟠';
  const what = job.state === 'waiting_approval' ? 'Waiting on approval'
    : job.state === 'input_required' ? 'Needs your answer'
      : 'Running';
  return `${dot} ${what}${job.title ? `: ${job.title}` : ''}`;
}

/** Pill window bounds for this OS, or null when the pill lives in the tray (native Wayland). */
export function islandPillBounds(
  platform: string,
  linuxBackend: 'wayland' | 'x11',
  display: { bounds: Rectangle; workArea: Rectangle },
  size: { width: number; height: number },
): Rectangle | null {
  if (platform === 'darwin') return macIslandPillBounds(display, size);
  if (platform === 'win32') return windowsIslandPillBounds(display, size);
  if (linuxIslandPillMode(linuxBackend) === 'tray') return null;
  return linuxIslandPillBounds(display, size);
}

/** A size from the renderer, clamped; null when it is not two numbers. */
export function clampIslandPillSize(value: unknown): { width: number; height: number } | null {
  const v = value as { width?: unknown; height?: unknown } | null;
  const w = v?.width;
  const h = v?.height;
  if (typeof w !== 'number' || typeof h !== 'number' || !Number.isFinite(w) || !Number.isFinite(h)) return null;
  return {
    width: Math.round(Math.min(PILL_MAX.width, Math.max(PILL_MIN.width, w))),
    height: Math.round(Math.min(PILL_MAX.height, Math.max(PILL_MIN.height, h))),
  };
}

export interface PillRect { x: number; y: number; width: number; height: number }

/** Click-taking parts from the page (window CSS px), clamped to the window; [] = the whole window takes clicks. */
export function sanitizePillRegions(value: unknown, size: { width: number; height: number }): PillRect[] {
  if (!Array.isArray(value)) return [];
  const out: PillRect[] = [];
  for (const raw of value.slice(0, PILL_MAX_REGIONS)) {
    const r = raw as Partial<PillRect> | null;
    const nums = [r?.x, r?.y, r?.width, r?.height];
    if (!nums.every((n) => typeof n === 'number' && Number.isFinite(n))) continue;
    const x = Math.max(0, Math.min(size.width, r!.x!));
    const y = Math.max(0, Math.min(size.height, r!.y!));
    const width = Math.min(size.width - x, Math.max(0, r!.width!));
    const height = Math.min(size.height - y, Math.max(0, r!.height!));
    if (width > 0 && height > 0) out.push({ x, y, width, height });
  }
  return out;
}

/** True when a screen point (relative to the window's top-left) falls in a click-taking part. */
export function pillPointHits(point: { x: number; y: number }, regions: PillRect[]): boolean {
  return regions.some((r) => point.x >= r.x && point.x < r.x + r.width && point.y >= r.y && point.y < r.y + r.height);
}

/**
 * When the pill shows. Pure, with injected timers, so the 4 s receipt hold is
 * testable: `update(live)` after every report; `onChange(visible)` fires on
 * each change.
 */
export function createIslandPillVisibility(deps: {
  onChange: (visible: boolean) => void;
  setTimer: (fn: () => void, ms: number) => unknown;
  clearTimer: (handle: unknown) => void;
  receiptMs?: number;
}) {
  let visible = false;
  let hold: unknown = null;
  const cancelHold = () => {
    if (hold !== null) deps.clearTimer(hold);
    hold = null;
  };
  const set = (next: boolean) => {
    if (next === visible) return;
    visible = next;
    deps.onChange(next);
  };
  return {
    update(live: number): void {
      if (live > 0) {
        cancelHold();
        set(true);
        return;
      }
      // Last live job ended: keep the receipt up, then hide.
      if (visible && hold === null) {
        hold = deps.setTimer(() => { hold = null; set(false); }, deps.receiptMs ?? ISLAND_PILL_RECEIPT_MS);
      }
    },
    /** Flag off / signed out: hide now. */
    reset(): void {
      cancelHold();
      set(false);
    },
    visible: () => visible,
  };
}

export interface IslandPillWindowDeps {
  isMac: boolean;
  platform: string;
  /** hud-windowing.ts linuxOzoneBackend(process.env, process.argv). */
  linuxBackend: 'wayland' | 'x11';
  preload: string;
  platformUrl: () => string;
  /** Flag `bar.island` on and the computer paired. */
  enabled: () => boolean;
  guardNavigation: (wc: WebContents) => void;
  openExternal: (url: string) => void;
  isQuitting: () => boolean;
  /** Live jobs changed: the tray menu redraws (dot + "Open Island bar"). */
  onJobsChanged: (live: IslandBarJobReport[]) => void;
  log: { info: (...a: unknown[]) => void; warn: (...a: unknown[]) => void; error: (...a: unknown[]) => void };
}

export interface IslandPillWindow {
  /** IPC `island-bar:jobs`: `sender`'s whole current list. */
  report: (sender: WebContents, jobs: unknown) => void;
  /** IPC `island-bar:set-pill-size` from the pill page. */
  setSize: (sender: WebContents, size: unknown) => void;
  liveJobs: () => IslandBarJobReport[];
  /** False on native Wayland: the tray carries the job instead. */
  hasWindow: () => boolean;
  isFrom: (sender: WebContents) => boolean;
  /** Flag off: hide and forget every report. */
  reset: () => void;
  /**
   * IPC `island-live:set-open` (pill page, `allternitIslandPill.setLiveOpen`): Live's card is
   * open (the window may take focus) and whether its field is typing (focus it now). Closed:
   * never takes focus, clicks pass through. Once called, the height fallback is off.
   */
  setLiveOpen: (sender: WebContents, open: unknown, typing: unknown) => void;
  /** IPC `island-bar:set-pill-hit`: the parts of the page that take clicks; the rest lets them through. */
  setHitRegions: (sender: WebContents, regions: unknown) => void;
  /** Island hotkey: open Live in the pill (it stays up with no job). False when there is no pill window here. */
  openLive: () => boolean;
  closeLive: () => void;
  isLive: () => boolean;
  /** ⌘D: typing on takes focus for the pill's input; off gives it back. */
  setTyping: (typing: boolean) => void;
  typing: () => boolean;
  /** Send to the pill page when it exists (Live control events). */
  send: (channel: string, payload: unknown) => void;
}

export function createIslandPillWindow(deps: IslandPillWindowDeps): IslandPillWindow {
  const reports = new Map<number, IslandBarJobReport[]>();
  let win: BrowserWindow | null = null;
  let size = { width: ISLAND_PILL_WIDTH, height: ISLAND_PILL_HEIGHT };
  let lastLiveKey = '';
  let regions: PillRect[] = [];
  let passThrough = false;
  let hitTimer: ReturnType<typeof setInterval> | null = null;
  let liveOpen = false;
  let typingOn = false;
  /** The page's own signal (`setLiveOpen`); null until it calls, then it wins over the height check. */
  let pageLive: { open: boolean; typing: boolean } | null = null;

  /** Clicks pass through outside `regions`; a light pointer poll flips it over the capsule. */
  function applyHit(): void {
    if (!alive()) return;
    const w = win!;
    const watch = regions.length > 0 && w.isVisible() && !typingOn;
    if (!watch) {
      if (hitTimer) { clearInterval(hitTimer); hitTimer = null; }
      if (passThrough) { w.setIgnoreMouseEvents(false); passThrough = false; }
      return;
    }
    const check = () => {
      if (!alive() || !win!.isVisible()) return;
      const b = win!.getBounds();
      const p = screen.getCursorScreenPoint();
      const over = pillPointHits({ x: p.x - b.x, y: p.y - b.y }, regions);
      if (over === !passThrough) return;
      passThrough = !over;
      win!.setIgnoreMouseEvents(passThrough, passThrough ? { forward: true } : undefined);
    };
    check();
    if (!hitTimer) {
      hitTimer = setInterval(check, ISLAND_PILL_HIT_POLL_MS);
      hitTimer.unref?.();
    }
  }

  /**
   * The pill takes focus only while Live is open and expanded (the Listening
   * card with its field is showing), so a click in the field can type. Closed
   * or collapsed: it never takes focus again and lets clicks through.
   */
  function syncFocusable(): void {
    if (!alive()) return;
    const want = pageLive !== null ? pageLive.open : liveOpen && size.height > ISLAND_PILL_COLLAPSED_MAX_H;
    if (!want && typingOn) typingOn = false;
    win!.setFocusable(want);
    applyHit();
  }

  /** Fire the page's LIVE_ASK_EVENT in its own world (ai IslandPill mounts useLiveAskEvent). */
  function dispatchAsk(mode: 'voice' | 'type'): void {
    if (!alive()) return;
    const w = win!;
    const js = `window.dispatchEvent(new CustomEvent(${JSON.stringify(LIVE_ASK_EVENT)}, { detail: { mode: ${JSON.stringify(mode)} } }))`;
    const fire = () => { if (!w.isDestroyed()) void w.webContents.executeJavaScript(js).catch(() => {}); };
    if (w.webContents.isLoading()) {
      // A fresh page mounts its listener after load: fire again shortly after (opening is idempotent).
      w.webContents.once('did-finish-load', () => { fire(); setTimeout(fire, 800); });
    } else {
      fire();
    }
  }

  /** ⌘D / the page: typing on takes focus for the Listening card's field; off gives it back. */
  function setTyping(next: boolean): void {
    if (!alive() || (next && !liveOpen)) return;
    typingOn = next;
    const w = win!;
    if (next) {
      w.setFocusable(true);
      w.setIgnoreMouseEvents(false);
      passThrough = false;
      w.focus();
      w.webContents.focus();
    } else if (w.isFocused()) {
      w.blur(); // Talking again: keys go back to the app below.
    }
    dispatchAsk(next ? 'type' : 'voice');
    applyHit();
    sendLive();
  }

  /** Typing ends without touching the ask (Esc in the field, focus left): keys go back to the app below. */
  function endTyping(): void {
    if (!typingOn) return;
    typingOn = false;
    applyHit();
    sendLive();
  }

  function sendLive(): void {
    if (!alive()) return;
    const w = win!;
    const send = () => { if (!w.isDestroyed()) w.webContents.send('island-live:state', { open: liveOpen, typing: typingOn }); };
    if (w.webContents.isLoading()) w.webContents.once('did-finish-load', send);
    else send();
  }

  const alive = (): boolean => win !== null && !win.isDestroyed();
  const pillUrl = () => new URL(ISLAND_PILL_ROUTE, deps.platformUrl()).toString();

  function bounds(): Rectangle | null {
    const display = screen.getDisplayNearestPoint(screen.getCursorScreenPoint());
    return islandPillBounds(deps.platform, deps.linuxBackend, display, size);
  }

  function ensure(at: Rectangle): BrowserWindow {
    if (alive()) return win!;
    const next = new BrowserWindow(floatingPanelWindowOptions({
      isMac: deps.isMac,
      preload: deps.preload,
      bounds: at,
      title: 'Allternit Island pill',
      // Never takes focus from the app the person is in.
      focusable: false,
    }));
    win = next;
    pinAboveEverything(next, deps.isMac);
    deps.guardNavigation(next.webContents);
    next.webContents.setWindowOpenHandler(({ url }) => {
      deps.openExternal(url);
      return { action: 'deny' };
    });
    next.webContents.on('did-fail-load', (_e, code, description) => {
      deps.log.error('[IslandPill] Failed to load the pill page:', code, description);
    });
    next.on('close', (event) => {
      if (deps.isQuitting()) return;
      event.preventDefault();
      next.hide();
    });
    next.on('closed', () => { if (win === next) { win = null; pageLive = null; } });
    // A new page load (an older ai build may never signal): back to the height fallback.
    next.webContents.on('did-start-navigation', (_e, _url, inPlace, isMainFrame) => { if (isMainFrame && !inPlace) pageLive = null; });
    // A click in the Listening card's field focuses the pill: that is typing.
    next.on('focus', () => { if (liveOpen && !typingOn) { typingOn = true; applyHit(); sendLive(); } });
    next.on('blur', () => endTyping());
    // Esc in the field ends typing (the page closes its ask); never preventDefault, so
    // live-native still counts it toward Esc twice, which stops every agent.
    next.webContents.on('before-input-event', (_event, input) => {
      if (input.type === 'keyDown' && input.key === 'Escape' && typingOn) {
        endTyping();
        if (next.isFocused()) next.blur();
      }
    });
    void next.loadURL(pillUrl());
    return next;
  }

  const visibility = createIslandPillVisibility({
    setTimer: (fn, ms) => setTimeout(fn, ms),
    clearTimer: (handle) => clearTimeout(handle as ReturnType<typeof setTimeout>),
    onChange: (visible) => {
      if (!visible) {
        if (alive()) win!.hide();
        applyHit();
        return;
      }
      const at = bounds();
      if (!at) return; // Native Wayland: tray only.
      const w = ensure(at);
      const current = w.webContents.getURL();
      if (current && new URL(current).origin !== new URL(pillUrl()).origin) void w.loadURL(pillUrl());
      w.setBounds(at);
      pinAboveEverything(w, deps.isMac);
      w.showInactive();
      applyHit();
      if (liveOpen) sendLive();
    },
  });

  function liveJobs(): IslandBarJobReport[] {
    const byId = new Map<string, IslandBarJobReport>();
    for (const list of reports.values()) for (const job of list) if (isLiveBarJob(job)) byId.set(job.id, job);
    return [...byId.values()];
  }

  function recompute(): void {
    const live = deps.enabled() ? liveJobs() : [];
    if (!deps.enabled()) liveOpen = false;
    if (deps.enabled()) visibility.update(live.length + (liveOpen ? 1 : 0));
    else visibility.reset();
    const key = JSON.stringify(live);
    if (key !== lastLiveKey) {
      lastLiveKey = key;
      deps.onJobsChanged(live);
    }
  }

  return {
    report(sender, jobs) {
      const id = sender.id;
      if (!reports.has(id)) sender.once('destroyed', () => { reports.delete(id); recompute(); });
      reports.set(id, sanitizeBarJobs(jobs));
      recompute();
    },
    setSize(sender, value) {
      if (!alive() || sender !== win!.webContents) return;
      const next = clampIslandPillSize(value);
      if (!next) return;
      size = next;
      const at = bounds();
      if (at && win!.isVisible()) win!.setBounds(at);
      // Live collapsed to the capsule (or expanded again): focus follows.
      if (liveOpen) syncFocusable();
    },
    liveJobs,
    hasWindow: () => deps.platform !== 'linux' || linuxIslandPillMode(deps.linuxBackend) === 'window',
    isFrom: (sender) => alive() && sender === win!.webContents,
    reset() {
      reports.clear();
      liveOpen = false;
      typingOn = false;
      recompute();
    },
    setHitRegions(sender, value) {
      if (!alive() || sender !== win!.webContents) return;
      const b = win!.getBounds();
      regions = sanitizePillRegions(value, { width: b.width, height: b.height });
      applyHit();
    },
    openLive() {
      if (!deps.enabled() || !bounds()) return false;
      liveOpen = true;
      recompute();
      // Listening: the page opens its ask; the window may take focus for the field.
      dispatchAsk('voice');
      syncFocusable();
      sendLive();
      return alive();
    },
    closeLive() {
      if (!liveOpen) return;
      liveOpen = false;
      typingOn = false;
      if (alive() && win!.isFocused()) win!.blur();
      syncFocusable();
      sendLive();
      recompute();
    },
    setLiveOpen(sender, open, typing) {
      if (!alive() || sender !== win!.webContents) return;
      const w = win!;
      pageLive = { open: open === true, typing: open === true && typing === true };
      if (pageLive.typing) {
        typingOn = true;
        w.setFocusable(true);
        w.setIgnoreMouseEvents(false);
        passThrough = false;
        if (!w.isFocused()) { w.focus(); w.webContents.focus(); }
      } else if (typingOn) {
        typingOn = false;
        if (w.isFocused()) w.blur(); // Keys go back to the app below.
      }
      syncFocusable();
      sendLive();
    },
    isLive: () => liveOpen,
    setTyping,
    typing: () => typingOn,
    send(channel, payload) {
      if (alive()) win!.webContents.send(channel, payload);
    },
  };
}
