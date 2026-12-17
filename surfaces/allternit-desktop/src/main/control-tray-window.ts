/**
 * Control tray popover (Control plan, step B6a, PLAN D9).
 *
 * Left click on the menu-bar / tray icon opens a small frameless window under
 * (or over) the icon that loads the ai route `/tray/control` (lane B5):
 * who this computer is, a pending control request with Allow / Decline, the
 * Remote control / Agents / Mesh switches, pair with a code, and Open Control ·
 * Activity · Quit. Right click keeps the existing tray menu.
 *
 * The page runs in the default session with the shared preload, exactly like
 * the main window, the HUD and the Island bar, so it is signed in the same way.
 * It is created hidden once the app is paired (`prewarm`) so the page can keep
 * the pending-request badge current while the popover is closed. A Mac can be
 * asked only while Desktop runs (D9); Desktop may start hidden at login.
 */
import { BrowserWindow, screen, type Rectangle, type WebContents } from 'electron';
import { floatingPanelWindowOptions, pinAboveEverything } from './island-bar-window.js';

/** The ai route the popover loads. Lane B5 mounts the tray page here. */
// Outside /embed/: embed pages run signed out (src/embed/embed-isolation.ts in allternit-ai).
export const CONTROL_TRAY_ROUTE = '/tray/control';
export const CONTROL_TRAY_WIDTH = 340;
export const CONTROL_TRAY_HEIGHT = 520;
/** Space between the icon (or taskbar) and the popover, and from screen edges. */
const GAP = 6;
const EDGE = 8;
/** Sections the main window's Control view may open on (`openControl`). */
export const CONTROL_TABS = ['overview', 'requests', 'activity', 'computers'] as const;
export type ControlTab = (typeof CONTROL_TABS)[number];
export interface OpenControlDetail { tab: ControlTab | null; requestId: string | null }

export function controlTrayUrl(platformUrl: string): string {
  return new URL(CONTROL_TRAY_ROUTE, platformUrl).toString();
}

/**
 * Where the popover goes for a tray icon at `tray` on a display with
 * `workArea`. Top bar (macOS menu bar, a top panel): under the icon. Bottom
 * taskbar (Windows default): above it. Side taskbar: beside it. Always inside
 * the work area. An empty `tray` rect (Linux AppIndicator reports none) is
 * treated as a point; the caller passes the cursor then.
 */
export function controlTrayBounds(
  tray: Rectangle,
  workArea: Rectangle,
  size: { width: number; height: number } = { width: CONTROL_TRAY_WIDTH, height: CONTROL_TRAY_HEIGHT },
): Rectangle {
  const width = Math.min(size.width, Math.max(200, workArea.width - EDGE * 2));
  const height = Math.min(size.height, Math.max(200, workArea.height - EDGE * 2));
  const right = workArea.x + workArea.width;
  const bottom = workArea.y + workArea.height;
  const cx = tray.x + tray.width / 2;
  const cy = tray.y + tray.height / 2;
  const clampX = (x: number) => Math.min(Math.max(x, workArea.x + EDGE), right - width - EDGE);
  const clampY = (y: number) => Math.min(Math.max(y, workArea.y + EDGE), bottom - height - EDGE);

  let x: number;
  let y: number;
  if (cx >= right) {
    // Taskbar on the right edge.
    x = right - width - GAP;
    y = clampY(cy - height / 2);
  } else if (cx < workArea.x) {
    // Taskbar on the left edge.
    x = workArea.x + GAP;
    y = clampY(cy - height / 2);
  } else if (cy < workArea.y + workArea.height / 2) {
    // Menu bar or panel at the top: hang under the icon.
    x = clampX(cx - width / 2);
    y = Math.min(Math.max(tray.y + tray.height, workArea.y) + GAP, bottom - height - EDGE);
  } else {
    // Taskbar at the bottom: sit above it.
    x = clampX(cx - width / 2);
    y = Math.max(Math.min(tray.y, bottom) - height - GAP, workArea.y + EDGE);
  }
  return { x: Math.round(x), y: Math.round(y), width: Math.round(width), height: Math.round(height) };
}

/** A pending-request count from the page, clamped to 0…999; null when it is not a number. */
export function clampControlBadge(count: unknown): number | null {
  if (typeof count !== 'number' || !Number.isFinite(count)) return null;
  return Math.min(999, Math.max(0, Math.floor(count)));
}

/** `openControl` options from the page, reduced to known values. */
export function parseOpenControl(raw: unknown): OpenControlDetail {
  const r = (raw && typeof raw === 'object' ? raw : {}) as { tab?: unknown; requestId?: unknown };
  const tab = typeof r.tab === 'string' && (CONTROL_TABS as readonly string[]).includes(r.tab) ? (r.tab as ControlTab) : null;
  const requestId = typeof r.requestId === 'string' && /^[A-Za-z0-9_-]{1,64}$/.test(r.requestId) ? r.requestId : null;
  return { tab: requestId && !tab ? 'requests' : tab, requestId };
}

/** macOS menu-bar title: the request count first (it needs the person), then the meeting word. */
export function controlTrayTitle(pending: number, meetingTitle: string): string {
  return [pending > 0 ? String(pending) : '', meetingTitle].filter(Boolean).join(' · ');
}

/** Tray tooltip: a waiting control request wins over the base text (bar job or "Allternit"). */
export function controlTrayTooltip(pending: number, base: string): string {
  if (pending <= 0) return base;
  return `Allternit · ${pending} control request${pending === 1 ? '' : 's'}`;
}

export interface ControlTrayWindowDeps {
  isMac: boolean;
  preload: string;
  /** Current ai origin (activePlatformUrl), the same one the main window loads. */
  platformUrl: () => string;
  /** False before this computer is paired (mayOpenHud). */
  mayOpen: () => boolean;
  /** The tray icon's bounds (tray.getBounds()); null when there is no tray. */
  trayBounds: () => Rectangle | null;
  /** installWillNavigateGuard (security.ts). */
  guardNavigation: (wc: WebContents) => void;
  /** Links from the popover open in the browser. */
  openExternal: (url: string) => void;
  isQuitting: () => boolean;
  log: { info: (...a: unknown[]) => void; warn: (...a: unknown[]) => void; error: (...a: unknown[]) => void };
}

export interface ControlTrayWindow {
  /** Show the popover anchored to the tray icon. */
  open: () => void;
  hide: () => void;
  /** Tray left click: open, or hide when it is showing. */
  toggle: () => void;
  /** Create the page hidden so it can keep the badge current. No-op before pairing. */
  prewarm: () => void;
  isOpen: () => boolean;
  /** True when an IPC event came from the popover's top frame. */
  isFrom: (sender: WebContents, frame?: unknown) => boolean;
  /** Close the window (sign-out, origin change); the next open makes a fresh one. */
  reset: () => void;
}

export function createControlTrayWindow(deps: ControlTrayWindowDeps): ControlTrayWindow {
  let win: BrowserWindow | null = null;
  let shownAt = 0;
  let hiddenByBlurAt = 0;

  const alive = (): boolean => win !== null && !win.isDestroyed();

  function anchorBounds(): Rectangle {
    const tray = deps.trayBounds();
    // Linux AppIndicator reports an empty rect: anchor to the cursor, which is
    // on the panel item that was just clicked.
    const anchor = tray && tray.width > 0 && tray.height > 0
      ? tray
      : { ...screen.getCursorScreenPoint(), width: 1, height: 1 };
    const { workArea } = screen.getDisplayMatching(anchor);
    return controlTrayBounds(anchor, workArea);
  }

  function ensure(): BrowserWindow {
    if (alive()) return win!;
    const base = floatingPanelWindowOptions({
      isMac: deps.isMac,
      preload: deps.preload,
      bounds: anchorBounds(),
      title: 'Allternit Control',
    });
    const next = new BrowserWindow({
      ...base,
      // A popover: native shadow and material on macOS (the mini window uses
      // vibrancy the same way); the page draws the card on Windows/Linux.
      hasShadow: deps.isMac,
      ...(deps.isMac ? { vibrancy: 'popover' as const, visualEffectState: 'active' as const } : {}),
      webPreferences: {
        ...base.webPreferences,
        // Hidden most of the time; the page polls requests for the badge.
        backgroundThrottling: false,
      },
    });
    win = next;
    pinAboveEverything(next, deps.isMac);
    deps.guardNavigation(next.webContents);
    next.webContents.setWindowOpenHandler(({ url }) => {
      deps.openExternal(url);
      return { action: 'deny' };
    });
    next.webContents.on('did-fail-load', (_e, code, description, _url, isMainFrame) => {
      if (isMainFrame) deps.log.error('[ControlTray] Failed to load the popover page:', code, description);
    });
    next.webContents.on('before-input-event', (event, input) => {
      if (input.type === 'keyDown' && input.key === 'Escape') {
        event.preventDefault();
        hide();
      }
    });
    next.on('blur', () => {
      // A blur right after show is the OS settling focus, not the user leaving.
      if (Date.now() - shownAt < 200) return;
      if (next.webContents.isDevToolsFocused()) return;
      if (!next.isVisible()) return;
      hiddenByBlurAt = Date.now();
      hide();
    });
    // ⌘W / Alt+F4 hide; only quitting closes it.
    next.on('close', (event) => {
      if (deps.isQuitting()) return;
      event.preventDefault();
      hide();
    });
    next.on('closed', () => { if (win === next) win = null; });
    void next.loadURL(controlTrayUrl(deps.platformUrl()));
    return next;
  }

  function open(): void {
    if (!deps.mayOpen()) {
      deps.log.info('[ControlTray] Not opening before pairing');
      return;
    }
    const fresh = !alive();
    const w = ensure();
    // The app may have switched platform origins since the page loaded.
    const want = controlTrayUrl(deps.platformUrl());
    const current = w.webContents.getURL();
    if (!fresh && current && new URL(current).origin !== new URL(want).origin) void w.loadURL(want);
    w.setBounds(anchorBounds());
    w.show();
    w.focus();
    w.moveTop();
    w.webContents.focus();
    shownAt = Date.now();
    const notify = () => { if (!w.isDestroyed()) w.webContents.send('control-tray:shown'); };
    if (w.webContents.isLoading()) w.webContents.once('did-finish-load', notify);
    else notify();
  }

  function hide(): void {
    if (alive() && win!.isVisible()) win!.hide();
  }

  return {
    open,
    hide,
    toggle() {
      if (alive() && win!.isVisible()) {
        hide();
        return;
      }
      // Clicking the icon while the popover shows blurs it first (it hides);
      // that same click must not open it again.
      if (Date.now() - hiddenByBlurAt < 300) return;
      open();
    },
    prewarm() {
      if (alive() || !deps.mayOpen() || deps.isQuitting()) return;
      try {
        ensure();
      } catch (error) {
        deps.log.warn('[ControlTray] Pre-warm failed; the popover is created on first open:', error);
      }
    },
    isOpen: () => alive() && win!.isVisible(),
    isFrom: (sender, frame) => alive() && sender === win!.webContents && (frame === undefined || frame === sender.mainFrame),
    reset() {
      if (!alive()) return;
      const w = win!;
      win = null;
      w.destroy();
    },
  };
}
