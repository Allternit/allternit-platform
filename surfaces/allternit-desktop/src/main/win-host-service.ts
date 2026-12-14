/**
 * "This PC" device access (native-mac step 17; contract sections 5, 6 and 8 on
 * Windows): the sparse identity package, the permission request through the
 * host, the switches, the login item and the cloud report. Windows only;
 * every call is a no-op or `unavailable` elsewhere.
 *
 * The host (native/device-win) owns the switches; Desktop changes them only
 * through `device.access.set` with principal runtime:desktop. A switch is
 * widened only here, on the PC itself.
 */
import { app } from 'electron';
import { execFile, spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import log from 'electron-log';
import { authManager } from './auth-manager.js';
import { URLS } from './config.js';
import { readWinHostState, WIN_CAPABILITIES, winHostCall, winHostDisconnect, type WinCapability } from './win-host-client.js';

const HOST_EXE = 'AllternitDeviceHost.exe';
const HOST_MSIX = 'AllternitDeviceHost.msix';
const LOGIN_ITEM_NAME = 'AllternitDeviceHost';
const DESKTOP_PRINCIPAL = 'runtime:desktop';
const REQUEST_TIMEOUT_MS = 120_000;
const REGISTER_TIMEOUT_MS = 60_000;

export type WinPermissionStatus = 'granted' | 'denied' | 'restricted' | 'not_determined' | 'unavailable';
export interface WinTurnOnResult {
  capability: WinCapability;
  status: WinPermissionStatus;
  enabled: boolean;
  needsSystemSettings?: boolean;
  /** Why it could not start: the build has no signed identity package, or Windows refused to register it. */
  reason?: 'host_missing' | 'identity_package_missing' | 'identity_package_refused';
}

const isWin = (): boolean => process.platform === 'win32';

function hostDir(): string {
  return app.isPackaged ? path.join(process.resourcesPath ?? '', 'device-win') : path.join(app.getAppPath(), 'resources', 'device-win');
}
const hostExe = (): string => path.join(hostDir(), HOST_EXE);
const hostMsix = (): string => path.join(hostDir(), HOST_MSIX);

/** Runs the host in a one-shot mode and parses the last JSON line it prints. */
function runHost(args: string[], timeout: number): Promise<Record<string, unknown> | null> {
  return new Promise((resolve) => {
    execFile(hostExe(), args, { timeout, windowsHide: true }, (_err, stdout) => {
      const line = String(stdout ?? '')
        .split(/\r?\n/)
        .reverse()
        .find((l) => l.trim().startsWith('{'));
      try {
        resolve(line ? (JSON.parse(line) as Record<string, unknown>) : null);
      } catch {
        resolve(null);
      }
    });
  });
}

function setLoginItem(open: boolean): void {
  if (!isWin()) return;
  // `name` keeps this entry apart from Desktop's own login item (Windows Run key value name).
  (app.setLoginItemSettings as (s: unknown) => void)({ openAtLogin: open, path: hostExe(), args: ['--serve'], name: LOGIN_ITEM_NAME });
}

interface Describe {
  detail?: { serial?: string; packaged?: boolean; access?: Record<string, boolean>; capabilities?: Record<string, { available?: boolean; availability?: string }> };
}

async function describe(): Promise<Describe | null> {
  try {
    return (await winHostCall<Describe>('device.describe')) ?? {};
  } catch {
    return null;
  }
}

function startHost(): void {
  const child = spawn(hostExe(), ['--serve'], { detached: true, stdio: 'ignore', windowsHide: true });
  child.on('error', (error) => log.warn('[WinHost] host did not start:', error.message));
  child.unref();
}

/** Registers the identity package, then makes sure the running host has identity (a process started before registration does not). */
async function ensureHostWithIdentity(): Promise<WinTurnOnResult['reason'] | null> {
  if (!fs.existsSync(hostExe())) return 'host_missing';
  if (!fs.existsSync(hostMsix())) return 'identity_package_missing';
  const reg = await runHost(['--register', hostMsix()], REGISTER_TIMEOUT_MS);
  if (reg?.registered !== true) {
    log.warn('[WinHost] identity package not registered:', JSON.stringify(reg));
    return 'identity_package_refused';
  }
  let d = await describe();
  if (d && d.detail?.packaged !== true) {
    await winHostCall('device.host.quit', { principal: DESKTOP_PRINCIPAL }).catch(() => undefined);
    winHostDisconnect();
    await new Promise((r) => setTimeout(r, 750));
    d = null;
  }
  if (!d) startHost();
  return null;
}

export async function turnOn(capability: WinCapability): Promise<WinTurnOnResult> {
  if (!isWin()) return { capability, status: 'unavailable', enabled: false };
  const reason = await ensureHostWithIdentity();
  if (reason) return { capability, status: 'unavailable', enabled: false, reason };
  const r = await runHost(['--request', capability], REQUEST_TIMEOUT_MS);
  const status = (['granted', 'denied', 'restricted', 'not_determined'].includes(String(r?.status)) ? r?.status : 'unavailable') as WinPermissionStatus;
  if (status !== 'granted') return { capability, status, enabled: false, needsSystemSettings: status === 'denied' || status === 'restricted' };
  await winHostCall('device.access.set', { capability, enabled: true, principal: DESKTOP_PRINCIPAL });
  setLoginItem(true);
  void reportToCloud();
  return { capability, status, enabled: true };
}

export async function turnOff(capability: WinCapability): Promise<{ capability: WinCapability; enabled: false }> {
  await turnOffQuietly(capability);
  void reportToCloud();
  return { capability, enabled: false };
}

async function turnOffQuietly(capability: WinCapability): Promise<void> {
  await winHostCall('device.access.set', { capability, enabled: false, principal: DESKTOP_PRINCIPAL });
  const now = await status();
  // Every switch off (as the host itself reports): no login item.
  if (now.running && WIN_CAPABILITIES.every((c) => !now.access[c])) setLoginItem(false);
}

export interface WinHostStatus {
  supported: boolean;
  hostInstalled: boolean;
  /** The build carries the signed identity package (Calendar and Contacts need it). */
  identityPackage: boolean;
  running: boolean;
  /** The running host has package identity. */
  packaged: boolean;
  access: Partial<Record<WinCapability, boolean>>;
}

export async function status(): Promise<WinHostStatus> {
  if (!isWin()) return { supported: false, hostInstalled: false, identityPackage: false, running: false, packaged: false, access: {} };
  const base = { supported: true, hostInstalled: fs.existsSync(hostExe()), identityPackage: fs.existsSync(hostMsix()) };
  const d = await describe();
  if (!d) return { ...base, running: false, packaged: false, access: {} };
  return { ...base, running: true, packaged: d.detail?.packaged === true, access: (d.detail?.access ?? {}) as Partial<Record<WinCapability, boolean>> };
}

/** At launch: start the host when a switch was left on (the login item may be off, e.g. after an update). */
function startIfSwitchedOn(): void {
  const access = readWinHostState()?.access ?? {};
  if (WIN_CAPABILITIES.some((c) => access[c]) && fs.existsSync(hostExe())) {
    void describe().then((d) => {
      if (!d) startHost();
    });
  }
}

// ---- Cloud report (contract section 6, same endpoint as the Mac) -------------------------

const REPORT_EVERY_MS = 60_000;
let reportTimer: NodeJS.Timeout | null = null;
let reporting = false;

const cloudApiBaseUrl = (): string => (process.env.ALLTERNIT_CLOUD_API_URL || URLS.CLOUD_API).replace(/\/$/, '');

/** Sends this PC's capability map and applies any "turn off" queued from another surface. */
export async function reportToCloud(): Promise<void> {
  if (!isWin() || reporting) return;
  reporting = true;
  try {
    const token = (await authManager.getSession())?.accessToken;
    if (!token) return;
    const detail = (await describe())?.detail;
    if (!detail?.serial?.startsWith('win:')) return;
    const capabilities: Record<string, { enabled: boolean; available: boolean; availability: string }> = {
      // Windows has no Reminders store: reported so other surfaces show it as not on this device.
      reminders: { enabled: false, available: false, availability: 'unsupported_os' },
    };
    for (const c of WIN_CAPABILITIES) {
      const cap = detail.capabilities?.[c];
      capabilities[c] = { enabled: detail.access?.[c] === true, available: cap?.available === true, availability: cap?.availability ?? 'unknown' };
    }
    const res = await fetch(`${cloudApiBaseUrl()}/api/v1/runtime-devices/me/device-capabilities`, {
      method: 'PUT',
      headers: { Authorization: `Bearer ${token}`, 'Content-Type': 'application/json', Accept: 'application/json' },
      body: JSON.stringify({ serial: detail.serial, name: 'This PC', platform: 'windows', capabilities }),
      signal: AbortSignal.timeout(15_000),
    });
    if (!res.ok) {
      log.warn(`[WinHost] capability report refused: HTTP ${res.status}`);
      return;
    }
    const body = (await res.json().catch(() => ({}))) as { pendingNarrowings?: { capability?: string; enabled?: boolean }[] };
    for (const n of body.pendingNarrowings ?? []) {
      // Only narrowing is applied from the cloud; widening happens on this PC only.
      if (n.enabled === false && WIN_CAPABILITIES.includes(n.capability as WinCapability)) await turnOffQuietly(n.capability as WinCapability);
    }
  } catch (error) {
    log.warn('[WinHost] capability report failed:', error instanceof Error ? error.message : String(error));
  } finally {
    reporting = false;
  }
}

export function startWinHostReporting(): void {
  if (!isWin() || reportTimer) return;
  reportTimer = setInterval(() => void reportToCloud(), REPORT_EVERY_MS);
  reportTimer.unref?.();
  void app.whenReady().then(() => {
    startIfSwitchedOn();
    return reportToCloud();
  });
}

type Guarded = (channel: string, fn: (event: unknown, ...args: any[]) => unknown) => void;
const asCapability = (v: unknown): WinCapability => {
  if (!WIN_CAPABILITIES.includes(v as WinCapability)) throw new Error('invalid_args');
  return v as WinCapability;
};

/** IPC for Settings > Device Access > This PC (preload `winHost`, same shape as `macHost`). */
export function registerWinHostIpc(handle: Guarded): void {
  startWinHostReporting();
  handle('winHost:status', () => status());
  handle('winHost:turnOn', (_e, capability: unknown) => turnOn(asCapability(capability)));
  handle('winHost:turnOff', (_e, capability: unknown) => turnOff(asCapability(capability)));
}
