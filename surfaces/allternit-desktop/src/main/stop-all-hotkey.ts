/**
 * Stop all hotkey (Agents wall W9; PLAN D6, pick P6).
 *
 * Pressing the key, in this order:
 *   1. halts this computer's Allternit Driver over its own socket
 *      (computer-use-driver-manager `haltAll`). This leg never waits on the
 *      API, so it works with allternit-api hung and the network down;
 *   2. calls the local API `POST /api/v1/computer-agents/stop-all`
 *      `{reason, source: "hotkey"}` with a 2 s timeout. The API stops every
 *      run and tells cloud-api, which reaches the owner's other runtimes;
 *   3. when the API can't be reached, queues the call and retries it on the
 *      next API-up signal (`apiUp`) or every 10 s for 2 minutes.
 * A native notification says what happened.
 *
 * Default key: ⌃⌥⌘. on macOS, Ctrl+Alt+Shift+. on Windows and Linux. The
 * owner can change it (`breaker.hotkey` in the safety settings, read from
 * `GET /computer-agents/breaker` once the API is up). A key another app
 * holds is never taken: the status says so, and Settings → Computers →
 * Safety shows "Hotkey unavailable: taken by another app".
 *
 * Person input: the driver pauses itself when someone uses this computer
 * while an agent acts (B6). `driverControlChanged` forwards that to
 * `POST /computer-agents/breaker/pause {computer_id, source: "driver"}` and
 * resumes the driver once a person resumes that pause anywhere.
 *
 * Electron-free so the ordering can be unit tested: unified-main passes
 * globalShortcut, the driver manager, fetch and Notification in.
 */

import type { DriverControl, DriverControlState, DriverHaltResult } from './computer-use-driver-manager.js';

export const STOP_ALL_HOTKEY_MAC = 'Control+Alt+Command+.';
export const STOP_ALL_HOTKEY_OTHER = 'Control+Alt+Shift+.';
export const STOP_ALL_API_TIMEOUT_MS = 2000;
export const STOP_ALL_RETRY_EVERY_MS = 10_000;
export const STOP_ALL_RETRY_FOR_MS = 120_000;
/** How often a forwarded person pause is checked for a Resume. */
export const PERSON_PAUSE_CHECK_MS = 5000;
const REASON = 'Stop all hotkey';
const PERSON_REASON = 'Someone used this computer';

export function defaultStopAllAccelerator(platform: NodeJS.Platform): string {
  return platform === 'darwin' ? STOP_ALL_HOTKEY_MAC : STOP_ALL_HOTKEY_OTHER;
}

/**
 * The saved key (`breaker.hotkey`, an Electron accelerator) or the default.
 * Command exists only on a Mac, so a Command key saved there (the stored
 * default included) means the off-Mac default on Windows and Linux.
 */
export function stopAllAccelerator(saved: string | null | undefined, platform: NodeJS.Platform): string {
  const key = (saved ?? '').trim();
  if (!key) return defaultStopAllAccelerator(platform);
  if (platform !== 'darwin' && /(^|\+)(command|cmd)(\+|$)/i.test(key)) return STOP_ALL_HOTKEY_OTHER;
  return key;
}

/** Why the key is (or is not) live. Mirrored in the ai Safety settings. */
export type StopAllHotkeyReason = 'ok' | 'fallback' | 'taken' | 'invalid' | 'wayland' | 'off';

export interface StopAllHotkeyStatus {
  /** The key the owner picked (or the default), as an Electron accelerator. */
  accelerator: string;
  /** The key the OS gave us; null when none is registered. */
  active: string | null;
  reason: StopAllHotkeyReason;
  /** Plain words for Settings; null when the picked key is live. */
  message: string | null;
  /** A Stop all is waiting to reach Allternit (retried every 10 s for 2 min). */
  retrying: boolean;
  /** This computer's driver: `halted` after Stop all until Resume; `off` = no driver here. */
  localDriver: DriverControlState | 'off';
}

export type StopAllOutcome =
  | { api: 'ok'; stopped: number; driver: DriverHaltResult['result'] }
  | { api: 'queued' | 'refused'; driver: DriverHaltResult['result'] };

export interface StopAllHotkeyDeps {
  platform: NodeJS.Platform;
  /** XDG_SESSION_TYPE on Linux. */
  sessionType?: string;
  /** globalShortcut.register: false when another app holds the key; throws on a malformed one. */
  register: (accelerator: string, onPress: () => void) => boolean;
  unregister: (accelerator: string) => void;
  haltDriver: (reason: string) => Promise<DriverHaltResult>;
  resumeDriver: () => Promise<unknown>;
  fetch: (url: string, init: RequestInit) => Promise<Response>;
  /** The local allternit-api origin. */
  apiBase: () => string;
  /** Local auth + this device's headers (so `this-device` resolves to this computer). */
  authHeaders: () => Record<string, string>;
  notify: (title: string, body: string) => void;
  onStatus: (status: StopAllHotkeyStatus) => void;
  log: { info: (...args: unknown[]) => void; warn: (...args: unknown[]) => void };
}

export interface StopAllHotkey {
  /** Register the key (the default until settings are read). */
  start: () => StopAllHotkeyStatus;
  /** Release the key and drop any queued retry (app quit). */
  stop: () => void;
  /** What pressing the key does. Concurrent presses share one run. */
  stopAll: () => Promise<StopAllOutcome>;
  /** The local API answered health: send a queued Stop all now, and read the settings. */
  apiUp: () => Promise<void>;
  /** From computer-use-driver-manager `onControlChange`. */
  driverControlChanged: (control: DriverControl | null, previous: DriverControl | null) => void;
  /** Clear a halt or person pause on this computer's driver (a person pressed Resume). */
  resumeLocalDriver: () => Promise<StopAllHotkeyStatus>;
  status: () => StopAllHotkeyStatus;
}

type ApiResult<T> = { kind: 'ok'; body: T } | { kind: 'unreachable'; why: string } | { kind: 'refused'; status: number };

interface BreakerState {
  scopes?: Array<{ scope?: string; kind?: string }>;
  settings?: { hotkey?: string; pause_on_person_input?: boolean };
}

export function createStopAllHotkey(deps: StopAllHotkeyDeps): StopAllHotkey {
  const fallback = defaultStopAllAccelerator(deps.platform);
  const here = deps.platform === 'darwin' ? "this Mac's" : "this computer's";
  let picked = fallback;
  let active: string | null = null;
  let reason: StopAllHotkeyReason = 'off';
  let localDriver: StopAllHotkeyStatus['localDriver'] = 'off';
  let pauseOnPersonInput = true;

  let inFlight: Promise<StopAllOutcome> | null = null;
  let queuedSince: number | null = null;
  let retryTimer: ReturnType<typeof setInterval> | null = null;
  let retrying: Promise<void> | null = null;

  let personScope: string | null = null;
  let personTimer: ReturnType<typeof setInterval> | null = null;

  const status = (): StopAllHotkeyStatus => ({
    accelerator: picked,
    active,
    reason,
    message: messageFor(),
    retrying: queuedSince !== null,
    localDriver,
  });
  const emit = () => deps.onStatus(status());

  function messageFor(): string | null {
    switch (reason) {
      case 'ok':
        return null;
      case 'fallback':
        return `${picked} is taken by another app. Using ${active}.`;
      case 'taken':
        return 'Hotkey unavailable: taken by another app';
      case 'invalid':
        return `Hotkey unavailable: ${picked} is not a key combination this computer can use`;
      case 'wayland':
        return 'Hotkey unavailable: this Wayland desktop does not let apps set global shortcuts';
      default:
        return 'Hotkey off';
    }
  }

  const onPress = () => {
    void stopAll();
  };

  /** Try one key: 'ok', 'taken' or 'invalid'. */
  function tryRegister(accelerator: string): 'ok' | 'taken' | 'invalid' {
    try {
      return deps.register(accelerator, onPress) ? 'ok' : 'taken';
    } catch (error) {
      deps.log.warn(`[StopAll] ${accelerator} is not a valid accelerator:`, error);
      return 'invalid';
    }
  }

  function release(): void {
    if (active) {
      try {
        deps.unregister(active);
      } catch {
        // Already gone (unregisterAll at quit).
      }
    }
    active = null;
  }

  function apply(accelerator: string): void {
    release();
    picked = accelerator;
    const first = tryRegister(picked);
    if (first === 'ok') {
      active = picked;
      reason = 'ok';
    } else if (picked !== fallback && tryRegister(fallback) === 'ok') {
      active = fallback;
      reason = 'fallback';
    } else {
      reason = first === 'invalid' ? 'invalid' : deps.platform === 'linux' && deps.sessionType === 'wayland' ? 'wayland' : 'taken';
    }
    if (reason === 'ok') deps.log.info(`[StopAll] Registered Stop all hotkey: ${active}`);
    else deps.log.warn(`[StopAll] Stop all hotkey ${picked}: ${messageFor()}`);
    emit();
  }

  async function api<T>(method: 'GET' | 'POST', path: string, body?: unknown): Promise<ApiResult<T>> {
    const abort = new AbortController();
    const timer = setTimeout(() => abort.abort(), STOP_ALL_API_TIMEOUT_MS);
    try {
      const res = await deps.fetch(`${deps.apiBase()}${path}`, {
        method,
        headers: { ...deps.authHeaders(), ...(body === undefined ? {} : { 'content-type': 'application/json' }) },
        ...(body === undefined ? {} : { body: JSON.stringify(body) }),
        signal: abort.signal,
      });
      // A starting, crashed or restarting API (or the proxy in front of it).
      if (res.status >= 500) return { kind: 'unreachable', why: `HTTP ${res.status}` };
      if (!res.ok) return { kind: 'refused', status: res.status };
      return { kind: 'ok', body: (await res.json().catch(() => ({}))) as T };
    } catch (error) {
      return { kind: 'unreachable', why: abort.signal.aborted ? 'timeout' : error instanceof Error ? error.message : String(error) };
    } finally {
      clearTimeout(timer);
    }
  }

  const stopAllCall = () =>
    api<{ stopped?: number }>('POST', '/api/v1/computer-agents/stop-all', { reason: REASON, source: 'hotkey' });

  const stoppedText = (n: number) => `Stopped ${n} agent${n === 1 ? '' : 's'}`;

  async function run(): Promise<StopAllOutcome> {
    // 1. This computer first, over the driver's own socket.
    const halt = await deps.haltDriver(REASON);
    if (halt.result === 'halted') localDriver = halt.control.state;
    // 2. Every run, through the API.
    const res = await stopAllCall();
    if (res.kind === 'ok') {
      const stopped = Number(res.body.stopped ?? 0);
      cancelQueue();
      deps.notify('Stop all', stoppedText(stopped));
      deps.log.info(`[StopAll] ${stoppedText(stopped)} (driver: ${halt.result})`);
      emit();
      return { api: 'ok', stopped, driver: halt.result };
    }
    if (res.kind === 'refused') {
      deps.log.warn(`[StopAll] allternit-api refused Stop all (HTTP ${res.status}); driver: ${halt.result}`);
      deps.notify('Stop all', halt.result === 'halted'
        ? `Stopped ${here} agent. Allternit refused Stop all (error ${res.status}).`
        : `Allternit refused Stop all (error ${res.status}).`);
      emit();
      return { api: 'refused', driver: halt.result };
    }
    // 3. Unreachable: queue it.
    deps.log.warn(`[StopAll] allternit-api unreachable (${res.why}); driver: ${halt.result}; queued`);
    queue();
    deps.notify('Stop all', halt.result === 'failed'
      ? `Couldn't stop ${here} agent or reach Allternit; will retry.`
      : halt.result === 'halted'
        ? `Stopped ${here} agent. Couldn't reach Allternit; will retry.`
        : "Couldn't reach Allternit; will retry.");
    emit();
    return { api: 'queued', driver: halt.result };
  }

  function stopAll(): Promise<StopAllOutcome> {
    inFlight ??= run().finally(() => {
      inFlight = null;
    });
    return inFlight;
  }

  function queue(): void {
    // A second press while queued keeps the first deadline.
    queuedSince ??= Date.now();
    retryTimer ??= setInterval(() => void retry(), STOP_ALL_RETRY_EVERY_MS);
  }

  function cancelQueue(): void {
    queuedSince = null;
    if (retryTimer) clearInterval(retryTimer);
    retryTimer = null;
  }

  function retry(): Promise<void> {
    if (queuedSince === null) return Promise.resolve();
    retrying ??= (async () => {
      const res = await stopAllCall();
      if (queuedSince === null) return; // Cancelled while waiting.
      if (res.kind === 'ok') {
        const stopped = Number(res.body.stopped ?? 0);
        cancelQueue();
        deps.log.info(`[StopAll] queued Stop all reached Allternit: ${stoppedText(stopped)}`);
        deps.notify('Stop all', stoppedText(stopped));
      } else if (res.kind === 'refused') {
        cancelQueue();
        deps.log.warn(`[StopAll] queued Stop all refused (HTTP ${res.status})`);
        deps.notify('Stop all', `Allternit refused Stop all (error ${res.status}).`);
      } else if (Date.now() - queuedSince >= STOP_ALL_RETRY_FOR_MS) {
        cancelQueue();
        deps.log.warn('[StopAll] gave up: allternit-api unreachable for 2 minutes');
        deps.notify('Stop all', `Couldn't reach Allternit for 2 minutes. ${here[0].toUpperCase()}${here.slice(1)} agent stays stopped; stop other agents from the Agents wall.`);
      } else {
        return;
      }
      emit();
    })().finally(() => {
      retrying = null;
    });
    return retrying;
  }

  async function loadSettings(): Promise<void> {
    const res = await api<BreakerState>('GET', '/api/v1/computer-agents/breaker');
    if (res.kind !== 'ok') return;
    const settings = res.body.settings ?? {};
    pauseOnPersonInput = settings.pause_on_person_input !== false;
    const want = stopAllAccelerator(settings.hotkey, deps.platform);
    // `off` = stopped (quit): don't take the key back.
    if (reason !== 'off' && want !== picked) apply(want);
  }

  async function forwardPersonPause(): Promise<void> {
    if (!pauseOnPersonInput) {
      // The owner turned the pause off: let the driver go on.
      deps.log.info('[StopAll] person input pause is off in settings; resuming the driver');
      await deps.resumeDriver().catch((error) => deps.log.warn('[StopAll] driver resume failed:', error));
      return;
    }
    const res = await api<BreakerState>('POST', '/api/v1/computer-agents/breaker/pause', {
      computer_id: 'this-device',
      reason: PERSON_REASON,
      source: 'driver',
    });
    if (res.kind !== 'ok') {
      // The driver stays paused here; Resume on this computer clears it.
      deps.log.warn('[StopAll] could not record the person pause:', res.kind === 'refused' ? `HTTP ${res.status}` : res.why);
      return;
    }
    personScope = res.body.scopes?.find((s) => s.kind === 'computer')?.scope ?? null;
    if (personScope && !personTimer) personTimer = setInterval(() => void checkPersonResume(), PERSON_PAUSE_CHECK_MS);
  }

  function clearPersonWatch(): void {
    personScope = null;
    if (personTimer) clearInterval(personTimer);
    personTimer = null;
  }

  /** A person resumed the pause (here, on the web or a phone): let the driver go on too. */
  async function checkPersonResume(): Promise<void> {
    if (!personScope) return;
    const res = await api<BreakerState>('GET', '/api/v1/computer-agents/breaker');
    if (res.kind !== 'ok' || !personScope) return;
    const open = (res.body.scopes ?? []).some((s) => s.scope === personScope || s.kind === 'owner');
    if (open) return;
    clearPersonWatch();
    deps.log.info('[StopAll] person pause resumed; resuming the driver');
    await deps.resumeDriver().catch((error) => deps.log.warn('[StopAll] driver resume failed:', error));
  }

  function driverControlChanged(control: DriverControl | null, previous: DriverControl | null): void {
    localDriver = control?.state ?? 'off';
    if (control?.state === 'paused_for_person' && control.person?.since !== previous?.person?.since) {
      void forwardPersonPause();
    } else if (control?.state !== 'paused_for_person') {
      clearPersonWatch();
    }
    emit();
  }

  return {
    start: () => {
      apply(picked);
      return status();
    },
    stop: () => {
      release();
      reason = 'off';
      cancelQueue();
      clearPersonWatch();
    },
    stopAll,
    apiUp: async () => {
      if (queuedSince !== null) await retry();
      await loadSettings();
    },
    driverControlChanged,
    resumeLocalDriver: async () => {
      clearPersonWatch();
      await deps.resumeDriver();
      return status();
    },
    status,
  };
}
