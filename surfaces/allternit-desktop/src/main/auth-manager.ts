import { app, BrowserWindow, dialog, ipcMain, net, powerMonitor, session, shell } from 'electron';
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import { hardwareModel } from './hardware-model.js';
import { openClerkOAuthPopup, setCookieOnSession } from './clerk-oauth-popup.js';
import { stripDesktopHumanProof, stripDesktopProofParam } from './human-proof.js';
import {
  buildAuthForwardInit,
  cookieFromSetCookieHeader,
  setCookiesFromResponse,
} from './auth-https-forward.js';
import { PORTS } from './config.js';
import { connectorSidecarManager } from './connector-sidecar-manager.js';
import { isEncryptionAvailable, KeychainUnavailableError } from './os-crypt.js';
import {
  assertLocalEnvelopeAllowed,
  openOsEncrypted,
  SAFE_STORAGE_HEADER,
  sealWithOsEncryption,
  secretsReady,
} from './secure-store.js';
import { internalServiceLaunchEnvironment, loadOrCreateInternalServiceToken } from './internal-service-token.js';

const __dirname = dirname(fileURLToPath(import.meta.url));
import {
  createCipheriv,
  createDecipheriv,
  createHash,
  generateKeyPairSync,
  randomBytes,
  sign,
} from 'node:crypto';
import * as fs from 'node:fs';
import * as path from 'node:path';
import * as os from 'node:os';
import log from 'electron-log';
import WebSocket from 'ws';
import { URLS } from './config.js';
import { dropRuntimeCredentialForGizzi, isGizziOwnedRelayPath, isGizziProviderListPath } from './relay-gizzi-credential.js';
import { isDesktopAuthNavigation, pairingLookupFailureMessage, shouldPairWithLateClerkToken } from './desktop-auth-url.js';
import {
  PairingFailure,
  pairingErrorView,
  pairingFailureKindForStatus,
  platformLabel,
  type PairingPhase,
  type PairingState,
} from './pairing-state.js';
import { renderPairingCard, type PairingComputerInfo } from './startup-page.js';
import {
  ClerkTokenBroker,
  cloudSessionState,
  RECONNECT_AFTER_FAILURES,
  type CloudSessionState,
} from './clerk-token-broker.js';
import {
  clerkFrontendApiHost,
  clerkSessionFromJwtPayload,
  clerkTokenRequest,
  jwtFromClerkTokenResponse,
} from './clerk-session-refresh.js';
import { cloudAccountMismatch, type CloudReconnectResult } from './cloud-account.js';
import {
  consumeProvisionedBootstrap,
  provisionedPairingBody,
  readProvisionedBootstrap,
  type ProvisionedBootstrap,
} from './provisioned-bootstrap.js';

const RUNTIME_CLIENT_ID = 'allternit-desktop-runtime';
const PAIRING_TIMEOUT_MS = 10 * 60 * 1000;
const ROTATION_SKEW_MS = 7 * 24 * 60 * 60 * 1000;
const HEARTBEAT_INTERVAL_MS = 45 * 1000;
// Longest a request may wait for a Clerk token when none is cached. The
// renderer's value is decorative on Desktop (main injects credentials).
const REQUEST_CLERK_WAIT_MS = 4_000;
const RENDERER_CLERK_WAIT_MS = 1_500;
/** Pushed to every app window when the cloud (Clerk) sign-in state changes. */
export const CLOUD_STATE_CHANNEL = 'auth:cloud-state-changed';
// One-shot flows that need a real token wait out a full hidden refresh.
export const FULL_CLERK_REFRESH_WAIT_MS = 25_000;
const LOCAL_STORAGE_HEADER = 'allternit-local-aes-gcm-v1\n';

/**
 * The auth window loads from https://accounts.<clerk-instance-domain>/__desktop_auth__/
 * (served locally via protocol interception) so Clerk's production-origin
 * checks and the Turnstile CAPTCHA hostname lock pass legitimately.
 */
const AUTH_WINDOW_PATH_PREFIX = '/__desktop_auth__';
const AUTH_SESSION_PARTITION = 'persist:allternit-auth';


const AUTH_FILE_MIME_TYPES: Record<string, string> = {
  '.html': 'text/html',
  '.js': 'application/javascript',
  '.mjs': 'application/javascript',
  '.css': 'text/css',
  '.json': 'application/json',
  '.png': 'image/png',
  '.jpg': 'image/jpeg',
  '.jpeg': 'image/jpeg',
  '.svg': 'image/svg+xml',
  '.ico': 'image/x-icon',
  '.woff': 'font/woff',
  '.woff2': 'font/woff2',
  '.ttf': 'font/ttf',
};

export type RelayHostHandler = (
  method: string,
  path: string,
  body: string | undefined,
) => Promise<{ status: number; payload: unknown } | null>;

/** Start anywhere (D6): a relayed session start just succeeded on this computer. */
export type RemoteStartListener = (notice: { title: string; body: string }) => void;

/**
 * One cloud relay per machine (Start anywhere step 10): Desktop holds
 * `~/.config/allternit/relay.lock` while its relay is up, and gizzi's own
 * relay connector yields while a live desktop-owned lock exists.
 */
export function relayLockPath(): string {
  return process.env.ALLTERNIT_RELAY_LOCK_PATH || path.join(os.homedir(), '.config', 'allternit', 'relay.lock');
}

/**
 * Write `{pid, owner: "desktop", startedAt, connected}` (overwrites any holder),
 * or with `null` remove it when this process holds it. Never throws.
 */
export function writeRelayLock(state: { startedAt: string; connected: boolean } | null, file: string = relayLockPath()): void {
  try {
    if (state === null) {
      const held = JSON.parse(fs.readFileSync(file, 'utf8')) as { pid?: unknown };
      if (held.pid === process.pid) fs.rmSync(file, { force: true });
      return;
    }
    fs.mkdirSync(path.dirname(file), { recursive: true });
    fs.writeFileSync(file, JSON.stringify({ pid: process.pid, owner: 'desktop', ...state }), { mode: 0o600 });
  } catch (error) {
    if ((error as NodeJS.ErrnoException)?.code !== 'ENOENT') log.warn('[Auth] relay.lock update failed:', error);
  }
}

/** Contract `errors.json` body for a start refused because Remote start is off. */
export const REMOTE_START_OFF_ERROR = {
  error: 'remote_start_off',
  message: 'Remote start is turned off on this computer.',
  action: 'Turn on Remote start in Settings on that computer, or start the session there.',
} as const;

/**
 * Which session-start route a relayed request is, if any: `POST
 * /api/v1/session-start` starts a session, `GET .../options` lists what a
 * start can pick (the engine also serves both under `/v1/`). With Remote
 * start off (D6) these are refused too, because each opens something new on
 * this computer: `terminal` = a new shell (allternit-api `POST
 * /terminal/create`, also sent as `/api/v1/terminal/create`, and gizzi's
 * `POST /v1/pty/create`); `adopt` = `POST /api/v1/live-sessions/adopt` with
 * mode `new` or `copy` (`move` and `cancel` act on an existing session).
 * Everything else, driving sessions that already run, is not a start.
 */
export function relayedSessionStartRoute(
  method: string,
  requestPath: string,
  requestBody?: string,
): 'start' | 'options' | 'terminal' | 'adopt' | null {
  const pathname = requestPath.split('?')[0].replace(/\/+$/, '');
  const route = pathname.replace(/^\/api\/v1\//, '/v1/');
  if (method === 'POST' && route === '/v1/session-start') return 'start';
  if (method === 'GET' && route === '/v1/session-start/options') return 'options';
  if (method === 'POST' && (route === '/terminal/create' || route === '/v1/terminal/create' || route === '/v1/pty/create')) {
    return 'terminal';
  }
  if (method === 'POST' && route === '/v1/live-sessions/adopt') {
    let mode: unknown;
    try {
      mode = (JSON.parse(requestBody || '{}') as { mode?: unknown })?.mode;
    } catch {
      return null; // allternit-api answers a bad body with its own 400.
    }
    if (mode === 'new' || mode === 'copy') return 'adopt';
  }
  return null;
}

const REMOTE_START_RUNTIME_LABELS: Record<string, string> = {
  allternit: 'Gizzi',
  gizzi: 'Gizzi',
  claude: 'Claude Code',
  codex: 'Codex',
};

/** Notification body for a remote start: "<runtime> in <folder>[ from <device>]", read from the request JSON. */
export function describeRemoteStart(requestBody: string): string {
  let request: any = {};
  try { request = JSON.parse(requestBody) ?? {}; } catch { request = {}; }
  const runtimeId = typeof request.runtime === 'string' ? request.runtime : '';
  const runtime = REMOTE_START_RUNTIME_LABELS[runtimeId]
    ?? (runtimeId ? runtimeId.charAt(0).toUpperCase() + runtimeId.slice(1) : 'A session');
  const folderPath = typeof request.folder?.path === 'string' ? request.folder.path : '';
  const remote = typeof request.folder?.git?.remote === 'string' ? request.folder.git.remote : '';
  const source = folderPath || remote;
  const folder = source.replace(/[\\/]+$/, '').split(/[\\/:]/).pop()?.replace(/\.git$/, '') || 'a folder';
  const deviceName = typeof request.origin?.deviceName === 'string' ? request.origin.deviceName.trim() : '';
  return `${runtime} in ${folder}${deviceName ? ` from ${deviceName}` : ''}`;
}

export interface DesktopAuthSession {
  accessToken: string;
  refreshToken: string;
  tokenType: string;
  scope: string;
  expiresAt: number;
  userId: string;
  userEmail: string;
  clientId: string;
  runtimeId: string;
  organizationId?: string;
  capabilities: string[];
}

interface PersistedRuntimeIdentity extends DesktopAuthSession {
  privateKeyPem: string;
  publicKey: string;
  savedAt: string;
}

interface PairingStartResponse {
  pairingId: string;
  deviceCode: string;
  userCode: string;
  challenge: string;
  verificationUrl: string;
  expiresAt: string;
  pollIntervalSeconds: number;
}

interface PairingExchangeResponse {
  runtimeId: string;
  userId: string;
  userEmail: string;
  organizationId?: string;
  deviceToken: string;
  tokenType: string;
  expiresAt: string;
  capabilities: string[];
}

interface PendingPairing {
  pairing: PairingStartResponse;
  privateKeyPem: string;
  publicKey: string;
  resolve: (session: DesktopAuthSession) => void;
  reject: (error: Error) => void;
  promise: Promise<DesktopAuthSession>;
  timeout: NodeJS.Timeout;
  exchangeInFlight: boolean;
}

export interface DesktopBackendProfile {
  mode: 'bundled' | 'remote' | 'development';
  remoteUrl?: string;
}

export interface DesktopAccountRecord {
  userId: string;
  userEmail: string;
  clientId: string;
  lastSignedInAt: string;
  lastSeenAt: string;
  current: boolean;
  backend?: DesktopBackendProfile;
}

function cloudApiBaseUrl(): string {
  return (process.env.ALLTERNIT_CLOUD_API_URL || URLS.CLOUD_API).replace(/\/$/, '');
}

function pairingSignatureMessage(pairingId: string, challenge: string): string {
  return `allternit-runtime-pairing:${pairingId}:${challenge}`;
}

const SYNTHETIC_EMAIL_SUFFIX = '@users.allternit.local';

interface ClerkSessionPayload {
  token: string;
  userId: string;
  email: string;
}

function isSyntheticEmail(email: string | null | undefined): boolean {
  if (!email || !email.includes('@')) return true;
  return email.endsWith(SYNTHETIC_EMAIL_SUFFIX);
}

function preferredEmail(...candidates: Array<string | null | undefined>): string | null {
  for (const value of candidates) {
    const email = typeof value === 'string' ? value.trim() : '';
    if (email && !isSyntheticEmail(email)) return email;
  }
  return null;
}

function decodeJwtPayload(token: string): Record<string, unknown> | null {
  try {
    const part = token.split('.')[1];
    if (!part) return null;
    return JSON.parse(Buffer.from(part, 'base64url').toString('utf8')) as Record<string, unknown>;
  } catch {
    return null;
  }
}

function emailFromJwt(token: string | null | undefined): string | null {
  if (!token) return null;
  const payload = decodeJwtPayload(token);
  if (!payload) return null;
  const direct = [payload.email, payload.email_address, payload.primary_email];
  const nested = Array.isArray(payload.email_addresses)
    ? payload.email_addresses.flatMap((entry) => {
        if (typeof entry === 'string') return [entry];
        if (entry && typeof entry === 'object' && 'email_address' in entry) {
          return [String((entry as { email_address?: string }).email_address ?? '')];
        }
        return [];
      })
    : [];
  return preferredEmail(...direct.map((value) => typeof value === 'string' ? value : null), ...nested);
}

/** The Clerk user id (`sub`) of a session JWT, or null. */
function jwtSubject(token: string): string | null {
  const sub = decodeJwtPayload(token)?.sub;
  return typeof sub === 'string' && sub ? sub : null;
}

function jwtExpiresAt(token: string): number | null {
  const payload = decodeJwtPayload(token);
  return typeof payload?.exp === 'number' ? payload.exp * 1000 : null;
}

function sleep(milliseconds: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, milliseconds));
}

export class DesktopAuthManager {
  private session: DesktopAuthSession | null = null;
  private runtimeIdentity: PersistedRuntimeIdentity | null = null;
  private pendingPairing: PendingPairing | null = null;
  private heartbeatTimer: NodeJS.Timeout | null = null;
  private relaySocket: any = null;
  private relayReconnectTimer: NodeJS.Timeout | null = null;
  private relayReconnectDelayMs = 1_000;
  private relayWatchdogTimer: NodeJS.Timeout | null = null;
  private relayLastMessageAt = 0;
  private relayLocalSockets = new Map<string, WebSocket>();
  /** Relayed `/host/...` commands the Desktop host itself answers (`POST /host/shares/start`, `POST /host/shares/:id/{resume,pause,stop}`, lane 40). */
  private relayHostHandler: RelayHostHandler | null = null;
  /** Settings "Allow new sessions from my other devices" (D6, default on); sent as `remote_start` at relay `authenticate`. */
  private remoteStartEnabled = true;
  /** Settings "Let my devices see and control this computer". */
  private screenSharingEnabled = false;
  /** relay.lock `startedAt` of the current hold; null = this process does not hold the lock. */
  private relayLockStartedAt: string | null = null;
  private remoteStartListener: RemoteStartListener | null = null;
  /** Idempotency keys already announced: a replayed start answers 2xx again but is not a new session. */
  private readonly announcedStartKeys: string[] = [];
  private refreshInFlight: Promise<void> | null = null;
  private readonly identityPath = path.join(app.getPath('userData'), 'auth', 'runtime-identity.json');
  private readonly platformKeyPath = path.join(app.getPath('userData'), 'auth', 'platform-encryption-key.bin');
  private readonly connectorSidecarTokensPath = path.join(app.getPath('userData'), 'auth', 'connector-sidecar-tokens.json');
  private readonly internalServiceTokenPath = path.join(app.getPath('userData'), 'auth', 'internal-service-token');
  private readonly legacySessionPath = path.join(app.getPath('userData'), 'auth', 'desktop-session.json');
  private readonly accountsPath = path.join(app.getPath('userData'), 'auth', 'desktop-accounts.json');
  /**
   * The Clerk session id (never the token) of the cloud sign-in, sealed like
   * the runtime identity, so the windowless refresh works after a restart.
   */
  private readonly clerkSessionPath = path.join(app.getPath('userData'), 'auth', 'clerk-session.json');
  private lastCloudState: CloudSessionState | null = null;
  /** In-memory copy of the sealed file (undefined = not read yet). */
  private storedClerkSession: { sessionId: string; organizationId: string | null; userId: string } | null | undefined;
  private signInResolver: ((session: DesktopAuthSession) => void) | null = null;
  private signInRejecter: ((error: Error) => void) | null = null;
  private startupGateResolver: ((session: DesktopAuthSession) => void) | null = null;
  private splashWindow: BrowserWindow | null = null;
  /** Where the pairing card is; a failure is reported against this step. */
  private pairingPhase: PairingPhase = 'welcome';
  private clerkTokenResolver: ((payload: ClerkSessionPayload) => void) | null = null;
  private clerkTokenRejecter: ((error: Error) => void) | null = null;
  private authWindow: BrowserWindow | null = null;
  private authWindowBaseUrl: string | null = null;
  private authSessionProtocolRegistered = false;
  private oauthPopupInFlight = false;
  private pendingClerkEmail: string | null = null;
  /** The last direct (windowless) Clerk refresh failed; logged once per streak. */
  private directRefreshFailing = false;
  // Clerk session JWT for cloud calls. Never makes a caller wait out the
  // hidden-window refresh (see clerk-token-broker.ts).
  private readonly clerkTokens = new ClerkTokenBroker({
    refresh: () => this.refreshClerkToken(),
    expiresAt: jwtExpiresAt,
    onFailure: (error, retryInMs) => {
      const message = `[Auth] Could not refresh Clerk session token (next try in ${Math.round(retryInMs / 1000)}s):`;
      // Past the reconnect point the renderer already shows Reconnect; keep
      // the background retries out of the warning log.
      if (this.clerkTokens.snapshot().failures <= RECONNECT_AFTER_FAILURES) log.warn(message, error);
      else log.debug(message, error instanceof Error ? error.message : error);
    },
    onToken: (token) => this.persistClerkSession(token),
    onChange: () => this.broadcastCloudState(),
    // Retry on its own only while paired and not mid-pairing.
    retryInBackground: () => Boolean(this.session) && !this.pendingPairing,
  });

  constructor() {
    ipcMain.on('auth:start-login', () => {
      void this.handleLoginRequest();
    });
    // Pairing card "Cancel": stop this attempt and go back to Welcome.
    ipcMain.on('auth:cancel-login', () => {
      this.cancelLogin();
    });
    // Kept for older startup-window bundles. Human login method selection now
    // belongs entirely to Clerk inside the desktop app.
    ipcMain.on('auth:start-google-login', () => {
      void this.handleLoginRequest();
    });

    ipcMain.handle('auth:clerk-token', (_event, payload: { token: string; userId: string; email: string }) => {
      const email = preferredEmail(payload?.email, emailFromJwt(payload?.token)) ?? payload?.email ?? '';
      const normalized: ClerkSessionPayload = {
        token: payload?.token ?? '',
        userId: payload?.userId ?? '',
        email,
      };
      log.info('[Auth] Clerk session received from renderer. Pending request:', Boolean(this.clerkTokenResolver));
      // Pending callers validate the reply and cache it after accepting it.
      // Caching here would supersede the very refresh that requested it.
      if (!this.clerkTokenResolver && this.session && normalized.token &&
          this.cacheClerkToken(normalized.token) && email) {
        this.applyAccountEmail(email);
      }
      if (shouldPairWithLateClerkToken({
        waiting: Boolean(this.clerkTokenResolver),
        token: normalized.token,
        paired: Boolean(this.session),
        pairingInFlight: Boolean(this.pendingPairing),
      })) {
        // A sign-in that finished after its pairing expired (or after the
        // wait was dropped): the person is signed in, so pair with this token
        // instead of leaving the window on "Completing runtime pairing".
        log.info('[Auth] Late Clerk token with no pairing in progress; starting a new pairing with it');
        this.closeAuthWindow();
        this.pendingClerkEmail = preferredEmail(email, emailFromJwt(normalized.token));
        void this.handleLoginRequest(normalized.token);
        return;
      }
      this.clerkTokenResolver?.(normalized);
      this.clerkTokenResolver = null;
      this.clerkTokenRejecter = null;
    });

    // The renderer asks on every runtime API call; Electron main injects the
    // real credentials, so this must never hold a request up.
    // An optional { maxWaitMs } (capped at a full refresh) lets a renderer that
    // needs a real token wait out one refresh instead of failing at 1.5 s.
    ipcMain.handle('auth:get-clerk-token', (_event, options?: { maxWaitMs?: unknown }) => {
      const asked = typeof options?.maxWaitMs === 'number' && Number.isFinite(options.maxWaitMs) ? options.maxWaitMs : RENDERER_CLERK_WAIT_MS;
      return this.getClerkToken(Math.min(Math.max(asked, 0), FULL_CLERK_REFRESH_WAIT_MS));
    });
    ipcMain.handle('auth:get-cloud-state', () => this.getCloudState());
    ipcMain.handle('auth:reconnect-cloud', () => this.reconnectCloud());

    ipcMain.handle('auth:clerk-error', (_event, message: string) => {
      log.warn('[Auth] Clerk renderer error:', message);
      this.clerkTokenRejecter?.(new PairingFailure('sign-in', `Clerk renderer error: ${message}`));
      this.clerkTokenResolver = null;
      this.clerkTokenRejecter = null;
    });

    ipcMain.on('app:quit', () => app.quit());
  }

  async initialize(): Promise<void> {
    log.info('[Auth] Initializing paired runtime identity');
    // Packaged macOS already passed the startup Keychain gate (this returns at
    // once); a dev build unlocks lazily here only if the identity is sealed.
    await secretsReady(this.identityPath);
    // After sleep the relay socket is usually dead without a TCP reset; the
    // watchdog would notice within ~75s, but the phone is in use right now.
    powerMonitor?.on?.('resume', () => {
      if (this.session) this.reconnectRuntimeRelay();
    });
    this.quarantineLegacyOAuthSession();
    this.runtimeIdentity = this.readIdentityFromDisk();
    this.session = this.runtimeIdentity ? this.toSession(this.runtimeIdentity) : null;
    if (!this.session) {
      log.info('[Auth] This desktop has not been paired yet');
      return;
    }

    await this.upsertAccountRecord(this.session);
    if (isSyntheticEmail(this.session.userEmail)) {
      void this.recoverAccountEmail();
    }
    this.scheduleHeartbeat();
    this.connectRuntimeRelay();
    // Warm the cloud sign-in now (one Frontend API call with the saved
    // session id) so the first view after launch does not see "signed out".
    void this.clerkTokens.get(0);
    void this.refreshSessionIfNeeded()
      .then(() => this.sendHeartbeat())
      .catch((error) => {
        // Network loss must not destroy an otherwise valid local runtime
        // identity. A definitive 401/403 is handled by refresh/heartbeat.
        log.warn('[Auth] Cloud runtime validation deferred:', error);
      });
  }

  /**
   * Compatibility shim for older startup code. Pairing always uses the fixed
   * Allternit Cloud API and platform URL; it never follows the local/static UI.
   */
  setOAuthBaseUrl(_baseUrl: string): void {
    this.notifySplash('auth:ready', 'Allternit account pairing is ready');
  }

  isOAuthReady(): boolean {
    return true;
  }

  /**
   * Connector encryption is owned by Electron main, not the frequently rebuilt
   * Rust API. Packaged builds protect this key with the signed application's
   * OS encryption (os-crypt.ts); development uses the existing authenticated local envelope
   * so rebuilds cannot trigger recurring Keychain ACL prompts.
   */
  getPlatformEncryptionEnvironment(): Record<string, string> {
    let key: string | null = null;
    if (fs.existsSync(this.platformKeyPath)) {
      try {
        key = this.decodeSecret(fs.readFileSync(this.platformKeyPath));
        if (!/^[a-f0-9]{64}$/i.test(key)) throw new Error('Connector key has an invalid format');
      } catch (error) {
        // A locked Keychain is not a corrupt key: replacing it would orphan
        // every connector secret encrypted with it.
        if (error instanceof KeychainUnavailableError) throw error;
        log.warn('[Auth] Connector encryption key is unreadable; replacing it:', error);
        this.quarantineCorruptFile(this.platformKeyPath);
        key = null;
      }
    }
    if (!key) {
      key = randomBytes(32).toString('hex');
      fs.mkdirSync(path.dirname(this.platformKeyPath), { recursive: true });
      fs.writeFileSync(this.platformKeyPath, this.encodeSecret(key, this.platformKeyPath), { mode: 0o600 });
    }
    return { ALLTERNIT_ENCRYPTION_KEY: key };
  }

  /**
   * Bearer tokens shared between allternit-api and the open-connector
   * connector sidecar (see cmd/allternit-api/src/open_connector_proxy.rs and
   * services/open-connector/PROVENANCE.md). Same persistence pattern as
   * getPlatformEncryptionEnvironment() above — generated once, protected by
   * the same authenticated local envelope / OS encryption in packaged
   * builds, reused across restarts so existing connector connections don't
   * silently invalidate every relaunch.
   */
  getConnectorSidecarEnvironment(): Record<string, string> {
    let tokens: { admin: string; runtime: string } | null = null;
    if (fs.existsSync(this.connectorSidecarTokensPath)) {
      try {
        const parsed = JSON.parse(this.decodeSecret(fs.readFileSync(this.connectorSidecarTokensPath)));
        if (
          typeof parsed?.admin === 'string' && /^[a-f0-9]{48}$/i.test(parsed.admin) &&
          typeof parsed?.runtime === 'string' && /^[a-f0-9]{48}$/i.test(parsed.runtime)
        ) {
          tokens = parsed;
        } else {
          throw new Error('Connector sidecar tokens have an invalid format');
        }
      } catch (error) {
        if (error instanceof KeychainUnavailableError) throw error;
        log.warn('[Auth] Connector sidecar tokens are unreadable; replacing them:', error);
        this.quarantineCorruptFile(this.connectorSidecarTokensPath);
        tokens = null;
      }
    }
    if (!tokens) {
      tokens = { admin: randomBytes(24).toString('hex'), runtime: randomBytes(24).toString('hex') };
      fs.mkdirSync(path.dirname(this.connectorSidecarTokensPath), { recursive: true });
      fs.writeFileSync(
        this.connectorSidecarTokensPath,
        this.encodeSecret(JSON.stringify(tokens), this.connectorSidecarTokensPath),
        { mode: 0o600 },
      );
    }
    return {
      // The sidecar binds an ephemeral port and announces it at start; ask
      // the manager for the live URL (falls back to the default loopback
      // URL before the sidecar has started, which callers treat as
      // "connector unavailable" anyway).
      ALLTERNIT_CONNECTOR_SIDECAR_URL: connectorSidecarManager.getUrl(),
      ALLTERNIT_CONNECTOR_SIDECAR_ADMIN_TOKEN: tokens.admin,
      ALLTERNIT_CONNECTOR_SIDECAR_RUNTIME_TOKEN: tokens.runtime,
    };
  }

  /**
   * The shared ALLTERNIT_INTERNAL_SERVICE_TOKEN for allternit-api and gizzi
   * (see internal-service-token.ts). Generated once, encrypted like the
   * connector sidecar tokens, reused across restarts. An explicit env export
   * wins so dev setups that already share a token keep working.
   */
  getInternalServiceToken(): string {
    const explicit = process.env.ALLTERNIT_INTERNAL_SERVICE_TOKEN?.trim();
    if (explicit) return explicit;
    return loadOrCreateInternalServiceToken({
      filePath: this.internalServiceTokenPath,
      encode: (value) => this.encodeSecret(value, this.internalServiceTokenPath),
      decode: (raw) => this.decodeSecret(raw),
      quarantine: (filePath) => this.quarantineCorruptFile(filePath),
      warn: (message, error) => log.warn(message, error),
    });
  }

  /**
   * Launch env that lets gizzi's bundled `allternit-connectors` /
   * `allternit-tools` MCP servers reach allternit-api's `/internal/*` routes:
   * the same token for both, plus the runtime's paired owner for gizzi.
   */
  getInternalServiceLaunchEnvironment(): { api: Record<string, string>; gizzi: Record<string, string> } {
    return internalServiceLaunchEnvironment(this.getInternalServiceToken(), this.session?.userId);
  }

  /** Main-process-only snapshot for narrow request brokering. */
  private deletionSessionEpoch = 0;
  getDeletionSessionEpoch(): number { return this.deletionSessionEpoch; }

  getDeletionSessionIdentity(): { sessionId: string; organizationId: string | null; userId: string } | null {
    const saved = this.readStoredClerkSession();
    return saved ? { ...saved } : null;
  }

  getSessionSnapshot(): DesktopAuthSession | null {
    return this.session ? { ...this.session, capabilities: [...this.session.capabilities] } : null;
  }

  hasSession(): boolean {
    return this.session !== null;
  }

  async getSession(): Promise<DesktopAuthSession | null> {
    if (!this.session) return null;
    await this.refreshSessionIfNeeded();
    return this.session;
  }

  async waitForStartupSignIn(window?: BrowserWindow): Promise<DesktopAuthSession> {
    const existing = await this.getSession();
    if (existing) return existing;

    if (process.env.ALLTERNIT_SKIP_PAIRING === '1') {
      // Local-testing escape hatch: passes the startup gate and gives the
      // renderer's desktop auth broker an in-memory stub session. Nothing is
      // persisted, so the next launch without the env var returns to the
      // normal pairing flow. The far-future expiry keeps refreshSessionIfNeeded
      // from ever calling the cloud rotate endpoint for this fake identity.
      log.warn('[Auth] ALLTERNIT_SKIP_PAIRING=1 — skipping runtime pairing for local testing');
      this.session = {
        accessToken: '',
        refreshToken: '',
        tokenType: 'Bearer',
        scope: '',
        expiresAt: Date.now() + 365 * 24 * 60 * 60 * 1000,
        userId: 'local-test',
        userEmail: 'local-test@localhost',
        clientId: RUNTIME_CLIENT_ID,
        runtimeId: 'local-test',
        capabilities: [],
      };
      return this.session;
    }

    this.splashWindow = window || BrowserWindow.getAllWindows().find((candidate) => !candidate.isDestroyed()) || null;

    // An Allternit cloud computer signs itself in on first boot with the
    // one-time token its provisioning left behind; nobody is there to click.
    const bootstrap = readProvisionedBootstrap();
    if (bootstrap) {
      try {
        log.info('[Auth] Provisioned computer: pairing with the first-boot bootstrap');
        this.notifySplash('auth:login-started', 'Setting up your Allternit cloud computer…');
        return await this.startPairing(bootstrap);
      } catch (error) {
        log.warn('[Auth] Bootstrap pairing failed; falling back to normal sign-in:', error);
      }
    }

    this.notifySplash('auth:ready', 'Allternit account pairing is ready');
    log.info('[Auth] Startup gate is waiting for runtime pairing');
    return new Promise((resolve) => {
      this.startupGateResolver = resolve;
    });
  }

  async ensureAuthenticated(window?: BrowserWindow): Promise<DesktopAuthSession> {
    const existing = await this.getSession();
    if (existing) return existing;
    this.splashWindow = window || BrowserWindow.getAllWindows().find((candidate) => !candidate.isDestroyed()) || null;
    this.notifySplash('auth:ready', 'Allternit account pairing is ready');
    this.notifySplash('auth-required', 'Pair this runtime with your Allternit account');
    return new Promise((resolve, reject) => {
      this.signInResolver = resolve;
      this.signInRejecter = reject;
    });
  }

  // One restart only. This hint can request a confirmation, never authorize a session.
  private readonly switchPath = path.join(app.getPath('userData'), 'auth', 'next-account.json');

  private takeSwitchTarget(): string | undefined {
    if (!fs.existsSync(this.switchPath)) return;
    try {
      const { id, expires } = JSON.parse(fs.readFileSync(this.switchPath, 'utf8'));
      if (typeof id === 'string' && Number.isFinite(expires) && expires > Date.now()) return id;
    } catch {
      log.warn('[Auth] Ignoring an unreadable account switch hint');
    } finally {
      try { fs.rmSync(this.switchPath, { force: true }); } catch { log.warn('[Auth] Could not remove switch hint'); }
    }
  }

  async signOut(nextAccountId?: string): Promise<void> {
    const current = this.session;
    const token = current?.accessToken;
    const runtimeId = current?.runtimeId;
    this.clearPendingPairing(new Error('Pairing interrupted by sign-out'));

    if (token && runtimeId) {
      try {
        await fetch(`${cloudApiBaseUrl()}/api/v1/runtime-devices/${encodeURIComponent(runtimeId)}/revoke-self`, {
          method: 'POST',
          headers: { Authorization: `Bearer ${token}` },
        });
      } catch (error) {
        log.warn('[Auth] Could not notify cloud of runtime sign-out:', error);
      }
    }

    this.clearSession();
    await this.clearCurrentAccountFlag();
    this.takeSwitchTarget();
    if (typeof nextAccountId === 'string' && nextAccountId.length > 0 && nextAccountId.length <= 256) {
      try {
        fs.mkdirSync(path.dirname(this.switchPath), { recursive: true });
        fs.writeFileSync(this.switchPath, JSON.stringify({ id: nextAccountId, expires: Date.now() + 600_000 }), { mode: 0o600, flag: 'wx' });
      } catch {
        log.warn('[Auth] Could not save the account switch hint');
      }
    }
  }

  /** Handles the optional deep link used to return browser focus to desktop. */
  async handleCallbackUrl(callbackUrl: string): Promise<boolean> {
    const url = new URL(callbackUrl);
    if (url.protocol !== 'allternit:' || url.hostname !== 'pairing' || url.pathname !== '/complete') {
      return false;
    }
    const pairingId = url.searchParams.get('pairing_id');
    if (pairingId && this.pendingPairing?.pairing.pairingId === pairingId) {
      this.notifyPairing({ phase: 'approving' });
      void this.exchangePendingPairing(this.pendingPairing);
    }
    return true;
  }

  async listAccounts(): Promise<DesktopAccountRecord[]> {
    const accounts = this.readAccountsFromDisk();
    return accounts.sort((left, right) => {
      if (left.current !== right.current) return left.current ? -1 : 1;
      return new Date(right.lastSeenAt).getTime() - new Date(left.lastSeenAt).getTime();
    });
  }

  async forgetAccount(userId: string): Promise<void> {
    if (this.session?.userId === userId) return;
    this.writeAccountsToDisk(this.readAccountsFromDisk().filter((account) => account.userId !== userId));
  }

  async updateBackendProfile(profile: DesktopBackendProfile): Promise<void> {
    if (!this.session) return;
    const accounts = this.readAccountsFromDisk();
    const next = accounts.map((account) => account.userId === this.session?.userId
      ? {
          ...account,
          backend: profile.mode === 'remote'
            ? { mode: profile.mode, remoteUrl: profile.remoteUrl }
            : { mode: profile.mode },
          lastSeenAt: new Date().toISOString(),
        }
      : account);
    this.writeAccountsToDisk(next);
  }

  private async handleLoginRequest(clerkToken?: string): Promise<void> {
    const visibleWindow = this.splashWindow
      || BrowserWindow.getAllWindows().find((candidate) => candidate.isVisible() && !candidate.isDestroyed());
    visibleWindow?.setAlwaysOnTop(false);
    this.notifyPairing({ phase: clerkToken ? 'approving' : 'signing-in' });

    try {
      const session = await this.startPairing(undefined, clerkToken);
      this.notifyPairing({ phase: 'paired', email: session.userEmail });
      this.signInResolver?.(session);
      this.signInResolver = null;
      this.signInRejecter = null;
      this.startupGateResolver?.(session);
      this.startupGateResolver = null;
    } catch (error) {
      const failure = error instanceof Error ? error : new Error('Runtime pairing failed');
      // The raw reason goes to the log; the window shows a plain card.
      log.warn(`[Auth] Pairing ended in phase ${this.pairingPhase}:`, failure.message);
      const view = pairingErrorView(failure, this.pairingPhase === 'signing-in' ? 0 : 1);
      this.notifyPairing(view ? { phase: 'error', error: view } : { phase: 'welcome' });
      this.signInRejecter?.(failure);
      this.signInResolver = null;
      this.signInRejecter = null;
    }
  }

  private async startPairing(bootstrap?: ProvisionedBootstrap, clerkToken?: string): Promise<DesktopAuthSession> {
    // machineId() and persistIdentity() need the Keychain unlocked (packaged builds).
    await secretsReady(this.identityPath, path.join(app.getPath('userData'), 'machine-id.bin'));
    if (this.pendingPairing) return this.pendingPairing.promise;

    const { publicKey, privateKey } = generateKeyPairSync('ed25519');
    const publicKeyDer = publicKey.export({ format: 'der', type: 'spki' });
    const publicKeyRaw = publicKeyDer.subarray(publicKeyDer.length - 32).toString('base64url');
    const privateKeyPem = privateKey.export({ format: 'pem', type: 'pkcs8' }).toString();
    const pairingBody = {
      name: `${machineHostname()} Desktop`,
      runtimeType: 'desktop',
      hostname: machineHostname(),
      platform: `${process.platform}-${process.arch}`,
      version: app.getVersion(),
      machineId: bootstrap ? undefined : this.machineId(),
      publicKey: publicKeyRaw,
    };
    const response = await fetch(`${cloudApiBaseUrl()}/api/v1/runtime-pairings`, {
      method: 'POST',
      headers: {
        'Content-Type': 'application/json',
        ...(bootstrap ? { 'X-Allternit-Bootstrap-Token': bootstrap.token } : {}),
      },
      body: JSON.stringify(bootstrap ? provisionedPairingBody(pairingBody, bootstrap) : pairingBody),
    });
    if (!response.ok) {
      throw new PairingFailure(
        pairingFailureKindForStatus(response.status),
        `Allternit pairing is unavailable (${response.status})`,
        response.status,
      );
    }
    const pairing = await response.json() as PairingStartResponse;

    let resolvePairing!: (session: DesktopAuthSession) => void;
    let rejectPairing!: (error: Error) => void;
    const promise = new Promise<DesktopAuthSession>((resolve, reject) => {
      resolvePairing = resolve;
      rejectPairing = reject;
    });
    const timeout = setTimeout(() => {
      this.clearPendingPairing(new Error('Pairing expired before it finished.'));
    }, PAIRING_TIMEOUT_MS);
    const pending: PendingPairing = {
      pairing,
      privateKeyPem,
      publicKey: publicKeyRaw,
      resolve: resolvePairing,
      reject: rejectPairing,
      promise,
      timeout,
      exchangeInFlight: false,
    };
    this.pendingPairing = pending;

    if (bootstrap) {
      // The bootstrap token already approved this pairing for the computer's
      // owner: exchange it (polling past 428 until the approval commits), and
      // drop the single-use bootstrap once the identity is saved.
      void promise.then(() => consumeProvisionedBootstrap(bootstrap), () => {});
      void this.pollPairing(pending);
      return promise;
    }

    // Native Clerk auth: open a dedicated auth window with context isolation,
    // load the React/Clerk renderer, and wait for the user to sign in.
    void (async () => {
      try {
        const targetId = this.takeSwitchTarget();
        let clerk = clerkToken
          ? { token: clerkToken, userId: '', email: this.pendingClerkEmail ?? '' }
          : await this.requestClerkSession({ hidden: false });
        this.closeAuthWindow();
        // After a log out the next sign-in can quietly be another account
        // (12-20: a Mac paired to one account re-paired as another). Name both
        // and let the person switch before this computer pairs.
        while (!(await this.confirmFreshPairingAccount(clerk, targetId))) {
          if (this.pendingPairing !== pending) return;
          await session.fromPartition(AUTH_SESSION_PARTITION).clearStorageData({ storages: ['cookies'] });
          this.notifyPairing({ phase: 'signing-in' });
          clerk = await this.requestClerkSession({ hidden: false });
          this.closeAuthWindow();
        }
        if (this.pendingPairing !== pending) return;
        this.notifyPairing({ phase: 'approving' });
        this.pendingClerkEmail = preferredEmail(clerk.email, emailFromJwt(clerk.token));
        this.cacheClerkToken(clerk.token);
        await this.completePairingWithClerkToken(clerk.token, pending);
      } catch (error) {
        log.warn('[Auth] Pairing with Clerk token failed:', error);
        // A cancelled attempt can fail late; never clear a newer attempt.
        if (this.pendingPairing !== pending) return;
        this.closeAuthWindow();
        this.clearPendingPairing(error instanceof Error ? error : new Error('Clerk sign-in failed'));
      }
    })();

    return promise;
  }

  /**
   * True to pair with this sign-in. When the last account used on this
   * computer is a different one, asks first: "Continue as X" pairs, "Use
   * another account" (or closing the dialog) returns false.
   */
  private async confirmFreshPairingAccount(clerk: ClerkSessionPayload, targetId?: string): Promise<boolean> {
    const accounts = this.readAccountsFromDisk();
    const last = targetId ? accounts.find(account => account.userId === targetId) : accounts
      .slice()
      .sort((left, right) => new Date(right.lastSeenAt).getTime() - new Date(left.lastSeenAt).getTime())[0];
    const lastEmail = preferredEmail(last?.userEmail);
    if (!targetId && (!last || !lastEmail)) return true;
    const email = preferredEmail(clerk.email, emailFromJwt(clerk.token));
    const userId = jwtSubject(clerk.token) ?? (clerk.userId || null);
    const sameAccount = targetId ? userId === targetId : userId
      ? userId === last?.userId
      : Boolean(email && email.toLowerCase() === lastEmail?.toLowerCase());
    if (sameAccount) return true;
    const who = email ?? 'a different account';
    const options = {
      type: 'question' as const,
      buttons: [`Continue as ${who}`, 'Use another account'],
      defaultId: targetId ? 1 : 0,
      cancelId: 1,
      noLink: true,
      message: `Signing in as ${who}.`,
      detail: targetId
        ? (lastEmail ? `You selected ${lastEmail}. Choose Use another account to sign in there.` : 'This sign-in does not match the account you selected.')
        : `Last used on this computer: ${lastEmail}.`,
    };
    const parent = this.splashWindow && !this.splashWindow.isDestroyed() ? this.splashWindow : null;
    const { response } = parent ? await dialog.showMessageBox(parent, options) : await dialog.showMessageBox(options);
    log.info(`[Auth] Fresh sign-in differs from the last account on this computer; ${response === 0 ? 'continuing' : 'choosing another account'}`);
    return response === 0;
  }

  private async openAuthWindow(options: { hidden?: boolean; preserveSession?: boolean } = {}): Promise<BrowserWindow> {
    const hidden = options.hidden === true;
    const preserveSession = options.preserveSession === true || hidden;
    if (this.authWindow && !this.authWindow.isDestroyed()) {
      if (!hidden) this.authWindow.focus();
      return this.authWindow;
    }

    const authDir = join(__dirname, '../renderer/auth');
    const servingDomain = this.clerkAuthServingDomain();
    if (!servingDomain) {
      throw new PairingFailure('sign-in', 'Clerk auth serving domain is not configured. Rebuild with NEXT_PUBLIC_CLERK_PUBLISHABLE_KEY set.');
    }
    const authSession = this.prepareAuthSession(authDir, servingDomain);
    this.authWindowBaseUrl = `https://${servingDomain}${AUTH_WINDOW_PATH_PREFIX}/`;

    const window = new BrowserWindow({
      width: 560,
      height: 680,
      show: !hidden,
      skipTaskbar: hidden,
      resizable: false,
      alwaysOnTop: !hidden,
      titleBarStyle: 'hiddenInset',
      title: 'Allternit',
      autoHideMenuBar: true,
      parent: hidden ? undefined : this.splashWindow ?? undefined,
      modal: hidden ? false : Boolean(this.splashWindow),
      webPreferences: {
        preload: join(__dirname, '../preload/auth.js'),
        nodeIntegration: false,
        contextIsolation: true,
        session: authSession,
      },
    });

    window.on('page-title-updated', (event) => event.preventDefault());
    if (process.platform !== 'darwin') window.setMenuBarVisibility(false);

    window.webContents.on('console-message', (event) => {
      log.info(`[AuthRenderer] ${event.message} (${event.sourceId}:${event.lineNumber})`);
    });

    // Fresh pairing starts from a clean Clerk client. Email/token refresh
    // must keep the signed-in cookies in this partition.
    if (!preserveSession) {
      await authSession.clearStorageData();
    }

    // Intercept Clerk OAuth navigation so Google/GitHub sign-in opens in a modal
    // popup instead of navigating away from the isolated auth renderer. Also
    // block any other navigation away from the auth page (e.g. Clerk redirecting
    // to the instance home_url after sign-in). Stay on this document so
    // TokenBridge can finish; reloading remounts SignIn as signed-out.
    window.webContents.on('will-navigate', (event, url) => {
      if (this.isOAuthProviderUrl(url)) {
        event.preventDefault();

        // clerk-js retries the external verification navigation whenever the
        // attempt stays pending — without this guard every retry opens another
        // popup on top of the previous one.
        if (this.oauthPopupInFlight) {
          log.info('[Auth] OAuth popup already open; ignoring duplicate navigation to:', url);
          return;
        }
        this.oauthPopupInFlight = true;
        log.info('[Auth] Opening OAuth popup for:', url);
        void openClerkOAuthPopup(url, {
          clerkSession: authSession,
          redirectOrigin: `https://${servingDomain}`,
          redirectPathPrefix: AUTH_WINDOW_PATH_PREFIX,
        })
          .then(async (result) => {
            // The exchange completed in the popup's real cookie jar; move the
            // signed-in Clerk client into the auth partition and reload the
            // renderer so clerk-js (and TokenBridge) see the session.
            for (const cookie of result.cookies) {
              await setCookieOnSession(authSession, cookie);
            }
            if (!window.isDestroyed() && this.authWindowBaseUrl) {
              window.loadURL(this.authWindowBaseUrl).catch((err) => {
                log.error('[Auth] Failed to reload auth renderer after OAuth:', err);
              });
            }
          })
          .catch((err) => {
            log.warn('[Auth] OAuth popup failed:', err);
            // Don't fail the whole pairing when the user closes the popup.
            // Reset the auth renderer to a clean client instead, so clerk-js
            // abandons the pending external verification and stops
            // re-navigating to the provider (which would reopen the popup).
            if (!window.isDestroyed() && this.authWindowBaseUrl) {
              const baseUrl = this.authWindowBaseUrl;
              void authSession.clearStorageData().then(() => {
                if (!window.isDestroyed()) {
                  window.loadURL(baseUrl).catch((loadErr) => {
                    log.error('[Auth] Failed to reset auth renderer:', loadErr);
                  });
                }
              });
            }
          })
          .finally(() => {
            this.oauthPopupInFlight = false;
          });
        return;
      }

      const authBaseUrl = this.authWindowBaseUrl;
      if (authBaseUrl && !isDesktopAuthNavigation(url, authBaseUrl)) {
        event.preventDefault();
        log.warn('[Auth] Blocking navigation away from auth renderer to:', url);
        // Bounce back to the auth renderer. Clerk's default after-sign-in URL
        // is the Account Portal root; the session cookies now live in this
        // partition, so a reload lets TokenBridge see the signed-in user.
        if (!window.isDestroyed()) {
          window.loadURL(authBaseUrl).catch((err) => {
            log.error('[Auth] Failed to reload auth renderer:', err);
          });
        }
      }
    });
    window.webContents.on('will-redirect', (event, url) => {
      const authBaseUrl = this.authWindowBaseUrl;
      if (!authBaseUrl) return;
      if (this.isOAuthProviderUrl(url) || isDesktopAuthNavigation(url, authBaseUrl)) return;
      event.preventDefault();
      log.warn('[Auth] Blocking redirect away from auth renderer to:', url);
      if (!window.isDestroyed()) {
        window.loadURL(authBaseUrl).catch((err) => {
          log.error('[Auth] Failed to reload auth renderer after redirect:', err);
        });
      }
    });

    window.loadURL(this.authWindowBaseUrl).catch((err) => {
      log.error('[Auth] Failed to load auth renderer:', err);
      this.clerkTokenRejecter?.(new PairingFailure('sign-in', `Auth renderer failed to load: ${err instanceof Error ? err.message : String(err)}`));
    });

    window.on('closed', () => {
      // closeAuthWindow() already let go of this window (and may have opened
      // the next one): only a window the user closed ends the sign-in.
      if (this.authWindow !== window) return;
      this.authWindow = null;
      if (this.clerkTokenRejecter) {
        this.clerkTokenRejecter(new Error('Sign-in window was closed.'));
        this.clerkTokenResolver = null;
        this.clerkTokenRejecter = null;
      }
    });

    this.authWindow = window;
    return window;
  }

  /**
   * Destroy, not close: close() can be vetoed (a beforeunload in the Clerk
   * page, a hidden window that never finished loading), and the reference was
   * dropped either way, so a vetoed window stayed alive, hidden and orphaned.
   * destroy() still emits 'closed'.
   */
  private closeAuthWindow(): void {
    const window = this.authWindow;
    this.authWindow = null;
    if (!window) return;
    log.info('[Auth] destroying the sign-in window');
    if (!window.isDestroyed()) window.destroy();
  }

  /**
   * Decodes the domain the auth window should be served from, based on the
   * publishable key baked into clerk-config.json at build time
   * (pk_(test|live)_<base64(host)$>).
   *
   * We serve from the instance's Account Portal domain (accounts.<domain>)
   * rather than the bare instance domain: Clerk manages its Turnstile
   * CAPTCHA sitekey for the hosted-pages domain, so the widget only renders
   * there (elsewhere it fails with error 600010 "missing hostname in widget
   * configuration"). The Frontend API also accepts subdomains of the instance
   * domain as a valid origin for production keys.
   *
   * clerk.platform.example.com -> accounts.platform.example.com
   * foo-123.clerk.accounts.dev -> foo-123.accounts.dev
   */
  private clerkAuthServingDomain(): string | null {
    const frontendApiHost = this.clerkFrontendApiHost();
    if (!frontendApiHost) return null;
    return frontendApiHost.endsWith('.clerk.accounts.dev')
      ? frontendApiHost.replace('.clerk.accounts.dev', '.accounts.dev')
      : frontendApiHost.replace(/^clerk\./, 'accounts.');
  }

  /** The Clerk Frontend API host from the publishable key in clerk-config.json. */
  private clerkFrontendApiHost(): string | null {
    try {
      const configPath = join(__dirname, '../renderer/auth/clerk-config.json');
      const { publishableKey } = JSON.parse(fs.readFileSync(configPath, 'utf8')) as { publishableKey?: string };
      return clerkFrontendApiHost(publishableKey);
    } catch (error) {
      log.warn('[Auth] Could not decode Clerk auth serving domain:', error);
      return null;
    }
  }

  /**
   * Prepares the dedicated session for the auth window. The auth renderer is
   * served from https://accounts.<instance-domain>/__desktop_auth__/ via
   * protocol interception, which makes Clerk's browser checks pass
   * legitimately: production keys accept subdomains of the instance domain as
   * request origin, and Clerk's Turnstile CAPTCHA sitekey is configured for
   * the hosted-pages (accounts.*) domain. All other https traffic passes
   * through untouched.
   */
  private prepareAuthSession(authDir: string, instanceDomain: string): Electron.Session {
    const authSession = session.fromPartition(AUTH_SESSION_PARTITION);
    if (!this.authSessionProtocolRegistered) {
      authSession.protocol.handle('https', (request) => {
        const url = new URL(request.url);
        if (url.host !== instanceDomain || !url.pathname.startsWith(AUTH_WINDOW_PATH_PREFIX)) {
          return this.forwardThroughAuthSession(authSession, request);
        }
        return this.serveAuthFile(authDir, url.pathname.slice(AUTH_WINDOW_PATH_PREFIX.length) || '/');
      });
      this.authSessionProtocolRegistered = true;
    }
    return authSession;
  }

  /**
   * Forward intercepted https (Clerk FAPI, captcha, anything not the local
   * auth renderer). `protocol.handle('https')` owns the whole scheme, so
   * Chromium does not attach partition cookies to the Request we receive, and
   * session.fetch() on this partition re-enters the handler (Clerk JS then
   * times out). net.fetch + bypassCustomProtocolHandlers hits the real
   * network; we copy Cookie / Set-Cookie against the auth jar ourselves.
   */
  private async forwardThroughAuthSession(
    authSession: Electron.Session,
    request: Request,
  ): Promise<Response> {
    try {
      const cookies = await authSession.cookies.get({ url: request.url });
      const init = await buildAuthForwardInit(request, cookies);
      const response = await net.fetch(request.url, init);
      for (const raw of setCookiesFromResponse(response)) {
        try {
          await setCookieOnSession(authSession, cookieFromSetCookieHeader(raw, request.url));
        } catch (error) {
          log.warn('[Auth] Failed to persist forwarded Set-Cookie:', error);
        }
      }
      return new Response(response.body, {
        status: response.status,
        statusText: response.statusText,
        headers: response.headers,
      });
    } catch (error) {
      log.error(`[Auth] https forward failed for ${request.url}:`, error);
      return new Response('Bad gateway', { status: 502 });
    }
  }

  private serveAuthFile(authDir: string, requestPath: string): Response {
    const target = requestPath === '/' ? '/index.html' : requestPath;
    const filePath = path.normalize(path.join(authDir, target));
    if (!filePath.startsWith(path.normalize(authDir + path.sep))) {
      return new Response('Forbidden', { status: 403 });
    }
    try {
      const data = fs.readFileSync(filePath);
      return new Response(data, {
        headers: {
          'Content-Type': AUTH_FILE_MIME_TYPES[path.extname(filePath).toLowerCase()] || 'application/octet-stream',
          'Cache-Control': 'no-cache',
        },
      });
    } catch {
      return new Response('Not found', { status: 404 });
    }
  }

  private isOAuthProviderUrl(url: string): boolean {
    try {
      const parsed = new URL(url);
      const hosts = new Set(['accounts.google.com', 'github.com']);
      return hosts.has(parsed.hostname) || parsed.hostname.endsWith('.google.com');
    } catch {
      return false;
    }
  }

  private requestClerkSession(options: { hidden?: boolean; timeoutMs?: number } = {}): Promise<ClerkSessionPayload> {
    return new Promise((resolve, reject) => {
      const timeoutMs = options.timeoutMs ?? PAIRING_TIMEOUT_MS;
      const timeout = setTimeout(() => {
        if (this.clerkTokenRejecter !== rejectWithCleanup) return;
        this.clerkTokenResolver = null;
        this.clerkTokenRejecter = null;
        if (options.hidden) this.closeAuthWindow();
        reject(new Error('Clerk session timed out'));
      }, timeoutMs);
      const resolveWithCleanup = (payload: ClerkSessionPayload) => {
        clearTimeout(timeout);
        resolve(payload);
      };
      const rejectWithCleanup = (error: Error) => {
        clearTimeout(timeout);
        reject(error);
      };
      this.clerkTokenResolver = resolveWithCleanup;
      this.clerkTokenRejecter = rejectWithCleanup;
      void this.openAuthWindow({
        hidden: options.hidden,
        preserveSession: options.hidden === true,
      }).catch(rejectWithCleanup);
    });
  }

  /**
   * Every token stored for cloud calls comes through here (pairing, renderer
   * IPC, reconnect, email recovery; refreshes check the same rule in
   * refreshClerkToken). While paired, a token for another Clerk user is
   * refused: not cached, the cloud state goes to reconnect, and it is logged
   * without account details. Returns whether the token was stored.
   */
  private cacheClerkToken(token: string): boolean {
    if (this.refuseOtherAccountToken(token)) return false;
    this.clerkTokens.remember(token);
    return true;
  }

  /** True (and reconnect state) when paired and the token's `sub` is another user. */
  private refuseOtherAccountToken(token: string): boolean {
    const sub = jwtSubject(token);
    if (!this.session || sub === this.session.userId) return false;
    log.warn('[Auth] Cloud token identity missing or mismatched. Reconnect required.');
    this.clerkTokens.requireReconnect();
    return true;
  }

  /**
   * The Clerk session JWT without stalling on a refresh: a cached token comes
   * back at once (a near-expiry one refreshes in the background); with none,
   * wait at most `maxWaitMs`. One-shot flows that need a real token (pairing
   * approval, quit-time handoff) pass a longer wait.
   */
  async getClerkToken(maxWaitMs = REQUEST_CLERK_WAIT_MS): Promise<string | null> {
    return this.clerkTokens.get(maxWaitMs);
  }

  /**
   * The cloud (Clerk) sign-in state for the renderer: signed_in, renewing (a
   * refresh is pending or in flight for a paired device), reconnect (refresh
   * keeps failing; reconnectCloud() is needed) or signed_out (not paired).
   * Asking starts a refresh when none is running and no backoff holds it.
   */
  getCloudState(): CloudSessionState {
    if (this.session) void this.clerkTokens.get(0);
    return cloudSessionState({ paired: Boolean(this.session), ...this.clerkTokens.snapshot() });
  }

  private broadcastCloudState(): void {
    const state = cloudSessionState({ paired: Boolean(this.session), ...this.clerkTokens.snapshot() });
    if (state === this.lastCloudState) return;
    const previous = this.lastCloudState;
    this.lastCloudState = state;
    if (previous !== null) log.info(`[Auth] Cloud sign-in state: ${previous} -> ${state}`);
    for (const window of BrowserWindow.getAllWindows()) {
      if (window.isDestroyed() || window === this.authWindow) continue;
      window.webContents.send(CLOUD_STATE_CHANNEL, state);
    }
  }

  /** Seal the token's session id (not the token) when it changes. Never logs it. */
  private persistClerkSession(token: string): void {
    const payload = decodeJwtPayload(token);
    const info = clerkSessionFromJwtPayload(payload);
    const userId = typeof payload?.sub === 'string' ? payload.sub : null;
    if (!info || !userId) return;
    const stored = this.readStoredClerkSession();
    if (stored && stored.sessionId === info.sessionId && stored.organizationId === info.organizationId && stored.userId === userId) return;
    const next = { sessionId: info.sessionId, organizationId: info.organizationId, userId };
    this.deletionSessionEpoch += 1;
    try {
      fs.mkdirSync(path.dirname(this.clerkSessionPath), { recursive: true });
      fs.writeFileSync(this.clerkSessionPath, this.encodeSecret(JSON.stringify(next), this.clerkSessionPath), { mode: 0o600 });
      this.storedClerkSession = next;
    } catch (error) {
      log.warn('[Auth] Could not save the cloud sign-in for the next launch:', error instanceof Error ? error.name : 'error');
    }
  }

  private readStoredClerkSession(): { sessionId: string; organizationId: string | null; userId: string } | null {
    if (this.storedClerkSession !== undefined) return this.storedClerkSession;
    if (!fs.existsSync(this.clerkSessionPath)) return (this.storedClerkSession = null);
    try {
      const parsed = JSON.parse(this.decodeSecret(fs.readFileSync(this.clerkSessionPath))) as Record<string, unknown>;
      const sessionId = typeof parsed.sessionId === 'string' && /^sess_[A-Za-z0-9]+$/.test(parsed.sessionId) ? parsed.sessionId : null;
      const userId = typeof parsed.userId === 'string' ? parsed.userId : null;
      if (!sessionId || !userId) throw new Error('Saved cloud sign-in is incomplete');
      return (this.storedClerkSession = {
        sessionId,
        userId,
        organizationId: typeof parsed.organizationId === 'string' ? parsed.organizationId : null,
      });
    } catch (error) {
      // A locked Keychain: try again on the next refresh, keep the file.
      if (error instanceof KeychainUnavailableError) return null;
      log.warn('[Auth] Saved cloud sign-in is unreadable; removing it');
      fs.rmSync(this.clerkSessionPath, { force: true });
      return (this.storedClerkSession = null);
    }
  }

  /** The saved session id, only for the account this device is paired to. */
  private storedClerkSessionForPairedUser(): { sessionId: string; organizationId: string | null } | null {
    const stored = this.readStoredClerkSession();
    if (!stored || !this.session || stored.userId !== this.session.userId) return null;
    return { sessionId: stored.sessionId, organizationId: stored.organizationId };
  }

  /**
   * Renews the cloud (Clerk) sign-in of the paired device without re-pairing.
   * Once Clerk's session has ended the hidden refresh can only time out, so
   * the user signs in again in the visible auth window. Only the account this
   * device is paired to is accepted.
   */
  async reconnectCloud(): Promise<CloudReconnectResult> {
    if (!this.session) return { ok: false, error: 'This device is not signed in.' };
    if (this.pendingPairing) return { ok: false, error: 'Sign-in is already in progress.' };
    // A background refresh may own the (hidden) auth window: end it first.
    // Its late 'closed' event is ignored once it is no longer authWindow.
    this.clerkTokenRejecter?.(new Error('Replaced by a visible sign-in'));
    this.clerkTokenResolver = null;
    this.clerkTokenRejecter = null;
    this.closeAuthWindow();
    try {
      const clerk = await this.requestClerkSession({ hidden: false });
      this.closeAuthWindow();
      if (!this.session) return { ok: false, error: 'Sign-in ended. Open the account menu to try again.' };
      const signedInEmail = preferredEmail(clerk.email, emailFromJwt(clerk.token));
      const mismatch = cloudAccountMismatch(this.session, jwtSubject(clerk.token) ?? '', signedInEmail);
      if (mismatch) {
        this.clerkTokens.requireReconnect();
        await session.fromPartition(AUTH_SESSION_PARTITION).clearStorageData();
        return { ok: false, error: mismatch };
      }
      if (!this.cacheClerkToken(clerk.token)) {
        return { ok: false, error: cloudAccountMismatch(this.session, jwtSubject(clerk.token) ?? '', signedInEmail) ?? 'That is a different account.' };
      }
      if (signedInEmail) this.applyAccountEmail(signedInEmail);
      log.info('[Auth] Cloud sign-in renewed');
      return { ok: true };
    } catch (error) {
      this.closeAuthWindow();
      return { ok: false, error: error instanceof Error ? error.message : 'Sign-in failed' };
    }
  }

  private async refreshClerkToken(): Promise<string> {
    const revision = this.clerkTokens.currentRevision();
    const ensureCurrent = () => {
      if (revision !== this.clerkTokens.currentRevision()) throw new Error('Cloud session changed');
    };
    if (this.pendingPairing) {
      const cached = this.clerkTokens.cachedToken();
      if (cached) return cached;
      throw new Error('Pairing in progress');
    }
    // One Frontend API call with the sign-in cookie, like clerk-js does. The
    // hidden auth window is only the fallback (it loads the whole Clerk page).
    try {
      const token = await this.refreshClerkTokenDirect(ensureCurrent);
      if (this.directRefreshFailing) log.info('[Auth] Clerk token refresh without a window works again');
      this.directRefreshFailing = false;
      return token;
    } catch (error) {
      ensureCurrent();
      if (!this.directRefreshFailing) {
        log.warn('[Auth] Clerk token refresh without a window failed; using the hidden sign-in window:', error instanceof Error ? error.message : error);
      }
      this.directRefreshFailing = true;
    }
    try {
      const clerk = await this.requestClerkSession({ hidden: true, timeoutMs: 20_000 });
      ensureCurrent();
      this.closeAuthWindow();
      if (this.refuseOtherAccountToken(clerk.token)) throw new Error('Clerk sign-in is for another account');
      const email = preferredEmail(clerk.email, emailFromJwt(clerk.token));
      if (email) this.applyAccountEmail(email);
      return clerk.token;
    } catch (error) {
      ensureCurrent();
      this.closeAuthWindow();
      throw error;
    }
  }

  /**
   * POST /v1/client/sessions/<sid>/tokens on the Clerk Frontend API with the
   * auth partition's cookies (net.fetch + bypassCustomProtocolHandlers, the
   * same path forwardThroughAuthSession uses), keeping any rotated cookie.
   */
  private async refreshClerkTokenDirect(ensureCurrent: () => void): Promise<string> {
    // The cached token's session, or after a restart the sealed session id.
    const cached = this.clerkTokens.cachedToken();
    const sessionInfo = clerkSessionFromJwtPayload(cached ? decodeJwtPayload(cached) : null)
      ?? this.storedClerkSessionForPairedUser();
    if (!sessionInfo) throw new Error('no saved Clerk session to refresh');
    const frontendApiHost = this.clerkFrontendApiHost();
    if (!frontendApiHost) throw new Error('Clerk Frontend API host unknown');
    const request = clerkTokenRequest({
      frontendApiHost,
      originHost: this.clerkAuthServingDomain(),
      sessionId: sessionInfo.sessionId,
      organizationId: sessionInfo.organizationId,
    });
    const authSession = session.fromPartition(AUTH_SESSION_PARTITION);
    const cookies = await authSession.cookies.get({ url: request.url });
    if (cookies.length === 0) throw new Error('no Clerk cookies in the auth session');
    const headers = new Headers(request.headers);
    headers.set('Cookie', cookies.map((cookie) => `${cookie.name}=${cookie.value}`).join('; '));
    const response = await net.fetch(request.url, {
      method: request.method,
      headers,
      body: request.body,
      bypassCustomProtocolHandlers: true,
      signal: AbortSignal.timeout(15_000),
    });
    ensureCurrent();
    for (const raw of setCookiesFromResponse(response)) {
      ensureCurrent();
      try {
        await setCookieOnSession(authSession, cookieFromSetCookieHeader(raw, request.url));
      } catch (error) {
        log.warn('[Auth] Failed to persist Clerk Set-Cookie:', error);
      }
    }
    if (!response.ok) throw new Error(`Clerk token endpoint answered ${response.status}`);
    const body = await response.json() as unknown;
    ensureCurrent();
    const token = jwtFromClerkTokenResponse(body, sessionInfo.sessionId, decodeJwtPayload);
    if (!token) throw new Error('Clerk token response had no token for this session');
    if (this.refuseOtherAccountToken(token)) throw new Error('Clerk token is for another account');
    const email = preferredEmail(emailFromJwt(token));
    if (email) this.applyAccountEmail(email);
    return token;
  }

  private applyAccountEmail(email: string): void {
    if (isSyntheticEmail(email) || !this.runtimeIdentity || !this.session) return;
    if (this.session.userEmail === email) return;
    log.info('[Auth] Updating account email to', email);
    this.persistIdentity({ ...this.runtimeIdentity, userEmail: email });
    void this.upsertAccountRecord(this.session);
    for (const window of BrowserWindow.getAllWindows()) {
      if (window.isDestroyed() || window === this.authWindow) continue;
      window.webContents.send('auth:session-updated', {
        userId: this.session.userId,
        userEmail: email,
      });
    }
  }

  private async recoverAccountEmail(): Promise<void> {
    const verified = await this.emailFromVerifyToken();
    if (verified) {
      this.applyAccountEmail(verified);
      return;
    }
    try {
      const clerk = await this.requestClerkSession({ hidden: true, timeoutMs: 20_000 });
      this.closeAuthWindow();
      if (!this.cacheClerkToken(clerk.token)) return;
      const email = preferredEmail(clerk.email, emailFromJwt(clerk.token));
      if (email) this.applyAccountEmail(email);
    } catch (error) {
      log.warn('[Auth] Could not recover account email from Clerk:', error);
      this.closeAuthWindow();
    }
  }

  private async emailFromVerifyToken(): Promise<string | null> {
    if (!this.session?.accessToken) return null;
    try {
      const response = await fetch(`${cloudApiBaseUrl()}/api/v1/runtime-devices/verify-token`, {
        method: 'POST',
        headers: { Authorization: `Bearer ${this.session.accessToken}` },
      });
      if (!response.ok) return null;
      const body = await response.json() as { email?: string };
      return preferredEmail(body.email);
    } catch (error) {
      log.warn('[Auth] verify-token email lookup failed:', error);
      return null;
    }
  }

  private async completePairingWithClerkToken(clerkToken: string, pending: PendingPairing): Promise<void> {
    const code = pending.pairing.userCode;
    const normalized = code.toUpperCase().replace(/[^A-Z2-9]/g, '').replace(/(.{4})(?=.)/, '$1-');
    log.info('[Auth] Completing pairing with Clerk token; looking up pairing code');

    // Verify the pairing exists.
    const lookup = await fetch(
      `${cloudApiBaseUrl()}/api/v1/runtime-pairings/code/${encodeURIComponent(normalized)}`,
      { headers: { Authorization: `Bearer ${clerkToken}` } },
    );
    log.info('[Auth] Pairing lookup status:', lookup.status);
    if (!lookup.ok) {
      const body = await lookup.json().catch(() => ({})) as { code?: string; error?: unknown };
      log.warn('[Auth] Pairing lookup failed:', lookup.status, body.code ?? '');
      throw new PairingFailure(
        pairingFailureKindForStatus(lookup.status, body.code ?? ''),
        pairingLookupFailureMessage(lookup.status, body.code),
        lookup.status,
      );
    }

    // Approve it with the Clerk-authenticated user.
    const approve = await fetch(
      `${cloudApiBaseUrl()}/api/v1/runtime-pairings/code/${encodeURIComponent(normalized)}/approve`,
      {
        method: 'POST',
        headers: {
          Authorization: `Bearer ${clerkToken}`,
          'Content-Type': 'application/json',
        },
        body: JSON.stringify({}),
      },
    );
    log.info('[Auth] Pairing approve status:', approve.status);
    if (!approve.ok) {
      const payload = await approve.json().catch(() => ({})) as { code?: string; message?: string; error?: string };
      const serverText = [payload.code, payload.message, payload.error].filter(Boolean).join(' ');
      throw new PairingFailure(
        pairingFailureKindForStatus(approve.status, serverText),
        `Pairing approve failed (${approve.status}): ${serverText || 'no detail'}`,
        approve.status,
      );
    }

    // Exchange for the device credential. The exchange may return 428 if the
    // approve transaction hasn't committed yet, so start polling after the first
    // attempt instead of giving up and leaving the pending pairing stranded.
    log.info('[Auth] Pairing approved; exchanging for device credential');
    const exchanged = await this.exchangePendingPairing(pending);
    if (!exchanged) {
      log.info('[Auth] Exchange not ready; starting pairing poll');
      void this.pollPairing(pending);
    }
  }



  private async pollPairing(pending: PendingPairing): Promise<void> {
    const interval = Math.max(pending.pairing.pollIntervalSeconds || 2, 2) * 1000;
    while (this.pendingPairing === pending) {
      const completed = await this.exchangePendingPairing(pending);
      if (completed || this.pendingPairing !== pending) return;
      await sleep(interval);
    }
  }

  private async exchangePendingPairing(pending: PendingPairing): Promise<boolean> {
    if (pending.exchangeInFlight) {
      log.info('[Auth] Skipping exchange; another exchange is already in flight');
      return false;
    }
    if (this.pendingPairing !== pending) {
      log.info('[Auth] Skipping exchange; pending pairing changed');
      return false;
    }
    pending.exchangeInFlight = true;
    try {
      const message = pairingSignatureMessage(pending.pairing.pairingId, pending.pairing.challenge);
      const signature = sign(null, Buffer.from(message, 'utf8'), pending.privateKeyPem).toString('base64url');
      const response = await fetch(`${cloudApiBaseUrl()}/api/v1/runtime-pairings/exchange`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          pairingId: pending.pairing.pairingId,
          deviceCode: pending.pairing.deviceCode,
          signature,
        }),
      });
      log.info('[Auth] Pairing exchange status:', response.status);
      if (response.status === 428) return false;
      if (!response.ok) {
        const payload = await response.json().catch(() => null) as { error?: string; message?: string } | null;
        log.warn('[Auth] Pairing exchange failed:', response.status, payload);
        if (response.status >= 500) return false;
        const serverText = [payload?.message, payload?.error].filter(Boolean).join(' ');
        throw new PairingFailure(
          pairingFailureKindForStatus(response.status, serverText),
          `Pairing exchange failed (${response.status}): ${serverText || 'no detail'}`,
          response.status,
        );
      }

      const exchange = await response.json() as PairingExchangeResponse;
      const identity: PersistedRuntimeIdentity = {
        accessToken: exchange.deviceToken,
        refreshToken: '',
        tokenType: exchange.tokenType || 'Bearer',
        scope: exchange.capabilities.join(' '),
        expiresAt: new Date(exchange.expiresAt).getTime(),
        userId: exchange.userId,
        userEmail: preferredEmail(this.pendingClerkEmail, exchange.userEmail) ?? exchange.userEmail,
        clientId: RUNTIME_CLIENT_ID,
        runtimeId: exchange.runtimeId,
        organizationId: exchange.organizationId,
        capabilities: exchange.capabilities,
        privateKeyPem: pending.privateKeyPem,
        publicKey: pending.publicKey,
        savedAt: new Date().toISOString(),
      };
      this.persistIdentity(identity);
      await this.upsertAccountRecord(identity);
      this.pendingClerkEmail = null;
      clearTimeout(pending.timeout);
      this.pendingPairing = null;
      pending.resolve(this.toSession(identity));
      this.scheduleHeartbeat();
      this.connectRuntimeRelay();
      this.broadcastCloudState();
      log.info('[Auth] Pairing exchange completed; identity saved for user', identity.userId);
      return true;
    } catch (error) {
      if (error instanceof TypeError) {
        log.warn('[Auth] Pairing poll could not reach Allternit Cloud; retrying');
        return false;
      }
      if (this.pendingPairing === pending) this.clearPendingPairing(error instanceof Error ? error : new Error('Pairing failed'));
      return true;
    } finally {
      pending.exchangeInFlight = false;
    }
  }

  private async refreshSessionIfNeeded(): Promise<void> {
    if (!this.session || this.session.expiresAt - Date.now() > ROTATION_SKEW_MS) return;
    if (this.refreshInFlight) return this.refreshInFlight;
    this.refreshInFlight = this.rotateCredential();
    try {
      await this.refreshInFlight;
    } finally {
      this.refreshInFlight = null;
    }
  }

  private async rotateCredential(): Promise<void> {
    if (!this.session || !this.runtimeIdentity) return;
    const response = await fetch(
      `${cloudApiBaseUrl()}/api/v1/runtime-devices/${encodeURIComponent(this.session.runtimeId)}/rotate`,
      { method: 'POST', headers: { Authorization: `Bearer ${this.session.accessToken}` } },
    );
    if (response.status === 401 || response.status === 403) {
      this.clearSession();
      await this.clearCurrentAccountFlag();
      throw new Error('This runtime was revoked. Pair it with Allternit again.');
    }
    if (!response.ok) throw new Error(`Runtime credential rotation failed (${response.status})`);
    const rotated = await response.json() as { deviceToken: string; expiresAt: string };
    this.persistIdentity({
      ...this.runtimeIdentity,
      accessToken: rotated.deviceToken,
      expiresAt: new Date(rotated.expiresAt).getTime(),
      savedAt: new Date().toISOString(),
    });
    this.reconnectRuntimeRelay();
  }

  private scheduleHeartbeat(): void {
    if (this.heartbeatTimer) clearInterval(this.heartbeatTimer);
    if (!this.session) return;
    this.heartbeatTimer = setInterval(() => {
      void this.sendHeartbeat().catch((error) => log.warn('[Auth] Runtime heartbeat deferred:', error));
    }, HEARTBEAT_INTERVAL_MS);
  }

  private async sendHeartbeat(): Promise<void> {
    const model = await hardwareModel();
    if (!this.session) return;
    const response = await fetch(
      `${cloudApiBaseUrl()}/api/v1/runtime-devices/${encodeURIComponent(this.session.runtimeId)}/heartbeat`,
      {
        method: 'POST',
        headers: { Authorization: `Bearer ${this.session.accessToken}`, 'Content-Type': 'application/json' },
        body: JSON.stringify({ runtimeVersion: app.getVersion(), hardwareModel: model }),
      },
    );
    if (response.status === 401 || response.status === 403) {
      this.clearSession();
      await this.clearCurrentAccountFlag();
      this.notifyPairing({ phase: 'error', error: pairingErrorView(new PairingFailure('revoked', 'Runtime revoked'))! });
      return;
    }
    if (response.status === 429) {
      log.warn('[Auth] Runtime heartbeat rate-limited; will retry on the next interval');
      return;
    }
    if (!response.ok) throw new Error(`Runtime heartbeat failed (${response.status})`);
    // The heartbeat is what makes this Mac read "online"; never let it run
    // without a relay behind it, or every phone request answers offline.
    if (!this.relaySocket && !this.relayReconnectTimer) this.connectRuntimeRelay();
  }

  private persistIdentity(identity: PersistedRuntimeIdentity): void {
    if (!this.session || this.session.userId !== identity.userId || this.session.organizationId !== identity.organizationId
      || this.session.runtimeId !== identity.runtimeId || this.session.clientId !== identity.clientId) this.deletionSessionEpoch += 1;
    this.runtimeIdentity = identity;
    this.session = this.toSession(identity);
    fs.mkdirSync(path.dirname(this.identityPath), { recursive: true });
    fs.writeFileSync(this.identityPath, this.encodeSecret(JSON.stringify(identity), this.identityPath));
    this.persistDaemonIdentity(identity);
  }

  /**
   * The node daemon (cmd/allternit-node, `node.core`) reads a plain-JSON copy
   * of the runtime identity from ~/.config/allternit/runtime-identity.json.
   * The desktop app is the single writer: pair/rotate rewrites this file, and
   * clearSession removes it so a revoked runtime leaves no creds the daemon
   * can adopt. Daemon serde field names are camelCase runtimeId/deviceToken/
   * userId/expiresAt (expiresAt RFC3339 — a numeric epoch is rejected).
   */
  private daemonIdentityPath = path.join(os.homedir(), '.config', 'allternit', 'runtime-identity.json');

  private persistDaemonIdentity(identity: PersistedRuntimeIdentity): void {
    try {
      const payload = {
        runtimeId: identity.runtimeId,
        deviceToken: identity.accessToken,
        userId: identity.userId,
        expiresAt: new Date(identity.expiresAt).toISOString(),
      };
      fs.mkdirSync(path.dirname(this.daemonIdentityPath), { recursive: true });
      fs.writeFileSync(this.daemonIdentityPath, JSON.stringify(payload), { mode: 0o600 });
    } catch (error) {
      log.warn('[Auth] Failed to write daemon identity file (desktop remains the source of truth):', error);
    }
  }

  private removeDaemonIdentity(): void {
    try {
      fs.rmSync(this.daemonIdentityPath, { force: true });
    } catch (error) {
      log.warn('[Auth] Failed to remove daemon identity file:', error);
    }
  }

  private readIdentityFromDisk(): PersistedRuntimeIdentity | null {
    if (!fs.existsSync(this.identityPath)) return null;
    try {
      const parsed = JSON.parse(this.decodeSecret(fs.readFileSync(this.identityPath))) as PersistedRuntimeIdentity;
      if (!parsed.runtimeId || !parsed.accessToken || !parsed.privateKeyPem || !parsed.userId) {
        throw new Error('Runtime identity is incomplete');
      }
      return parsed;
    } catch (error) {
      // Keychain pending/denied/failing: the identity is fine, it just can't be
      // opened right now. Quarantining it here forced a re-pair (data loss).
      if (error instanceof KeychainUnavailableError) throw error;
      log.warn('[Auth] Runtime identity is unreadable:', error);
      this.quarantineCorruptFile(this.identityPath);
      return null;
    }
  }

  private toSession(identity: PersistedRuntimeIdentity): DesktopAuthSession {
    const { privateKeyPem: _privateKeyPem, publicKey: _publicKey, savedAt: _savedAt, ...session } = identity;
    return session;
  }

  private clearSession(): void {
    this.deletionSessionEpoch += 1;
    this.session = null;
    this.runtimeIdentity = null;
    if (this.heartbeatTimer) {
      clearInterval(this.heartbeatTimer);
      this.heartbeatTimer = null;
    }
    if (this.relayReconnectTimer) {
      clearTimeout(this.relayReconnectTimer);
      this.relayReconnectTimer = null;
    }
    this.stopRelayWatchdog();
    if (this.relaySocket) {
      this.relaySocket.close();
      this.relaySocket = null;
    }
    this.releaseRelayLock();
    fs.rmSync(this.identityPath, { force: true });
    fs.rmSync(this.clerkSessionPath, { force: true });
    this.storedClerkSession = null;
    this.removeDaemonIdentity();
    this.clerkTokens.reset();
  }

  private connectRuntimeRelay(): void {
    if (!this.session || this.relaySocket) return;
    const runtimeId = this.session.runtimeId;
    const relayUrl = new URL(`${cloudApiBaseUrl()}/api/v1/runtime-relay/connect/${encodeURIComponent(runtimeId)}`);
    relayUrl.protocol = relayUrl.protocol === 'https:' ? 'wss:' : 'ws:';
    const socket = new WebSocket(relayUrl.toString());
    this.relaySocket = socket;
    this.relayLastMessageAt = Date.now();
    this.startRelayWatchdog();

    socket.addEventListener('open', () => {
      if (!this.session || this.session.runtimeId !== runtimeId) return socket.close();
      socket.send(JSON.stringify({
        type: 'authenticate',
        runtime_id: runtimeId,
        device_token: this.session.accessToken,
        // Start anywhere (D6): cloud-api routes session starts here only while
        // this is true, and reads it only at authenticate (platform #3181).
        remote_start: this.remoteStartEnabled,
      }));
    });
    socket.addEventListener('message', (event: { data: unknown }) => {
      this.relayLastMessageAt = Date.now();
      const text = typeof event.data === 'string' ? event.data : Buffer.from(event.data as ArrayBuffer).toString('utf8');
      let message: any;
      try { message = JSON.parse(text); } catch { return; }
      if (message.type === 'authenticated') {
        this.relayReconnectDelayMs = 1_000;
        log.info('[Auth] Paired runtime relay connected');
        this.relayLockStartedAt = new Date().toISOString();
        writeRelayLock({ startedAt: this.relayLockStartedAt, connected: true });
      } else if (message.type === 'request') {
        void this.handleRelayRequest(socket, message);
      } else if (message.type === 'socket_open') {
        this.handleRelaySocketOpen(socket, message);
      } else if (message.type === 'socket_data') {
        this.handleRelaySocketData(message);
      } else if (message.type === 'socket_close') {
        this.handleRelaySocketClose(message);
      } else if (message.type === 'ping') {
        socket.send(JSON.stringify({ type: 'pong' }));
      }
    });
    socket.addEventListener('close', () => {
      // A socket the watchdog or a reconnect already dropped can close late:
      // its cleanup must not tear down the connection that replaced it.
      if (this.relaySocket !== socket) return;
      this.relaySocket = null;
      this.stopRelayWatchdog();
      for (const local of this.relayLocalSockets.values()) local.close(1012, 'Relay disconnected');
      this.relayLocalSockets.clear();
      // Still held while reconnecting, so gizzi does not take the relay meanwhile.
      if (this.relayLockStartedAt) writeRelayLock({ startedAt: this.relayLockStartedAt, connected: false });
      if (this.session) this.scheduleRelayReconnect();
    });
    socket.addEventListener('error', (error: unknown) => {
      log.warn('[Auth] Runtime relay connection error:', error);
    });
  }

  /**
   * Heartbeat watchdog for the runtime relay socket. The cloud relay pings
   * every 25s; a silently dead connection (laptop sleep without a TCP reset,
   * network change, NAT timeout) never fires `close`, so without this the
   * node could stay dark until an app restart. Closing the stale socket
   * triggers the `close` handler, which schedules the normal reconnect.
   */
  private startRelayWatchdog(): void {
    this.stopRelayWatchdog();
    this.relayWatchdogTimer = setInterval(() => {
      if (!this.relaySocket) {
        this.stopRelayWatchdog();
        return;
      }
      if (Date.now() - this.relayLastMessageAt > 75_000) {
        log.warn('[Auth] Runtime relay heartbeat timed out; reconnecting');
        // terminate(), not close(): a dead connection never answers the close
        // handshake, and waiting on it leaves the Mac heartbeating "online"
        // with no relay. Reconnect now instead of on the late close event.
        this.reconnectRuntimeRelay();
      }
    }, 30_000);
    this.relayWatchdogTimer.unref?.();
  }

  private stopRelayWatchdog(): void {
    if (this.relayWatchdogTimer) {
      clearInterval(this.relayWatchdogTimer);
      this.relayWatchdogTimer = null;
    }
  }

  /** unified-main registers the share manager here; `null` for an unhandled path answers 404. */
  setRelayHostHandler(handler: RelayHostHandler | null): void {
    this.relayHostHandler = handler;
  }

  /**
   * Settings "Allow new sessions from my other devices". cloud-api reads
   * `remote_start` only in the relay `authenticate` message, so a change on
   * an open relay reconnects it (the same path as wake-from-sleep and token
   * rotation); a relay still connecting sends the new value when it opens.
   */
  setRemoteStartEnabled(enabled: boolean): void {
    if (this.remoteStartEnabled === enabled) return;
    this.remoteStartEnabled = enabled;
    if (this.session && this.relaySocket && this.relaySocket.readyState === WebSocket.OPEN) {
      log.info(`[Auth] Remote start turned ${enabled ? 'on' : 'off'}; reconnecting the runtime relay`);
      this.reconnectRuntimeRelay();
    }
  }

  setScreenSharingEnabled(enabled: boolean): void {
    this.screenSharingEnabled = enabled;
  }

  /** Real quit or unpair: drop relay.lock so gizzi's connector may take the relay. */
  releaseRelayLock(): void {
    if (!this.relayLockStartedAt) return;
    this.relayLockStartedAt = null;
    writeRelayLock(null);
  }

  /** The cloud relay is open: other devices can reach this computer now (tray "Reachable from your devices"). */
  isRelayOpen(): boolean {
    return Boolean(this.session && this.relaySocket && this.relaySocket.readyState === WebSocket.OPEN);
  }

  /** unified-main shows the "Session started from another device" notification from here. */
  setRemoteStartListener(listener: RemoteStartListener | null): void {
    this.remoteStartListener = listener;
  }

  private async handleRelayRequest(socket: any, message: any): Promise<void> {
    const requestId = typeof message.request_id === 'string' ? message.request_id : '';
    const method = typeof message.method === 'string' ? message.method.toUpperCase() : 'GET';
    const requestPath = typeof message.path === 'string' ? message.path : '';
    if (!requestId || !requestPath.startsWith('/') || requestPath.includes('..') || requestPath.includes('://')) return;
    const allowedPrefixes = [
      '/api/', '/viz', '/sandbox', '/vm-session', '/stream',
      '/terminal', '/mcp', '/platform', '/metrics', '/alabs', '/cowork',
      '/webhooks', '/status', '/health',
      '/ws', '/panes',
      '/v1/',
    ];
    // The one host command (lane 40): exact path only, never the whole /host prefix (matches cloud-api's allow-list).
    if (requestPath === '/host/shares/start' || /^\/host\/shares\/[A-Za-z0-9_-]{1,64}\/(?:resume|pause|stop)$/.test(requestPath)) {
      const result = method === 'POST' && this.relayHostHandler
        ? await this.relayHostHandler(method, requestPath, typeof message.body === 'string'
          ? (message.body_encoding === 'base64' ? Buffer.from(message.body, 'base64').toString('utf8') : message.body)
          : undefined).catch((error: unknown) => ({ status: 502, payload: { error: 'host_failed', message: error instanceof Error ? error.message : String(error) } }))
        : null;
      this.sendRelayJson(socket, requestId, result?.status ?? 404, result?.payload ?? { error: 'not_found', message: 'This computer cannot start live links.' });
      return;
    }
    // Live-link gates on allternit-api: /shares and /shares/:id/* (cloud-api allows them since platform #2971).
    const isShareGatePath = /^\/shares(?:[/?]|$)/.test(requestPath);
    if (!isShareGatePath && !allowedPrefixes.some((prefix) => requestPath.startsWith(prefix))) return;
    // Remote start off: refuse here too, beside cloud-api's capability check
    // (a relay connected before the switch changed must not start sessions).
    // Remote start off also covers a new shell and adopt new/copy (D6).
    const sessionStartRoute = relayedSessionStartRoute(
      method,
      requestPath,
      method === 'POST' && typeof message.body === 'string'
        ? (message.body_encoding === 'base64' ? Buffer.from(message.body, 'base64').toString('utf8') : message.body)
        : undefined,
    );
    if (sessionStartRoute && !this.remoteStartEnabled) {
      this.sendRelayJson(socket, requestId, 403, REMOTE_START_OFF_ERROR);
      return;
    }
    // phone-remote refuses these itself when it is ours; this also covers a
    // server on its port that Desktop did not start.
    if (!this.screenSharingEnabled && /^\/(?:api\/)?v1\/remote-control\/desktop(?:[/?]|$)/.test(requestPath)) {
      this.sendRelayJson(socket, requestId, 403, { error: 'turned_off', message: 'Seeing and controlling this computer is turned off in Allternit Desktop.' });
      return;
    }

    try {
      const headers = new Headers(message.headers || {});
      const session = this.session;
      if (!session) throw new Error('Runtime is no longer paired');
      headers.set('Authorization', `Bearer ${session.accessToken}`);
      headers.set('X-Allternit-Desktop-Access-Token', session.accessToken);
      // Another device's request: it proves a person with its own Clerk
      // session, never with this Desktop's proof (D16).
      stripDesktopHumanProof(headers);
      // Another device's request: the API checks that device, not this one.
      headers.set('X-Allternit-Relayed', '1');
      headers.set('X-Allternit-User-Id', session.userId);
      headers.set('X-Allternit-User-Email', session.userEmail);
      if (session.organizationId) headers.set('X-Allternit-Tenant-Id', session.organizationId);
      const body = method === 'GET' || method === 'HEAD' || !message.body
        ? undefined
        : message.body_encoding === 'base64'
          ? Buffer.from(message.body, 'base64')
          : Buffer.from(message.body, 'utf8');

      const fabricPayload = this.fabricRelayPayload(method, requestPath, body);
      if (fabricPayload) {
        this.sendRelayJson(socket, requestId, 200, fabricPayload);
        return;
      }
      if (requestPath === '/api/v1/session-worker/invoke' && method === 'POST') {
        const payload = JSON.parse(body?.toString('utf8') || '{}') as { capability?: string; inputs?: Record<string, unknown> };
        const result = await this.invokeNodeHarness(payload.capability || '', payload.inputs || {});
        this.sendRelayJson(socket, requestId, 200, { result });
        return;
      }

      const localUrl = this.relayLocalUrl(stripDesktopProofParam(requestPath));
      dropRuntimeCredentialForGizzi(localUrl, headers);
      const response = await fetch(localUrl, { method, headers, body });
      const startKey = headers.get('idempotency-key') ?? '';
      if (sessionStartRoute === 'start' && response.ok && !(startKey && this.announcedStartKeys.includes(startKey))) {
        if (startKey) {
          this.announcedStartKeys.push(startKey);
          if (this.announcedStartKeys.length > 50) this.announcedStartKeys.shift();
        }
        try {
          this.remoteStartListener?.({
            title: 'Session started from another device',
            body: describeRemoteStart(body?.toString('utf8') ?? ''),
          });
        } catch (error) {
          log.warn('[Auth] Remote start notification failed:', error);
        }
      }
      const responseHeaders: Record<string, string> = {};
      for (const name of ['content-type', 'cache-control', 'content-disposition', 'etag', 'last-modified', 'x-request-id']) {
        const value = response.headers.get(name);
        if (value) responseHeaders[name] = value;
      }
      socket.send(JSON.stringify({
        type: 'response_start',
        request_id: requestId,
        status: response.status,
        headers: responseHeaders,
      }));
      if (response.body) {
        const reader = response.body.getReader();
        for (;;) {
          const { done, value } = await reader.read();
          if (done) break;
          if (value?.byteLength) {
            socket.send(JSON.stringify({
              type: 'response_chunk',
              request_id: requestId,
              body: Buffer.from(value).toString('base64'),
              body_encoding: 'base64',
            }));
          }
        }
      }
      socket.send(JSON.stringify({ type: 'response_end', request_id: requestId }));
    } catch (error) {
      socket.send(JSON.stringify({
        type: 'response_start',
        request_id: requestId,
        status: 502,
        headers: { 'content-type': 'application/json' },
      }));
      socket.send(JSON.stringify({
        type: 'response_chunk',
        request_id: requestId,
        body: Buffer.from(JSON.stringify({ error: 'runtime_proxy_error', message: String(error) })).toString('base64'),
        body_encoding: 'base64',
      }));
      socket.send(JSON.stringify({ type: 'response_end', request_id: requestId }));
    }
  }

  private sendRelayJson(socket: any, requestId: string, status: number, payload: unknown): void {
    const body = Buffer.from(JSON.stringify(payload));
    socket.send(JSON.stringify({
      type: 'response_start',
      request_id: requestId,
      status,
      headers: { 'content-type': 'application/json' },
    }));
    socket.send(JSON.stringify({
      type: 'response_chunk',
      request_id: requestId,
      body: body.toString('base64'),
      body_encoding: 'base64',
    }));
    socket.send(JSON.stringify({ type: 'response_end', request_id: requestId }));
  }

  private localFabricPeer(): Record<string, unknown> {
    const hostname = os.hostname() || 'Allternit Desktop';
    return {
      id: 'local-desktop',
      nodeId: 'local-desktop',
      name: hostname,
      hostname,
      status: 'online',
      runtimeType: 'desktop',
      platform: process.platform,
      endpoints: [{ transport: 'loopback', url: URLS.GIZZI, priority: 0 }],
      capabilities: [
        'harness.session',
        'harness.session.get',
        'harness.session.create',
        'harness.session.message',
        'harness.session.abort',
        'runtime:connect',
        'runtime:remote_control',
      ],
      resources: [],
    };
  }

  private fabricRelayPayload(method: string, requestPath: string, body?: Buffer): unknown | null {
    const pathOnly = requestPath.split('?')[0];
    if (pathOnly === '/api/v1/fabric/leases' && method === 'POST') {
      const payload = JSON.parse(body?.toString('utf8') || '{}') as { capabilityId?: string; grantee?: string; ttlSeconds?: number };
      return {
        id: 'lease-desktop-local',
        capabilityId: payload.capabilityId ?? 'harness.session',
        grantee: payload.grantee ?? 'web-client',
        ttlSeconds: payload.ttlSeconds ?? 300,
        status: 'active',
        signature: 'desktop-local',
        issuedAt: new Date().toISOString(),
      };
    }
    if (method !== 'GET') return null;
    const peer = this.localFabricPeer();
    if (pathOnly === '/api/v1/fabric/peers/local') return peer;
    if (pathOnly === '/api/v1/fabric/peers') return [peer];
    if (pathOnly === '/api/v1/fabric/directory') return { local: peer, peers: [peer] };
    if (pathOnly === '/api/v1/fabric/workers/self') {
      return {
        name: 'desktop-session-worker',
        version: app.getVersion(),
        capabilities: peer.capabilities,
      };
    }
    return null;
  }

  private relayLocalUrl(requestPath: string): string {
    const desktopPrefix = '/v1/remote-control/desktop';
    if (requestPath.startsWith(desktopPrefix)) {
      return `http://127.0.0.1:8477${requestPath.slice(desktopPrefix.length) || '/'}`;
    }
    if (requestPath.startsWith('/v1/browser-skills')) {
      return `${URLS.ACU}${requestPath}`;
    }
    if (requestPath.startsWith('/api/v1/remote-control/')) {
      return `${URLS.GIZZI}${requestPath.replace('/api/v1/remote-control/', '/v1/remote-control/')}`;
    }
    if (requestPath.startsWith('/v1/remote-control/')) return `${URLS.GIZZI}${requestPath}`;
    // Only the bare list goes to gizzi; sub-routes (auth/status, :id, …)
    // are allternit-api's and have their own shapes (live: auth/status got
    // gizzi's registry and crashed the web chat view).
    if (isGizziProviderListPath(requestPath)) return `${URLS.GIZZI}/v1/provider`;
    if (
      requestPath.startsWith('/v1/provider')
      || requestPath.startsWith('/v1/agent')
      || requestPath.startsWith('/v1/permission')
      || requestPath.startsWith('/v1/question')
      || requestPath === '/v1/session'
      || requestPath.startsWith('/v1/session/')
      || isGizziOwnedRelayPath(requestPath)
    ) {
      return `${URLS.GIZZI}${requestPath}`;
    }
    return `${URLS.API}${requestPath}`;
  }

  private async invokeNodeHarness(capability: string, inputs: Record<string, unknown>): Promise<unknown> {
    const gizzi = URLS.GIZZI;
    const sessionId = typeof inputs.sessionID === 'string' ? inputs.sessionID : '';
    const getJson = async (path: string, init?: RequestInit) => {
      const res = await fetch(`${gizzi}${path}`, init);
      const text = await res.text();
      if (!res.ok) throw new Error(`${res.status} ${path}: ${text.slice(0, 240)}`);
      return text ? JSON.parse(text) : null;
    };
    switch (capability) {
      case 'harness.session':
        return getJson('/v1/remote-control/sessions');
      case 'harness.session.get':
        return getJson(`/v1/remote-control/sessions/${encodeURIComponent(sessionId)}`);
      case 'harness.session.message':
        return getJson(`/v1/remote-control/sessions/${encodeURIComponent(sessionId)}/messages`, {
          method: 'POST',
          headers: { 'content-type': 'application/json' },
          body: JSON.stringify({
            text: inputs.text,
            attachments: inputs.attachments,
            agent: inputs.agent,
            model: inputs.model,
          }),
        });
      case 'harness.session.abort':
        return getJson(`/v1/remote-control/sessions/${encodeURIComponent(sessionId)}/abort`, { method: 'POST' });
      case 'harness.session.create':
        return getJson('/v1/session', {
          method: 'POST',
          headers: { 'content-type': 'application/json' },
          body: JSON.stringify(inputs),
        });
      case 'harness.session.permissions.list':
        return getJson('/v1/permission');
      case 'harness.session.questions.list':
        return getJson('/v1/question');
      case 'harness.session.permissions.reply':
        return getJson(`/v1/permission/${encodeURIComponent(String(inputs.requestID))}/reply`, {
          method: 'POST',
          headers: { 'content-type': 'application/json' },
          body: JSON.stringify({ reply: inputs.reply, message: inputs.message }),
        });
      case 'harness.session.questions.reply':
        return getJson(`/v1/question/${encodeURIComponent(String(inputs.requestID))}/reply`, {
          method: 'POST',
          headers: { 'content-type': 'application/json' },
          body: JSON.stringify({ answers: inputs.answers }),
        });
      case 'harness.session.questions.reject':
        return getJson(`/v1/question/${encodeURIComponent(String(inputs.requestID))}/reject`, { method: 'POST' });
      default:
        throw new Error(`unsupported harness capability ${capability}`);
    }
  }

  private handleRelaySocketOpen(relay: WebSocket, message: any): void {
    const socketId = typeof message.socket_id === 'string' ? message.socket_id : '';
    const requestPath = typeof message.path === 'string' ? message.path : '';
    const allowedPrefixes = [
      '/api/', '/viz', '/sandbox', '/vm-session', '/stream',
      '/terminal', '/mcp', '/platform', '/metrics', '/alabs', '/cowork',
      '/webhooks', '/ws', '/panes', '/status', '/health',
      '/v1/',
    ];
    if (!socketId || !requestPath.startsWith('/') || requestPath.includes('..')
      || requestPath.includes('://') || !allowedPrefixes.some((prefix) => requestPath.startsWith(prefix))) return;
    this.relayLocalSockets.get(socketId)?.close();
    const session = this.session;
    if (!session) return;
    // gizzi-owned sockets (the pty attach the native phone app opens over
    // the relay) go to the local gizzi-code, which needs no credential.
    const toGizzi = isGizziOwnedRelayPath(requestPath);
    const local = new WebSocket(`${(toGizzi ? URLS.GIZZI : URLS.API).replace(/^http/, 'ws')}${requestPath}`, toGizzi ? {
      headers: {
        'X-Allternit-Relayed': '1',
        'X-Allternit-User-Id': session.userId,
        'X-Allternit-User-Email': session.userEmail,
      },
    } : {
      headers: {
        Authorization: `Bearer ${session.accessToken}`,
        'X-Allternit-Desktop-Access-Token': session.accessToken,
        'X-Allternit-Relayed': '1',
        'X-Allternit-User-Id': session.userId,
        'X-Allternit-User-Email': session.userEmail,
        ...(session.organizationId ? { 'X-Allternit-Tenant-Id': session.organizationId } : {}),
      },
    });
    this.relayLocalSockets.set(socketId, local);
    local.on('open', () => {
      if (relay.readyState === WebSocket.OPEN) relay.send(JSON.stringify({ type: 'socket_ready', socket_id: socketId }));
    });
    local.on('message', (data: any, isBinary: boolean) => {
      if (relay.readyState !== WebSocket.OPEN) return;
      relay.send(JSON.stringify({
        type: 'socket_data',
        socket_id: socketId,
        body: isBinary ? Buffer.from(data).toString('base64') : data.toString(),
        body_encoding: isBinary ? 'base64' : 'utf8',
      }));
    });
    let localFailed = false;
    local.on('close', (code: number, reason: Buffer) => {
      this.relayLocalSockets.delete(socketId);
      if (relay.readyState === WebSocket.OPEN) {
        // A refused upgrade (the host forward answers 502 when its TCP dial
        // fails) or a dropped socket closes locally as 1006, which must not go
        // on the wire. Tell the cloud 1011 (local failure); 1005 means a clean
        // close without a code.
        const wireCode = localFailed || code === 1006 ? 1011 : code === 1005 ? 1000 : code;
        relay.send(JSON.stringify({
          type: 'socket_close',
          socket_id: socketId,
          code: wireCode,
          reason: wireCode === 1011 && !reason.length ? 'Local runtime socket failed' : reason.toString(),
        }));
      }
    });
    local.on('error', (error: Error) => {
      log.warn('[Auth] Local runtime socket error:', error.message);
      localFailed = true;
      local.close(1011, 'Local runtime socket failed');
    });
  }

  private handleRelaySocketData(message: any): void {
    const local = this.relayLocalSockets.get(message.socket_id);
    if (!local || local.readyState !== WebSocket.OPEN) return;
    local.send(message.body_encoding === 'base64'
      ? Buffer.from(String(message.body || ''), 'base64')
      : String(message.body || ''));
  }

  private handleRelaySocketClose(message: any): void {
    const local = this.relayLocalSockets.get(message.socket_id);
    if (!local) return;
    this.relayLocalSockets.delete(message.socket_id);
    const code = Number(message.code) >= 1000 && Number(message.code) <= 4999 ? Number(message.code) : 1000;
    local.close(code, String(message.reason || ''));
  }

  private scheduleRelayReconnect(): void {
    if (this.relayReconnectTimer || !this.session) return;
    const delay = this.relayReconnectDelayMs;
    this.relayReconnectDelayMs = Math.min(this.relayReconnectDelayMs * 2, 30_000);
    this.relayReconnectTimer = setTimeout(() => {
      this.relayReconnectTimer = null;
      this.connectRuntimeRelay();
    }, delay);
  }

  private reconnectRuntimeRelay(): void {
    this.stopRelayWatchdog();
    if (this.relaySocket) {
      const stale = this.relaySocket;
      this.relaySocket = null;
      try { stale.terminate(); } catch { /* already gone */ }
    }
    for (const socket of this.relayLocalSockets.values()) socket.close(1012, 'Relay reconnecting');
    this.relayLocalSockets.clear();
    if (this.relayLockStartedAt) writeRelayLock({ startedAt: this.relayLockStartedAt, connected: false });
    this.scheduleRelayReconnect();
  }

  private clearPendingPairing(error?: Error): void {
    const pending = this.pendingPairing;
    if (!pending) return;
    clearTimeout(pending.timeout);
    this.pendingPairing = null;
    if (error) pending.reject(error);
  }

  private async upsertAccountRecord(session: DesktopAuthSession): Promise<void> {
    const accounts = this.readAccountsFromDisk();
    const now = new Date().toISOString();
    let found = false;
    const next = accounts.map((account) => {
      if (account.userId !== session.userId) return { ...account, current: false };
      found = true;
      return {
        ...account,
        userEmail: preferredEmail(session.userEmail, account.userEmail) ?? session.userEmail,
        clientId: session.runtimeId,
        current: true,
        lastSeenAt: now,
        lastSignedInAt: account.lastSignedInAt || now,
      };
    });
    if (!found) {
      next.push({
        userId: session.userId,
        userEmail: preferredEmail(session.userEmail) ?? session.userEmail,
        clientId: session.runtimeId,
        lastSignedInAt: now,
        lastSeenAt: now,
        current: true,
      });
    }
    this.writeAccountsToDisk(next);
  }

  private async clearCurrentAccountFlag(): Promise<void> {
    this.writeAccountsToDisk(this.readAccountsFromDisk().map((account) => (
      account.current ? { ...account, current: false } : account
    )));
  }

  private readAccountsFromDisk(): DesktopAccountRecord[] {
    if (!fs.existsSync(this.accountsPath)) return [];
    try {
      const raw = fs.readFileSync(this.accountsPath);
      let json: string;
      try {
        json = raw.toString('utf8');
        JSON.parse(json);
      } catch {
        json = this.decodeLegacyLocalEncryption(raw);
      }
      const parsed = JSON.parse(json);
      return Array.isArray(parsed) ? parsed.filter((account) => (
        account && typeof account.userId === 'string' && typeof account.userEmail === 'string'
      )) : [];
    } catch (error) {
      log.warn('[Auth] Account registry is unreadable:', error);
      this.quarantineCorruptFile(this.accountsPath);
      return [];
    }
  }

  private writeAccountsToDisk(accounts: DesktopAccountRecord[]): void {
    fs.mkdirSync(path.dirname(this.accountsPath), { recursive: true });
    fs.writeFileSync(this.accountsPath, JSON.stringify(accounts, null, 2), { mode: 0o600 });
  }

  /**
   * This machine's stable id for runtime pairing: random, made once, sealed
   * with the same secret storage as the runtime identity. A plain copy sits in
   * ~/.allternit/machine-id (it names the machine, it is not a credential) so
   * the gizzi CLI on this Mac reports the same machine and counts once.
   */
  private machineId(): string {
    const sealedPath = path.join(app.getPath('userData'), 'machine-id.bin');
    const sharedPath = path.join(os.homedir(), '.allternit', 'machine-id');
    const valid = (v: string) => /^[A-Za-z0-9_-]{16,64}$/.test(v);
    const readShared = (): string | null => {
      try {
        const v = fs.readFileSync(sharedPath, 'utf8').trim();
        return valid(v) ? v : null;
      } catch {
        return null;
      }
    };
    let id: string | null = null;
    try {
      const v = this.decodeSecret(fs.readFileSync(sealedPath)).trim();
      if (valid(v)) id = v;
    } catch (error) {
      // A locked Keychain must not mint a second machine id for this Mac.
      if (error instanceof KeychainUnavailableError) throw error;
      // missing or unreadable: adopt the shared copy or make a new one below
    }
    if (!id) id = readShared() ?? randomBytes(24).toString('base64url');
    if (!fs.existsSync(sealedPath)) {
      try {
        fs.mkdirSync(path.dirname(sealedPath), { recursive: true });
        fs.writeFileSync(sealedPath, this.encodeSecret(id, sealedPath), { mode: 0o600 });
      } catch (error) {
        log.warn('[Auth] Could not seal the machine id', error);
      }
    }
    if (readShared() !== id) {
      try {
        fs.mkdirSync(path.dirname(sharedPath), { recursive: true });
        fs.writeFileSync(sharedPath, `${id}\n`, { mode: 0o600 });
      } catch {
        // the shared copy only helps the gizzi CLI match; Desktop works without it
      }
    }
    return id;
  }

  private encodeSecret(value: string, target: string): Buffer {
    // In production Electron's signed main process is the sole Keychain owner
    // (os-crypt.ts). Dev builds use authenticated local encryption so
    // rebuilding the API or Electron does not cause repeated macOS Keychain
    // prompts. A Keychain that is merely unavailable never downgrades or
    // overwrites a Keychain-sealed file (assertLocalEnvelopeAllowed throws).
    if (app.isPackaged && isEncryptionAvailable()) return sealWithOsEncryption(value);
    assertLocalEnvelopeAllowed(target);
    const key = this.localHardwareKey();
    const iv = randomBytes(12);
    const cipher = createCipheriv('aes-256-gcm', key, iv);
    const ciphertext = Buffer.concat([cipher.update(value, 'utf8'), cipher.final()]);
    const payload = Buffer.concat([iv, cipher.getAuthTag(), ciphertext]).toString('base64');
    return Buffer.from(`${LOCAL_STORAGE_HEADER}${payload}`, 'utf8');
  }

  private decodeSecret(raw: Buffer): string {
    const value = raw.toString('utf8');
    if (value.startsWith(SAFE_STORAGE_HEADER)) return openOsEncrypted(value);
    if (value.startsWith(LOCAL_STORAGE_HEADER)) {
      const payload = Buffer.from(value.slice(LOCAL_STORAGE_HEADER.length), 'base64');
      const iv = payload.subarray(0, 12);
      const tag = payload.subarray(12, 28);
      const ciphertext = payload.subarray(28);
      const decipher = createDecipheriv('aes-256-gcm', this.localHardwareKey(), iv);
      decipher.setAuthTag(tag);
      return Buffer.concat([decipher.update(ciphertext), decipher.final()]).toString('utf8');
    }
    throw new Error('Unknown runtime identity format');
  }

  private localHardwareKey(): Buffer {
    // Deliberately excludes os.hostname(): on macOS it flips between the mDNS
    // form ("foo.local") and the DHCP/ISP-assigned form ("foo.hsd1.mn.comcast.net")
    // depending on network state, which changed this key across relaunches,
    // failed GCM auth-tag verification on otherwise-valid secrets, and caused
    // readIdentityFromDisk() to quarantine a good runtime-identity.json as
    // "corrupt" — silently forcing re-pairing on every network change.
    return createHash('sha256')
      .update(os.userInfo().username)
      .update(os.platform())
      .update(os.arch())
      .update('allternit-desktop-runtime-v2')
      .digest();
  }

  private decodeLegacyLocalEncryption(raw: Buffer): string {
    const key = createHash('sha256')
      .update(os.hostname())
      .update(os.userInfo().username)
      .update(os.platform())
      .update(os.arch())
      .update('allternit-desktop-salt-v1')
      .digest();
    const decipher = createDecipheriv('aes-256-cbc', key, raw.subarray(0, 16));
    return Buffer.concat([decipher.update(raw.subarray(16)), decipher.final()]).toString('utf8');
  }

  private quarantineLegacyOAuthSession(): void {
    if (!fs.existsSync(this.legacySessionPath)) return;
    try {
      fs.renameSync(this.legacySessionPath, `${this.legacySessionPath}.legacy-oauth-${Date.now()}`);
      log.info('[Auth] Retired legacy desktop OAuth session; runtime pairing is required once');
    } catch (error) {
      log.warn('[Auth] Could not retire legacy OAuth session:', error);
    }
  }

  private quarantineCorruptFile(filePath: string): void {
    if (!fs.existsSync(filePath)) return;
    try {
      fs.renameSync(filePath, `${filePath}.corrupt-${Date.now()}`);
    } catch {
      fs.rmSync(filePath, { force: true });
    }
  }

  /** Stop the running pairing attempt (pairing card "Cancel"); back to Welcome. */
  private cancelLogin(): void {
    log.info('[Auth] Pairing cancelled from the pairing window');
    this.clerkTokenRejecter?.(new Error('Sign-in window was closed.'));
    this.clerkTokenResolver = null;
    this.clerkTokenRejecter = null;
    this.closeAuthWindow();
    if (this.pendingPairing) this.clearPendingPairing(new Error('Sign-in window was closed.'));
    else this.notifyPairing({ phase: 'welcome' });
  }

  /** Re-render the startup window's pairing card for `state`. */
  private notifyPairing(state: PairingState): void {
    this.pairingPhase = state.phase;
    const window = this.splashWindow;
    if (!window || window.isDestroyed()) return;
    window.webContents.send('pairing:render', renderPairingCard(state, pairingComputerInfo()));
  }

  private notifySplash(channel: string, message: string): void {
    const window = this.splashWindow
      || BrowserWindow.getAllWindows().find((candidate) => candidate.isVisible() && !candidate.isDestroyed());
    if (window && !window.isDestroyed()) window.webContents.send(channel, message);
  }
}

export const authManager = new DesktopAuthManager();

/** This computer's name and OS for the pairing card (the name pairing sends). */
let cachedComputerInfo: PairingComputerInfo | null = null;
export function pairingComputerInfo(): PairingComputerInfo {
  cachedComputerInfo ??= { computerName: machineHostname(), platformLabel: platformLabel(process.platform) };
  return cachedComputerInfo;
}

/**
 * This machine's name for runtime pairing. On macOS `os.hostname()` follows
 * the network (the mDNS "foo.local" vs an ISP-assigned "foo.hsd1…" name), so
 * the platform took Desktop and the gizzi CLI on one Mac for two machines.
 * The LocalHostName is stable; gizzi sends the same one.
 */
function machineHostname(): string {
  if (process.platform === 'darwin') {
    try {
      const name = execFileSync('scutil', ['--get', 'LocalHostName'], { encoding: 'utf8', timeout: 2000 }).trim();
      if (name) return name;
    } catch {
      // fall back below
    }
  }
  return os.hostname();
}
