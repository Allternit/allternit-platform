import { app, BrowserWindow, ipcMain, screen, type Display, type IpcMainEvent, type IpcMainInvokeEvent } from 'electron';

/**
 * What the overlay page needs to map native screen pixels to its CSS pixels.
 * `width`/`height`/`scaleFactor` are the display this window covers (the
 * original contract); `id`, `x`, `y` and `primary` were added for Allternit
 * Live so one page per display can tell which actors are on its screen.
 */
export interface AgentCursorDisplay {
  width: number;
  height: number;
  scaleFactor: number;
  /**
   * Electron display id as a string (= CGDirectDisplayID on macOS). Computer
   * events name the same id in `display_id` (the driver's `window.display_id`).
   */
  id: string;
  /** Top-left in global screen points. */
  x: number;
  y: number;
  /** The primary display's page owns the lease checks, the status pill and notices. */
  primary: boolean;
}

/**
 * Hidden displays the agents work on (arc_cua `macos_parking.py`): the shared
 * own-screen display ("Allternit Agents") and the per-app parking display
 * ("arc-cua"). No cursor window goes there: the person never sees them, and
 * "Their screen, live" draws its own cursors over the preview.
 */
export const AGENTS_DISPLAY_LABELS: ReadonlySet<string> = new Set(['Allternit Agents', 'arc-cua']);

export function isAgentsDisplay(display: Pick<Display, 'label'>): boolean {
  return AGENTS_DISPLAY_LABELS.has(String(display.label ?? '').trim());
}

/** The person's displays: every display but the agents' hidden ones. */
export function personDisplays(): Display[] {
  return screen.getAllDisplays().filter((d) => !isAgentsDisplay(d));
}

function describe(d: Display, primaryId: number): AgentCursorDisplay {
  return {
    width: d.bounds.width, height: d.bounds.height, scaleFactor: d.scaleFactor || 1,
    id: String(d.id), x: d.bounds.x, y: d.bounds.y, primary: d.id === primaryId,
  };
}

interface CursorWindow {
  win: BrowserWindow;
  displayId: number;
  ready: boolean;
}

/**
 * The real-screen agent cursors on this computer: one transparent,
 * click-through window per display the person has (not the work area, so
 * the menu bar and Dock are covered too), each drawing the named cursors of
 * the actors on that display. They never take clicks or focus, and content
 * protection keeps them out of the agents' own screenshots.
 *
 * Main only owns the windows. Each page (`companion.html?surface=agent-cursor&display=<id>`)
 * subscribes to this device's `computer.action` events, draws the cursors on
 * its display and decides when to show or hide its own window. While the
 * person holds the control lease the page keeps showing actors on other
 * displays and on the agents' own screen; only an actor on the person's
 * screen greys out (renderer rule, ai AgentCursorSurface).
 *
 * `window()` is the primary display's window: agent-attention trusts only its
 * main frame for the status pill and notices, so those are never doubled.
 */
export function installAgentCursorWindow(options: { origin: () => string; preload: string }) {
  const windows = new Map<number, CursorWindow>();
  let started = false;
  let quitting = false;

  const entryFor = (event: IpcMainEvent | IpcMainInvokeEvent): CursorWindow | null => {
    for (const entry of windows.values()) {
      if (!entry.win.isDestroyed() && event.sender === entry.win.webContents && event.senderFrame === event.sender.mainFrame) return entry;
    }
    return null;
  };
  const primaryId = () => screen.getPrimaryDisplay().id;
  const displayById = (id: number) => personDisplays().find((d) => d.id === id) ?? null;
  const describeAll = () => {
    const primary = primaryId();
    return personDisplays().map((d) => describe(d, primary));
  };

  function makeWindow(display: Display): CursorWindow {
    const next = new BrowserWindow({
      ...display.bounds,
      title: 'Allternit Agent Cursor',
      frame: false, transparent: true, backgroundColor: '#00000000', hasShadow: false,
      resizable: false, movable: false, minimizable: false, maximizable: false, fullscreenable: false,
      focusable: false, skipTaskbar: true, alwaysOnTop: true, show: false, enableLargerThanScreen: true,
      type: process.platform === 'darwin' ? 'panel' : undefined,
      webPreferences: { preload: options.preload, sandbox: true, contextIsolation: true, nodeIntegration: false },
    });
    const entry: CursorWindow = { win: next, displayId: display.id, ready: false };
    next.setAlwaysOnTop(true, 'screen-saver');
    next.setVisibleOnAllWorkspaces(true, { visibleOnFullScreen: true, skipTransformProcessType: true });
    next.setIgnoreMouseEvents(true);
    next.setContentProtection(true);
    const url = new URL('/companion.html?surface=agent-cursor', options.origin());
    url.searchParams.set('display', String(display.id));
    const target = url.toString();
    next.webContents.setWindowOpenHandler(() => ({ action: 'deny' }));
    next.webContents.on('will-navigate', (event, to) => { if (to !== target) event.preventDefault(); });
    next.webContents.on('did-start-navigation', () => { entry.ready = false; next.hide(); });
    next.webContents.on('did-finish-load', () => {
      void next.webContents.executeJavaScript('document.documentElement.dataset.desktopCompanion === "true"')
        .then((valid: boolean) => {
          if (next.isDestroyed()) return;
          if (!valid) { console.error(`[agent-cursor] ${target} did not render the companion entry`); return; }
          entry.ready = true;
        })
        .catch(error => { console.error('[agent-cursor] renderer validation failed', error); });
    });
    next.on('close', event => { if (!quitting && windows.get(entry.displayId) === entry) { event.preventDefault(); next.hide(); } });
    next.on('closed', () => { if (windows.get(entry.displayId) === entry) windows.delete(entry.displayId); });
    void next.loadURL(target).catch(error => console.warn('[agent-cursor] overlay page did not load', error));
    return entry;
  }

  /** One window per person display: add new displays, drop gone ones, refit the rest. */
  function sync() {
    if (quitting || !started) return;
    const displays = personDisplays();
    const ids = new Set(displays.map((d) => d.id));
    for (const [id, entry] of windows) {
      if (ids.has(id)) continue;
      windows.delete(id);
      if (!entry.win.isDestroyed()) entry.win.destroy();
    }
    const list = describeAll();
    for (const display of displays) {
      let entry = windows.get(display.id);
      if (!entry || entry.win.isDestroyed()) {
        entry = makeWindow(display);
        windows.set(display.id, entry);
        continue;
      }
      entry.win.setBounds(display.bounds);
      const mine = list.find((d) => d.id === String(display.id));
      if (mine) entry.win.webContents.send('agent-cursor:display-changed', mine);
      entry.win.webContents.send('agent-cursor:displays-changed', list);
    }
  }

  ipcMain.handle('agent-cursor:display', event => {
    const entry = entryFor(event);
    if (!entry) throw new Error('Untrusted agent cursor sender');
    const d = displayById(entry.displayId) ?? screen.getPrimaryDisplay();
    return describe(d, primaryId());
  });
  /** Every display the person has (agents' hidden displays left out). */
  ipcMain.handle('agent-cursor:displays', event => {
    if (!entryFor(event)) throw new Error('Untrusted agent cursor sender');
    return describeAll();
  });
  // show = showInactive: the cursors never take focus from the app the agent is using.
  ipcMain.on('agent-cursor:show', event => {
    const entry = entryFor(event);
    if (!entry || quitting || !entry.ready) return;
    const d = displayById(entry.displayId);
    if (d) entry.win.setBounds(d.bounds);
    entry.win.showInactive();
  });
  ipcMain.on('agent-cursor:hide', event => {
    const entry = entryFor(event);
    if (entry) entry.win.hide();
  });
  app.whenReady().then(() => {
    screen.on('display-added', sync); screen.on('display-removed', sync); screen.on('display-metrics-changed', sync);
  });
  app.on('before-quit', () => {
    quitting = true;
    for (const entry of windows.values()) if (!entry.win.isDestroyed()) entry.win.hide();
  });

  const primaryWindow = () => {
    const entry = windows.get(primaryId()) ?? windows.values().next().value;
    return entry && !entry.win.isDestroyed() ? entry.win : null;
  };
  return {
    start: () => { started = true; sync(); },
    /** The primary display's cursor window (trusted for the status pill and notices). */
    window: primaryWindow,
    /** Every cursor window, one per person display. */
    windows: () => [...windows.values()].map((e) => e.win).filter((w) => !w.isDestroyed()),
    /** True while any display shows agent cursors (a computer-use run is driving here). */
    anyVisible: () => [...windows.values()].some((e) => !e.win.isDestroyed() && e.win.isVisible()),
  };
}
