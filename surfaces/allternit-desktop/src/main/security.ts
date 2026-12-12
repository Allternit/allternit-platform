/**
 * Allternit Desktop — main-process security helpers
 *
 * One guarded path for the security-sensitive surface:
 *  - openExternalAllowlisted(): scheme allowlist for shell.openExternal
 *  - assertTrustedSender(): sender-frame origin validation for sensitive IPC
 *  - installNavigationGuards(): will-navigate allowlist + guarded window.open
 *  - installSessionSecurityHandlers(): CSP via onHeadersReceived and a
 *    default-deny permission handler for app-owned origins.
 *
 * Renderer content that is NOT app-owned (Browser Mode webviews, mini-app
 * sandbox windows, Clerk/oauth popups) loads in the same default session, so
 * the session-wide handlers scope their policy by origin and leave every
 * other origin untouched.
 */

import {
  desktopCapturer,
  screen,
  shell,
  systemPreferences,
  type DesktopCapturerSource,
  type DisplayMediaRequestHandlerHandlerRequest,
  type IpcMainEvent,
  type IpcMainInvokeEvent,
  type Session,
  type Streams,
  type WebContents,
} from 'electron';
import os from 'node:os';
import log from 'electron-log';
import { onWebRequest } from './web-request-hub.js';
import { ESPRESSIF_VID, pickEspressifPort, usbId } from './phone-usb-agent-firmware.js';

/** Schemes a renderer-initiated openExternal is allowed to use. */
const ALLOWED_EXTERNAL_SCHEMES = new Set(['https:', 'http:', 'mailto:']);

/** Custom protocol documents are first-party app content. */
const ALLOWED_APP_SCHEMES = new Set(['allternit-api:', 'allternit-gizzi:']);

export interface SecurityConfig {
  isDev: boolean;
  /**
   * Origins that host first-party app renderers (platform UI, local static
   * UI, HUD/office/design windows, and in dev the Vite dev server). Evaluated
   * per call because the platform URL is resolved during initialization.
   */
  getAppOrigins: () => string[];
  /**
   * Exact file:// pages bundled with the app that may call guarded IPC (the
   * Connect screen, static/connect.html). A file URL's origin is "null", so
   * these are matched by full path, never by origin: any other local file
   * stays untrusted.
   */
  getAppFileUrls?: () => string[];
}

let config: SecurityConfig | null = null;

export function configureSecurity(next: SecurityConfig): void {
  config = next;
}

/**
 * Open an external URL in the system browser, gated by a scheme allowlist.
 * Returns true when the URL was handed to the OS. Denials are logged with the
 * raw URL so abuse attempts leave an audit trail.
 */
export function openExternalAllowlisted(rawUrl: string): boolean {
  try {
    const url = new URL(rawUrl);
    if (!ALLOWED_EXTERNAL_SCHEMES.has(url.protocol)) {
      log.warn(`[Security] Blocked openExternal: disallowed scheme "${url.protocol}" for ${rawUrl}`);
      return false;
    }
    void shell.openExternal(rawUrl);
    return true;
  } catch {
    log.warn(`[Security] Blocked openExternal: malformed URL ${rawUrl}`);
    return false;
  }
}

function trustedOrigins(): Set<string> {
  const origins = new Set<string>();
  for (const origin of config?.getAppOrigins() ?? []) {
    try {
      if (origin) origins.add(new URL(origin).origin);
    } catch {
      // Ignore malformed configured origins.
    }
  }
  return origins;
}

function trustedFilePaths(): Set<string> {
  const paths = new Set<string>();
  for (const fileUrl of config?.getAppFileUrls?.() ?? []) {
    try {
      const url = new URL(fileUrl);
      if (url.protocol === 'file:') paths.add(url.pathname);
    } catch {
      // Ignore malformed configured file URLs.
    }
  }
  return paths;
}

/** True when the URL belongs to a first-party app origin (or app scheme). */
export function isTrustedAppUrl(rawUrl: string): boolean {
  try {
    const url = new URL(rawUrl);
    if (ALLOWED_APP_SCHEMES.has(url.protocol)) return true;
    if (url.protocol === 'file:') return trustedFilePaths().has(url.pathname);
    return trustedOrigins().has(url.origin);
  } catch {
    return false;
  }
}

/**
 * Validate that an IPC message arrived from a first-party renderer frame.
 * Throws with a non-enumerable-channel-safe message so ipcMain.handle
 * surfaces the rejection to the caller instead of executing the handler.
 */
export function assertTrustedSender(
  event: IpcMainEvent | IpcMainInvokeEvent,
  channel: string,
): void {
  const frameUrl = event.senderFrame?.url ?? '';
  if (isTrustedAppUrl(frameUrl)) return;
  log.warn(`[Security] Rejected IPC "${channel}" from untrusted sender frame: ${frameUrl || '(unknown)'}`);
  throw new Error(`Untrusted IPC sender for channel "${channel}"`);
}

/**
 * will-navigate: keep each app window on its own current origin or another
 * first-party origin. External/top-level navigations are cancelled and
 * logged; they cannot hijack an app window into attacker content.
 */
export function installWillNavigateGuard(webContents: WebContents): void {
  webContents.on('will-navigate', (event, url) => {
    if (isTrustedAppUrl(url)) return;
    const current = webContents.getURL();
    try {
      if (current && new URL(url).origin === new URL(current).origin) return;
    } catch {
      // Fall through to deny.
    }
    log.warn(`[Security] Blocked navigation to untrusted URL: ${url}`);
    event.preventDefault();
  });
}

/**
 * window.open for windows that have no more specific handler: in-app targets
 * stay in-app; everything else is denied in-window and routed through the
 * allowlisted external opener.
 */
export function installWindowOpenGuard(webContents: WebContents): void {
  webContents.setWindowOpenHandler(({ url }) => {
    if (isTrustedAppUrl(url)) {
      return { action: 'allow' };
    }
    openExternalAllowlisted(url);
    return { action: 'deny' };
  });
}

/**
 * Session-wide response-header policy, scoped to first-party app origins.
 * CSP: the platform UI is a Next.js build that needs inline styles/scripts
 * (styled-jsx, __NEXT_DATA__); connect-src covers the loopback backend, the
 * cloud API, the local Vite dev server (dev) and the custom protocols the
 * main process proxies. Dev mode additionally allows eval (HMR/dev builds)
 * and ws: for the Vite HMR socket. Every non-app origin passes through
 * untouched so Browser Mode webviews keep working.
 */
export function installSessionSecurityHandlers(session: Session): void {
  const csp = buildContentSecurityPolicy();

  onWebRequest(session, 'onHeadersReceived', (details, callback) => {
    if (!isTrustedAppUrl(details.url)) {
      callback({});
      return;
    }
    callback({
      responseHeaders: {
        ...details.responseHeaders,
        'Content-Security-Policy': [csp],
      },
    });
  });

  // Default-deny permission requests. First-party origins may use the
  // microphone (voice/dictation), capture the screen (this Mac's live
  // screen in the Computer view, composer screen share) and read a rough
  // location when the user turned on Settings → Privacy → Location.
  session.setPermissionRequestHandler((_webContents, permission, callback, details) => {
    const requestingUrl = details.requestingUrl ?? '';
    const granted = (permission === 'media' || permission === 'display-capture' || permission === 'geolocation') && isTrustedAppUrl(requestingUrl);
    if (!granted) {
      log.warn(`[Security] Denied permission "${permission}" for ${requestingUrl || '(unknown origin)'}`);
      callback(false);
      return;
    }
    // macOS gives a silent microphone until the app is allowed in Privacy &
    // Security. A new signing identity resets that, so ask on first use and
    // let a denial reach the page as "blocked" instead of a silent stream.
    const wantsMic = permission === 'media' && (details as { mediaTypes?: string[] }).mediaTypes?.includes('audio');
    if (process.platform === 'darwin' && wantsMic) {
      void macMicrophoneAllowed().then(callback, () => callback(false));
      return;
    }
    callback(true);
  });

  session.setPermissionCheckHandler((_webContents, permission, requestingOrigin) => {
    // serial: the Connect an iPhone setup flashes an Allternit USB Agent board.
    return (permission === 'media' || permission === 'serial' || permission === 'geolocation') && isTrustedAppUrl(requestingOrigin);
  });

  // Web Serial for first-party pages, Espressif boards only (USB Agent
  // setup). No picker: the board the user just plugged in is chosen; any
  // other serial device is never offered to the page.
  session.setDevicePermissionHandler((details) => {
    if (details.deviceType !== 'serial' || !isTrustedAppUrl(details.origin)) return false;
    const device = details.device as { vendorId?: string | number };
    return usbId(device.vendorId) === ESPRESSIF_VID;
  });
  session.on('select-serial-port', (event, portList, webContents, callback) => {
    event.preventDefault();
    callback(isTrustedAppUrl(webContents.getURL()) ? pickEspressifPort(portList) : '');
  });

  session.setDisplayMediaRequestHandler(
    displayMediaHandler({
      getSources: () => desktopCapturer.getSources({ types: ['screen'] }),
      primaryDisplayId: () => String(screen.getPrimaryDisplay().id),
      loopbackSupported: systemLoopbackSupported,
    }),
  );
}

/**
 * System-audio loopback (Interpret call mode, the other person's voice).
 * Windows and Linux always; macOS needs 13+ (ScreenCaptureKit audio).
 * Darwin kernel 22 = macOS 13.
 */
export function systemLoopbackSupported(): boolean {
  if (process.platform !== 'darwin') return true;
  return Number.parseInt(os.release().split('.')[0] ?? '0', 10) >= 22;
}

/**
 * getDisplayMedia() for app-owned pages: the primary screen, no picker
 * (macOS still requires the Screen Recording permission). When the page asks
 * for audio too, the system output is captured by loopback; where that is
 * unsupported the audio is left out, so the page sees a video-only stream and
 * can say so. Web pages in Browser Mode share this session and get nothing.
 */
export function displayMediaHandler(deps: {
  getSources: () => Promise<DesktopCapturerSource[]>;
  primaryDisplayId: () => string;
  loopbackSupported?: () => boolean;
}): (request: DisplayMediaRequestHandlerHandlerRequest, callback: (streams: Streams) => void) => void {
  return (request, callback) => {
    const origin = request.securityOrigin || request.frame?.url || '';
    if (!isTrustedAppUrl(origin)) {
      log.warn(`[Security] Denied screen capture for ${origin || '(unknown origin)'}`);
      callback({});
      return;
    }
    deps
      .getSources()
      .then((sources) => {
        const primary = deps.primaryDisplayId();
        const source = sources.find((s) => s.display_id === primary) ?? sources[0];
        if (!source) {
          callback({});
          return;
        }
        const wantsAudio = request.audioRequested && (deps.loopbackSupported?.() ?? false);
        callback(wantsAudio ? { video: source, audio: 'loopback' } : { video: source });
      })
      .catch((err) => {
        log.warn('[Security] Screen capture unavailable:', err);
        callback({});
      });
  };
}

// Stripe.js + Checkout + Link, exactly as Stripe's CSP guide lists them
// (docs.stripe.com/security/guide#content-security-policy, 2026-11-26).
// No wallet hosts. connect-src, frame-src and img-src already allow https:,
// so the explicit entries there only keep payments working if that narrows.
const STRIPE_SCRIPT_SRC = ['https://js.stripe.com', 'https://*.js.stripe.com', 'https://checkout.stripe.com'];
const STRIPE_CONNECT_SRC = ['https://api.stripe.com', 'https://checkout.stripe.com', 'https://link.com', 'https://*.link.com'];
const STRIPE_FRAME_SRC = [
  'https://js.stripe.com', 'https://*.js.stripe.com', 'https://hooks.stripe.com',
  'https://checkout.stripe.com', 'https://link.com', 'https://*.link.com',
];

function buildContentSecurityPolicy(): string {
  const dev = config?.isDev ?? false;
  const directives: Record<string, string[]> = {
    'default-src': ["'self'"],
    // wasm-unsafe-eval: compiling WebAssembly (the PDF editor's PDFium engine
    // runs in a worker). It allows WASM compilation only, not JS eval.
    'script-src': ["'self'", "'unsafe-inline'", "'wasm-unsafe-eval'", ...(dev ? ["'unsafe-eval'"] : []), ...STRIPE_SCRIPT_SRC],
    'style-src': ["'self'", "'unsafe-inline'"],
    'img-src': ["'self'", 'data:', 'blob:', 'https:'],
    'font-src': ["'self'", 'data:'],
    'connect-src': [
      "'self'",
      'https:', 'wss:',
      'http://127.0.0.1:*', 'http://localhost:*',
      'ws://127.0.0.1:*', 'ws://localhost:*',
      'allternit-api:', 'allternit-gizzi:',
      ...STRIPE_CONNECT_SRC,
    ],
    // ElevenLabs voice previews (Settings > Voice picker) play straight from
    // the vendor: storage.googleapis.com and api.us.elevenlabs.io (2026-11-13).
    'media-src': ["'self'", 'blob:', 'data:', 'https://storage.googleapis.com', 'https://*.elevenlabs.io'],
    'worker-src': ["'self'", 'blob:'],
    // box.allternit.com: the browser computer (colibri/unkernel) iframe.
    'frame-src': ["'self'", 'https:', 'https://box.allternit.com', 'http://127.0.0.1:*', 'http://localhost:*', 'allternit-preview:', ...STRIPE_FRAME_SRC],
    'object-src': ["'none'"],
    'base-uri': ["'self'"],
  };
  return Object.entries(directives)
    .map(([name, values]) => `${name} ${[...new Set(values)].join(' ')}`)
    .join('; ');
}

/** Asks macOS for the microphone once (the system prompt), then remembers its answer. */
async function macMicrophoneAllowed(): Promise<boolean> {
  const status = systemPreferences.getMediaAccessStatus('microphone');
  if (status === 'granted') return true;
  if (status === 'not-determined') return systemPreferences.askForMediaAccess('microphone');
  log.warn(`[Security] Microphone is ${status} for Allternit in System Settings › Privacy & Security`);
  return false;
}
