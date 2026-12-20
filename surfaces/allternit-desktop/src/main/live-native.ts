/**
 * Allternit Live, Desktop main (PLAN steps 5, 7 and 10; contract live_run.v1).
 *
 * - Own screen (step 5, macOS): `live:set-display` moves the run's apps to the
 *   agents' hidden display or back ("Bring it here") through the Allternit
 *   Driver (`own_screen`, arc_cua macos_parking.py). Private APIs fail closed:
 *   the answer is `mode: here` with a reason and nothing moves. Windows and
 *   Linux answer `unsupported` (one actor works here; own screen is the cloud
 *   computer). allternit-api's `set_display` command calls the same driver
 *   method; both are idempotent.
 * - "Their screen, live": `live:preview-arm` lets that window's next
 *   getDisplayMedia call (within PREVIEW_ARM_MS) get the own-screen display.
 *   Local preview only; the model never gets video.
 * - Stops (step 10), all through the existing Stop all path (stop-all-hotkey:
 *   driver halt first, then the API for every run):
 *   - Esc twice within 1 s. On macOS the driver's listen-only tap sees it in
 *     any app and halts with `source: "escape"`; this module then runs Stop
 *     all. Inside Allternit's own windows (every OS) `before-input-event`
 *     counts presses without preventDefault, so a single Esc is never
 *     swallowed anywhere.
 *   - The person's own mouse during an actor's "here" input: the driver pauses
 *     that input (own-screen actors keep going) and this module tells every
 *     window `live:control {kind: "you_have_control"}`.
 */
import { app, ipcMain, type IpcMainInvokeEvent, type WebContents } from 'electron';
import type { DriverControl, DriverOwnScreen } from './computer-use-driver-manager.js';
import { createDoubleEscape } from './island-hotkey.js';
import { ownScreenSource } from './screen-context.js';

/** A window's getDisplayMedia answer is armed this long after `live:preview-arm`. */
export const PREVIEW_ARM_MS = 5000;

export type LiveControlEvent =
  | { kind: 'stopped'; source: 'escape' | 'stop_all' }
  | { kind: 'you_have_control'; source: string }
  | { kind: 'resumed' };

export interface LiveNativeDeps {
  ownScreen: (mode: 'here' | 'own', target: { pids?: number[]; apps?: string[] }) => Promise<DriverOwnScreen>;
  /** stop-all-hotkey `stopAll`: driver halt, then the API stops every run. */
  stopAll: () => Promise<unknown>;
  /** Agents are acting here (cursors up, or the driver says so). Gates the in-app Esc twice. */
  agentsActive: () => boolean;
  /** Main windows, cursor windows, the Island pill and bar. */
  isTrusted: (sender: WebContents) => boolean;
  /** Send to every Allternit window that shows Live. */
  broadcast: (channel: string, payload: unknown) => void;
  /** The local allternit-api, with this device's auth (null = no answer / refused). */
  api: <T>(method: 'GET' | 'POST', path: string, body?: unknown) => Promise<T | null>;
  /** This device's id (computers' `native_id` for this Mac's computer row). */
  deviceId: () => string;
  /** stop-all-hotkey `resumeLocalDriver`: clear the driver's person pause here. */
  resumeDriver: () => Promise<unknown>;
  log: { info: (...a: unknown[]) => void; warn: (...a: unknown[]) => void };
}

/** Pure: what a driver control change means for Live (null = nothing to say). */
export function liveControlEvent(control: DriverControl | null, previous: DriverControl | null): LiveControlEvent | null {
  if (control?.state === 'halted' && control.halt && control.halt.since !== previous?.halt?.since) {
    return { kind: 'stopped', source: control.halt.source === 'escape' ? 'escape' : 'stop_all' };
  }
  if (control?.state === 'paused_for_person' && control.person && control.person.since !== previous?.person?.since) {
    return { kind: 'you_have_control', source: control.person.source };
  }
  if (control?.state === 'running' && previous && previous.state !== 'running') return { kind: 'resumed' };
  return null;
}

/** How often a person's takeover lease is checked for "Give back control". */
export const TAKEOVER_CHECK_MS = 3000;

export function installLiveNative(deps: LiveNativeDeps) {
  const armed = new Map<number, number>(); // webContents id → armed until (ms)
  const escape = createDoubleEscape();
  let localStopAt = 0; // An in-app Esc twice already ran Stop all; the driver's tap saw the same keys.
  const trusted = (event: IpcMainInvokeEvent) => event.senderFrame === event.sender.mainFrame && deps.isTrusted(event.sender);

  // ── Mouse takeover = the control lease, never stop-run ──────────────────────
  // The driver paused "here" input (stop-all-hotkey already records the
  // breaker pause). The person also takes this computer's control lease, the
  // one L4's cursors and "You have control" read (getComputerControl). When
  // the lease leaves the person (Give back control, anywhere), the breaker
  // pause is resumed and the driver goes on.
  let takeover: { computerId: string; timer: ReturnType<typeof setInterval> } | null = null;
  async function thisComputerId(): Promise<string | null> {
    const list = await deps.api<{ computers?: Array<{ id: string; kind?: string; provider?: string; native_id?: string }> }>('GET', '/api/v1/computers');
    return list?.computers?.find((c) => c.kind === 'local' && c.provider === 'host' && c.native_id === deps.deviceId())?.id ?? null;
  }
  async function takeControlForPerson(): Promise<void> {
    if (takeover) return;
    const id = await thisComputerId();
    if (!id || takeover) return;
    const took = await deps.api('POST', `/api/v1/computers/${encodeURIComponent(id)}/control/take`, {});
    if (!took) { deps.log.warn('[Live] takeover: could not take the control lease'); return; }
    const timer = setInterval(() => void checkGiveBack(), TAKEOVER_CHECK_MS);
    timer.unref?.();
    takeover = { computerId: id, timer };
  }
  async function checkGiveBack(): Promise<void> {
    const held = takeover;
    if (!held) return;
    const state = await deps.api<{ control?: { holder?: { kind?: string } } | null }>('GET', `/api/v1/computers/${encodeURIComponent(held.computerId)}/control`);
    if (state === null || state.control?.holder?.kind === 'user') return;
    endTakeover();
    deps.log.info('[Live] control given back: resuming');
    await deps.api('POST', '/api/v1/computer-agents/breaker/resume', { computer_id: 'this-device' });
    await deps.resumeDriver();
  }
  function endTakeover(): void {
    if (takeover) clearInterval(takeover.timer);
    takeover = null;
  }

  ipcMain.handle('live:set-display', async (event, raw: unknown): Promise<DriverOwnScreen> => {
    if (!trusted(event)) throw new Error('Untrusted sender');
    const r = (raw && typeof raw === 'object' ? raw : {}) as { mode?: unknown; pids?: unknown; apps?: unknown };
    const mode = r.mode === 'own' ? 'own' : 'here';
    const pids = Array.isArray(r.pids) ? r.pids.filter((p): p is number => Number.isInteger(p) && p > 0).slice(0, 16) : [];
    const apps = Array.isArray(r.apps) ? r.apps.filter((a): a is string => typeof a === 'string' && a.trim().length > 0).map((a) => a.trim().slice(0, 120)).slice(0, 16) : [];
    const out = await deps.ownScreen(mode, { pids, apps });
    deps.log.info(`[Live] display ${mode} → ${out.mode}${out.reason ? ` (${out.reason})` : ''}`);
    deps.broadcast('live:display-changed', out);
    return out;
  });

  ipcMain.handle('live:preview-arm', async (event, raw: unknown) => {
    if (!trusted(event)) throw new Error('Untrusted sender');
    const target = (raw && typeof raw === 'object' ? raw : {}) as { runId?: unknown };
    if (typeof target.runId === 'string') deps.log.info(`[Live] preview for run ${target.runId.slice(0, 64)}`);
    const found = await ownScreenSource();
    if (found.kind !== 'source') return { ok: false, reason: found.reason };
    armed.set(event.sender.id, Date.now() + PREVIEW_ARM_MS);
    return { ok: true, displayId: found.displayId };
  });

  // Esc twice inside Allternit's own windows (every OS). Never preventDefault:
  // the page still gets its Esc (close a menu, leave typing).
  app.on('web-contents-created', (_event, contents) => {
    contents.on('before-input-event', (_e, input) => {
      if (input.type !== 'keyDown' || input.key !== 'Escape' || input.isAutoRepeat) return;
      if (!escape.press() || !deps.agentsActive()) return;
      deps.log.info('[Live] Esc twice in an Allternit window: Stop all');
      localStopAt = Date.now();
      deps.broadcast('live:control', { kind: 'stopped', source: 'escape' } satisfies LiveControlEvent);
      void deps.stopAll();
    });
  });

  return {
    /** setDisplayMediaRequestHandler: true when this was an armed preview request (answered here). */
    answerPreview(requester: WebContents | undefined, videoRequested: boolean, callback: (streams: { video?: Electron.DesktopCapturerSource }) => void): boolean {
      if (!requester) return false;
      const until = armed.get(requester.id);
      if (until === undefined) return false;
      armed.delete(requester.id);
      if (until < Date.now() || !videoRequested) { callback({}); return true; }
      void ownScreenSource().then((found) => callback(found.kind === 'source' ? { video: found.source } : {}))
        .catch(() => callback({}));
      return true;
    },
    /** From computer-use-driver-manager `onControlChange`. */
    driverControlChanged(control: DriverControl | null, previous: DriverControl | null): void {
      const event = liveControlEvent(control, previous);
      if (!event) return;
      deps.broadcast('live:control', event);
      if (event.kind === 'you_have_control') void takeControlForPerson();
      else if (event.kind === 'resumed' || event.kind === 'stopped') endTakeover();
      // Esc twice seen by the driver's tap: it already halted this computer;
      // Stop all reaches every other run through the API.
      if (event.kind === 'stopped' && event.source === 'escape' && Date.now() - localStopAt > 3000) {
        deps.log.info('[Live] Esc twice (driver): Stop all');
        void deps.stopAll();
      }
    },
  };
}
