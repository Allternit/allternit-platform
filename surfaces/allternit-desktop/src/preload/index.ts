import type { HostDeleteBinding } from '../shared/host-delete-binding.js';
/**
 * Allternit Desktop — Preload Script
 *
 * Exposes safe, structured APIs to the renderer via contextBridge.
 * The renderer (https://platform.allternit.com or local backend /platform)
 * accesses these as `window.allternit.*`.
 */

import { contextBridge, ipcRenderer, IpcRendererEvent } from 'electron';

// Same-origin gateway (local allternit-api). Main injects the paired device
// token and the local API introspects it against cloudApiUrl.
try {
  const info = ipcRenderer.sendSync('app:get-platform-url');
  const platformUrl =
    info && typeof info === 'object' ? info.platformUrl : info;
  if (typeof platformUrl === 'string' && platformUrl) {
    (window as any).__ALLTERNIT_GATEWAY_URL__ = platformUrl;
  }
  if (info && typeof info === 'object' && typeof info.gatewayUrl === 'string') {
    (window as any).__ALLTERNIT_CLOUD_API_URL__ = info.gatewayUrl;
  }
} catch (e) {
  console.warn('[preload] Could not set __ALLTERNIT_GATEWAY_URL__:', e);
}

// ─── SDK / Backend URL ────────────────────────────────────────────────────────

const sdkAPI = {
  /** Resolves the active backend URL so the renderer can init its API client. */
  getBackendUrl: (): Promise<string> => ipcRenderer.invoke('sdk:get-backend-url'),
};

// ─── Connection / Backend mode ────────────────────────────────────────────────

const connectionAPI = {
  /** Checks the active engine, or `target.remoteUrl` before it is saved (Connect page). */
  test: (target?: { remoteUrl?: string }): Promise<{ mode: string; url: string; status: string; latencyMs?: number; lastError?: string }> =>
    ipcRenderer.invoke('connection:test', target),
  getBackend: (): Promise<{ mode: 'bundled' | 'remote' | 'development'; url: string }> =>
    ipcRenderer.invoke('connection:get-backend'),
  /** `restart: true` relaunches the app after saving (Connect page "Save and restart"). */
  setBackend: (config: { mode: 'bundled' | 'remote'; remoteUrl?: string; restart?: boolean }): Promise<void> =>
    ipcRenderer.invoke('connection:set-backend', config),
  onStateChange: (callback: (state: unknown) => void): (() => void) => {
    const handler = (_: IpcRendererEvent, state: unknown) => callback(state);
    ipcRenderer.on('connection:state', handler);
    return () => ipcRenderer.off('connection:state', handler);
  },
};

// ─── Backend / Sidecar lifecycle ──────────────────────────────────────────────

const backendAPI = {
  getStatus: (): Promise<{ installed: boolean; running: boolean; version?: string; url: string }> =>
    ipcRenderer.invoke('backend:get-status'),
  restart: (): Promise<string> => ipcRenderer.invoke('backend:restart'),
  /** Legacy sidecar controls (API server subprocess) */
  sidecar: {
    start: (): Promise<boolean> => ipcRenderer.invoke('sidecar:start'),
    stop: (): Promise<boolean> => ipcRenderer.invoke('sidecar:stop'),
    restart: (): Promise<boolean> => ipcRenderer.invoke('sidecar:restart'),
    getStatus: (): Promise<'stopped' | 'starting' | 'running' | 'error' | 'crashed'> =>
      ipcRenderer.invoke('sidecar:get-status'),
    getApiUrl: (): Promise<string | undefined> => ipcRenderer.invoke('sidecar:get-api-url'),
    onStatusChanged: (handler: (status: string) => void): (() => void) => {
      const listener = (_: IpcRendererEvent, s: string) => handler(s);
      ipcRenderer.on('sidecar:status-changed', listener);
      return () => ipcRenderer.removeListener('sidecar:status-changed', listener);
    },
  },
  onDownloadProgress: (handler: (progress: { stage: string; percent: number }) => void): (() => void) => {
    const listener = (_: IpcRendererEvent, p: { stage: string; percent: number }) => handler(p);
    ipcRenderer.on('backend:download-progress', listener);
    return () => ipcRenderer.removeListener('backend:download-progress', listener);
  },
};

// ─── Engine status (consumer-packaged Cowork P1) ─────────────────────────────
// One aggregate green/yellow/red indicator over the four managed engines.
// Present only in the packaged desktop bridge; absent in browser/cloud.

export interface EngineComponentStatus {
  status: 'pending' | 'up' | 'down';
  detail: string;
}

export interface EnginesStatus {
  api: EngineComponentStatus;
  gizzi: EngineComponentStatus;
  fabricWorker: EngineComponentStatus;
  office: EngineComponentStatus;
}

const enginesAPI = {
  getStatus: (): Promise<EnginesStatus> => ipcRenderer.invoke('engines:get-status'),
  onStatusChange: (handler: (status: EnginesStatus) => void): (() => void) => {
    const listener = (_: IpcRendererEvent, s: EnginesStatus) => handler(s);
    ipcRenderer.on('engines:status', listener);
    return () => ipcRenderer.removeListener('engines:status', listener);
  },
};

// ─── System One (S1) + Laya ───────────────────────────────────────────────────
// Settings → Models & tiers reads install state from here (Q28/Q29).

export interface SystemOneStatus {
  layaSupported: boolean;
  systemOne: { available: boolean; running: boolean; url: string };
  laya: {
    installed: boolean;
    installing: boolean;
    running: boolean;
    url: string;
    version: string;
    checkpoint: { source: 'pinned' | 'revision' | 'path'; revision?: string; path?: string };
    needsUv: boolean;
    uvHint?: string;
    installDir: string;
  };
  backend: 'laya_bundled' | 'system_one_local';
  apiBackend?: 'laya_bundled' | 'system_one_local' | 'auto';
  shadowDir: string | null;
  shadowState: boolean;
  liveMode: boolean;
  embed: { running: boolean; url: string };
  error?: string;
}

export interface SystemOneProgress {
  stage: 'starting' | 'installing' | 'ready' | 'error' | 'cancelled' | 'needs-uv';
  message: string;
}

const systemOneAPI = {
  getStatus: (): Promise<SystemOneStatus> => ipcRenderer.invoke('system-one:get-status'),
  install: (): Promise<void> => ipcRenderer.invoke('system-one:install'),
  cancelInstall: (): Promise<boolean> => ipcRenderer.invoke('system-one:cancel-install'),
  repair: (): Promise<void> => ipcRenderer.invoke('system-one:repair'),
  remove: (): Promise<void> => ipcRenderer.invoke('system-one:remove'),
  start: (): Promise<void> => ipcRenderer.invoke('system-one:start'),
  stop: (): Promise<boolean> => ipcRenderer.invoke('system-one:stop'),
  setCheckpoint: (checkpoint: { revision?: string; path?: string } | null): Promise<SystemOneStatus['laya']['checkpoint']> =>
    ipcRenderer.invoke('system-one:set-checkpoint', checkpoint),
  setShadowState: (enabled: boolean): Promise<boolean> => ipcRenderer.invoke('system-one:set-shadow-state', enabled),
  setLiveMode: (enabled: boolean): Promise<boolean> => ipcRenderer.invoke('system-one:set-live-mode', enabled),
  onProgress: (handler: (progress: SystemOneProgress) => void): (() => void) => {
    const listener = (_: IpcRendererEvent, p: SystemOneProgress) => handler(p);
    ipcRenderer.on('system-one:progress', listener);
    return () => ipcRenderer.removeListener('system-one:progress', listener);
  },
};

// ─── VM Setup (onboarding wizard) ─────────────────────────────────────────────

type DownloadProgress = {
  stage: 'downloading' | 'verifying' | 'extracting' | 'complete';
  fileName: string;
  bytesDownloaded: number;
  totalBytes: number;
  speed: number;
  eta: number;
};

type InitProgress = {
  stage: 'verifying' | 'booting' | 'connecting' | 'ready';
  message: string;
  progress: number;
};

const vmAPI = {
  checkConnectivity: (): Promise<{ internet: boolean; github: boolean; allternitServices: boolean }> =>
    ipcRenderer.invoke('vm-setup:check-connectivity'),

  downloadImages: (onProgress: (p: DownloadProgress) => void): Promise<boolean> => {
    const listener = (_: IpcRendererEvent, p: unknown) => onProgress(p as DownloadProgress);
    ipcRenderer.on('vm-setup:download-progress', listener);
    return ipcRenderer.invoke('vm-setup:download-images').finally(() => {
      ipcRenderer.removeListener('vm-setup:download-progress', listener);
    });
  },

  initializeVm: (onProgress: (p: InitProgress) => void): Promise<boolean> => {
    const listener = (_: IpcRendererEvent, p: unknown) => onProgress(p as InitProgress);
    ipcRenderer.on('vm-setup:init-progress', listener);
    return ipcRenderer.invoke('vm-setup:initialize-vm').finally(() => {
      ipcRenderer.removeListener('vm-setup:init-progress', listener);
    });
  },

  checkImagesExist: (): Promise<boolean> => ipcRenderer.invoke('vm-setup:check-images-exist'),
  getStatus: (): Promise<'stopped' | 'starting' | 'running' | 'error'> =>
    ipcRenderer.invoke('vm-setup:get-vm-status'),
};

// ─── Window controls ──────────────────────────────────────────────────────────

type WindowBounds = { x: number; y: number; width: number; height: number };
type WindowState = {
  maximized: boolean;
  minimized: boolean;
  fullscreen: boolean;
  focused: boolean;
  bounds: WindowBounds;
};

/** Full-screen slice of window.allternit.window (D2-14a). allternit-ai types it in src/lib/globals.d.ts (D2-14c). */
export interface WindowFullScreenBridge {
  /** Resolves with the state after the call; false when the caller is not the main app window. */
  setFullScreen(on: boolean): Promise<boolean>;
  isFullScreen(): Promise<boolean>;
  /** Fires on enter and leave (including leaving with Esc or the green button). Returns unsubscribe. */
  onFullScreenChange(callback: (fullscreen: boolean) => void): () => void;
}

const windowAPI = {
  // D2-14a: native full screen for the app window (Desktop lock, ACI). Main accepts these
  // from the main app window's main frame only. Renderer type: WindowFullScreenBridge below.
  setFullScreen: (on: boolean): Promise<boolean> => ipcRenderer.invoke('window:set-full-screen', on === true),
  isFullScreen: (): Promise<boolean> => ipcRenderer.invoke('window:is-full-screen'),
  onFullScreenChange: (callback: (fullscreen: boolean) => void): (() => void) => {
    const enter = () => callback(true);
    const leave = () => callback(false);
    ipcRenderer.on('window:event:enter-full-screen', enter);
    ipcRenderer.on('window:event:leave-full-screen', leave);
    return () => {
      ipcRenderer.removeListener('window:event:enter-full-screen', enter);
      ipcRenderer.removeListener('window:event:leave-full-screen', leave);
    };
  },
  getState: (): Promise<WindowState> => ipcRenderer.invoke('window:get-state'),
  /** This window's number, tint slot and the open-window count (null outside a main window). */
  getIdentity: (): Promise<{ number: number; tintIndex: number; count: number } | null> =>
    ipcRenderer.invoke('window:get-identity'),
  onEvent: (event: string, handler: (payload: unknown) => void): (() => void) => {
    const listener = (_: IpcRendererEvent, payload: unknown) => handler(payload);
    ipcRenderer.on(`window:event:${event}`, listener);
    return () => ipcRenderer.removeListener(`window:event:${event}`, listener);
  },
};

// ─── Store ────────────────────────────────────────────────────────────────────

const storeAPI = {
  get: <T>(key: string): Promise<T> => ipcRenderer.invoke('store:get', key) as Promise<T>,
  set: <T>(key: string, value: T): Promise<void> => ipcRenderer.invoke('store:set', key, value),
};

// ─── App info ─────────────────────────────────────────────────────────────────

export type UpdateStatus =
  | { state: 'checking' }
  | { state: 'available' }
  | { state: 'up-to-date' }
  | { state: 'downloaded'; version?: string; releaseNotes?: string; updateURL?: string }
  | { state: 'error'; message: string };

const appAPI = {
  /** This build lets first-party pages read a rough location (Settings → Privacy → Location). */
  geolocation: true,
  getInfo: (): Promise<{
    version: string;
    platform: string;
    isPackaged: boolean;
    manifest: unknown;
    buildInfo?: {
      version?: string;
      buildVersion?: string;
      buildSuffix?: string;
      builtAt?: string;
    } | null;
  }> => ipcRenderer.invoke('app:get-info'),
  isFirstLaunch: (): Promise<boolean> => ipcRenderer.invoke('app:is-first-launch'),
  completeOnboarding: (): Promise<boolean> => ipcRenderer.invoke('app:complete-onboarding'),
  checkForUpdates: (): Promise<{ ok: boolean; reason?: string; message?: string }> =>
    ipcRenderer.invoke('app:check-for-updates'),
  installUpdate: (): Promise<void> => ipcRenderer.invoke('app:install-update'),
  onUpdateStatus: (handler: (status: UpdateStatus) => void): (() => void) => {
    const listener = (_: IpcRendererEvent, status: UpdateStatus) => handler(status);
    ipcRenderer.on('app:update-status', listener);
    return () => ipcRenderer.removeListener('app:update-status', listener);
  },
  /** Record this computer as a trusted Cowork device (main holds the API secret). */
  registerDevice: (): Promise<boolean> => ipcRenderer.invoke('device:register'),
  /** This computer in Settings → Cowork devices (stable id, host name, OS). */
  deviceInfo: ipcRenderer.sendSync('device:info') as {
    id: string;
    name: string;
    platform: string;
    kind: 'desktop';
  } | null,
};

// ─── Links ──────────────────────────────────────────────────────────────────
// Settings → Cowork "Open links in the built-in browser": the renderer mirrors
// the saved preference to main, and main hands external links back here
// instead of the system browser while it's on.

const linksAPI = {
  setOpenInApp: (enabled: boolean): Promise<void> => ipcRenderer.invoke('links:set-open-in-app', enabled),
  onOpenInApp: (callback: (url: string) => void): (() => void) => {
    const listener = (_: IpcRendererEvent, url: string) => callback(url);
    ipcRenderer.on('links:open-in-app', listener);
    return () => ipcRenderer.removeListener('links:open-in-app', listener);
  },
};

// ─── Auth ─────────────────────────────────────────────────────────────────────

const authAPI = {
  startLogin: async (): Promise<void> => {
    ipcRenderer.send('auth:start-login');
  },
  getSession: (): Promise<null | {
    userId: string;
    userEmail: string;
    expiresAt: number;
    runtimeId: string;
    organizationId?: string;
    capabilities: string[];
  }> => ipcRenderer.invoke('auth:get-session'),
  listAccounts: (): Promise<Array<{
    userId: string;
    userEmail: string;
    clientId: string;
    lastSignedInAt: string;
    lastSeenAt: string;
    current: boolean;
    backend?: {
      mode: 'bundled' | 'remote' | 'development';
      remoteUrl?: string;
    };
  }>> => ipcRenderer.invoke('auth:list-accounts'),
  forgetAccount: (userId: string): Promise<void> =>
    ipcRenderer.invoke('auth:forget-account', userId),
  signOut: (nextAccountId?: string): Promise<void> => ipcRenderer.invoke('auth:sign-out', nextAccountId),
  hardSignOut: (): Promise<void> => ipcRenderer.invoke('auth:sign-out'),
  /** Clerk JWT for cloud calls; `maxWaitMs` (capped at 25 s) waits out one refresh when there is none yet. */
  getClerkToken: (options?: { maxWaitMs?: number }): Promise<string | null> =>
    ipcRenderer.invoke('auth:get-clerk-token', options),
  /**
   * Cloud (Clerk) sign-in state, read by allternit-ai `cloudSessionState()`:
   * 'signed_in' | 'renewing' (paired, a refresh is pending) | 'reconnect'
   * (refresh keeps failing: call reconnectCloud) | 'signed_out' (not paired).
   */
  getCloudState: (): Promise<'signed_in' | 'renewing' | 'reconnect' | 'signed_out'> =>
    ipcRenderer.invoke('auth:get-cloud-state'),
  /** Fires with the new state whenever it changes. */
  onCloudStateChanged: (
    handler: (state: 'signed_in' | 'renewing' | 'reconnect' | 'signed_out') => void,
  ): (() => void) => {
    const listener = (_: IpcRendererEvent, state: 'signed_in' | 'renewing' | 'reconnect' | 'signed_out') => handler(state);
    ipcRenderer.on('auth:cloud-state-changed', listener);
    return () => ipcRenderer.removeListener('auth:cloud-state-changed', listener);
  },
  /** Sign in to the cloud again (same account) when the Clerk session has ended. */
  reconnectCloud: (): Promise<{ ok: true } | { ok: false; error: string }> => ipcRenderer.invoke('auth:reconnect-cloud'),
  onSessionUpdated: (handler: (session: { userId: string; userEmail: string }) => void): (() => void) => {
    const listener = (_: IpcRendererEvent, session: { userId: string; userEmail: string }) => handler(session);
    ipcRenderer.on('auth:session-updated', listener);
    return () => ipcRenderer.removeListener('auth:session-updated', listener);
  },
};

// ─── Device Pairing ───────────────────────────────────────────────────────────
// Approving `gizzi pair` codes in-app. Electron main holds the runtime device
// credential and brokers these calls to the Allternit Cloud API.

export type PairingInfo = {
  pairingId: string;
  userCode: string;
  name: string;
  runtimeType: string;
  hostname?: string;
  platform?: string;
  publicKeyFingerprint: string;
  capabilities: string[];
  status: string;
  expiresAt: string;
};

export type RuntimeDevice = {
  id: string;
  name: string;
  runtimeType: string;
  hostname?: string;
  platform?: string;
  version?: string;
  capabilities: string[];
  publicKeyFingerprint: string;
  status: string;
  lastSeenAt?: string;
  createdAt: string;
  credentialExpiresAt: string;
};

const devicePairingAPI = {
  lookup: (code: string): Promise<PairingInfo> => ipcRenderer.invoke('device-pairing:lookup', code),
  approve: (code: string): Promise<{ status: string; pairingId?: string; runtimeName?: string }> =>
    ipcRenderer.invoke('device-pairing:approve', code),
  deny: (code: string): Promise<{ status: string }> => ipcRenderer.invoke('device-pairing:deny', code),
  listDevices: (): Promise<RuntimeDevice[]> => ipcRenderer.invoke('device-pairing:list'),
};

// ─── Mesh (Allternit tailnet client) ──────────────────────────────────────────
// Reaching gizzi instances registered with 100.x mesh URLs. Electron main
// enrolls against the cloud API with the runtime device credential and runs
// mesh-node sidecars; the renderer only ever sees loopback URLs.

export type MeshState = 'stopped' | 'starting' | 'running' | 'error';

export type MeshStatus = {
  state: MeshState;
  meshIp?: string;
  error?: string;
  proxies: Array<{ target: string; url: string }>;
};

const meshAPI = {
  start: (): Promise<MeshStatus> => ipcRenderer.invoke('mesh:start'),
  stop: (): Promise<MeshStatus> => ipcRenderer.invoke('mesh:stop'),
  status: (): Promise<MeshStatus> => ipcRenderer.invoke('mesh:status'),
  proxyFor: (instanceUrl: string): Promise<string> => ipcRenderer.invoke('mesh:proxy-for', instanceUrl),
};

// ─── Files drive (macOS Finder locations) ─────────────────────────────────────
// Electron main keeps one File Provider location per computer in the Finder
// sidebar (files-drive-manager.ts). The first-run checklist (design 3A) reads
// this: status, the File Providers switch in System Settings, Show in Finder.

export type FilesDriveStatus = {
  availability: 'unsupported' | 'missing' | 'available';
  signedIn: boolean;
  flag: boolean | null;
  computers: Array<{ id: string; name: string; enabled: boolean }>;
  needsProviderSwitch: boolean;
  syncing: boolean;
  lastSyncAt?: string;
  error?: string;
};

const filesDriveAPI = {
  status: (): Promise<FilesDriveStatus> => ipcRenderer.invoke('files-drive:status'),
  sync: (): Promise<FilesDriveStatus> => ipcRenderer.invoke('files-drive:sync'),
  /** Checks for the System Settings switch every few seconds for 10 minutes. */
  watch: (): Promise<FilesDriveStatus> => ipcRenderer.invoke('files-drive:watch'),
  openProviderSettings: (): Promise<{ opened: boolean }> => ipcRenderer.invoke('files-drive:open-settings'),
  showInFinder: (computerId: string): Promise<{ opened: boolean; error?: string }> =>
    ipcRenderer.invoke('files-drive:show-in-finder', computerId),
  onChange: (callback: (status: FilesDriveStatus) => void): (() => void) => {
    const listener = (_event: IpcRendererEvent, status: FilesDriveStatus) => callback(status);
    ipcRenderer.on('files-drive:changed', listener);
    return () => ipcRenderer.removeListener('files-drive:changed', listener);
  },
};

// ─── Stop all hotkey (Agents wall W9) ─────────────────────────────────────────
// main/stop-all-hotkey.ts. Settings → Computers → Safety shows whether the
// key is live ("Hotkey unavailable: taken by another app") and offers Resume
// for this computer's driver after a Stop all or a person-input pause.

/** Mirrors main/stop-all-hotkey.ts StopAllHotkeyStatus. */
interface StopAllHotkeyStatus {
  /** The key the owner picked (or the default), Electron accelerator spelling ("Control+Alt+Command+."). */
  accelerator: string;
  /** The key the OS gave us; null when none is registered. */
  active: string | null;
  reason: 'ok' | 'fallback' | 'taken' | 'invalid' | 'wayland' | 'off';
  /** Plain words for Settings; null when the picked key is live. */
  message: string | null;
  /** A Stop all is waiting to reach Allternit (retried every 10 s for 2 min). */
  retrying: boolean;
  /** This computer's driver: `halted` after Stop all until Resume; `off` = no driver here. */
  localDriver: 'running' | 'halted' | 'paused_for_person' | 'off';
}

const stopAllHotkeyAPI = {
  status: (): Promise<StopAllHotkeyStatus> => ipcRenderer.invoke('stop-all-hotkey:status'),
  /** Clear a halt or person pause on this computer's driver. Call only from a person's Resume. */
  resumeLocalDriver: (): Promise<StopAllHotkeyStatus> => ipcRenderer.invoke('stop-all-hotkey:resume-local-driver'),
  onStatusChanged: (callback: (status: StopAllHotkeyStatus) => void): (() => void) => {
    const listener = (_: IpcRendererEvent, status: unknown) => callback(status as StopAllHotkeyStatus);
    ipcRenderer.on('stop-all-hotkey:status-changed', listener);
    return () => ipcRenderer.removeListener('stop-all-hotkey:status-changed', listener);
  },
};

// ─── Point and ask (main/point-overlay.ts) ────────────────────────────────────
// Mirrors ai `globals.d.ts` PointAPI and PointOverlayAPI. Rectangles reach the
// overlay page only; the message box gets marks without them.

interface PointRect { x: number; y: number; width: number; height: number }
type PointFrom = 'keys' | 'box';
type PointLimit = 'accessibility' | 'screen_recording' | 'no_window_list' | 'no_elements_on_platform';
interface PointCaps { overlay: boolean; elements: boolean; pictures: boolean; picker: boolean; limits: PointLimit[] }
interface PointMark {
  id: string;
  n: number;
  kind: 'element' | 'box' | 'window';
  app: string;
  title: string;
  label: string;
  text?: string;
  inside?: { ref: string; role: string; name: string }[];
  image?: string;
  note?: 'no_picture' | 'no_text';
}
interface PointState { seq: number; pointing: boolean; from: PointFrom | null; marks: PointMark[] }
interface PointOverlayInit {
  from: PointFrom;
  display: PointRect;
  /** Front to back. */
  windows: { key: string; app: string; rect: PointRect; blocked?: 'app' | 'private' | 'bank' }[];
  marks: { n: number; rect: PointRect }[];
  caps: PointCaps;
}
interface PointOverlayPick { windowKey: string; kind: 'element' | 'box' | 'window'; elementId?: string; rect?: PointRect; more: boolean }
interface PointOverlayUpdate { marks: { n: number; rect: PointRect }[]; back?: { rect: PointRect; label: string } | null; done?: boolean }

function onPointEvent<T>(channel: string, callback: (value: T) => void): () => void {
  const listener = (_: IpcRendererEvent, value: unknown) => callback(value as T);
  ipcRenderer.on(channel, listener);
  return () => { ipcRenderer.removeListener(channel, listener); };
}

/** The message box (marks) and Settings (the Call Gizzi key). */
const pointAPI = {
  caps: (): Promise<PointCaps> => ipcRenderer.invoke('point:caps'),
  start: (from: 'box'): Promise<PointState> => ipcRenderer.invoke('point:start', from),
  stop: (): Promise<PointState> => ipcRenderer.invoke('point:stop'),
  state: (): Promise<PointState> => ipcRenderer.invoke('point:state'),
  remove: (id: string): Promise<PointState> => ipcRenderer.invoke('point:remove', id),
  clear: (): Promise<PointState> => ipcRenderer.invoke('point:clear'),
  onState: (callback: (state: PointState) => void): (() => void) => onPointEvent('point:state', callback),
  back: (request: { ref: string; label?: string }): Promise<{ shown: boolean; why?: 'unknown_ref' | 'moved' | 'closed' | 'blocked' }> =>
    ipcRenderer.invoke('point:back', request),
  backHide: (): void => { ipcRenderer.send('point:back-hide'); },
  getHotkey: (): Promise<IslandHotkeyStatus> => ipcRenderer.invoke('point:get-hotkey'),
  setHotkey: (shortcut: string | null): Promise<IslandHotkeyStatus> => ipcRenderer.invoke('point:set-hotkey', shortcut),
  suspendHotkey: (suspended: boolean): Promise<void> => ipcRenderer.invoke('point:suspend-hotkey', suspended),
  onHotkeyChanged: (callback: (status: IslandHotkeyStatus) => void): (() => void) => onPointEvent('point:hotkey-changed', callback),
};

/** The see-through page over a display; main refuses these calls from anywhere else. */
const pointOverlayAPI = {
  ready: (): Promise<PointOverlayInit> => ipcRenderer.invoke('point-overlay:ready'),
  elements: (key: string): Promise<{ els: { id: string; role: string; name: string; rect: PointRect }[] } | { blocked: true } | { none: PointLimit }> =>
    ipcRenderer.invoke('point-overlay:elements', key),
  pick: (pick: PointOverlayPick): Promise<{ ok: true } | { ok: false; why: 'blocked' | 'gone' }> => ipcRenderer.invoke('point-overlay:pick', pick),
  cancel: (): void => { ipcRenderer.send('point-overlay:cancel'); },
  onUpdate: (callback: (update: PointOverlayUpdate) => void): (() => void) => onPointEvent('point-overlay:update', callback),
};

// ─── Island bar (lane 28) ─────────────────────────────────────────────────────
// Global hotkey + bar window (main/island-hotkey.ts, main/island-bar-window.ts).
// Shortcuts use the Settings recorder's spelling ("alt+space", "mod+shift+k").
// Settings → Shortcuts (ai shell-shortcuts.ts) and the bar page (ai /bar) use it.

/** Mirrors main/island-hotkey.ts IslandHotkeyStatus. */
interface IslandHotkeyStatus {
  shortcut: string;
  active: string | null;
  reason: 'ok' | 'fallback' | 'taken' | 'wayland' | 'off';
  rejected?: { shortcut: string; why: 'taken' | 'invalid'; heldBy?: 'gizzi' | 'islandBar' };
  default?: string;
  fallback?: string;
  /** The picked key is not live because the other feature holds it. */
  heldBy?: 'gizzi' | 'islandBar';
}

const islandBarAPI = {
  getHotkey: (): Promise<IslandHotkeyStatus> => ipcRenderer.invoke('island-bar:get-hotkey'),
  /** `null` restores the default. A key another app holds comes back in `rejected`; the old key stays live. */
  setHotkey: (shortcut: string | null): Promise<IslandHotkeyStatus> => ipcRenderer.invoke('island-bar:set-hotkey', shortcut),
  /** Release the key while Settings records a new one (so pressing it does not open the bar). */
  suspendHotkey: (suspended: boolean): Promise<void> => ipcRenderer.invoke('island-bar:suspend-hotkey', suspended),
  onHotkeyChanged: (callback: (status: IslandHotkeyStatus) => void): (() => void) => {
    const listener = (_: IpcRendererEvent, status: unknown) => callback(status as IslandHotkeyStatus);
    ipcRenderer.on('island-bar:hotkey-changed', listener);
    return () => ipcRenderer.removeListener('island-bar:hotkey-changed', listener);
  },
  open: (): Promise<void> => ipcRenderer.invoke('island-bar:open'),
  toggle: (): Promise<void> => ipcRenderer.invoke('island-bar:toggle'),
  /** Bar window only: hide after Escape or a run. */
  hide: (): Promise<void> => ipcRenderer.invoke('island-bar:hide'),
  /** Bar window only: fit the window to the page (56–560 px). */
  setHeight: (height: number): Promise<void> => ipcRenderer.invoke('island-bar:set-height', height),
  /**
   * Main windows, bar window and pill page: this page's whole current list of
   * bar jobs (ai BarJobState; `title` is the tray line, ≤60 chars). The pill
   * window shows while any job is waiting_approval / working / input_required
   * and hides 4 s after the last one ends. Send `[]` when the page stops following jobs.
   */
  reportJobs: (jobs: Array<{ id: string; state: string; title?: string }>): void => {
    ipcRenderer.send('island-bar:jobs', jobs);
  },
  /** Pill page only: fit the pill window to the capsule and Live's drop-down (120–460 × 32–560 px). */
  setPillSize: (size: { width: number; height: number }): Promise<void> => ipcRenderer.invoke('island-bar:set-pill-size', size),
  /**
   * Pill page only: the parts that take clicks (window CSS px: capsule,
   * drop-down card). Everywhere else clicks go through to the app below.
   * `[]` = the whole window takes clicks (the old pill).
   */
  setPillHitRegions: (regions: Array<{ x: number; y: number; width: number; height: number }>): Promise<void> =>
    ipcRenderer.invoke('island-bar:set-pill-hit', regions),
  /** Pill page only: Live opened or closed (Island hotkey) and talk/type (⌘D). */
  onLiveState: (callback: (state: { open: boolean; typing: boolean }) => void): (() => void) => {
    const listener = (_: IpcRendererEvent, state: unknown) => callback(state as { open: boolean; typing: boolean });
    ipcRenderer.on('island-live:state', listener);
    return () => ipcRenderer.removeListener('island-live:state', listener);
  },
  /** Pill page only: close Live (the capsule's close, or the run ended). */
  closeLive: (): Promise<void> => ipcRenderer.invoke('island-live:close'),
  /** Pill page only: switch Live to typing (takes focus) or back to talking. */
  setLiveTyping: (typing: boolean): Promise<void> => ipcRenderer.invoke('island-live:set-typing', typing),
  /** Bar window only: the window was just shown; focus the input. */
  onShown: (callback: () => void): (() => void) => {
    const listener = () => callback();
    ipcRenderer.on('island-bar:shown', listener);
    return () => ipcRenderer.removeListener('island-bar:shown', listener);
  },
};

// ─── Shell ────────────────────────────────────────────────────────────────────

interface HudPrefs {
  hideOnBlur: boolean;
  /** Global HUD / Quick Chat chords and whether registering each succeeded. */
  hotkeys: Array<{ accelerator: string; registered: boolean }>;
}

const shellAPI = {
  openExternal: (url: string): Promise<void> => ipcRenderer.invoke('shell:open-external', url),
  openPrivacySettings: (pane: 'fullDisk' | 'automation'): Promise<{ supported: false } | { supported: true; opened: boolean }> =>
    ipcRenderer.invoke('shell:open-privacy-settings', pane),
  messagesAccessHint: (): Promise<{ supported: false } | { supported: true; appName: string; appPath: string }> =>
    ipcRenderer.invoke('shell:messages-access-hint'),
  openDesign: (): Promise<void> => ipcRenderer.invoke('shell:open-design'),
  /** Real PDF of an HTML page via Chromium printToPDF. `pdf` is base64. */
  printToPdf: (req: { html: string; pageSize?: 'Letter' | 'A4'; landscape?: boolean; printBackground?: boolean }): Promise<{ ok: boolean; pdf?: string; bytes?: number; error?: string }> =>
    ipcRenderer.invoke('shell:print-to-pdf', req),
  openOfficeWindow: (): Promise<void> => ipcRenderer.invoke('shell:open-office-window'),
  openBotsWindow: (): Promise<void> => ipcRenderer.invoke('shell:open-bots-window'),
  openMainWindow: (): Promise<void> => ipcRenderer.invoke('shell:open-main-window'),
  openRemoteControl: (runtimeId?: string): Promise<void> => ipcRenderer.invoke('shell:open-remote-control', runtimeId),
  openFabricSession: (runtimeId?: string): Promise<void> => ipcRenderer.invoke('shell:open-fabric-session', runtimeId),
  openHud: (options?: { sessionId?: string }): Promise<void> => ipcRenderer.invoke('shell:open-hud', options),
  closeHud: (): Promise<void> => ipcRenderer.invoke('shell:close-hud'),
  toggleHud: (): Promise<void> => ipcRenderer.invoke('shell:toggle-hud'),
  moveHudBy: (delta: { x: number; y: number; width: number; height: number }): Promise<void> =>
    ipcRenderer.invoke('shell:move-hud', delta),
  setHudBounds: (bounds: { x?: number; y?: number; width?: number; height?: number }): Promise<void> =>
    ipcRenderer.invoke('shell:set-hud-bounds', bounds),
  // HUD mode: chrome-free floating composer. These mirror the Hermes Desktop
  // HUD bridge but are namespaced under `window.allternit.shell.hud` and use
  // `shell:*` / `shell:hud:*` IPC channels.
  hud: {
    /** Open the plain HUD; `sessionId` retargets it to that chat (`onGoto`). */
    open: (options?: { sessionId?: string }): Promise<void> => ipcRenderer.invoke('shell:open-hud', options),
    close: (): Promise<void> => ipcRenderer.invoke('shell:close-hud'),
    /** "Open in app": hide the HUD (handing its session to the main window) and focus the app. */
    handoff: (): Promise<void> => ipcRenderer.invoke('shell:hud:handoff'),
    toggle: (): Promise<void> => ipcRenderer.invoke('shell:toggle-hud'),
    setIgnoreMouse: (ignore: boolean): void => ipcRenderer.send('shell:hud:ignore-mouse', ignore),
    moveBy: (delta: { x: number; y: number; width: number; height: number }): Promise<void> =>
      ipcRenderer.invoke('shell:move-hud', delta),
    beginMove: (): Promise<void> => ipcRenderer.invoke('shell:hud:begin-move'),
    endMove: (): Promise<void> => ipcRenderer.invoke('shell:hud:end-move'),
    setBounds: (bounds: { x?: number; y?: number; width?: number; height?: number }): Promise<void> =>
      ipcRenderer.invoke('shell:set-hud-bounds', bounds),
    resetLayout: (): Promise<{ ok: boolean }> => ipcRenderer.invoke('shell:hud:reset-layout'),
    setWorkspaceTransfer: (transferring: boolean): void =>
      ipcRenderer.send('shell:hud:workspace-transfer', transferring),
    reportSession: (sessionId: string | null): void =>
      ipcRenderer.send('shell:hud:session', sessionId),
    onCursor: (callback: (point: { x: number; y: number } | null) => void): (() => void) => {
      const listener = (_: IpcRendererEvent, point: unknown) =>
        callback(point as { x: number; y: number } | null);
      ipcRenderer.on('shell:hud:cursor', listener);
      return () => ipcRenderer.removeListener('shell:hud:cursor', listener);
    },
    // The window a carried-out bot is sitting on (app, title, optional picture).
    getCarryContext: (): Promise<unknown> => ipcRenderer.invoke('shell:hud:carry-context'),
    onCarryContext: (callback: (context: unknown) => void): (() => void) => {
      const listener = (_: IpcRendererEvent, context: unknown) => callback(context);
      ipcRenderer.on('shell:hud:carry-context', listener);
      return () => ipcRenderer.removeListener('shell:hud:carry-context', listener);
    },
    onGameOverlay: (callback: (state: unknown) => void): (() => void) => {
      const listener = (_: IpcRendererEvent, state: unknown) => callback(state);
      ipcRenderer.on('shell:hud:game-overlay', listener);
      return () => ipcRenderer.removeListener('shell:hud:game-overlay', listener);
    },
    onGoto: (callback: (sessionId: string) => void): (() => void) => {
      const listener = (_: IpcRendererEvent, sessionId: string) => callback(sessionId);
      ipcRenderer.on('shell:hud:goto', listener);
      return () => ipcRenderer.removeListener('shell:hud:goto', listener);
    },
    /** Fired after every show+focus of the HUD window; put the caret back in the composer. */
    onShown: (callback: () => void): (() => void) => {
      const listener = () => callback();
      ipcRenderer.on('shell:hud:shown', listener);
      return () => ipcRenderer.removeListener('shell:hud:shown', listener);
    },
    getPrefs: (): Promise<HudPrefs> => ipcRenderer.invoke('shell:hud:get-prefs'),
    setPrefs: (prefs: { hideOnBlur?: boolean }): Promise<HudPrefs> => ipcRenderer.invoke('shell:hud:set-prefs', prefs),
    /** Count a menu/picker/dialog in (true) or out (false) so hide-on-blur ignores it. */
    suppressBlur: (on: boolean): void => ipcRenderer.send('shell:hud:suppress-blur', on),
    onChanged: (callback: (state: { open: boolean; sessionId: string | null }) => void): (() => void) => {
      const listener = (_: IpcRendererEvent, state: unknown) =>
        callback(state as { open: boolean; sessionId: string | null });
      ipcRenderer.on('shell:hud:state', listener);
      return () => ipcRenderer.removeListener('shell:hud:state', listener);
    },
    annotation: {
      open: (): Promise<void> => ipcRenderer.invoke('shell:hud:annotation:open'),
      close: (): Promise<void> => ipcRenderer.invoke('shell:hud:annotation:close'),
      clear: (): void => ipcRenderer.send('shell:hud:annotation:clear'),
      save: (base64Png: string): Promise<{ success: boolean; path?: string; error?: string }> =>
        ipcRenderer.invoke('shell:hud:annotation:save', base64Png),
      onClear: (callback: () => void): (() => void) => {
        const listener = (_: IpcRendererEvent) => callback();
        ipcRenderer.on('shell:hud:annotation:clear', listener);
        return () => ipcRenderer.removeListener('shell:hud:annotation:clear', listener);
      },
      onStateChange: (callback: (state: { open: boolean }) => void): (() => void) => {
        const listener = (_: IpcRendererEvent, state: unknown) => callback(state as { open: boolean });
        ipcRenderer.on('shell:hud:annotation:state', listener);
        return () => ipcRenderer.removeListener('shell:hud:annotation:state', listener);
      },
    },
    windowing: ipcRenderer.sendSync('shell:hud:windowing') as {
      clientPlacement: boolean;
      controlDrag: boolean;
      nativeDrag: boolean;
      workspaceTransfer: boolean;
    },
  },
  openDocs: (artifactId?: string): Promise<void> => ipcRenderer.invoke('shell:open-docs', artifactId),
  openOffice: (target?: string, artifactId?: string): Promise<void> =>
    ipcRenderer.invoke('shell:open-office', target, artifactId),
  openSession: (options: { sessionId: string; workspaceId?: string; title?: string }): Promise<void> =>
    ipcRenderer.invoke('shell:open-session', options),
  openBotComputer: (options: { botId: string; title?: string; sandboxId?: string }): Promise<void> =>
    ipcRenderer.invoke('shell:open-bot-computer', options),
  openBotPhone: (options: { botId: string; title?: string }): Promise<void> =>
    ipcRenderer.invoke('shell:open-bot-phone', options),
  getOfficeHostStatus: (): Promise<Record<'word' | 'excel' | 'powerpoint', {
    installed: boolean;
    running: boolean;
    bundlePath: string | null;
  }>> => ipcRenderer.invoke('shell:get-office-host-status'),
  showSave: (options: unknown): Promise<unknown> => ipcRenderer.invoke('dialog:show-save', options),
  showOpen: (options: unknown): Promise<unknown> => ipcRenderer.invoke('dialog:show-open', options),
  moveHud: (delta: { dx: number; dy: number }): Promise<void> =>
    ipcRenderer.invoke('shell:move-hud', delta),
  resizeHud: (size: { width?: number; height: number }): Promise<void> =>
    ipcRenderer.invoke('shell:resize-hud', size),
  showHud: (): Promise<void> => ipcRenderer.invoke('shell:show-hud'),
};

// ─── Office programs ─────────────────────────────────────────────────────────
// File-association delivery: the main process sends `office:open-file` with
// { name, bytes } after the main window loads; the platform surface's
// office desktop bridge registers a handler here and routes the bytes via
// its file-handoff store. `office:open-target` is the sibling channel for
// target/artifact opens (app menu, shell:open-office IPC).

const officeAPI = {
  onOpenFile: (
    callback: (payload: { name: string; bytes: Uint8Array }) => void,
  ): (() => void) => {
    const listener = (_event: Electron.IpcRendererEvent, payload: { name: string; bytes: Uint8Array }) =>
      callback(payload);
    ipcRenderer.on('office:open-file', listener);
    return () => {
      ipcRenderer.removeListener('office:open-file', listener);
    };
  },
  onOpenTarget: (
    callback: (payload: { target: string; artifactId?: string | null }) => void,
  ): (() => void) => {
    const listener = (
      _event: Electron.IpcRendererEvent,
      payload: { target: string; artifactId?: string | null },
    ) => callback(payload);
    ipcRenderer.on('office:open-target', listener);
    return () => {
      ipcRenderer.removeListener('office:open-target', listener);
    };
  },
};

const officeAddinsAPI = {
  getStatus: () => ipcRenderer.invoke('office-addins:get-status'),
  install: (product: 'word' | 'excel' | 'powerpoint') => ipcRenderer.invoke('office-addins:install', product),
  repair: (product: 'word' | 'excel' | 'powerpoint') => ipcRenderer.invoke('office-addins:repair', product),
  remove: (product: 'word' | 'excel' | 'powerpoint', binding?: HostDeleteBinding) => ipcRenderer.invoke('office-addins:remove', product, binding),
};

// ─── Theme ────────────────────────────────────────────────────────────────────

const themeAPI = {
  get: (): Promise<'light' | 'dark'> => ipcRenderer.invoke('theme:get'),
  set: (theme: 'light' | 'dark' | 'system'): Promise<void> =>
    ipcRenderer.invoke('theme:set', theme),
  onChanged: (handler: (dark: boolean) => void): (() => void) => {
    const listener = (_: IpcRendererEvent, dark: boolean) => handler(dark);
    ipcRenderer.on('theme:updated', listener);
    return () => ipcRenderer.removeListener('theme:updated', listener);
  },
};

// ─── Extension Bridge ─────────────────────────────────────────────────────────
// Lets the platform renderer listen for Chrome extension messages relayed via
// the native messaging host and send responses back.

const extensionAPI = {
  getStatus: (): Promise<{ connected: boolean }> =>
    ipcRenderer.invoke('extension:get-status'),
  send: (message: unknown): Promise<boolean> =>
    ipcRenderer.invoke('extension:send', message),
  /** Answer a paused extension task: sends {type:"resume_task", payload:{handoffId, approved}}. */
  resumeTask: (handoffId: string, approved: boolean): Promise<boolean> =>
    ipcRenderer.invoke('extension:resume-task', handoffId, approved),
  /** The extension's {type:"needs_you"} pause, as {kind,url,domain,handoffId,botName}. */
  onNeedsYou: (handler: (needs: unknown) => void): (() => void) => {
    const listener = (_: IpcRendererEvent, needs: unknown) => handler(needs);
    ipcRenderer.on('agent-attention:needs-you', listener);
    return () => ipcRenderer.removeListener('agent-attention:needs-you', listener);
  },
  onMessage: (handler: (message: unknown) => void): (() => void) => {
    const listener = (_: IpcRendererEvent, msg: unknown) => handler(msg);
    ipcRenderer.on('extension:message', listener);
    return () => ipcRenderer.removeListener('extension:message', listener);
  },
  onStatusChange: (handler: (status: { connected: boolean }) => void): (() => void) => {
    const listener = (_: IpcRendererEvent, status: { connected: boolean }) => handler(status);
    ipcRenderer.on('extension:status', listener);
    return () => ipcRenderer.removeListener('extension:status', listener);
  },
};

// ─── Tunnel (Cloudflare Web Access) ──────────────────────────────────────────

type TunnelStatus = 'stopped' | 'starting' | 'running' | 'error';
type TunnelState = { status: TunnelStatus; url?: string; error?: string };

const tunnelAPI = {
  /** Start tunnel + open browser to /connect (full "Enable Web Access" flow). */
  enable: (): Promise<{ success: boolean; url?: string; error?: string }> =>
    ipcRenderer.invoke('tunnel:enable'),
  /** Start tunnel only — returns URL + token without opening a browser tab.
   *  Use this from within the in-app onboarding wizard. */
  start: (): Promise<{ success: boolean; url?: string; token?: string; error?: string }> =>
    ipcRenderer.invoke('tunnel:start'),
  disable: (): Promise<{ success: boolean }> =>
    ipcRenderer.invoke('tunnel:disable'),
  getUrl: (): Promise<string | null> =>
    ipcRenderer.invoke('tunnel:get-url'),
  getState: (): Promise<TunnelState> =>
    ipcRenderer.invoke('tunnel:get-status'),
  onStateChange: (handler: (state: TunnelState) => void): (() => void) => {
    const listener = (_: IpcRendererEvent, state: TunnelState) => handler(state);
    ipcRenderer.on('tunnel:state', listener);
    return () => ipcRenderer.removeListener('tunnel:state', listener);
  },
};

// ─── Permission Guide ─────────────────────────────────────────────────────────

type PermissionPanel = 'accessibility' | 'screen-recording';
type PermissionStatus = {
  accessibility: 'granted' | 'denied' | 'unknown' | 'not-applicable';
  screenRecording: 'granted' | 'denied' | 'unknown' | 'not-applicable';
};

const permissionGuideAPI = {
  check: (): Promise<PermissionStatus> =>
    ipcRenderer.invoke('permission-guide:check'),
  requestCheck: (): Promise<PermissionStatus> =>
    ipcRenderer.invoke('permission-guide:request-check'),
  readyForCheck: (): Promise<PermissionStatus> =>
    ipcRenderer.invoke('permission-guide:ready-for-check'),
  present: (panel: PermissionPanel): Promise<{ success: boolean; alreadyGranted?: boolean; error?: string }> =>
    ipcRenderer.invoke('permission-guide:present', panel),
  dismiss: (): Promise<{ success: boolean; error?: string }> =>
    ipcRenderer.invoke('permission-guide:dismiss'),
  getStatus: (): Promise<{ active: boolean }> =>
    ipcRenderer.invoke('permission-guide:get-status'),
  getDriverStatus: (): Promise<{
    available: boolean; running: boolean; embedded: boolean; executable?: string; socket?: string; error?: string;
  }> => ipcRenderer.invoke('computer-use-driver:get-status'),
  /** Decision Runtime local scorer: first-use install/download progress and readiness. */
  getDecisionRuntimeStatus: (): Promise<{
    running: boolean; endpoint?: string; status?: string; progress?: number; model?: string; engine?: string; error?: string;
  }> => ipcRenderer.invoke('decision-runtime:get-status'),
  onStatusChanged: (handler: (status: PermissionStatus) => void): (() => void) => {
    const listener = (_: IpcRendererEvent, status: PermissionStatus) => handler(status);
    ipcRenderer.on('permission-guide:status', listener);
    return () => ipcRenderer.removeListener('permission-guide:status', listener);
  },
};

// ─── Phones (Android over Wi-Fi; iPhone over an Allternit USB Agent) ─────────────────────

// ─── In-app live view (scrcpy-server video + input) ─────────────────────────
// Types mirror the renderer contract in src/types/electron-api.d.ts and the
// main-side protocol in src/main/phone-scrcpy.ts; a WebCodecs client decodes
// the Annex-B chunks and sends PhoneInputEvents back.

type PhoneStreamOptions = { maxSize?: number; videoBitrate?: number; maxFps?: number };
type PhoneStreamMeta = { deviceName: string; width: number; height: number; codec: 'h264'; rotation?: 0 | 90 | 180 | 270 };
/** Phone audio format (opus from Android, AAC from iPhone); description = base64 WebCodecs AudioDecoderConfig.description. */
type PhoneAudioMeta = { codec: 'opus' | 'aac'; sampleRate: number; channels: number; description: string };
type PhoneStreamStatus =
  | { state: 'idle' }
  | { state: 'starting' }
  | { state: 'live'; meta: PhoneStreamMeta }
  | { state: 'ended'; reason: string }
  | { state: 'error'; message: string };
type PhoneInputEvent =
  | { type: 'touch'; action: 'down' | 'move' | 'up'; pointerId: number; x: number; y: number; pressure?: number }
  | { type: 'key'; action: 'down' | 'up'; keyCode: number; metaState?: number }
  | { type: 'text'; text: string }
  | { type: 'scroll'; x: number; y: number; hScroll?: number; vScroll?: number }
  | { type: 'back' } | { type: 'home' } | { type: 'app_switch' } | { type: 'power' };

// Chunks cross IPC as Buffers and arrive here as Uint8Array views; hand the
// caller a standalone ArrayBuffer (the contract's chunk type).
function toArrayBuffer(data: unknown): ArrayBuffer {
  if (data instanceof ArrayBuffer) return data;
  if (data instanceof Uint8Array) return data.buffer.slice(data.byteOffset, data.byteOffset + data.byteLength) as ArrayBuffer;
  return new ArrayBuffer(0);
}

// Refcounted per-serial subscription: main pushes to a webContents while it
// has at least one subscriber for that serial.
const streamSubCounts = new Map<string, number>();
function streamSubscribe(serial: string): void {
  const count = streamSubCounts.get(serial) ?? 0;
  streamSubCounts.set(serial, count + 1);
  if (count === 0) void ipcRenderer.invoke('phone:stream-subscribe', serial);
}
function streamUnsubscribe(serial: string): void {
  const count = (streamSubCounts.get(serial) ?? 0) - 1;
  if (count > 0) {
    streamSubCounts.set(serial, count);
  } else {
    streamSubCounts.delete(serial);
    void ipcRenderer.invoke('phone:stream-unsubscribe', serial);
  }
}

// ─── Phone Link (phone-link.ts) ───────────────────────────────────────────────
// Apple ID credentials pass through once to main; nothing here stores them.

const selfhostAPI = {
  /** Keychain-sealed credentials for the self-hosted server panel. A missing secret is null. */
  credentials: {
    get: (name: string): Promise<string | null> => ipcRenderer.invoke('selfhost:credentials:get', name),
    set: (name: string, value: string): Promise<{ success: boolean; error?: string }> =>
      ipcRenderer.invoke('selfhost:credentials:set', name, value),
    delete: (name: string): Promise<{ success: boolean }> => ipcRenderer.invoke('selfhost:credentials:delete', name),
  },
};

const phoneLinkAPI = {
  status: (): Promise<unknown> => ipcRenderer.invoke('phone-link:status'),
  devices: (): Promise<unknown> => ipcRenderer.invoke('phone-link:devices'),
  handoverTargets: (): Promise<unknown> => ipcRenderer.invoke('phone-link:handover-targets'),
  handover: (opts: { deviceId: string; computerId: string }): Promise<unknown> => ipcRenderer.invoke('phone-link:handover', opts),
  /** Forget a linked phone on this Desktop (record + pairing secret); true when one was removed. */
  remove: (deviceId: string, binding?: HostDeleteBinding): Promise<boolean> => ipcRenderer.invoke('phone-link:remove', deviceId, binding),
  /** Connections wizard: open a catalog app (phone-app-catalog.json id) on a linked phone so the person can sign in there. */
  openApp: (opts: { deviceId: string; app: string }): Promise<unknown> => ipcRenderer.invoke('phone-link:open-app', opts),
  /** Connections wizard: read that app's screen; { ok, signedIn: true | false | null, account?, error? }. */
  checkApp: (opts: { deviceId: string; app: string }): Promise<unknown> => ipcRenderer.invoke('phone-link:check-app', opts),
  /** Read-only account read: { ok, account, plan, usage: { windows: [{ id, label, remaining_pct, resets_at }], observedAt } | null, error? }. */
  readAccount: (opts: { deviceId: string; app: string }): Promise<unknown> => ipcRenderer.invoke('phone-link:read-account', opts),
  start: (opts: { platform: 'ios' | 'android'; serial?: string; linkHost?: string }): Promise<unknown> => ipcRenderer.invoke('phone-link:start', opts),
  cancel: (): Promise<unknown> => ipcRenderer.invoke('phone-link:cancel'),
  continue: (): Promise<unknown> => ipcRenderer.invoke('phone-link:continue'),
  retry: (): Promise<unknown> => ipcRenderer.invoke('phone-link:retry'),
  submitAppleId: (creds: { appleId: string; password: string }): Promise<unknown> => ipcRenderer.invoke('phone-link:submit-apple-id', creds),
  submitTwoFactor: (code: string): Promise<unknown> => ipcRenderer.invoke('phone-link:submit-two-factor', code),
  onStatusChanged: (handler: (status: unknown) => void): (() => void) => {
    const listener = (_: IpcRendererEvent, status: unknown) => handler(status);
    ipcRenderer.on('phone-link:status-changed', listener);
    return () => ipcRenderer.removeListener('phone-link:status-changed', listener);
  },
};

// ─── Meetings presence (allternit-ai src/views/meetings/MeetingsHost.tsx) ──────
// The app window reports which calls Gizzi is in; main shows them in the tray
// menu and the macOS menu bar, and a tray click asks the app to open that
// meeting. A bridge call, not the window event: under context isolation a
// CustomEvent's detail does not reach the preload.

const meetingsAPI = {
  reportPresence: (detail: unknown): void => ipcRenderer.send('meetings:presence', detail),
  onOpen: (callback: (meetingId: string) => void): (() => void) => {
    const listener = (_event: IpcRendererEvent, meetingId: unknown) => {
      if (typeof meetingId === 'string') callback(meetingId);
    };
    ipcRenderer.on('meetings:open', listener);
    return () => { ipcRenderer.removeListener('meetings:open', listener); };
  },
};

// ─── Presence (main/presence.ts, D2-13a) ─────────────────────────────────────
// The Desktop lock (allternit-ai D2-13c) asks the OS whether a person is here.
// Narrow on purpose: availability, one confirm, and system lock/sleep events.
// The renderer never receives a presence proof; main mints and attaches those
// itself. Renderer type: allternit-ai src/lib/globals.d.ts `window.allternit.presence`.

export type PresenceMethod = 'touch-id' | 'windows-hello' | 'os-passcode' | 'none';
export type PresenceConfirmResult =
  | { ok: true; method: 'touch-id' | 'windows-hello' | 'os-passcode' }
  | { ok: false; reason: 'unavailable' | 'cancelled' | 'busy' | 'rate-limited' | 'refused'; detail: string };
export type PresenceSystemEvent = { type: 'lock-screen' | 'unlock-screen' | 'suspend' | 'resume'; at: number };
export interface PresenceBridge {
  /** Touch ID / Windows Hello / none, from the real platform check. No prompt. */
  available(): Promise<{ method: PresenceMethod }>;
  /** Shows the OS prompt with `reason` ("Allternit is trying to <reason>"). Rate-limited in main. */
  confirm(reason: string): Promise<PresenceConfirmResult>;
  /** OS screen lock/unlock and sleep/wake (Electron powerMonitor). Returns unsubscribe. */
  onSystemEvent(callback: (event: PresenceSystemEvent) => void): () => void;
}

const presenceAPI: PresenceBridge = {
  available: () => ipcRenderer.invoke('presence:available'),
  confirm: (reason: string) => ipcRenderer.invoke('presence:confirm', reason),
  onSystemEvent: (callback) => {
    const listener = (_event: IpcRendererEvent, event: PresenceSystemEvent) => callback(event);
    ipcRenderer.on('presence:system-event', listener);
    return () => { ipcRenderer.removeListener('presence:system-event', listener); };
  },
};

// ─── Voice provider keys (voice-keys-ipc.ts) ──────────────────────────────────
// The renderer's KeyStore (allternit-ai src/lib/voice/byok/desktopStore.ts) caches
// these in memory; main keeps them in secure-store. readClipboard backs the
// Paste button (renderer clipboard-read permission stays denied).

const voiceKeysAPI = {
  get: (): Promise<string | null> => ipcRenderer.invoke('voiceKeys:get'),
  set: (json: string): Promise<boolean> => ipcRenderer.invoke('voiceKeys:set', json),
  clear: (): Promise<boolean> => ipcRenderer.invoke('voiceKeys:clear'),
  readClipboard: (): Promise<string | null> => ipcRenderer.invoke('voiceKeys:readClipboard'),
};

// ─── This Mac device access (mac-host-service.ts, native-mac contract section 6) ──
// Switches widen only here, on the Mac itself; turnOn asks macOS in the foreground.
const macHostAPI = {
  status: (): Promise<unknown> => ipcRenderer.invoke('macHost:status'),
  turnOn: (capability: 'calendar' | 'reminders' | 'contacts' | 'location'): Promise<unknown> => ipcRenderer.invoke('macHost:turnOn', capability),
  turnOff: (capability: 'calendar' | 'reminders' | 'contacts' | 'location'): Promise<unknown> => ipcRenderer.invoke('macHost:turnOff', capability),
};

// ─── This PC device access (win-host-service.ts, native-mac step 17) ──
// Same shape as macHost; Windows has no Reminders. status().supported is false off Windows.
const winHostAPI = {
  status: (): Promise<unknown> => ipcRenderer.invoke('winHost:status'),
  turnOn: (capability: 'calendar' | 'contacts' | 'location'): Promise<unknown> => ipcRenderer.invoke('winHost:turnOn', capability),
  turnOff: (capability: 'calendar' | 'contacts' | 'location'): Promise<unknown> => ipcRenderer.invoke('winHost:turnOff', capability),
};

const phonesAPI = {
  status: (): Promise<unknown> => ipcRenderer.invoke('phone:status'),
  startQrPairing: (): Promise<{ payload: string }> => ipcRenderer.invoke('phone:pair-qr-start'),
  pairWithCode: (hostPort: string, code: string): Promise<unknown> => ipcRenderer.invoke('phone:pair-code', hostPort, code),
  /** Add a phone by adb address with no pairing (cloud phones, emulators). */
  addByAddress: (host: string, port?: number, label?: string): Promise<unknown> => ipcRenderer.invoke('phone:add-by-address', host, port, label),
  /** The signed-in account's cloud phones (GET /api/v1/cloud-phones), adding any running ones by address. */
  cloudPhones: (): Promise<unknown> => ipcRenderer.invoke('phone:cloud-phones'),
  cancelPairing: (): Promise<void> => ipcRenderer.invoke('phone:pair-cancel'),
  forget: (id: string, binding?: HostDeleteBinding): Promise<void> => ipcRenderer.invoke('phone:forget', id, binding),
  startScrcpy: (serial: string): Promise<{ ok: boolean; error?: string }> => ipcRenderer.invoke('phone:scrcpy-start', serial),
  stopScrcpy: (serial: string): Promise<void> => ipcRenderer.invoke('phone:scrcpy-stop', serial),
  /** App maps: { platform? } → { ok, maps: Summary[] }. Errors: { ok:false, error, message } (unsupported = old or stopped local API). */
  mapsList: (args?: { platform?: 'android' | 'ios' }): Promise<Record<string, unknown>> => ipcRenderer.invoke('phone:maps-list', args ?? {}),
  mapsGet: (args: { app: string; platform?: 'android' | 'ios' }): Promise<Record<string, unknown>> => ipcRenderer.invoke('phone:maps-get', args),
  mapsForget: (args: { app: string; platform?: 'android' | 'ios' }, binding?: HostDeleteBinding): Promise<Record<string, unknown>> => ipcRenderer.invoke('phone:maps-forget', args, binding),
  /** Starts Explore (Android only): { app, serial, minutes?, max_screens? } → { ok, run_id, status } or an error code (money_app, phone_busy, explore_running…). */
  mapsExplore: (args: { app: string; serial: string; minutes?: number; max_screens?: number }): Promise<Record<string, unknown>> => ipcRenderer.invoke('phone:maps-explore', args),
  /** Stops a task, skill or Explore run by run_id. */
  mapsStop: (args: { run_id: string }): Promise<Record<string, unknown>> => ipcRenderer.invoke('phone:maps-stop', args),
  /** iPhones connected with the Allternit app (serial "app:…"): [{ serial, name, screen, route: 'iphone-app-store', … }]. */
  appPhones: (): Promise<unknown> => ipcRenderer.invoke('phone:app-phones'),
  /** Answer an Allternit app pairing request shown on this Desktop. */
  appPairDecision: (phoneId: string, approve: boolean): Promise<{ ok: boolean; message?: string }> =>
    ipcRenderer.invoke('phone:app-pair-decision', phoneId, approve),
  startStream: (serial: string, opts?: PhoneStreamOptions): Promise<{ ok: true } | { ok: false; message: string }> =>
    ipcRenderer.invoke('phone:stream-start', serial, opts ?? {}),
  stopStream: (serial: string): Promise<void> => ipcRenderer.invoke('phone:stream-stop', serial),
  streamStatus: (serial: string): Promise<PhoneStreamStatus> => ipcRenderer.invoke('phone:stream-status', serial),
  onStreamMeta: (serial: string, cb: (meta: PhoneStreamMeta) => void): (() => void) => {
    const listener = (_: IpcRendererEvent, s: string, meta: PhoneStreamMeta) => {
      if (s === serial) cb(meta);
    };
    ipcRenderer.on('phone:stream-meta', listener);
    streamSubscribe(serial);
    return () => {
      ipcRenderer.removeListener('phone:stream-meta', listener);
      streamUnsubscribe(serial);
    };
  },
  onStreamChunk: (serial: string, cb: (chunk: ArrayBuffer) => void): (() => void) => {
    const listener = (_: IpcRendererEvent, s: string, chunk: Uint8Array) => {
      if (s === serial) cb(toArrayBuffer(chunk));
    };
    ipcRenderer.on('phone:stream-chunk', listener);
    streamSubscribe(serial);
    return () => {
      ipcRenderer.removeListener('phone:stream-chunk', listener);
      streamUnsubscribe(serial);
    };
  },
  /** Audio format for the stream; also delivers the current one right away when the stream already has audio. */
  onStreamAudioMeta: (serial: string, cb: (meta: PhoneAudioMeta) => void): (() => void) => {
    let active = true;
    let seen = false;
    const listener = (_: IpcRendererEvent, s: string, meta: PhoneAudioMeta) => {
      if (s !== serial) return;
      seen = true;
      cb(meta);
    };
    ipcRenderer.on('phone:stream-audio-meta', listener);
    streamSubscribe(serial);
    // A late subscriber missed the push: read the current format once.
    void ipcRenderer.invoke('phone:stream-audio-meta-get', serial).then(
      (meta: PhoneAudioMeta | null) => {
        if (active && !seen && meta) cb(meta);
      },
      () => undefined,
    );
    return () => {
      active = false;
      ipcRenderer.removeListener('phone:stream-audio-meta', listener);
      streamUnsubscribe(serial);
    };
  },
  /** One encoded audio packet (no header), decoded per the last onStreamAudioMeta. */
  onStreamAudioChunk: (serial: string, cb: (chunk: ArrayBuffer) => void): (() => void) => {
    const listener = (_: IpcRendererEvent, s: string, chunk: Uint8Array) => {
      if (s === serial) cb(toArrayBuffer(chunk));
    };
    ipcRenderer.on('phone:stream-audio-chunk', listener);
    streamSubscribe(serial);
    return () => {
      ipcRenderer.removeListener('phone:stream-audio-chunk', listener);
      streamUnsubscribe(serial);
    };
  },
  onStreamEnd: (serial: string, cb: (info: { reason: string }) => void): (() => void) => {
    const listener = (_: IpcRendererEvent, s: string, info: { reason: string }) => {
      if (s === serial) cb(info);
    };
    ipcRenderer.on('phone:stream-end', listener);
    streamSubscribe(serial);
    return () => {
      ipcRenderer.removeListener('phone:stream-end', listener);
      streamUnsubscribe(serial);
    };
  },
  sendStreamInput: (serial: string, events: PhoneInputEvent[]): Promise<{ ok: boolean; message?: string }> =>
    ipcRenderer.invoke('phone:stream-input', serial, events),
  requestStreamControl: (serial: string): Promise<{ ok: boolean; message?: string }> =>
    ipcRenderer.invoke('phone:stream-request-control', serial),
  setStreamDisplayPower: (serial: string, on: boolean): Promise<{ ok: boolean; message?: string }> =>
    ipcRenderer.invoke('phone:stream-display-power', serial, on),
  // User comms (Phones 2.0 Phase 3): texts/calls through the phone's own SIM.
  // No serial — main resolves the user's linked phone.
  smsList: (): Promise<unknown> => ipcRenderer.invoke('phone:comms-sms-list'),
  smsMessages: (address: string, afterTimestamp?: number): Promise<unknown> =>
    ipcRenderer.invoke('phone:comms-sms-messages', address, afterTimestamp),
  smsSendUser: (to: string, text: string): Promise<unknown> => ipcRenderer.invoke('phone:comms-sms-send', to, text),
  callDialUser: (number: string, opts?: { confirmEmergency?: boolean }): Promise<unknown> =>
    ipcRenderer.invoke('phone:comms-call-dial', number, opts),
  callEnd: (): Promise<unknown> => ipcRenderer.invoke('phone:comms-call-end'),
  callState: (): Promise<unknown> => ipcRenderer.invoke('phone:comms-call-state'),
  listApps: (serial: string): Promise<unknown> => ipcRenderer.invoke('phone:comms-list-apps', serial),
  // Call bridge (bot answers carrier calls through an audio cable to this Mac).
  // serial = the mirror's key: adb serial, or link:<deviceId> for an iPhone.
  callBridgeGet: (serial: string): Promise<unknown> => ipcRenderer.invoke('phone:call-bridge-get', serial),
  callBridgeSet: (serial: string, cfg: {
    enabled: boolean;
    botId: string | null;
    /** Optional: shown read-only on web/PWA ("answered by <bot>"). */
    botName?: string | null;
    inputDeviceId: string | null;
    inputLabel: string | null;
    outputDeviceId: string | null;
    outputLabel: string | null;
  }): Promise<unknown> => ipcRenderer.invoke('phone:call-bridge-set', serial, cfg),
  callBridgeStatus: (): Promise<unknown> => ipcRenderer.invoke('phone:call-bridge-status'),
  onCallBridgeEvent: (cb: (ev: unknown) => void): (() => void) => {
    const listener = (_: IpcRendererEvent, ev: unknown) => cb(ev);
    ipcRenderer.on('phone:call-bridge-event', listener);
    // Starting the watcher also wires the broadcast (cheap: idle phones aren't polled).
    void ipcRenderer.invoke('phone:call-bridge-status').catch(() => {});
    return () => ipcRenderer.removeListener('phone:call-bridge-event', listener);
  },
  onCommsEvent: (cb: (ev: unknown) => void): (() => void) => {
    const listener = (_: IpcRendererEvent, ev: unknown) => cb(ev);
    ipcRenderer.on('phone:comms-event', listener);
    void ipcRenderer.invoke('phone:comms-subscribe');
    return () => {
      ipcRenderer.removeListener('phone:comms-event', listener);
      void ipcRenderer.invoke('phone:comms-unsubscribe');
    };
  },
  tryOpenApp: (serial: string, app: string): Promise<{ ok: boolean; message?: string }> => ipcRenderer.invoke('phone:try-open-app', serial, app),
  screenshot: (serial: string): Promise<{ ok: boolean; dataBase64?: string; message?: string }> => ipcRenderer.invoke('phone:screenshot', serial),
  installArtemis: (): Promise<unknown> => ipcRenderer.invoke('phone:artemis-install'),
  home: (serial: string): Promise<{ ok: boolean; message?: string }> => ipcRenderer.invoke('phone:home', serial),
  // Channel readers: messaging apps on the linked phone (Discord first), read by driving their UI.
  channelApps: (): Promise<Array<{ app: string; name: string }>> => ipcRenderer.invoke('phone:channel-apps'),
  channelCached: (app: string, conversationId?: string): Promise<unknown> => ipcRenderer.invoke('phone:channel-cached', app, conversationId),
  channelConversations: (app: string): Promise<unknown> => ipcRenderer.invoke('phone:channel-conversations', app),
  channelMessages: (app: string, conversation: unknown): Promise<unknown> => ipcRenderer.invoke('phone:channel-messages', app, conversation),
  channelSend: (app: string, conversation: unknown, text: string): Promise<unknown> => ipcRenderer.invoke('phone:channel-send', app, conversation, text),
  channelClip: (app: string, conversation: unknown): Promise<unknown> => ipcRenderer.invoke('phone:channel-clip', app, conversation),
  channelCachedClip: (app: string, conversationId: string): Promise<unknown> => ipcRenderer.invoke('phone:channel-cached-clip', app, conversationId),
  // Phone Use (CONTRACT-phone-use-2026-11-16 §3.1): { routes: [{ route, healthy, available, needs_you?, message?, needsYou?, covers }], chosen } or null.
  phoneRoutes: (serial: string): Promise<unknown> => ipcRenderer.invoke('phone:routes', serial),
  // "Control my iPhone by Bluetooth" (macOS): this Mac as a Bluetooth keyboard and mouse ("Allternit Keyboard").
  // Each returns { available, enabled, status: 'unavailable'|'off'|'blocked'|'refused'|'waiting'|'connected', connected, deviceName, message }.
  btMacStatus: (): Promise<unknown> => ipcRenderer.invoke('phone:bt-mac-status'),
  btMacPair: (): Promise<unknown> => ipcRenderer.invoke('phone:bt-mac-pair'),
  btMacDisconnect: (): Promise<unknown> => ipcRenderer.invoke('phone:bt-mac-disconnect'),
  usbStatus: (): Promise<unknown> => ipcRenderer.invoke('phone:usb-status'),
  usbPorts: (): Promise<string[]> => ipcRenderer.invoke('phone:usb-ports'),
  usbIdentify: (port: string): Promise<unknown> => ipcRenderer.invoke('phone:usb-identify', port),
  usbSetup: (port: string, ssid: string, password: string, name: string): Promise<unknown> =>
    ipcRenderer.invoke('phone:usb-setup', port, ssid, password, name),
  usbFirmware: (): Promise<unknown> => ipcRenderer.invoke('phone:usb-firmware'),
  usbCalibrate: (boardId: string): Promise<{ ok: boolean; message?: string }> => ipcRenderer.invoke('phone:usb-calibrate', boardId),
  usbStop: (boardId: string): Promise<{ ok: boolean; message?: string }> => ipcRenderer.invoke('phone:usb-stop', boardId),
  usbForget: (boardId: string, binding?: HostDeleteBinding): Promise<void> => ipcRenderer.invoke('phone:usb-forget', boardId, binding),
  onUsbDevices: (handler: (boards: unknown) => void): (() => void) => {
    const listener = (_: IpcRendererEvent, boards: unknown) => handler(boards);
    ipcRenderer.on('phone:usb-devices', listener);
    return () => ipcRenderer.removeListener('phone:usb-devices', listener);
  },
  onDevices: (handler: (phones: unknown) => void): (() => void) => {
    const listener = (_: IpcRendererEvent, phones: unknown) => handler(phones);
    ipcRenderer.on('phone:devices', listener);
    return () => ipcRenderer.removeListener('phone:devices', listener);
  },
  onPairing: (handler: (status: unknown) => void): (() => void) => {
    const listener = (_: IpcRendererEvent, status: unknown) => handler(status);
    ipcRenderer.on('phone:pairing', listener);
    return () => ipcRenderer.removeListener('phone:pairing', listener);
  },
};

// ─── Feature Flags ────────────────────────────────────────────────────────────

const featureFlagsAPI = {
  get: (key?: string): Promise<unknown> => ipcRenderer.invoke('featureFlags:get', key),
  set: (key: string, value: unknown): Promise<boolean> => ipcRenderer.invoke('featureFlags:set', key, value),
  onChanged: (handler: (key: string, value: unknown) => void): (() => void) => {
    const listener = (_: IpcRendererEvent, data: { key: string; value: unknown }) => handler(data.key, data.value);
    ipcRenderer.on('featureFlags:changed', listener);
    return () => ipcRenderer.removeListener('featureFlags:changed', listener);
  },
};

// ─── Installed apps (plan v3 lane 38; feature flag apps.install, default on) ──────

type AppTier = 'browser' | 'app' | 'full';
interface InstalledAppInfo {
  slug: string;
  name: string;
  tier: AppTier;
  menuBar: boolean;
  kind: 'mac-dock' | 'windows-start-menu' | 'linux-desktop-entry';
  launcherPath: string;
  iconPath: string | null;
  installedAt: string;
}

const appsAPI = {
  /** Adds the app's own launcher: macOS Dock app, Windows Start menu, Linux app menu. */
  install: (request: { slug: string; name: string; iconUrl?: string | null; tier: AppTier; menuBar?: boolean; url?: string | null }): Promise<
    | { ok: true; app: InstalledAppInfo }
    | { ok: false; error: 'disabled' | 'bad_slug' | 'bad_name' | 'unsupported_platform' | 'helper_missing' | 'install_failed'; message: string }
  > => ipcRenderer.invoke('apps:install', request),
  uninstall: (slug: string): Promise<{ ok: boolean; removed: boolean }> => ipcRenderer.invoke('apps:uninstall', slug),
  /** Opens the app in its own window (its own Dock helper on macOS). handoff = one-time session token (D15). */
  open: (slug: string, options?: { handoff?: string | null; url?: string | null }): Promise<{ ok: boolean; mode?: 'helper' | 'window'; error?: string }> =>
    ipcRenderer.invoke('apps:open', slug, options),
  reveal: (slug: string): Promise<{ ok: boolean }> => ipcRenderer.invoke('apps:reveal', slug),
  status: (slug: string): Promise<{ enabled: boolean; installed: InstalledAppInfo | null }> => ipcRenderer.invoke('apps:status', slug),
};

// ─── Persisted State ──────────────────────────────────────────────────────────

const stateAPI = {
  get: (key: string): Promise<unknown> => ipcRenderer.invoke('state:get', key),
  set: (key: string, value: unknown): Promise<boolean> => ipcRenderer.invoke('state:set', key, value),
  patch: (key: string, partial: unknown): Promise<boolean> => ipcRenderer.invoke('state:patch', key, partial),
  onChanged: (handler: (key: string, value: unknown) => void): (() => void) => {
    const listener = (_: IpcRendererEvent, data: { key: string; value: unknown }) => handler(data.key, data.value);
    ipcRenderer.on('state:changed', listener);
    return () => ipcRenderer.removeListener('state:changed', listener);
  },
};

// ─── Find in Page ─────────────────────────────────────────────────────────────

type FindInPageResult = { requestId: number; activeMatchOrdinal: number; matches: number; finalUpdate: boolean };

const findInPageAPI = {
  search: (text: string, options?: { forward?: boolean; matchCase?: boolean }): Promise<void> =>
    ipcRenderer.invoke('window:find-in-page', text, options),
  next: (): Promise<void> => ipcRenderer.invoke('window:find-in-page', undefined, { findNext: true }),
  previous: (): Promise<void> => ipcRenderer.invoke('window:find-in-page', undefined, { forward: false, findNext: true }),
  stop: (keepSelection?: boolean): Promise<void> => ipcRenderer.invoke('window:find-stop', keepSelection),
  onResult: (handler: (result: FindInPageResult) => void): (() => void) => {
    const listener = (_: IpcRendererEvent, result: FindInPageResult) => handler(result);
    ipcRenderer.on('window:find-result', listener);
    return () => ipcRenderer.removeListener('window:find-result', listener);
  },
};

// ─── Locale / i18n ────────────────────────────────────────────────────────────

const localeAPI = {
  get: (): Promise<string> => ipcRenderer.invoke('locale:get'),
  set: (locale: string): Promise<boolean> => ipcRenderer.invoke('locale:set', locale),
  onChanged: (handler: (locale: string) => void): (() => void) => {
    const listener = (_: IpcRendererEvent, locale: string) => handler(locale);
    ipcRenderer.on('locale:changed', listener);
    return () => ipcRenderer.removeListener('locale:changed', listener);
  },
};

// ─── Menu Bar + Startup on Login ──────────────────────────────────────────────

const menuBarAPI = {
  getMode: (): Promise<boolean> => ipcRenderer.invoke('menuBar:getMode'),
  setMode: (enabled: boolean): Promise<boolean> => ipcRenderer.invoke('menuBar:setMode', enabled),
  onModeChanged: (handler: (enabled: boolean) => void): (() => void) => {
    const listener = (_: IpcRendererEvent, enabled: boolean) => handler(enabled);
    ipcRenderer.on('menuBar:modeChanged', listener);
    return () => ipcRenderer.removeListener('menuBar:modeChanged', listener);
  },
};

const startupAPI = {
  getOnLogin: (): Promise<boolean> => ipcRenderer.invoke('startup:getOnLogin'),
  setOnLogin: (enabled: boolean): Promise<boolean> => ipcRenderer.invoke('startup:setOnLogin', enabled),
};

/** Windows/Linux: keep serving live links from the tray after the last window closes. */
const trayAPI = {
  getKeepRunning: (): Promise<boolean> => ipcRenderer.invoke('tray:getKeepRunning'),
  setKeepRunning: (enabled: boolean): Promise<boolean> => ipcRenderer.invoke('tray:setKeepRunning', enabled),
  onKeepRunningChanged: (cb: (enabled: boolean) => void): (() => void) => {
    const handler = (_e: unknown, enabled: boolean) => cb(enabled);
    ipcRenderer.on('tray:keepRunningChanged', handler);
    return () => ipcRenderer.removeListener('tray:keepRunningChanged', handler);
  },
  /** Fires once per run when a live link starts with keep-running off (not macOS). */
  onKeepRunningHint: (cb: (hint: { message: string }) => void): (() => void) => {
    const handler = (_e: unknown, hint: { message: string }) => cb(hint);
    ipcRenderer.on('tray:keepRunningHint', handler);
    return () => ipcRenderer.removeListener('tray:keepRunningHint', handler);
  },
};

/** Mirrors main/control-tray-window.ts CONTROL_TABS / OpenControlDetail. */
export type ControlTrayTab = 'overview' | 'requests' | 'activity' | 'computers';
export interface ControlTrayOpenDetail { tab: ControlTrayTab | null; requestId: string | null }

/**
 * Control tray popover (Control plan B6a, PLAN D9). The popover page
 * (ai `/tray/control`) and the main window use these; main checks the
 * sender (hide and quit: the popover only).
 */
const controlTrayAPI = {
  /** Show the main window on the Control view, optionally on a tab or a request. */
  openControl: (options?: { tab?: ControlTrayTab; requestId?: string }): Promise<void> =>
    ipcRenderer.invoke('control-tray:open-control', options ?? null),
  hide: (): Promise<void> => ipcRenderer.invoke('control-tray:hide'),
  /** Pending control requests: menu-bar title on macOS, tooltip everywhere, Linux menu row. */
  setBadge: (count: number): Promise<void> => ipcRenderer.invoke('control-tray:set-badge', count),
  /** The popover footer's Quit (same as the tray menu's last item). */
  quit: (): Promise<void> => ipcRenderer.invoke('control-tray:quit'),
  /** Popover: fires each time it opens (refresh the request list). */
  onShown: (callback: () => void): (() => void) => {
    const listener = () => callback();
    ipcRenderer.on('control-tray:shown', listener);
    return () => ipcRenderer.removeListener('control-tray:shown', listener);
  },
  /** Main window: open the Control view (sent by openControl from the popover). */
  onOpenControl: (callback: (detail: ControlTrayOpenDetail) => void): (() => void) => {
    const listener = (_: IpcRendererEvent, detail: ControlTrayOpenDetail) => callback(detail);
    ipcRenderer.on('control-tray:open-control', listener);
    return () => ipcRenderer.removeListener('control-tray:open-control', listener);
  },
};

/** Start anywhere: Settings "Allow new sessions from my other devices" (on by default). */
const remoteStartAPI = {
  get: (): Promise<boolean> => ipcRenderer.invoke('remote-start:get'),
  set: (enabled: boolean): Promise<boolean> => ipcRenderer.invoke('remote-start:set', enabled),
  onChanged: (cb: (enabled: boolean) => void): (() => void) => {
    const handler = (_e: unknown, enabled: boolean) => cb(enabled);
    ipcRenderer.on('remote-start:changed', handler);
    return () => ipcRenderer.removeListener('remote-start:changed', handler);
  },
};

/** Settings "Let my devices see and control this computer" (off by default). */
const screenSharingAPI = {
  get: (): Promise<boolean> => ipcRenderer.invoke('screen-sharing:get'),
  set: (enabled: boolean): Promise<boolean> => ipcRenderer.invoke('screen-sharing:set', enabled),
  onChanged: (cb: (enabled: boolean) => void): (() => void) => {
    const handler = (_e: unknown, enabled: boolean) => cb(enabled);
    ipcRenderer.on('screen-sharing:changed', handler);
    return () => ipcRenderer.removeListener('screen-sharing:changed', handler);
  },
};

/** Settings "Stay reachable after you quit" (Desktop keeps running in the menu bar / tray). */
const backgroundOnQuitAPI = {
  get: (): Promise<boolean> => ipcRenderer.invoke('background-on-quit:get'),
  set: (enabled: boolean): Promise<boolean> => ipcRenderer.invoke('background-on-quit:set', enabled),
  onChanged: (cb: (enabled: boolean) => void): (() => void) => {
    const handler = (_e: unknown, enabled: boolean) => cb(enabled);
    ipcRenderer.on('background-on-quit:changed', handler);
    return () => ipcRenderer.removeListener('background-on-quit:changed', handler);
  },
};

// ─── MCP Host ────────────────────────────────────────────────────────────────

// ─── Research Backend ────────────────────────────────────────────────────────

const researchAPI = {
  getStatus: (): Promise<{ running: boolean; ready: boolean }> =>
    ipcRenderer.invoke('research:get-status'),
  start: (): Promise<boolean> => ipcRenderer.invoke('research:start'),
  stop: (): Promise<void> => ipcRenderer.invoke('research:stop'),
};

const mcpAPI = {
  listServers: (): Promise<unknown[]> => ipcRenderer.invoke('mcp:list-servers'),
  listTools: (serverId?: string): Promise<unknown[]> => ipcRenderer.invoke('mcp:list-tools', serverId),
  callTool: (serverId: string, toolName: string, args: unknown): Promise<{ success: boolean; result?: unknown; error?: string }> =>
    ipcRenderer.invoke('mcp:call-tool', serverId, toolName, args),
  addServer: (id: string, config: unknown): Promise<{ success: boolean; error?: string }> =>
    ipcRenderer.invoke('mcp:add-server', id, config),
  removeServer: (id: string): Promise<{ success: boolean; error?: string }> =>
    ipcRenderer.invoke('mcp:remove-server', id),
  onServerReady: (handler: (data: { serverId: string; tools: unknown[] }) => void): (() => void) => {
    const listener = (_: IpcRendererEvent, data: unknown) => handler(data as { serverId: string; tools: unknown[] });
    ipcRenderer.on('mcp:server-ready', listener);
    return () => ipcRenderer.removeListener('mcp:server-ready', listener);
  },
  onServerError: (handler: (data: { serverId: string; error: string }) => void): (() => void) => {
    const listener = (_: IpcRendererEvent, data: unknown) => handler(data as { serverId: string; error: string });
    ipcRenderer.on('mcp:server-error', listener);
    return () => ipcRenderer.removeListener('mcp:server-error', listener);
  },
};

// ─── Mini-apps (install / start / stop / status) ─────────────────────────────

type MiniAppInstallProgress = { id: string; line: string; type: 'stdout' | 'stderr' | 'info' };
type MiniAppInstallResult  = { success: boolean; error?: string };
type MiniAppStatus         = { managed: boolean; running: boolean; port: number | null };
type MiniAppRuntimeRegistration = { id: string; name: string; version?: string; installCommand?: string; startCommand?: string; stopCommand?: string; healthUrl?: string; permissions?: { network?: string[]; filesystem?: string[]; secrets?: string[]; processes?: boolean }; oauth?: Record<string, unknown> };
type MiniAppReleaseInstallOptions = { registryUrl: string; id: string; version?: string };
type MiniAppReleaseInstallResult = { success: boolean; error?: string; id: string; version?: string; previousVersion?: string; rolledBack?: boolean };
type MiniAppReleaseInstallInfo = { id: string; currentVersion?: string; previousVersion?: string; healthy: boolean; releases: Record<string, { installedAt: string; sha256: string; signature: string; publisherKey: string; healthy: boolean }> };
type MiniAppOAuthProvider = { authorizationUrl: string; tokenUrl: string; revocationUrl?: string; clientId: string; scopes: string[]; additionalAuthParams?: Record<string, string> };
type MiniAppOAuthAccountMetadata = { appId: string; providerId: string; accountId: string; scopes: string[]; expiresAt?: string; createdAt: string; lastRefreshedAt?: string; needsReauth: boolean };
type MiniAppOAuthFlowResult = { flowId: string; success: boolean; error?: string; scopes?: string[]; expiresAt?: string; appId: string; providerId: string; accountId: string };

const miniAppsAPI = {
  install: (id: string): Promise<MiniAppInstallResult> =>
    ipcRenderer.invoke('miniApps:install', id),
  start: (id: string): Promise<MiniAppInstallResult> =>
    ipcRenderer.invoke('miniApps:start', id),
  stop: (id: string): Promise<{ success: boolean }> =>
    ipcRenderer.invoke('miniApps:stop', id),
  getStatus: (id: string): Promise<MiniAppStatus> =>
    ipcRenderer.invoke('miniApps:getStatus', id),
  launchDesktop: (id: string): Promise<MiniAppInstallResult> =>
    ipcRenderer.invoke('miniApps:launchDesktop', id),
  getApproval: (id: string, registration?: MiniAppRuntimeRegistration): Promise<{ approved: boolean; fingerprint?: string; approvedAt?: string }> =>
    ipcRenderer.invoke('miniApps:getApproval', id, registration),
  reviewAndApprove: (registration: MiniAppRuntimeRegistration): Promise<{ success: boolean; approved: boolean; fingerprint?: string; error?: string }> =>
    ipcRenderer.invoke('miniApps:reviewAndApprove', registration),
  revokeApproval: (id: string): Promise<{ success: boolean }> =>
    ipcRenderer.invoke('miniApps:revokeApproval', id),
  setSecret: (id: string, name: string, value: string): Promise<{ success: boolean; error?: string }> =>
    ipcRenderer.invoke('miniApps:setSecret', id, name, value),
  listSecrets: (id: string): Promise<string[]> => ipcRenderer.invoke('miniApps:listSecrets', id),
  deleteSecret: (id: string, name: string): Promise<{ success: boolean }> => ipcRenderer.invoke('miniApps:deleteSecret', id, name),
  removeRuntime: (id: string): Promise<{ success: boolean; error?: string }> => ipcRenderer.invoke('miniApps:removeRuntime', id),
  rollbackRuntime: (id: string): Promise<{ success: boolean; error?: string }> => ipcRenderer.invoke('miniApps:rollbackRuntime', id),
  installRelease: (options: MiniAppReleaseInstallOptions): Promise<MiniAppReleaseInstallResult> =>
    ipcRenderer.invoke('miniApps:installRelease', options),
  rollbackRelease: (id: string, registryUrl?: string): Promise<{ success: boolean; error?: string; currentVersion?: string }> =>
    ipcRenderer.invoke('miniApps:rollbackRelease', id, registryUrl),
  removeRelease: (id: string, registryUrl?: string): Promise<{ success: boolean; error?: string }> =>
    ipcRenderer.invoke('miniApps:removeRelease', id, registryUrl),
  listReleaseInstalls: (): Promise<MiniAppReleaseInstallInfo[]> => ipcRenderer.invoke('miniApps:listReleaseInstalls'),
  getReleaseInstall: (id: string): Promise<MiniAppReleaseInstallInfo | null> => ipcRenderer.invoke('miniApps:getReleaseInstall', id),
  oauthStart: (appId: string, providerId: string, provider: MiniAppOAuthProvider, accountId: string): Promise<{ flowId?: string; error?: string }> =>
    ipcRenderer.invoke('miniApps:oauthStart', appId, providerId, provider, accountId),
  oauthCancel: (flowId: string): Promise<{ success: boolean }> => ipcRenderer.invoke('miniApps:oauthCancel', flowId),
  oauthAccounts: (appId: string): Promise<MiniAppOAuthAccountMetadata[]> => ipcRenderer.invoke('miniApps:oauthAccounts', appId),
  oauthDisconnect: (appId: string, providerId: string, accountId: string): Promise<{ success: boolean; error?: string }> =>
    ipcRenderer.invoke('miniApps:oauthDisconnect', appId, providerId, accountId),
  onOAuthComplete: (handler: (result: MiniAppOAuthFlowResult) => void): (() => void) => {
    const listener = (_: IpcRendererEvent, result: MiniAppOAuthFlowResult) => handler(result);
    ipcRenderer.on('miniApps:oauth-complete', listener);
    return () => ipcRenderer.removeListener('miniApps:oauth-complete', listener);
  },
  onProgress: (handler: (p: MiniAppInstallProgress) => void): (() => void) => {
    const listener = (_: IpcRendererEvent, p: MiniAppInstallProgress) => handler(p);
    ipcRenderer.on('miniApps:install-progress', listener);
    return () => ipcRenderer.removeListener('miniApps:install-progress', listener);
  },
};

export interface HermesRoutingExportResult {
  success: boolean;
  path: string;
  backupPath?: string;
  replaced: boolean;
  error?: string;
}

// ACI → Hermes export bridge: the renderer fetches the generated
// provider_routing YAML from the gateway admin API, the main process splices
// it into ~/.hermes/config.yaml.
const hermesRoutingAPI = {
  export: (routingYaml: string): Promise<HermesRoutingExportResult> =>
    ipcRenderer.invoke('hermesRouting:export', routingYaml),
};

// ─── Voice call-mode dictation ────────────────────────────────────────────────
// macOS-first native dictation bridge. When unavailable, the renderer falls
// back to the browser's Web Speech API through the existing useSTT() hook.

const voiceAPI = {
  isAvailable: (): Promise<boolean> => ipcRenderer.invoke('voice:is-available'),
  /** Local Voice Session endpoint (ws URL + per-run token) for allternit-ai's voice client. */
  getSessionEndpoint: (): Promise<{ httpUrl: string; wsUrl: string; port: number; token?: string } | null> =>
    ipcRenderer.invoke('voice:session-endpoint'),
  startDictation: (): Promise<{ success: boolean; error?: string }> =>
    ipcRenderer.invoke('voice:start-dictation'),
  stopDictation: (): Promise<void> => ipcRenderer.invoke('voice:stop-dictation'),
  transcribe: (wav: ArrayBuffer): Promise<{ text?: string; error?: string; status?: 'downloading' }> =>
    ipcRenderer.invoke('voice:transcribe', wav),
  onTranscript: (callback: (event: { text: string; isFinal: boolean }) => void): (() => void) => {
    const handler = (_: IpcRendererEvent, event: { text: string; isFinal: boolean }) => callback(event);
    ipcRenderer.on('voice:transcript', handler);
    return () => ipcRenderer.off('voice:transcript', handler);
  },
};

// ─── Worker Bus (renderer → main → worker round-trip) ────────────────────────

const workerAPI = {
  send: (workerName: string, message: unknown): Promise<{ success: boolean; result?: unknown; error?: string }> =>
    ipcRenderer.invoke('worker:send', workerName, message),
  list: (): Promise<string[]> => ipcRenderer.invoke('worker:list'),
};

// ─── HyperFrames ─────────────────────────────────────────────────────────────

const hyperframesAPI = {
  check: (): Promise<{ available: boolean; version?: string }> =>
    ipcRenderer.invoke('hyperframes:check'),
  render: (
    html: string,
    options?: { format?: 'mp4' | 'mov' | 'webm'; fps?: number; width?: number; height?: number }
  ): Promise<{ success: boolean; savedPath?: string; error?: string }> =>
    ipcRenderer.invoke('hyperframes:render', html, options ?? {}),
  onProgress: (handler: (message: string) => void): (() => void) => {
    const listener = (_: IpcRendererEvent, msg: string) => handler(msg);
    ipcRenderer.on('hyperframes:progress', listener);
    return () => ipcRenderer.removeListener('hyperframes:progress', listener);
  },
};

// ─── Motion artifacts: export MP4 with the local ffmpeg ───────────────────────

const motionAPI = {
  check: (): Promise<{ ffmpeg: boolean }> => ipcRenderer.invoke('motion:check'),
  begin: (opts: { fps: number; width: number; height: number; frames: number }): Promise<{ id: string }> =>
    ipcRenderer.invoke('motion:begin', opts),
  frame: (id: string, index: number, jpeg: ArrayBuffer): Promise<void> => ipcRenderer.invoke('motion:frame', id, index, jpeg),
  finish: (id: string, opts: { title: string }): Promise<{ success: boolean; savedPath?: string; error?: string; cancelled?: boolean }> =>
    ipcRenderer.invoke('motion:finish', id, opts),
  abort: (id: string): Promise<void> => ipcRenderer.invoke('motion:abort', id),
};

// ─── Artifact preview capture ────────────────────────────────────────────────
// A real render of a site an agent built, as a picture it can look at.

const artifactPreviewAPI = {
  capture: (req: { html: string; width?: number; height?: number; fullPage?: boolean }): Promise<{
    ok: boolean;
    image?: string;
    width?: number;
    height?: number;
    error?: string;
  }> => ipcRenderer.invoke('artifact-preview:capture', req),
  /** Serve a Build page at an allternit-preview:// URL with its own CSP (CDNs load). */
  host: (html: string): Promise<{ ok: true; url: string } | { ok: false; error: string }> =>
    ipcRenderer.invoke('artifact-preview:host', html),
};

// ─── Browser API Capture ─────────────────────────────────────────────────────
// Records network traffic from the ACI browser and returns a HAR archive for
// the platform's HAR-derived API service.

const browserCaptureAPI = {
  isAvailable: (): Promise<boolean> => ipcRenderer.invoke('browser-capture:is-available'),
  start: (options?: { filterUrls?: string[] }): Promise<{ success: boolean; sessionId?: string; error?: string }> =>
    ipcRenderer.invoke('browser-capture:start', options),
  stop: (sessionId: string): Promise<{ success: boolean; har?: string; error?: string }> =>
    ipcRenderer.invoke('browser-capture:stop', sessionId),
};

// ─── Teach (Teach v2) ────────────────────────────────────────────────────────
// Records HAR + action timeline + local snapshots + narration. Also driven by
// the global Cmd/Ctrl+Shift+R hotkey and the floating record bar.

type TeachEvent =
  | { t: number; kind: 'navigate'; url: string; title?: string }
  | { t: number; kind: 'click'; url?: string; label: string; role?: string; selector?: string; id?: string; name?: string; frame?: string; tag?: string; type?: string }
  | { t: number; kind: 'input'; url?: string; label: string; field?: string; valuePreview?: string; id?: string; name?: string; frame?: string; tag?: string; type?: string }
  | { t: number; kind: 'key'; url?: string; key: string; label?: string; frame?: string }
  | { t: number; kind: 'select'; url?: string; label: string; value: string; css?: string; frame?: string }
  | { t: number; kind: 'upload'; url?: string; label: string; fileName: string; css?: string }
  | { t: number; kind: 'download'; url?: string; fileName: string; fromUrl?: string }
  | { t: number; kind: 'copy'; url?: string; textPreview: string }
  | { t: number; kind: 'paste'; url?: string; label: string; css?: string }
  | { t: number; kind: 'app'; app: string; window?: string }
  | { t: number; kind: 'snapshot'; id: string }
  | { t: number; kind: 'narration'; text: string };
interface TeachRecording { sessionId: string; startedAt: number; endedAt: number; har: string; events: TeachEvent[]; narration?: string; snapshotsSkipped?: boolean }
interface TeachStateInfo { recording: boolean; sessionId?: string; startedAt?: number; narration: boolean }

const teachDeliveredSessions = new Set<string>();
const teachAPI = {
  isAvailable: (): Promise<boolean> => ipcRenderer.invoke('teach:is-available'),
  start: (opts?: { narration?: boolean; filterUrls?: string[] }): Promise<{ success: boolean; sessionId?: string; error?: string }> =>
    ipcRenderer.invoke('teach:start', opts),
  stop: (): Promise<{ success: boolean; recording?: TeachRecording; error?: string }> =>
    ipcRenderer.invoke('teach:stop'),
  setNarration: (on: boolean): Promise<void> => ipcRenderer.invoke('teach:set-narration', on),
  getSnapshot: (id: string): Promise<string | null> => ipcRenderer.invoke('teach:get-snapshot', id),
  /** Wait for the next finished download whose name matches a glob (a Teach run's expect_download step). */
  waitForDownload: (pattern: string, timeoutMs?: number): Promise<{ ok: boolean; fileName?: string; savePath?: string; error?: string }> =>
    ipcRenderer.invoke('teach:wait-download', pattern, timeoutMs),
  onState: (cb: (s: TeachStateInfo) => void): (() => void) => {
    const listener = (_event: IpcRendererEvent, s: TeachStateInfo) => cb(s);
    ipcRenderer.on('teach:state', listener);
    void ipcRenderer.invoke('teach:get-state').then((s: TeachStateInfo) => { if (s?.recording) cb(s); }).catch(() => {});
    return () => ipcRenderer.removeListener('teach:state', listener);
  },
  // A recording stopped from the bar/hotkey can finish before the Teach view
  // mounts, so a late subscriber also receives one undelivered recording.
  onFinished: (cb: (r: TeachRecording) => void): (() => void) => {
    const deliver = (r: TeachRecording | null) => {
      if (!r || teachDeliveredSessions.has(r.sessionId)) return;
      teachDeliveredSessions.add(r.sessionId);
      try { cb(r); } finally { ipcRenderer.send('teach:ack', r.sessionId); }
    };
    const listener = (_event: IpcRendererEvent, r: TeachRecording) => deliver(r);
    ipcRenderer.on('teach:finished', listener);
    void ipcRenderer.invoke('teach:take-pending').then(deliver).catch(() => {});
    return () => ipcRenderer.removeListener('teach:finished', listener);
  },
};

// ─── Expose ───────────────────────────────────────────────────────────────────

const screenContextAPI = {
  /** Last-used non-Allternit window as {kind:'window'} or {kind:'unavailable'}; never prompts for permission. */
  captureWindow: (): Promise<unknown> => ipcRenderer.invoke('screen-context:capture-window'),
};

// Live links this computer hosts (main/share-manager.ts). Results are {ok:true,...} | {ok:false,error,message}.
type ShareView = {
  id: string; subdomain: string; url: string; shareUrl: string; token: string | null; port: number;
  subject: 'app' | 'mcp'; authMode: 'token' | 'public'; label: string | null;
  state: 'connected' | 'reconnecting' | 'paused' | 'stopped'; connections: number;
  lastHeartbeatAt: number | null; lastError: string | null; stopReason: string | null;
};
type ShareFailure = { ok: false; error: string; message: string; details?: unknown };
type ShareEvent = { type: 'share'; share: ShareView } | { type: 'removed'; id: string };

const sharesAPI = {
  /** Flag `share.live` (default on). */
  status: (): Promise<{ enabled: boolean }> => ipcRenderer.invoke('shares:status'),
  start: (request: {
    port?: number; appSlug?: string; subject?: 'app' | 'mcp'; authMode?: 'token' | 'public'; label?: string; artifactId?: string;
  }): Promise<{ ok: true; share: ShareView } | ShareFailure> => ipcRenderer.invoke('shares:start', request),
  list: (): Promise<ShareView[]> => ipcRenderer.invoke('shares:list'),
  pause: (id: string): Promise<{ ok: true; share: ShareView } | ShareFailure> => ipcRenderer.invoke('shares:pause', id),
  resume: (id: string): Promise<{ ok: true; share: ShareView } | ShareFailure> => ipcRenderer.invoke('shares:resume', id),
  stop: (id: string): Promise<{ ok: true; stopped: true } | ShareFailure> => ipcRenderer.invoke('shares:stop', id),
  rotate: (id: string): Promise<{ ok: true; share: ShareView } | ShareFailure> => ipcRenderer.invoke('shares:rotate', id),
  /** Status changes (connected, reconnecting, paused, stopped, token rotated) and removals. */
  onEvent: (callback: (event: ShareEvent) => void): (() => void) => {
    const handler = (_: IpcRendererEvent, event: ShareEvent) => callback(event);
    ipcRenderer.on('shares:event', handler);
    return () => ipcRenderer.off('shares:event', handler);
  },
};

const allternitDesktopAPI = {
  /** Main asks Leave or Stay when an editor blocks a close (will-prevent-unload). */
  promptsBeforeUnload: true,
  sdk: sdkAPI,
  connection: connectionAPI,
  backend: backendAPI,
  engines: enginesAPI,
  systemOne: systemOneAPI,
  vm: vmAPI,
  window: windowAPI,
  store: storeAPI,
  state: stateAPI,
  app: appAPI,
  links: linksAPI,
  auth: authAPI,
  devicePairing: devicePairingAPI,
  mesh: meshAPI,
  filesDrive: filesDriveAPI,
  shell: shellAPI,
  islandBar: islandBarAPI,
  point: pointAPI,
  pointOverlay: pointOverlayAPI,
  /** `window.allternit.stopAllHotkey` — Stop all hotkey status for Safety settings. */
  stopAllHotkey: stopAllHotkeyAPI,
  /** Short form for the Safety settings: the Stop all hotkey's current status. */
  stopAllHotkeyStatus: stopAllHotkeyAPI.status,
  office: officeAPI,
  officeAddins: officeAddinsAPI,
  theme: themeAPI,
  extension: extensionAPI,
  tunnel: tunnelAPI,
  permissionGuide: permissionGuideAPI,
  phones: phonesAPI,
  macHost: macHostAPI,
  winHost: winHostAPI,
  phoneLink: phoneLinkAPI,
  selfhost: selfhostAPI,
  featureFlags: featureFlagsAPI,
  findInPage: findInPageAPI,
  locale: localeAPI,
  menuBar: menuBarAPI,
  startup: startupAPI,
  // Windows/Linux only: macOS keeps the app in the Dock when windows close, so the setting would do nothing there.
  ...(process.platform === "darwin" ? {} : { tray: trayAPI }),
  controlTray: controlTrayAPI,
  remoteStart: remoteStartAPI,
  screenSharing: screenSharingAPI,
  backgroundOnQuit: backgroundOnQuitAPI,
  mcp: mcpAPI,
  research: researchAPI,
  worker: workerAPI,
  hyperframes: hyperframesAPI,
  motion: motionAPI,
  miniApps: miniAppsAPI,
  apps: appsAPI,
  hermesRouting: hermesRoutingAPI,
  aciImage: {
    read: (id: string) => ipcRenderer.invoke('aci-image:read', id),
    show: () => ipcRenderer.invoke('aci-image:show'),
    run: (request: { requestId: string; sessionId: string; prompt: string; timeoutMs?: number }) => ipcRenderer.invoke('aci-image:run', request),
    cancel: (requestId: string) => ipcRenderer.invoke('aci-image:cancel', requestId),
    onProgress: (callback: (progress: unknown) => void) => {
      const listener = (_event: Electron.IpcRendererEvent, progress: unknown) => callback(progress);
      ipcRenderer.on('aci-image:progress', listener);
      return () => ipcRenderer.removeListener('aci-image:progress', listener);
    },
  },
  browserCapture: browserCaptureAPI,
  teach: teachAPI,
  artifactPreview: artifactPreviewAPI,
  voice: voiceAPI,
  voiceKeys: voiceKeysAPI,
  meetings: meetingsAPI,
  presence: presenceAPI,
  screenContext: screenContextAPI,
  shares: sharesAPI,
};

// OS host (plan D7): `window.allternit.os` exists only when main says it is the
// AllternitOS host. Everywhere else the key is absent.
// Device accounts (plan D8, main/os-accounts.ts): the passcode goes to main
// and on to the in-image authority. The osp1 person proof stays in main (it
// is attached to approvals and consents there); verify answers only
// {ok, locked?, retryAfterSecs?}. onPasscodeRequest: main asks the lock UI for the passcode when an
// approve or consent needs a person; answer with account.verify(passcode),
// or cancelPasscode(id) when the person dismisses the prompt.
type OsAccountFailure = { ok: false; reason: string; retry_after_secs?: number };
type OsAccountSummary = { account_id: string; name: string; created_at: number };
const osHostAPI = ipcRenderer.sendSync('os:is-host') === true
  ? {
      host: 'os' as const,
      ready: (): void => { ipcRenderer.send('os:ready'); },
      bootLog: (): Promise<string[]> => ipcRenderer.invoke('os:boot-log'),
      account: {
        list: (): Promise<{ ok: true; accounts: OsAccountSummary[] } | OsAccountFailure> => ipcRenderer.invoke('os:account-list'),
        create: (passcode: string, name?: string): Promise<({ ok: true; signedIn: boolean } & OsAccountSummary) | OsAccountFailure> =>
          ipcRenderer.invoke('os:account-create', passcode, name),
        verify: (passcode: string, accountId?: string): Promise<{ ok: boolean; locked?: boolean; retryAfterSecs?: number }> =>
          ipcRenderer.invoke('os:account-verify', passcode, accountId),
      },
      setKeyboardLayout: (layout: string): Promise<{ ok: true } | { ok: false; reason: string }> =>
        ipcRenderer.invoke('os:set-keyboard-layout', layout),
      /** The paired runtime id that computer:<id> control leases name; null before pairing. */
      machineId: (): Promise<string | null> => ipcRenderer.invoke('os:machine-id'),
      onPasscodeRequest: (callback: (request: { id: string; reason: string }) => void): (() => void) => {
        const listener = (_event: Electron.IpcRendererEvent, request: { id: string; reason: string }) => callback(request);
        ipcRenderer.on('os:passcode-request', listener);
        return () => { ipcRenderer.removeListener('os:passcode-request', listener); };
      },
      cancelPasscode: (id: string): void => { ipcRenderer.send('os:passcode-cancel', id); },
      /** One `d2: ` console line (main refuses anything else). */
      log: (line: string): void => { ipcRenderer.send('os:log', line); },
    }
  : null;

contextBridge.exposeInMainWorld('allternit', osHostAPI ? { ...allternitDesktopAPI, os: osHostAPI } : allternitDesktopAPI);

// Temporary diagnostic: log a stack trace for native window.close() calls
// (e.g. TerminalClerkPage.tsx's self-close), which bypass windowAPI.close above.
const nativeWindowClose = window.close.bind(window);
window.close = () => {
  console.warn('[preload] native window.close() invoked', new Error('trace').stack);
  nativeWindowClose();
};

// ─── allternitSidecar bridge ──────────────────────────────────────────────────
// The platform renderer calls window.allternitSidecar to detect Electron and
// discover the credential-brokering gizzi-code URL. This is the well-known
// interface defined in surfaces/ai.allternit.com/src/lib/globals.d.ts.
contextBridge.exposeInMainWorld('allternitSidecar', {
  getStatus: (): Promise<'stopped' | 'starting' | 'running' | 'error' | 'crashed'> =>
    ipcRenderer.invoke('sidecar:get-status'),
  getApiUrl: (): Promise<string | undefined> =>
    ipcRenderer.invoke('sidecar:get-api-url'),
});

declare global {
  interface Window {
    allternit: typeof allternitDesktopAPI;
    allternitSidecar: {
      getStatus: () => Promise<'stopped' | 'starting' | 'running' | 'error' | 'crashed'>;
      getApiUrl: () => Promise<string | undefined>;
    };
  }
}

console.log('[preload] Allternit Desktop preload loaded.');

// Small, purpose-specific bridge for the independent desktop companion windows.
contextBridge.exposeInMainWorld('allternitCompanion', {
  getState: () => ipcRenderer.invoke('companion:get'),
  update: (patch: { enabled?: boolean; size?: number; agentId?: string | null; roam?: boolean }) => ipcRenderer.invoke('companion:update', patch),
  resetPosition: () => ipcRenderer.invoke('companion:reset'),
  open: (panel: 'chat' | 'settings' = 'chat') => ipcRenderer.invoke('companion:open', panel),
  close: () => ipcRenderer.invoke('companion:close'),
  menu: () => ipcRenderer.invoke('companion:menu'),
  drag: (phase: 'start' | 'move' | 'end') => ipcRenderer.send('companion:drag', phase),
  // A bot dragged out of the app window: the pet follows the cursor until the
  // drop, then Quick Work opens there. 'back' = the cursor came back inside.
  carry: (phase: 'start' | 'drop' | 'back' | 'cancel', agentId?: string) => ipcRenderer.send('companion:carry', { phase, agentId }),
  setHeight: (height: number) => ipcRenderer.send('companion:height', height),
  ignoreMouse: (ignore: boolean) => ipcRenderer.send('companion:ignore-mouse', ignore),
  onState: (callback: (state: unknown) => void) => {
    const listener = (_event: IpcRendererEvent, state: unknown) => callback(state);
    ipcRenderer.on('companion:state', listener);
    return () => ipcRenderer.removeListener('companion:state', listener);
  },
  // Desktop pet activity. The app window reports its pet state; the pet window
  // plays it, shows the unread badge and walks when roaming.
  activity: {
    report: (state: string) => ipcRenderer.send('companion:activity', state),
    get: () => ipcRenderer.invoke('companion:activity-get'),
    on: (callback: (activity: unknown) => void) => {
      const listener = (_event: IpcRendererEvent, activity: unknown) => callback(activity);
      ipcRenderer.on('companion:activity', listener);
      return () => ipcRenderer.removeListener('companion:activity', listener);
    },
    setReducedMotion: (reduced: boolean) => ipcRenderer.send('companion:motion-pref', reduced),
  },
  toggleMain: () => ipcRenderer.invoke('companion:toggle-main'),
  // Pet offers (pet-offers-v1). Renderers hear which offer shows (never its
  // screen text), mute an app, accept, edit the device-local settings and the
  // block list. Only the app window may report an in-app failure.
  offers: {
    onOffer: (callback: (offer: unknown) => void) => {
      const listener = (_event: IpcRendererEvent, offer: unknown) => callback(offer ?? null);
      ipcRenderer.on('companion:offer-state', listener);
      return () => ipcRenderer.removeListener('companion:offer-state', listener);
    },
    current: () => ipcRenderer.invoke('companion:offer-current'),
    mute: (appId?: string) => ipcRenderer.invoke('companion:offer-mute', appId),
    accept: (id: string) => ipcRenderer.invoke('companion:offer-accept', id),
    getSettings: () => ipcRenderer.invoke('companion:offer-settings-get'),
    setSettings: (patch: Record<string, unknown>) => ipcRenderer.invoke('companion:offer-settings-set', patch),
    listApps: () => ipcRenderer.invoke('companion:apps'),
    report: (offer: Record<string, unknown>) => ipcRenderer.invoke('companion:offer', offer),
  },
  // System drawer (Settings → Developer). The app window reports its summary
  // and hears "open"; the pet reads it for its dot, hovers and clicks the dot.
  system: {
    report: (summary: unknown) => ipcRenderer.send('companion:system-report', summary),
    get: () => ipcRenderer.invoke('companion:system-get'),
    on: (callback: (summary: unknown) => void) => {
      const listener = (_event: IpcRendererEvent, summary: unknown) => callback(summary);
      ipcRenderer.on('companion:system', listener);
      return () => ipcRenderer.removeListener('companion:system', listener);
    },
    hover: (on: boolean) => ipcRenderer.send('companion:system-hover', on),
    open: () => ipcRenderer.invoke('companion:system-open'),
    onOpen: (callback: (tab: string | null) => void) => {
      const listener = (_event: IpcRendererEvent, tab: unknown) => callback(typeof tab === 'string' ? tab : null);
      ipcRenderer.on('companion:system-open', listener);
      return () => ipcRenderer.removeListener('companion:system-open', listener);
    },
  },
});

// The agent cursor overlay (companion.html?surface=agent-cursor): show/hide
// its click-through window and read the display it covers. Main accepts these
// only from that window's main frame.
// One window per display (Allternit Live): getDisplay() is this window's
// display (id, origin, primary); getDisplays() lists every display the person
// has, so a page can tell which actors are on its screen.
interface AgentCursorDisplay { width: number; height: number; scaleFactor: number; id: string; x: number; y: number; primary: boolean }
contextBridge.exposeInMainWorld('allternitAgentCursor', {
  show: () => ipcRenderer.send('agent-cursor:show'),
  hide: () => ipcRenderer.send('agent-cursor:hide'),
  getDisplay: () => ipcRenderer.invoke('agent-cursor:display') as Promise<AgentCursorDisplay>,
  onDisplay: (callback: (display: AgentCursorDisplay) => void) => {
    const listener = (_event: IpcRendererEvent, display: AgentCursorDisplay) => callback(display);
    ipcRenderer.on('agent-cursor:display-changed', listener);
    return () => ipcRenderer.removeListener('agent-cursor:display-changed', listener);
  },
  getDisplays: () => ipcRenderer.invoke('agent-cursor:displays') as Promise<AgentCursorDisplay[]>,
  onDisplays: (callback: (displays: AgentCursorDisplay[]) => void) => {
    const listener = (_event: IpcRendererEvent, displays: AgentCursorDisplay[]) => callback(displays);
    ipcRenderer.on('agent-cursor:displays-changed', listener);
    return () => ipcRenderer.removeListener('agent-cursor:displays-changed', listener);
  },
});

// The Island pill page (ai IslandPill, #1818): tell Desktop when Live's card is
// open and whether its field is typing. Open = the pill window may take focus;
// typing = focus it now; closed = never takes focus, clicks pass through.
// Main accepts it from the pill window's main frame only.
contextBridge.exposeInMainWorld('allternitIslandPill', {
  setLiveOpen: (open: boolean, typing: boolean): Promise<void> => ipcRenderer.invoke('island-live:set-open', open === true, typing === true),
});

// "Their screen, live" (lane L4 LiveTheirScreen): attach(video, {runId, computerId})
// streams the agents' own hidden screen into `video` and returns stop. Local
// preview only, never sent to the model. Rejects with the reason when this Mac
// has no own screen up or Screen Recording is not granted.
contextBridge.exposeInMainWorld('allternitLivePreview', {
  attach: async (video: HTMLVideoElement, target: { runId: string; computerId: string }): Promise<() => void> => {
    const armed = await ipcRenderer.invoke('live:preview-arm', { runId: target?.runId, computerId: target?.computerId }) as
      { ok: true; displayId: number } | { ok: false; reason: string };
    if (!armed.ok) throw new Error(armed.reason);
    const stream = await navigator.mediaDevices.getDisplayMedia({ video: true, audio: false });
    let stopped = false;
    video.muted = true;
    video.srcObject = stream;
    void video.play().catch(() => {});
    return () => {
      if (stopped) return;
      stopped = true;
      for (const track of stream.getTracks()) track.stop();
      if (video.srcObject === stream) video.srcObject = null;
    };
  },
});

// Allternit Live, native side (main/live-native.ts). Main windows, agent
// cursor windows and the Island pill/bar only.
type LiveControlEvent =
  | { kind: 'stopped'; source: 'escape' | 'stop_all' }
  | { kind: 'you_have_control'; source: string }
  | { kind: 'resumed' };
interface LiveOwnScreen {
  mode: 'here' | 'own';
  reason?: string;
  message?: string;
  moved: Array<{ pid: number; app: string }>;
  failed: Array<{ pid?: number; app?: string; reason: string }>;
  apps: Array<{ pid: number; app: string }>;
  display: { id: number; name: string } | null;
}
contextBridge.exposeInMainWorld('allternitLive', {
  /**
   * Move the run's apps to the agents' own hidden screen (`own`) or back
   * here ("Bring it here", `here`; no apps = every app). macOS only. A
   * `reason` in the answer means nothing moved and the run stays here.
   */
  setDisplay: (mode: 'here' | 'own', target?: { apps?: string[]; pids?: number[] }): Promise<LiveOwnScreen> =>
    ipcRenderer.invoke('live:set-display', { mode, ...(target ?? {}) }),
  onDisplayChanged: (callback: (state: LiveOwnScreen) => void): (() => void) => {
    const listener = (_event: IpcRendererEvent, state: unknown) => callback(state as LiveOwnScreen);
    ipcRenderer.on('live:display-changed', listener);
    return () => ipcRenderer.removeListener('live:display-changed', listener);
  },
  /**
   * "Their screen, live": call, then navigator.mediaDevices.getDisplayMedia({video: true})
   * within 5 s; that one call gets the agents' own screen. Local preview only.
   */
  armPreview: (): Promise<{ ok: true; displayId: number } | { ok: false; reason: string }> => ipcRenderer.invoke('live:preview-arm'),
  /**
   * Stops (Esc twice, Stop all) and the person taking over ("You have control").
   * A takeover pauses "here" actors and takes this computer's control lease for
   * the person (the same lease `getComputerControl` reads); it never stops the run.
   */
  onControl: (callback: (event: LiveControlEvent) => void): (() => void) => {
    const listener = (_event: IpcRendererEvent, event: unknown) => callback(event as LiveControlEvent);
    ipcRenderer.on('live:control', listener);
    return () => ipcRenderer.removeListener('live:control', listener);
  },
});

contextBridge.exposeInMainWorld('allternitVoiceFloat', {
  update: (state: unknown) => ipcRenderer.send('voice-float:update', state),
  hide: (token: string) => ipcRenderer.send('voice-float:hide', token),
  onAction: (callback: (token: string, action: string) => void) => {
    const listener = (_event: IpcRendererEvent, token: string, action: string) => callback(token, action);
    ipcRenderer.on('voice-float:action', listener);
    return () => ipcRenderer.removeListener('voice-float:action', listener);
  },
});

// The agent status pill, Safari profile card and native "needs you" notices.
// Main accepts these only from the agent cursor window's main frame; that page
// owns the lease and the run, so pill clicks come back through onAction.
contextBridge.exposeInMainWorld('allternitAgentPill', {
  update: (state: { botName: string; step?: number; bounds?: { x: number; y: number; width: number; height: number } }) => ipcRenderer.send('agent-pill:update', state),
  hide: () => ipcRenderer.send('agent-pill:hide'),
  onAction: (callback: (action: 'takeover' | 'stop') => void) => {
    const listener = (_event: IpcRendererEvent, action: 'takeover' | 'stop') => callback(action);
    ipcRenderer.on('agent-pill:action', listener);
    return () => ipcRenderer.removeListener('agent-pill:action', listener);
  },
  notify: (input: { kind: 'credential' | 'human' | 'blocked'; runId?: string; computerId?: string; botName?: string; name?: string; domain?: string }) => ipcRenderer.send('agent-attention:notify', input),
  ensureSafariProfile: () => ipcRenderer.invoke('agent-safari-profile:ensure') as Promise<'ready' | 'card-shown' | 'not-applicable'>,
});

// Vendor bot runtime card: native "Reopen app" consent and the lane sign-in window.
contextBridge.exposeInMainWorld('allternitVendorCard', {
  confirmRelaunch: (app: string) => ipcRenderer.invoke('vendor-card:confirm-relaunch', { app }) as Promise<boolean>,
  showSignin: (sessionId: string, laneKey: string) =>
    ipcRenderer.invoke('vendor-card:show-signin', { sessionId, laneKey }) as Promise<{ shown: boolean; reason?: string }>,
});
