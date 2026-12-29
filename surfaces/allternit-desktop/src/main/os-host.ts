/**
 * OS host mode (AllternitOS plan D7). One switch, `ALLTERNIT_OS_HOST=1`, set by
 * the image's init for the `desktop` service. Everywhere else (Mac, Windows,
 * normal Linux) the env is unset and every field below keeps today's behaviour.
 *
 * Pure: no electron import, so unified-main, runtime-home, hud-windowing and
 * the tests all share one decision.
 */
import * as fs from 'fs';

export const OS_HOST_ENV = 'ALLTERNIT_OS_HOST';
export const OS_BOOT_LOG_PATH = '/run/allternit/boot.log';
/** The Desktop's own directory on the LUKS state partition (plan D8). */
export const OS_STATE_DESKTOP_DIR = '/state/desktop';
/** Lines init forwards to the serial console; CI greps these exactly. */
export const OS_WINDOW_SHOWN_LINE = 'desktop: window shown';
export const OS_READY_LINE = 'd2: ready host=os';

export interface OsHostPlan {
  osHost: boolean;
  /** One fullscreen, frameless, kiosk-style main window. */
  kiosk: boolean;
  tray: boolean;
  pillWindow: boolean;
  companionWindow: boolean;
  cursorWindow: boolean;
  /** Dock icon and the application menu bar. */
  dockAndMenu: boolean;
  /** electron-updater / app-updater. */
  appUpdater: boolean;
  /**
   * Global hotkeys that open their own windows (Quick Chat, HUD, Teach record bar, Island bar).
   * Under cage every new toplevel covers D2, and D2 has its own Spotlight. Stop all stays on.
   */
  windowHotkeys: boolean;
  /** Downloaded runtime packages; false = bundled resources only. */
  runtimePackages: boolean;
  /** Forced Ozone platform (cage provides Wayland); null = untouched. */
  ozonePlatform: 'wayland' | null;
  /**
   * The bundled-mode startup wizard (welcome → browser sign-in) that holds the main window until
   * sign-in. Off in OS host: D2's own onboarding owns sign-in (device session, "sign in later"), and
   * a held main window under cage leaves the screen blank.
   */
  startupWizard: boolean;
}

export function isOsHost(env: NodeJS.ProcessEnv = process.env): boolean {
  return env[OS_HOST_ENV]?.trim() === '1';
}

export function resolveOsHostPlan(env: NodeJS.ProcessEnv = process.env): OsHostPlan {
  const os = isOsHost(env);
  return {
    osHost: os,
    kiosk: os,
    tray: !os,
    pillWindow: !os,
    companionWindow: !os,
    cursorWindow: !os,
    dockAndMenu: !os,
    appUpdater: !os,
    windowHotkeys: !os,
    runtimePackages: !os,
    ozonePlatform: os ? 'wayland' : null,
    startupWizard: !os,
  };
}

/** BrowserWindow options layered over the normal ones in OS host mode. */
export function osHostWindowOptions(plan: OsHostPlan): Record<string, unknown> {
  if (!plan.kiosk) return {};
  return {
    fullscreen: true,
    kiosk: true,
    frame: false,
    resizable: false,
    movable: false,
    minimizable: false,
    maximizable: false,
    autoHideMenuBar: true,
    titleBarStyle: 'default',
    show: false, // shown on ready-to-show, which prints the console line
  };
}

/** Lines of the boot log; [] when the file is missing or unreadable. */
/**
 * A console line D2 asks main to print (`window.allternit.os.log`). Only one short `d2: ` line of
 * printable ASCII passes, so the page can never forge init or kernel lines CI gates on.
 */
export function osHostLogLine(line: unknown): string | null {
  if (typeof line !== 'string' || line.length > 120 || !line.startsWith('d2: ')) return null;
  if (!/^[\x20-\x7e]+$/.test(line)) return null;
  return line;
}

export function readBootLog(file: string = OS_BOOT_LOG_PATH): string[] {
  try {
    return fs.readFileSync(file, 'utf8').split(/\r?\n/).filter((line) => line.length > 0);
  } catch {
    return [];
  }
}

/** Wraps `fn` so it runs on the first call only. */
export function once<T extends unknown[]>(fn: (...args: T) => void): (...args: T) => void {
  let done = false;
  return (...args: T) => {
    if (done) return;
    done = true;
    fn(...args);
  };
}
