/**
 * "This Mac" device access (contract sections 5 and 6): the D9 login item, the
 * permission request through the nested host, and the switch flow. macOS only;
 * every call is a no-op or `unavailable` elsewhere.
 */
import { app } from 'electron';
import { execFile } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import log from 'electron-log';
import { authManager } from './auth-manager.js';
import { URLS } from './config.js';
import { macHostCall, setAccess, type MacCapability } from './mac-host-client.js';

export const MAC_CAPABILITIES: readonly MacCapability[] = ['calendar', 'reminders', 'contacts', 'location'];
const LOGIN_ITEM_SERVICE = 'com.allternit.desktop.native';
const REQUEST_TIMEOUT_MS = 120_000;

export type PermissionStatus = 'granted' | 'denied' | 'restricted' | 'not_determined' | 'unavailable';
export interface PermissionResult {
  capability: MacCapability;
  status: PermissionStatus;
}
export interface TurnOnResult extends PermissionResult {
  enabled: boolean;
  needsSystemSettings?: boolean;
}

const isMac = (): boolean => process.platform === 'darwin';
const enabledSet = new Set<MacCapability>();

function hostAppPath(): string {
  // <App>.app/Contents/MacOS/<exe> -> <App>.app/Contents/Library/LoginItems/Allternit.app
  const contents = path.resolve(path.dirname(app.getPath('exe')), '..');
  return path.join(contents, 'Library', 'LoginItems', 'Allternit.app');
}

function loginItemOptions() {
  return { type: 'loginItemService', serviceName: LOGIN_ITEM_SERVICE } as const;
}

function setLoginItem(open: boolean): void {
  if (!isMac()) return;
  // `type`/`serviceName` are macOS 13+ options; cast keeps older typings compiling.
  (app.setLoginItemSettings as (s: unknown) => void)({ openAtLogin: open, ...loginItemOptions() });
}

export function loginItemStatus(): string {
  if (!isMac()) return 'unsupported';
  const s = (app.getLoginItemSettings as (o: unknown) => { status?: string; openAtLogin: boolean })(loginItemOptions());
  return s.status ?? (s.openAtLogin ? 'enabled' : 'not-registered');
}

/** Runs the host in request mode through LaunchServices and reads its one JSON line. */
export async function requestPermission(capability: MacCapability): Promise<PermissionResult> {
  const hostApp = hostAppPath();
  if (!isMac() || !fs.existsSync(hostApp)) return { capability, status: 'unavailable' };
  const out = path.join(os.tmpdir(), `allternit-host-request-${process.pid}-${Date.now()}.json`);
  try {
    await new Promise<void>((resolve, reject) => {
      // Exit code 1 (denied) and 2 (error) are reported through the JSON line, so a non-zero exit is not fatal here.
      execFile('open', ['-n', '-W', '--stdout', out, hostApp, '--args', '--request', capability], { timeout: REQUEST_TIMEOUT_MS }, (err) =>
        err && (err as NodeJS.ErrnoException).code === 'ETIMEDOUT' ? reject(err) : resolve(),
      );
    });
    const line = fs.readFileSync(out, 'utf8').split('\n').find((l) => l.trim().startsWith('{'));
    const parsed = line ? (JSON.parse(line) as Partial<PermissionResult>) : null;
    const status = parsed?.status;
    if (status === 'granted' || status === 'denied' || status === 'restricted' || status === 'not_determined') {
      return { capability, status };
    }
    return { capability, status: 'unavailable' };
  } catch {
    return { capability, status: 'unavailable' };
  } finally {
    fs.rmSync(out, { force: true });
  }
}

export async function turnOn(capability: MacCapability): Promise<TurnOnResult> {
  const result = await requestPermission(capability);
  if (result.status !== 'granted') {
    return { ...result, enabled: false, needsSystemSettings: result.status !== 'unavailable' };
  }
  setLoginItem(true);
  await setAccess(capability, true);
  enabledSet.add(capability);
  void reportToCloud();
  return { ...result, enabled: true };
}

export async function turnOff(capability: MacCapability): Promise<{ capability: MacCapability; enabled: false }> {
  await setAccess(capability, false);
  enabledSet.delete(capability);
  // Unregister only when the host itself confirms every switch is off: the in-memory
  // set is empty after a launch where the host was down, and must not decide alone.
  const now = await status();
  if (now.running && MAC_CAPABILITIES.every((c) => !now.access[c])) setLoginItem(false);
  void reportToCloud();
  return { capability, enabled: false };
}

export interface MacHostStatus {
  supported: boolean;
  loginItem: string;
  hostInstalled: boolean;
  running: boolean;
  access: Partial<Record<MacCapability, boolean>>;
}

export async function status(): Promise<MacHostStatus> {
  if (!isMac()) return { supported: false, loginItem: 'unsupported', hostInstalled: false, running: false, access: {} };
  const base = { supported: true, loginItem: loginItemStatus(), hostInstalled: fs.existsSync(hostAppPath()) };
  try {
    const d = (await macHostCall<{ detail?: { access?: Record<string, boolean> } }>('device.describe')) ?? {};
    const access = (d.detail?.access ?? {}) as Partial<Record<MacCapability, boolean>>;
    enabledSet.clear();
    for (const c of MAC_CAPABILITIES) if (access[c]) enabledSet.add(c);
    return { ...base, running: true, access };
  } catch {
    return { ...base, running: false, access: {} };
  }
}

// ---- Cloud report (contract section 6, cloud-api step 10) ----------------------------
// Other surfaces learn the Mac's switch states from cloud-api, and may only turn a
// switch OFF there; Desktop picks those narrowings up in the report response.

const REPORT_EVERY_MS = 60_000; // cloud marks a device online for 180 s after a report
let reportTimer: NodeJS.Timeout | null = null;
let reporting = false;

function cloudApiBaseUrl(): string {
  return (process.env.ALLTERNIT_CLOUD_API_URL || URLS.CLOUD_API).replace(/\/$/, '');
}

interface DescribeDetail {
  serial?: string;
  access?: Record<string, boolean>;
  capabilities?: Record<string, { available?: boolean; availability?: string }>;
}

/** Sends the Mac's capability map and applies any "turn off" queued from another surface. */
export async function reportToCloud(): Promise<void> {
  if (!isMac() || reporting) return;
  reporting = true;
  try {
    const token = (await authManager.getSession())?.accessToken;
    if (!token) return; // not paired: nothing to report
    let detail: DescribeDetail;
    try {
      detail = ((await macHostCall<{ detail?: DescribeDetail }>('device.describe')) ?? {}).detail ?? {};
    } catch {
      return; // host not running (no switch on yet): the device simply stays offline in the cloud
    }
    if (!detail.serial?.startsWith('mac:')) return;
    const capabilities: Record<string, { enabled: boolean; available: boolean; availability: string }> = {};
    for (const c of MAC_CAPABILITIES) {
      const cap = detail.capabilities?.[c];
      capabilities[c] = { enabled: detail.access?.[c] === true, available: cap?.available === true, availability: cap?.availability ?? 'unknown' };
    }
    const res = await fetch(`${cloudApiBaseUrl()}/api/v1/runtime-devices/me/device-capabilities`, {
      method: 'PUT',
      headers: { Authorization: `Bearer ${token}`, 'Content-Type': 'application/json', Accept: 'application/json' },
      body: JSON.stringify({ serial: detail.serial, name: 'This Mac', capabilities }),
      signal: AbortSignal.timeout(15_000),
    });
    if (!res.ok) {
      log.warn(`[MacHost] capability report refused: HTTP ${res.status}`);
      return;
    }
    const body = (await res.json().catch(() => ({}))) as { pendingNarrowings?: { capability?: string; enabled?: boolean }[] };
    for (const n of body.pendingNarrowings ?? []) {
      // Only narrowing is ever applied from the cloud; widening happens on this Mac only (D7).
      if (n.enabled === false && MAC_CAPABILITIES.includes(n.capability as MacCapability)) {
        await turnOffQuietly(n.capability as MacCapability);
      }
    }
  } catch (error) {
    log.warn('[MacHost] capability report failed:', error instanceof Error ? error.message : String(error));
  } finally {
    reporting = false;
  }
}

/** turnOff without the trailing report (the report loop that called it already reported). */
async function turnOffQuietly(capability: MacCapability): Promise<void> {
  await setAccess(capability, false);
  enabledSet.delete(capability);
  const now = await status();
  if (now.running && MAC_CAPABILITIES.every((c) => !now.access[c])) setLoginItem(false);
}

/** Starts the report loop (macOS only). Safe to call more than once. */
export function startMacHostReporting(): void {
  if (!isMac() || reportTimer) return;
  reportTimer = setInterval(() => void reportToCloud(), REPORT_EVERY_MS);
  reportTimer.unref?.();
  void app.whenReady().then(() => reportToCloud());
}

type Guarded = (channel: string, fn: (event: unknown, ...args: any[]) => unknown) => void;
const asCapability = (v: unknown): MacCapability => {
  if (!MAC_CAPABILITIES.includes(v as MacCapability)) throw new Error('invalid_args');
  return v as MacCapability;
};

/** IPC for Settings > Device Access > This Mac (UI is built in a later step). */
export function registerMacHostIpc(handle: Guarded): void {
  startMacHostReporting();
  handle('macHost:status', () => status());
  handle('macHost:turnOn', (_e, capability: unknown) => turnOn(asCapability(capability)));
  handle('macHost:turnOff', (_e, capability: unknown) => turnOff(asCapability(capability)));
}
