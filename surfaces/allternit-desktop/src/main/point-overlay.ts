// point-overlay.ts — point and ask: see-through windows over the person's
// displays while they point at something, the marks they make, and Gizzi
// pointing back.
//
// The page (/hud/point) gets the window list once and does the hit-testing;
// main decides what may be read, takes the picture and owns the marks.
//
// Two rules matter most here:
// - The overlay swallows clicks, so it can never stay. It is shown only once its
//   page answered, and every way out ends in `end()`, which destroys the windows.
// - The block list and private windows are checked in main for every read and
//   every pick. The picture is the marked part of that one window, never the
//   screen. Screen text is never logged.

import { app, BrowserWindow, desktopCapturer, globalShortcut, ipcMain, nativeImage, powerMonitor, screen, systemPreferences, type IpcMainEvent, type IpcMainInvokeEvent, type WebContents } from 'electron';

import { personDisplays } from './agent-cursor-window.js';
import { captureWindow, cropCapture } from './bot-carry-context.js';
import { isShellWindow } from './hud-game-overlay.js';
import { nameGate, type LookWindow } from './pet-look.js';
import {
  PointMarkList, clipBox, markLabel, overlayElements, pointAccess, pointElements, readInside,
  type OverlayElements, type OverlayInit, type OverlayPick, type OverlayUpdate, type OverlayWindow, type PointAccess,
  type PointBackResult, type PointCaps, type PointElement, type PointFrom, type PointLimit, type PointMark, type PointState,
  type ReadUiElement, type Rect,
} from './point-marks.js';
import { assertTrustedSender } from './security.js';

/** No page answered this long after the start: nothing is shown and the plain way is used. */
const READY_MS = 1500;
const TICK_MS = 400;
/** A shown page that does not answer a ping this long is hung. */
const PING_MS = 700;
/** Nobody points this long. */
const IDLE_MS = 120_000;
/** A page that is still silent after this comes from an ai build without /hud/point. */
const PAGE_MISSING_MS = 20_000;
const PREWARM_MS = 3000;
const BACK_LOAD_MS = 5000;
const BACK_SHOWN_MS = 6000;
const REREAD_MS = 5000;
const READ_UI_MS = 2500;
const HUD_GRACE_MS = 3000;
const MAX_SNAPSHOTS = 300;

type Driver = (method: string, params: Record<string, unknown>, timeoutMs?: number) => Promise<unknown>;

export interface PointOverlayOptions {
  origin: () => string;
  preload: string;
  /** Signed in, the workspace is up, and windows may be shown. */
  allowed: () => boolean;
  /** False on an AllternitOS host and headless: no pointing of any kind. */
  supported: boolean;
  /** False on Wayland: no overlay, one window through the system picker instead. */
  clientPlacement: boolean;
  guardNavigation: (contents: WebContents) => void;
  /** Every window front to back, in points; null when the list cannot be read. */
  windows: () => Promise<LookWindow[] | null>;
  driver: Driver;
  blockList: () => readonly string[];
  hud: () => BrowserWindow | null;
  hideHud: () => void;
  /** Open the message box beside what was marked. */
  openHudAt: (rect: Rect) => void;
  /** The overlay cannot be used: attach this whole window the plain way (or just open the box). */
  attachWindow: (target: LookWindow | null) => void;
  /** This HUD does not know marks (older ai build): hand it the newest as a plain attachment. */
  attachMark: (mark: PointMark) => void;
  pet: { follow: () => void; release: () => void; raise: () => void };
  log: { info: (message: string) => void; warn: (message: string) => void };
}

interface Pane {
  win: BrowserWindow;
  display: Rect;
  /** Set once the pane has a job; answers the page's `ready`. */
  init: (() => OverlayInit) | null;
  onReady: (() => void) | null;
  waiting: ((init: OverlayInit) => void)[];
  pageReady: boolean;
  shown: boolean;
  pingAt: number | null;
}

interface WindowRead { access: PointAccess; title: string; els: PointElement[]; none?: PointLimit }

interface Session {
  from: PointFrom;
  panes: Pane[];
  list: { key: string; look: LookWindow; blocked?: OverlayWindow['blocked'] }[];
  reads: Map<string, { at: number; read: Promise<WindowRead> }>;
  shown: boolean;
  /** The last pick is in; the windows close as soon as its answer is out. */
  closing: boolean;
  lastInput: number;
  escape: boolean;
  deadline?: ReturnType<typeof setTimeout>;
  tick?: ReturnType<typeof setInterval>;
}

const isMac = process.platform === 'darwin';
const near = (a: number, b: number) => Math.abs(a - b) <= 2;
const sameRect = (a: Rect, b: Rect) => near(a.x, b.x) && near(a.y, b.y) && near(a.width, b.width) && near(a.height, b.height);
const holds = (r: Rect, p: { x: number; y: number }) => p.x >= r.x && p.x < r.x + r.width && p.y >= r.y && p.y < r.y + r.height;
const centreOf = (r: Rect) => ({ x: r.x + r.width / 2, y: r.y + r.height / 2 });
const accessibilityOn = () => isMac && systemPreferences.isTrustedAccessibilityClient(false);
const picturesOn = () => !isMac || systemPreferences.getMediaAccessStatus('screen') === 'granted';
/** Windows' accessibility rects are physical pixels. */
const toPoints = (r: Rect): Rect => (process.platform === 'win32' ? screen.screenToDipRect(null, r) : r);

/**
 * The windows a person can mean: real windows of any app, ours included. Not
 * the pet, the box or other floating panels of ours, tiny helper windows, or
 * the desktop itself.
 */
export function pointableWindows(all: readonly LookWindow[]): LookWindow[] {
  const own = new Set(BrowserWindow.getAllWindows()
    .filter((w) => !w.isDestroyed() && w.isVisible() && !w.isAlwaysOnTop())
    .map((w) => Number(w.getMediaSourceId().split(':')[1])));
  const displays = screen.getAllDisplays().map((d) => d.bounds);
  return all.filter((w) => w.bounds.width > 40 && w.bounds.height > 40
    && (w.pid !== process.pid || own.has(w.id))
    && !(isShellWindow(w.app) && displays.some((d) => w.bounds.width >= d.width && w.bounds.height >= d.height)));
}

/**
 * What may be taken from exactly this window. The driver's `context` describes
 * an app's front window, so a private or banking window behind it is caught by
 * its own title as well.
 */
export async function windowAccess(target: LookWindow, blockList: readonly string[], driver: Driver): Promise<PointAccess> {
  const own = target.title.trim() ? nameGate(target, blockList) : null;
  if (own) return { access: 'blocked', why: whyBlocked(own) };
  const access = await pointAccess(target, blockList, { driver, accessibility: accessibilityOn() });
  return access.access === 'full' && target.title.trim() ? { ...access, title: target.title } : access;
}

function whyBlocked(skip: NonNullable<ReturnType<typeof nameGate>>): 'app' | 'private' | 'bank' {
  if (skip === 'private_window' || skip === 'browser_no_title') return 'private';
  return skip === 'blocked_host' ? 'bank' : 'app';
}

const finiteRect = (value: unknown): Rect | null => {
  const r = (value && typeof value === 'object' ? value : {}) as Record<keyof Rect, unknown>;
  const ok = [r.x, r.y, r.width, r.height].every((v) => typeof v === 'number' && Number.isFinite(v) && Math.abs(v) < 100_000);
  if (!ok || (r.width as number) <= 0 || (r.height as number) <= 0) return null;
  return { x: r.x as number, y: r.y as number, width: r.width as number, height: r.height as number };
};

function parsePick(value: unknown): OverlayPick | null {
  const p = (value && typeof value === 'object' ? value : {}) as Record<string, unknown>;
  if (typeof p.windowKey !== 'string' || p.windowKey.length > 40) return null;
  const base = { windowKey: p.windowKey, more: p.more === true };
  if (p.kind === 'window') return { ...base, kind: 'window' };
  if (p.kind === 'element') {
    return typeof p.elementId === 'string' && p.elementId && p.elementId.length <= 200 ? { ...base, kind: 'element', elementId: p.elementId } : null;
  }
  const rect = p.kind === 'box' ? finiteRect(p.rect) : null;
  return rect ? { ...base, kind: 'box', rect } : null;
}

/**
 * The marked part of one window. If the window server's picture carries the
 * window's shadow, its points do not line up with the window's: then the whole
 * window's picture is used rather than a wrong crop.
 */
async function pictureOf(target: LookWindow, rect: Rect | null): Promise<string | undefined> {
  const whole = await captureWindow(target.id, target.bounds);
  if (!whole || !rect) return whole;
  const picture = nativeImage.createFromDataURL(whole);
  const { width, height } = picture.getSize();
  if (!width || !height) return undefined;
  const pixels = picture.toBitmap();
  const wide = Math.round(pixels.length / 4 / height);
  const clear = (x: number, y: number) => pixels[(y * wide + x) * 4 + 3] < 250;
  const midX = Math.floor(wide / 2), midY = Math.floor(height / 2);
  const shadow = clear(0, midY) || clear(wide - 1, midY) || clear(midX, 0) || clear(midX, height - 1);
  const stretch = (width / height) / (target.bounds.width / target.bounds.height);
  if (shadow || stretch < 0.97 || stretch > 1.03) return whole;
  const { x, y } = target.bounds;
  return cropCapture(target.id, target.bounds, { ...rect, x: rect.x - x, y: rect.y - y });
}

export function installPointOverlay(options: PointOverlayOptions) {
  const { log } = options;
  const marks = new PointMarkList();
  /** The windows marks were made on, for pointing back. */
  const snapshots = new Map<string, LookWindow>();
  const panes = new Set<Pane>();
  let session: Session | null = null;
  /** Bumped by every start and end: work that was waiting for something sees it is stale. */
  let token = 0;
  let starting: PointFrom | null = null;
  let picking = false;
  let spare: Pane | null = null;
  let prewarmTimer: ReturnType<typeof setTimeout> | undefined;
  let pageMissing = false;
  let back: { pane: Pane; timer: ReturnType<typeof setTimeout>; settle: (result: PointBackResult) => void } | null = null;
  let backToken = 0;
  let seq = 0;
  let nextKey = 0;
  /** The HUD's page asked for the marks, so it can show them. */
  let hudKnowsMarks = false;
  let picks: Promise<unknown> = Promise.resolve();
  let quitting = false;

  // ── State ─────────────────────────────────────────────────────────────────
  const state = (): PointState => ({
    seq,
    pointing: session !== null || starting !== null || picking,
    from: session?.from ?? starting ?? (picking ? 'box' : null),
    marks: marks.marks(),
  });
  function changed(): PointState {
    seq++;
    const now = state();
    const hud = options.hud();
    if (hud && !hud.isDestroyed()) hud.webContents.send('point:state', now);
    const update: OverlayUpdate = { marks: marks.rects() };
    for (const pane of session?.panes ?? []) if (!pane.win.isDestroyed()) pane.win.webContents.send('point-overlay:update', update);
    return now;
  }

  function caps(): PointCaps {
    if (!options.supported) return { overlay: false, elements: false, pictures: false, picker: false, limits: [] };
    const limits: PointLimit[] = [];
    if (isMac && !accessibilityOn()) limits.push('accessibility');
    if (!picturesOn()) limits.push('screen_recording');
    if (!options.clientPlacement) limits.push('no_window_list');
    if (process.platform === 'linux') limits.push('no_elements_on_platform');
    return {
      overlay: options.clientPlacement,
      elements: options.clientPlacement && (process.platform === 'win32' || accessibilityOn()),
      pictures: picturesOn(),
      picker: !options.clientPlacement,
      limits,
    };
  }

  // ── Windows ───────────────────────────────────────────────────────────────
  function makePane(display: Rect): Pane {
    const win = new BrowserWindow({
      ...display,
      title: 'Allternit Point',
      frame: false, transparent: true, backgroundColor: '#00000000', hasShadow: false, roundedCorners: false,
      resizable: false, movable: false, minimizable: false, maximizable: false, fullscreenable: false,
      skipTaskbar: true, alwaysOnTop: true, show: false, enableLargerThanScreen: true, hiddenInMissionControl: isMac,
      type: isMac ? 'panel' : undefined,
      webPreferences: { preload: options.preload, sandbox: true, contextIsolation: true, nodeIntegration: false },
    });
    const pane: Pane = { win, display, init: null, onReady: null, waiting: [], pageReady: false, shown: false, pingAt: null };
    panes.add(pane);
    // Below the Dock and the menu bar on a Mac: those always stay usable.
    win.setAlwaysOnTop(true, 'floating');
    try {
      win.setVisibleOnAllWorkspaces(true, { visibleOnFullScreen: true, skipTransformProcessType: true });
    } catch { /* not on every platform */ }
    options.guardNavigation(win.webContents);
    win.webContents.setWindowOpenHandler(() => ({ action: 'deny' }));
    win.webContents.on('before-input-event', (event, input) => {
      if (input.type === 'keyDown' && input.key === 'Escape' && !globalEscape()) { event.preventDefault(); cancel(); }
    });
    win.webContents.on('render-process-gone', () => paneFailed(pane, 'its page crashed'));
    win.webContents.on('did-fail-load', (_event, code, _text, _url, isMainFrame) => {
      // -3: replaced by another load.
      if (isMainFrame && code !== -3) paneFailed(pane, `its page did not load (${code})`);
    });
    win.on('unresponsive', () => paneFailed(pane, 'its page stopped answering'));
    win.on('closed', () => paneFailed(pane, 'it was closed'));
    win.on('focus', () => {
      const hud = options.hud();
      if (session?.from === 'box' && hud && !hud.isDestroyed()) hud.moveTop();
      options.pet.raise();
    });
    void win.loadURL(new URL('/hud/point', options.origin()).toString()).catch(() => { /* did-fail-load */ });
    return pane;
  }
  const globalEscape = () => session?.escape === true;

  /** `destroy` works on a hung or crashed page, where `close` would wait for it. */
  function destroyPane(pane: Pane): void {
    panes.delete(pane);
    pane.init = null; pane.onReady = null; pane.waiting = [];
    if (spare === pane) spare = null;
    if (!pane.win.isDestroyed()) pane.win.destroy();
  }

  function paneFailed(pane: Pane, why: string): void {
    if (!panes.has(pane)) return;
    log.warn(`[Point] Overlay window dropped: ${why}`);
    const shown = pane.shown;
    destroyPane(pane);
    if (back?.pane === pane) hideBack();
    if (!session) return;
    session.panes = session.panes.filter((p) => p !== pane);
    // Not shown yet: another display's window may still come, else the deadline ends it.
    if (shown && session.panes.every((p) => !p.shown)) abort('its window is gone');
  }

  /** Give a pane its job. Runs `onReady` when its page has asked for it. */
  function arm(pane: Pane, init: () => OverlayInit, onReady: () => void): void {
    pane.init = init; pane.onReady = onReady;
    if (!pane.waiting.length) return;
    const answer = init();
    for (const resolve of pane.waiting.splice(0)) resolve(answer);
    onReady();
  }

  function takePane(display: Rect): Pane {
    const pane = spare && !spare.win.isDestroyed() ? spare : makePane(display);
    spare = null;
    pane.display = display;
    pane.win.setBounds(display);
    return pane;
  }

  /** One hidden page kept loaded, so pointing starts at once. */
  function prewarm(fresh = false): void {
    if (fresh) pageMissing = false;
    clearTimeout(prewarmTimer);
    if (quitting || !options.supported || !options.clientPlacement || pageMissing) return;
    prewarmTimer = setTimeout(() => {
      if (quitting || spare || session || starting || !options.allowed()) return;
      const pane = makePane(screen.getPrimaryDisplay().bounds);
      spare = pane;
      setTimeout(() => {
        if (spare !== pane || pane.pageReady) return;
        pageMissing = true;
        log.info('[Point] This workspace build has no pointing page; marks attach whole windows');
        destroyPane(pane);
      }, PAGE_MISSING_MS);
    }, PREWARM_MS);
  }

  // ── Start and end ─────────────────────────────────────────────────────────
  const cursorDisplay = () => screen.getDisplayNearestPoint(screen.getCursorScreenPoint()).bounds;

  /** The marks as they were when the shortcut started pointing. */
  let keysFrom = marks.position();

  async function start(from: PointFrom): Promise<void> {
    if (session || starting || picking) return;
    if (quitting || !options.supported || !options.allowed()) return;
    hideBack();
    if (!options.clientPlacement) { if (from === 'box') await pickWithSystem(); return; }
    const mine = ++token;
    starting = from;
    // Marks already waiting in the box stay; cancelling takes away only what is marked from here on.
    if (from === 'keys') { options.hideHud(); keysFrom = marks.position(); }
    changed();
    const all = await options.windows().catch(() => null);
    if (mine !== token) return;
    starting = null;
    if (!options.allowed()) { changed(); return; }
    const looks = pointableWindows(all ?? []);
    if (!all || pageMissing) { changed(); if (from === 'keys') plainWay(looks); return; }

    const accessibility = accessibilityOn();
    const s: Session = {
      from, panes: [], reads: new Map(), shown: false, closing: false, lastInput: Date.now(), escape: false,
      list: looks.map((look) => {
        const skip = nameGate(look, options.blockList());
        // With Accessibility on the driver still has to say what an untitled browser window is.
        const blocked = skip && !(skip === 'browser_no_title' && accessibility) ? whyBlocked(skip) : undefined;
        return { key: remember(look), look, ...(blocked ? { blocked } : {}) };
      }),
    };
    session = s;
    s.deadline = setTimeout(() => {
      if (session !== s || s.shown) return;
      log.warn('[Point] No overlay page answered in time');
      end();
      if (from === 'keys') plainWay(looks);
    }, READY_MS);
    const here = cursorDisplay();
    // The display under the mouse first: it gets the page that is already loaded.
    for (const { bounds } of personDisplays().sort((a, b) => Number(sameRect(b.bounds, here)) - Number(sameRect(a.bounds, here)))) {
      const pane = takePane(bounds);
      s.panes.push(pane);
      arm(pane, () => ({
        from, display: pane.win.getBounds(), marks: marks.rects(), caps: caps(),
        windows: s.list.map(({ key, look, blocked }) => ({ key, app: look.app, rect: look.bounds, ...(blocked ? { blocked } : {}) })),
      }), () => showPane(s, pane));
    }
    changed();
  }

  function showPane(s: Session, pane: Pane): void {
    if (session !== s || s.closing || pane.shown || pane.win.isDestroyed()) return;
    if (!options.allowed()) { abort('no longer allowed'); return; }
    pane.shown = true;
    const first = !s.shown;
    s.shown = true;
    if (first) {
      clearTimeout(s.deadline);
      s.lastInput = Date.now();
      // Works whatever has the keyboard, also when the page hangs.
      try { s.escape = globalShortcut.register('Escape', cancel); } catch { s.escape = false; }
      s.tick = setInterval(() => watch(s), TICK_MS);
      if (s.from === 'keys') options.pet.follow();
      else raiseHud(true);
    }
    if (sameRect(pane.display, cursorDisplay())) focusPane(pane);
    else pane.win.showInactive();
    const hud = options.hud();
    if (s.from === 'box' && hud && !hud.isDestroyed()) hud.moveTop();
    options.pet.raise();
  }
  function focusPane(pane: Pane): void {
    pane.win.show();
    pane.win.focus();
    pane.win.webContents.focus();
  }
  /** The box stays usable over the overlay while things collect in it. */
  function raiseHud(on: boolean): void {
    const hud = options.hud();
    if (isMac && hud && !hud.isDestroyed()) hud.setAlwaysOnTop(true, on ? 'status' : 'floating');
  }

  /** Every 400 ms while shown: the last net under everything that could leave a window over the desktop. */
  function watch(s: Session): void {
    if (session !== s) return;
    const hud = options.hud();
    if (!options.allowed()) return abort('no longer allowed');
    if (s.from === 'box' && !(hud && !hud.isDestroyed() && hud.isVisible())) return abort('the message box closed');
    if (Date.now() - s.lastInput > IDLE_MS) return abort('nobody pointed');
    for (const pane of s.panes) {
      if (!pane.shown || pane.win.isDestroyed()) continue;
      // A script waits for the page to finish loading, which is not a hang. Esc and the idle limit still work.
      if (pane.pingAt === null && pane.win.webContents.isLoadingMainFrame()) continue;
      if (pane.pingAt !== null) {
        if (Date.now() - pane.pingAt > PING_MS) return abort('its page hangs');
        continue;
      }
      pane.pingAt = Date.now();
      pane.win.webContents.executeJavaScript('1').then(() => { pane.pingAt = null; }, () => { /* times out above */ });
    }
    // The keyboard follows the mouse to another display, never away from the box.
    const here = cursorDisplay();
    const under = s.panes.find((p) => p.shown && !p.win.isDestroyed() && sameRect(p.display, here));
    if (under && !under.win.isFocused() && s.panes.some((p) => !p.win.isDestroyed() && p.win.isFocused())) focusPane(under);
  }

  /** The one way out: the windows are destroyed, whatever state their pages are in. */
  function end(): void {
    const s = session;
    const was = s !== null || starting !== null;
    token++;
    session = null; starting = null;
    if (s) {
      clearTimeout(s.deadline); clearInterval(s.tick);
      for (const pane of s.panes) destroyPane(pane);
      if (s.escape) globalShortcut.unregister('Escape');
      if (s.from === 'box' && s.shown) raiseHud(false);
      if (s.from === 'keys') options.pet.release();
      prewarm();
    }
    if (was) changed();
  }

  /** Something took the overlay away (lock, sleep, displays, a crash): marks collected in the box stay. */
  function abort(why: string): void {
    hideBack();
    const from = session?.from ?? starting;
    if (!from) return;
    log.info(`[Point] Stopped: ${why}`);
    if (from === 'keys') marks.rewind(keysFrom);
    end();
  }

  /** Esc, or the shortcut again. */
  function cancel(): void {
    const from = session?.from ?? starting;
    if (!from) return;
    if (from === 'keys') marks.rewind(keysFrom);
    end();
    const hud = options.hud();
    if (from === 'box' && hud && !hud.isDestroyed() && hud.isVisible()) { hud.focus(); hud.webContents.focus(); }
  }

  /** No overlay: the window under the mouse goes to the box whole. */
  function plainWay(looks: LookWindow[]): void {
    const cursor = screen.getCursorScreenPoint();
    options.attachWindow(looks.find((w) => holds(w.bounds, cursor)) ?? null);
  }

  // ── Reading and marking ───────────────────────────────────────────────────
  function remember(look: LookWindow): string {
    const key = `w${++nextKey}`;
    snapshots.set(key, look);
    while (snapshots.size > MAX_SNAPSHOTS) snapshots.delete(snapshots.keys().next().value as string);
    return key;
  }

  async function readWindow(look: LookWindow): Promise<WindowRead> {
    const access = await windowAccess(look, options.blockList(), options.driver);
    if (access.access === 'blocked') return { access, title: '', els: [] };
    if (access.access === 'outline') return { access, title: '', els: [], none: 'no_elements_on_platform' };
    if (access.access === 'picture_only') return { access, title: access.title, els: [], none: access.limit };
    try {
      const answer = await options.driver('read_ui', { pid: look.pid, window_id: look.id, max_elements: 300, vision: 'off' }, READ_UI_MS) as
        { window?: { window_id?: unknown; title?: unknown }; elements?: unknown } | null;
      const id = answer?.window?.window_id;
      // Another window of the app than the one that was asked for.
      if (typeof id === 'number' && id !== look.id) return { access, title: look.title, els: [], none: 'no_elements_on_platform' };
      const title = (typeof answer?.window?.title === 'string' && answer.window.title.trim()) || look.title;
      // Now this window's own title is known.
      const skip = nameGate({ ...look, title }, options.blockList());
      if (skip) return { access: { access: 'blocked', why: whyBlocked(skip) }, title: '', els: [] };
      const raw = Array.isArray(answer?.elements) ? answer.elements.filter((e): e is ReadUiElement => Boolean(e) && typeof e === 'object') : [];
      return { access, title, els: pointElements(raw, look.bounds, toPoints) };
    } catch {
      // Unread, so an untitled browser window stays unknown: closed.
      const skip = nameGate(look, options.blockList());
      if (skip) return { access: { access: 'blocked', why: whyBlocked(skip) }, title: '', els: [] };
      return { access, title: look.title, els: [], none: 'no_elements_on_platform' };
    }
  }
  function read(s: Session, key: string, look: LookWindow): Promise<WindowRead> {
    const seen = s.reads.get(key);
    if (seen && Date.now() - seen.at < REREAD_MS) return seen.read;
    const entry = { at: Date.now(), read: readWindow(look) };
    s.reads.set(key, entry);
    return entry.read;
  }

  async function elements(key: unknown): Promise<OverlayElements> {
    const s = session;
    const found = s?.list.find((w) => w.key === key);
    if (!s || !found) return { none: 'no_elements_on_platform' };
    s.lastInput = Date.now();
    if (found.blocked) return { blocked: true };
    const got = await read(s, found.key, found.look);
    if (got.access.access === 'blocked') return { blocked: true };
    return got.none ? { none: got.none } : { els: overlayElements(got.els) };
  }

  type PickAnswer = { ok: true } | { ok: false; why: 'blocked' | 'gone' };
  const GONE: PickAnswer = { ok: false, why: 'gone' };
  const BLOCKED: PickAnswer = { ok: false, why: 'blocked' };

  async function pick(raw: unknown): Promise<PickAnswer> {
    const s = session;
    const choice = parsePick(raw);
    const listed = choice && s?.list.find((w) => w.key === choice.windowKey);
    if (!s || s.closing || !choice || !listed) return GONE;
    s.lastInput = Date.now();
    if (listed.blocked) return BLOCKED;
    // The list is from the start of pointing: the window must still be there, unmoved.
    const now = pointableWindows((await options.windows().catch(() => null)) ?? []);
    const target = now.find((w) => w.id === listed.look.id && w.pid === listed.look.pid);
    if (session !== s || !target || !sameRect(target.bounds, listed.look.bounds)) return GONE;
    // The window as it is now is what gets checked: a tab may have changed since the outline.
    const [access, got] = await Promise.all([
      windowAccess(target, options.blockList(), options.driver),
      read(s, listed.key, target),
    ]);
    if (session !== s || s.closing) return GONE;
    if (access.access === 'blocked' || got.access.access === 'blocked') return BLOCKED;

    let rect: Rect = target.bounds;
    let element: PointElement | undefined;
    if (choice.kind === 'element') {
      element = got.els.find((e) => e.id === choice.elementId);
      if (!element) return GONE;
      rect = element.rect;
    } else if (choice.kind === 'box') {
      const cut = clipBox(choice.rect!, now.map((w) => ({ rect: w.bounds, id: w.id })));
      if (!cut || cut.window.id !== target.id) return GONE;
      rect = cut.rect;
    }
    const known = access.access !== 'outline' && got.access.access !== 'outline';
    const { inside, text } = known ? readInside(got.els, rect) : { inside: [], text: '' };
    const image = known ? await pictureOf(target, choice.kind === 'window' ? null : rect) : undefined;
    if (session !== s || s.closing) return GONE;
    const mark = marks.add({
      kind: choice.kind, app: access.app, title: known ? got.title : '',
      label: markLabel(choice.kind, access.app, element),
      windowKey: remember(target), rect,
      // The marked thing itself is the mark, not something inside it.
      inside: inside.filter((t) => !sameRect(t.rect, rect)),
      ...(text ? { text } : {}),
      ...(image ? { image } : {}),
      ...(!image ? { note: 'no_picture' as const } : !text ? { note: 'no_text' as const } : {}),
    });
    s.lastInput = Date.now();
    const more = s.from === 'box' || choice.more;
    if (!more) {
      s.closing = true;
      // After the page has its answer.
      setTimeout(() => finish(s, rect, mark), 40);
    }
    changed();
    return { ok: true };
  }

  function finish(s: Session, rect: Rect, mark: PointMark): void {
    if (session !== s) return;
    end();
    if (!options.allowed()) return;
    options.openHudAt(rect);
    handOver(mark);
  }

  /** An older box that never asked for marks gets this one as a plain attachment. */
  function handOver(mark: PointMark, tries = 0): void {
    if (hudKnowsMarks) return;
    setTimeout(() => {
      const hud = options.hud();
      if (hudKnowsMarks || !hud || hud.isDestroyed() || !marks.marks().some((m) => m.id === mark.id)) return;
      if (hud.webContents.isLoading() && tries < 10) { handOver(mark, tries + 1); return; }
      marks.discard();
      changed();
      options.attachMark(mark);
    }, HUD_GRACE_MS);
  }

  /** Wayland: the system's own share picker gives one window's picture, no text and no place on screen. */
  async function pickWithSystem(): Promise<void> {
    picking = true;
    const mine = ++token;
    changed();
    try {
      const [source] = await desktopCapturer.getSources({ types: ['window'], thumbnailSize: { width: 1600, height: 1600 }, fetchWindowIcons: false });
      if (mine !== token || !source || source.thumbnail.isEmpty() || !options.allowed()) return;
      const name = source.name.trim();
      if (nameGate({ app: name, appId: '', pid: 0, id: 0, title: name, bounds: { x: 0, y: 0, width: 0, height: 0 } }, options.blockList())) {
        log.info('[Point] The picked window is off limits');
        return;
      }
      marks.add({
        kind: 'window', app: name || 'Window', title: '', label: markLabel('window', name), windowKey: '', rect: { x: 0, y: 0, width: 0, height: 0 },
        image: source.thumbnail.toDataURL(), note: 'no_text',
      });
    } catch {
      log.info('[Point] The system window picker was closed');
    } finally {
      picking = false;
      changed();
    }
  }

  // ── Pointing back ─────────────────────────────────────────────────────────
  function hideBack(): void {
    backToken++;
    if (!back) return;
    const { pane, timer, settle } = back;
    back = null;
    clearTimeout(timer);
    // Still loading: the answer is no. Already shown: this was answered.
    settle({ shown: false });
    destroyPane(pane);
    prewarm();
  }

  /** Show where a mark is. Lets every click through and never presses anything. */
  async function pointBack(request: unknown): Promise<PointBackResult> {
    const { ref, label } = (request && typeof request === 'object' ? request : {}) as { ref?: unknown; label?: unknown };
    const target = typeof ref === 'string' && ref.length <= 8 ? marks.resolve(ref) : null;
    const was = target && snapshots.get(target.windowKey);
    if (!target || !was) return { shown: false, why: 'unknown_ref' };
    if (session || starting || pageMissing || quitting || !options.clientPlacement || !options.allowed()) return { shown: false };
    hideBack();
    const mine = backToken;
    const all = pointableWindows((await options.windows().catch(() => null)) ?? []);
    const at = all.findIndex((w) => w.id === was.id && w.pid === was.pid);
    if (at < 0) return { shown: false, why: 'closed' };
    const now = all[at];
    if (!near(now.bounds.width, was.bounds.width) || !near(now.bounds.height, was.bounds.height)) return { shown: false, why: 'moved' };
    const rect = { ...target.rect, x: target.rect.x + now.bounds.x - was.bounds.x, y: target.rect.y + now.bounds.y - was.bounds.y };
    // Another window lies over it now.
    if (all.slice(0, at).some((w) => holds(w.bounds, centreOf(rect)))) return { shown: false, why: 'moved' };
    const access = await windowAccess(now, options.blockList(), options.driver);
    if (access.access === 'blocked') return { shown: false, why: 'blocked' };
    if (mine !== backToken || session || starting || !options.allowed()) return { shown: false };

    const said = typeof label === 'string' ? label.replace(/\s+/g, ' ').trim().slice(0, 40) : '';
    const wanted = screen.getDisplayMatching({ x: Math.round(rect.x), y: Math.round(rect.y), width: Math.ceil(rect.width), height: Math.ceil(rect.height) }).bounds;
    const pane = takePane(wanted);
    pane.win.setIgnoreMouseEvents(true);
    pane.win.setFocusable(false);
    return new Promise((resolve) => {
      back = { pane, timer: setTimeout(hideBack, BACK_LOAD_MS), settle: resolve };
      arm(pane, () => ({ from: 'box', display: pane.win.getBounds(), windows: [], marks: [], caps: caps() }), () => {
        if (back?.pane !== pane || pane.shown) return;
        pane.shown = true;
        clearTimeout(back.timer);
        back.timer = setTimeout(hideBack, BACK_SHOWN_MS);
        // Behind the answer to `ready`.
        setTimeout(() => {
          if (back?.pane !== pane || pane.win.isDestroyed()) return;
          const update: OverlayUpdate = { marks: [], back: { rect, label: said || target.label } };
          pane.win.webContents.send('point-overlay:update', update);
          pane.win.showInactive();
          resolve({ shown: true });
        }, 60);
      });
    });
  }

  // ── IPC ───────────────────────────────────────────────────────────────────
  /** Marks are the message box's alone: its own page, not a frame inside it. */
  function fromHud(event: IpcMainEvent | IpcMainInvokeEvent, channel: string): void {
    assertTrustedSender(event, channel);
    const hud = options.hud();
    if (!hud || hud.isDestroyed() || event.sender !== hud.webContents || event.senderFrame !== event.sender.mainFrame) {
      throw new Error(`Untrusted IPC sender for channel "${channel}"`);
    }
  }
  function paneFrom(event: IpcMainEvent | IpcMainInvokeEvent, channel: string): Pane {
    assertTrustedSender(event, channel);
    for (const pane of panes) {
      if (!pane.win.isDestroyed() && event.sender === pane.win.webContents && event.senderFrame === event.sender.mainFrame) return pane;
    }
    throw new Error(`Untrusted IPC sender for channel "${channel}"`);
  }
  const hudHandle = (channel: string, fn: (value: unknown) => unknown) =>
    ipcMain.handle(channel, (event, value: unknown) => { fromHud(event, channel); return fn(value); });

  hudHandle('point:caps', () => caps());
  hudHandle('point:state', () => { hudKnowsMarks = true; return state(); });
  hudHandle('point:start', async (from) => {
    if (from !== 'box') throw new Error('Pointing from the box only');
    await start('box');
    return state();
  });
  hudHandle('point:stop', () => { end(); return state(); });
  hudHandle('point:remove', (id) => {
    if (typeof id === 'string' && id.length <= 20) { marks.remove(id); changed(); }
    return state();
  });
  hudHandle('point:clear', () => { marks.clear(); return changed(); });
  hudHandle('point:back', (request) => pointBack(request));
  ipcMain.on('point:back-hide', (event) => { fromHud(event, 'point:back-hide'); hideBack(); });

  ipcMain.handle('point-overlay:ready', (event) => {
    const pane = paneFrom(event, 'point-overlay:ready');
    pane.pageReady = true;
    if (!pane.init) return new Promise<OverlayInit>((resolve) => { pane.waiting.push(resolve); });
    const answer = pane.init();
    pane.onReady?.();
    return answer;
  });
  /** Only the windows of the pointing that is on; not the spare one or the one pointing back. */
  const pointingPane = (event: IpcMainEvent | IpcMainInvokeEvent, channel: string) => session?.panes.includes(paneFrom(event, channel)) === true;
  ipcMain.handle('point-overlay:elements', (event, key: unknown) =>
    (pointingPane(event, 'point-overlay:elements') ? elements(key) : { none: 'no_elements_on_platform' as const }));
  ipcMain.handle('point-overlay:pick', (event, choice: unknown) => {
    if (!pointingPane(event, 'point-overlay:pick')) return GONE;
    // One at a time, so numbers follow the clicks.
    const next = picks.then(() => pick(choice)).catch(() => GONE);
    picks = next;
    return next;
  });
  ipcMain.on('point-overlay:cancel', (event) => { if (pointingPane(event, 'point-overlay:cancel')) cancel(); });

  // ── What ends pointing from outside ───────────────────────────────────────
  void app.whenReady().then(() => {
    screen.on('display-added', () => abort('a display was added'));
    screen.on('display-removed', () => abort('a display was removed'));
    screen.on('display-metrics-changed', (_event, _display, what) => {
      // The Dock sliding in only changes the work area.
      if (what.some((w) => w === 'bounds' || w === 'scaleFactor' || w === 'rotation')) abort('a display changed');
    });
    powerMonitor.on('suspend', () => abort('sleep'));
    powerMonitor.on('lock-screen', () => abort('the screen was locked'));
    powerMonitor.on('shutdown', () => abort('shutdown'));
    if (isMac) powerMonitor.on('user-did-resign-active', () => abort('another user took over'));
  });
  // A quit may only go to background mode, so pointing itself is not switched off here.
  app.on('before-quit', () => abort('quit'));
  app.on('will-quit', () => {
    quitting = true;
    clearTimeout(prewarmTimer);
    for (const pane of [...panes]) destroyPane(pane);
  });

  return {
    /** The Call Gizzi shortcut: start pointing, or put it away. */
    pressKey(): void {
      if (session || starting) cancel();
      else void start('keys');
    },
    /** Sign-out, background mode, the permission guide. */
    abort,
    prewarm: () => prewarm(true),
    /** The box must not hide itself because the overlay has the keyboard. */
    active: () => session !== null || starting !== null || picking,
    /** The box was hidden: pointing for it ends, and so does pointing back. */
    hudHidden(): void {
      hideBack();
      if ((session?.from ?? starting) === 'box') end();
    },
    /** The box loads its page anew: until it asks again it is not known to understand marks. */
    hudNavigated(): void { hudKnowsMarks = false; },
  };
}
