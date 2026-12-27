/**
 * Where our Dock icon is, and where the pet stands on it (macOS).
 *
 * The native helper (native/dock-spot) prints readings; this module parses
 * them, keeps it running and does the placement maths. No electron imports:
 * the caller injects spawn and paths. Coordinates are global points with a
 * top-left origin, as in Electron's screen API.
 */

import type { ChildProcess, SpawnOptions } from 'node:child_process';
import * as fs from 'node:fs';
import * as path from 'node:path';

interface Rect { x: number; y: number; width: number; height: number }
interface Point { x: number; y: number }

/** One line from the helper; the rectangles, edge and hidden are present when found. */
export interface DockReading {
  v: 1;
  trusted: boolean;
  found: boolean;
  icon?: Rect;
  dock?: Rect;
  edge?: 'bottom' | 'left' | 'right';
  hidden?: boolean;
  screen?: Rect;
}

function isRect(value: unknown): value is Rect {
  const r = value as Rect | null;
  return !!r && typeof r === 'object'
    && [r.x, r.y, r.width, r.height].every((n) => Number.isFinite(n)) && r.width > 0 && r.height > 0;
}

/** Parse one helper output line; null for anything that is not a complete reading. */
export function parseDockLine(line: string): DockReading | null {
  let r: DockReading;
  try {
    r = JSON.parse(line) as DockReading;
  } catch {
    return null;
  }
  if (!r || r.v !== 1 || typeof r.trusted !== 'boolean' || typeof r.found !== 'boolean') return null;
  if (!r.found) return { v: 1, trusted: r.trusted, found: false };
  if (!isRect(r.icon) || !isRect(r.screen) || typeof r.hidden !== 'boolean') return null;
  if (r.edge !== 'bottom' && r.edge !== 'left' && r.edge !== 'right') return null;
  if (r.dock !== undefined && !isRect(r.dock)) return null;
  return r;
}

const clamp = (value: number, min: number, max: number) => Math.max(min, Math.min(max, value));

/** Top-left of a petSize-square pet window standing on the icon (or on the screen edge while the Dock is hidden); null without an icon. */
export function dockSeat(reading: DockReading, petSize: number): Point | null {
  const { found, icon, screen, edge, hidden } = reading;
  if (!found || !icon || !screen || !edge) return null;
  let x = icon.x + icon.width / 2 - petSize / 2;
  let y = icon.y + icon.height / 2 - petSize / 2;
  if (edge === 'bottom') y = hidden ? screen.y + screen.height - petSize : icon.y - petSize;
  else if (edge === 'left') x = hidden ? screen.x : icon.x + icon.width;
  else x = hidden ? screen.x + screen.width - petSize : icon.x - petSize;
  return {
    x: Math.round(clamp(x, screen.x, screen.x + screen.width - petSize)),
    y: Math.round(clamp(y, screen.y, screen.y + screen.height - petSize)),
  };
}

const ZONE_SLACK = 16;

/** Whether a drop at `point`, on the display with bounds `display`, lands on the Dock (its strip at the screen edge while hidden). */
export function inDockZone(point: Point, reading: DockReading, display: Rect): boolean {
  const { found, icon, screen, edge, hidden } = reading;
  if (!found || !icon || !screen || !edge) return false;
  if (display.x !== screen.x || display.y !== screen.y) return false;
  const dock = reading.dock ?? icon;
  const right = display.x + display.width;
  const bottom = display.y + display.height;
  if (point.x < display.x || point.x > right || point.y < display.y || point.y > bottom) return false;
  const within = (v: number, start: number, length: number) =>
    v >= start - ZONE_SLACK && v <= start + length + ZONE_SLACK;
  if (edge === 'bottom') {
    const top = hidden ? bottom - dock.height : dock.y;
    return within(point.x, dock.x, dock.width) && point.y >= top - ZONE_SLACK;
  }
  if (!within(point.y, dock.y, dock.height)) return false;
  if (edge === 'left') {
    return point.x <= (hidden ? display.x + dock.width : dock.x + dock.width) + ZONE_SLACK;
  }
  return point.x >= (hidden ? right - dock.width : dock.x) - ZONE_SLACK;
}

/** Changes under 2 px (the Dock's magnification wobble) are not worth moving the pet for. */
function sameSpot(a: DockReading, b: DockReading): boolean {
  if (a.trusted !== b.trusted || a.found !== b.found || a.edge !== b.edge || a.hidden !== b.hidden) return false;
  return (['icon', 'dock', 'screen'] as const).every((key) => {
    const p = a[key];
    const q = b[key];
    if (!p || !q) return p === q;
    return (['x', 'y', 'width', 'height'] as const).every((k) => Math.abs(p[k] - q[k]) < 2);
  });
}

interface DockWatcherOptions {
  spawn: (command: string, args: string[], options: SpawnOptions) => ChildProcess;
  /** The helper binary: the packaged one, or the dev cache path when `source` is set. */
  binary: string;
  /** Dev builds: DockSpot.swift, compiled to `binary` when missing or older. */
  source?: string;
  /** Our .app bundle, as the Dock item's URL names it. */
  bundlePath: string;
  onReading: (reading: DockReading) => void;
  log?: (message: string) => void;
  intervalMs?: number;
}

const FIRST_RETRY_MS = 500;
const MAX_RETRY_MS = 30_000;
const HEALTHY_AFTER_MS = 10_000;

/** Run the helper, report each meaningful change, restart it with backoff if it dies; stop() ends it. */
export function startDockWatcher(options: DockWatcherOptions): { stop: () => void } {
  const { spawn, binary, source, bundlePath, onReading, log = () => {}, intervalMs = 250 } = options;
  let stopped = false;
  let child: ChildProcess | null = null;
  let timer: ReturnType<typeof setTimeout> | null = null;
  let retryMs = FIRST_RETRY_MS;
  let last: DockReading | null = null;

  const report = (reading: DockReading) => {
    if (stopped || (last && sameSpot(last, reading))) return;
    last = reading;
    onReading(reading);
  };

  const run = () => {
    const startedAt = Date.now();
    const proc = spawn(binary, ['--bundle', bundlePath, '--interval-ms', String(intervalMs)], {
      // stdin stays open: the helper exits on EOF, so it cannot outlive us.
      stdio: ['pipe', 'pipe', 'ignore'],
    });
    child = proc;
    let buffer = '';
    proc.stdout?.on('data', (chunk: Buffer | string) => {
      const lines = (buffer + chunk.toString()).split('\n');
      buffer = lines.pop() ?? '';
      for (const line of lines) {
        const reading = parseDockLine(line);
        if (reading) report(reading);
      }
    });
    const ended = (why: string) => {
      if (stopped || child !== proc) return;
      child = null;
      if (Date.now() - startedAt >= HEALTHY_AFTER_MS) retryMs = FIRST_RETRY_MS;
      log(`[dock-spot] helper ended (${why}); restarting in ${retryMs} ms`);
      timer = setTimeout(run, retryMs);
      retryMs = Math.min(retryMs * 2, MAX_RETRY_MS);
    };
    proc.on('error', (err) => ended(err.message));
    proc.on('exit', (code, signal) => ended(signal ?? `code ${code}`));
  };

  const unavailable = (why: string) => {
    log(`[dock-spot] helper unavailable: ${why}`);
    report({ v: 1, trusted: false, found: false });
  };

  const compileThenRun = (swift: string) => {
    try {
      if (fs.existsSync(binary) && fs.statSync(binary).mtimeMs >= fs.statSync(swift).mtimeMs) return run();
      fs.mkdirSync(path.dirname(binary), { recursive: true });
    } catch (err) {
      return unavailable(String(err));
    }
    const building = `${binary}.building`;
    const compile = spawn('swiftc', ['-O', '-o', building, swift], { stdio: 'ignore' });
    child = compile;
    compile.on('error', (err) => unavailable(`swiftc: ${err.message}`));
    compile.on('exit', (code) => {
      if (stopped) return;
      child = null;
      if (code !== 0) return unavailable(`swiftc exited with ${code}`);
      try {
        fs.renameSync(building, binary);
      } catch (err) {
        return unavailable(String(err));
      }
      run();
    });
  };

  if (source) compileThenRun(source);
  else run();

  return {
    stop: () => {
      stopped = true;
      if (timer) clearTimeout(timer);
      child?.kill();
      child = null;
    },
  };
}
