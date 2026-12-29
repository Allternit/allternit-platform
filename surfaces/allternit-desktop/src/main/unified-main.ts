import { guardHostDelete, guardProtocolDelete } from './host-delete-binding.js';
import type { HostDeleteBinding } from '../shared/host-delete-binding.js';
/**
 * Allternit Desktop — Unified Main Process
 * 
 * Unified architecture: Desktop is the control plane.
 * - Manages local backend (bundled, auto-extracted)
 * - Connects to remote backend (VPS)
 * - Version-locked: Desktop 1.2.3 = Backend 1.2.3
 */

import { setLinuxAutostart, isLinuxAutostartEnabled, launchedHidden } from './linux-autostart.js';
import { macLaunchedAtLogin } from './platform-macos.js';
import { noteShortcutResult } from './shortcut-notice.js';
import { warnIfNoKeyring } from './keyring-notice.js';
import { app, shell, BrowserWindow, desktopCapturer, ipcMain, nativeTheme, Notification, powerMonitor, session, Tray, webContents, Menu, dialog, globalShortcut, screen, systemPreferences, protocol, nativeImage, type WebContents } from 'electron';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { openPrivacySettings as openPrivacySettingsHelper, messagesAccessHint as messagesAccessHintHelper } from './messages-permissions.js';
import { dirname, join, resolve, basename } from 'node:path';
import * as fs from 'node:fs';
import * as net from 'node:net';
import { installSocketQosGuard } from './socket-qos.js';
import * as http from 'node:http';
import * as https from 'node:https';
import * as os from 'node:os';
import { execFile, spawn } from 'node:child_process';
import { runAciImage, cancelAciImage, teardownAciImages, showAciImageBrowser, readAciImageArtifact } from './aci-image.js';
import { createMotionRender } from './motion-render.js';
import Store from 'electron-store';
import log from 'electron-log';
import { startAppUpdater } from './app-updater.js';
import { passAppImageSandboxGate } from './appimage-sandbox.js';
import fixPath from 'fix-path';
import { installDesktopCompanion } from './desktop-companion.js';
import type { SystemTab } from './system-summary.js';
import { captureWindow, offerCarryContext, type BotCarryContext } from './bot-carry-context.js';
import { startDockWatcher } from './dock-spot.js';
import { installPointOverlay, pointableWindows, windowAccess } from './point-overlay.js';
import type { LookWindow } from './pet-look.js';
import { driverCall } from './driver-rpc.js';
import {
  HUD_MAX_HEIGHT, HUD_MAX_WIDTH, HUD_MIN_HEIGHT, HUD_MIN_WIDTH,
  applyHudBounds, clampHudBounds, debounce, defaultHudBounds, hudBoundsForDisplay, hudBoundsFromPet, hudBoundsNearRect, keepHudReachable,
  mergeHudBounds, parseHudBoundsByDisplay, resizeHudFromBottom, type HudBoundsByDisplay, type HudRect,
} from './hud-geometry.js';
import { cursorPointInWindow } from './hud-cursor.js';
import { hudWindowingView, linuxOzoneBackend, resolveHudWindowing } from './hud-windowing.js';
import { INACTIVE_GAME_OVERLAY, startHudGameOverlayWatch } from './hud-game-overlay.js';
import { enumerateWindowsFrontToBack, enumerationFailed } from './window-below.js';
import { installAgentCursorWindow } from './agent-cursor-window.js';
import { installAgentAttention } from './agent-attention-ipc.js';
import { installVendorCard } from './vendor-card-ipc.js';
import { startPetHookServer, type PetHookServer } from './pet-hook-server.js';
import { isPairingLink, pairingCodeFromUrl } from './pairing-link.js';
import { isModelLink, modelLinkTarget } from './model-link.js';
import { isArtifactLink, artifactLinkTarget } from './artifact-link.js';
import { isAppLink, appSlugFromLink, appShellUrl, resolveAppUrl, trustedAppUrl, requestAppHandoff } from './app-link.js';
import { createAppLaunchers, isValidAppSlug, type AppInstallRequest } from './app-launchers.js';
import { openAppWindow, closeAppWindow } from './app-window.js';
import { approvePairing, describePairingRequest } from './pairing-approval.js';
import { backendManager } from './backend-manager.js';
import { applyDesktopHumanProof, applyDesktopHumanProofTo, DESKTOP_PROOF_MARKER, HUMAN_PROOF_HEADER, takeDesktopProofParam } from './human-proof.js';
import { autonomyPresenceProof, autonomyPresenceRefusal, checkUserPresence, forwardPresenceSystemEvents, kernelApproveRequestId, kernelAutonomyPutLevel, kernelMachineConsentPut, machineConsentPresenceProof, osInstallPresenceProof, osInstallPresenceRefusal, osInstallTarget, osPackDigest, osPackPresenceProof, osPackPresenceRefusal, osUpdatePresenceProof, osUpdatePresenceRefusal, osUpdateVersion, PRESENCE_IPC, PRESENCE_PROOF_HEADER, presenceRefusal, presenceSecretFromHumanProof, registerPresenceIpc, setOsPasscodePresence, withOsPersonProof } from './presence.js';
import { createOsAccounts, machineIdFromSession, OS_ACCOUNT_IPC, toRendererCreate, toRendererVerify } from './os-accounts.js';
import { createAuthorityClient } from './os-authority-client.js';
import { officeEngineManager } from './office-engine-manager.js';
import { factoryEngineManager, bundledGizziBinary } from './factory-engine-manager.js';
import { fabricWorkerManager, type FabricWorkerState } from './fabric-worker-manager.js';
import {
  writeSecret,
  FABRIC_WORKER_TOKEN_KEY,
  hasKeychainSealedSecrets,
  keychainSettled,
  secretsReady,
} from './secure-store.js';
import { decryptString, encryptString, isEncryptionAvailable, osCryptReady, osCryptState } from './os-crypt.js';
import { localEngineManager } from './local-engine-manager.js';
import { installWindowsGizziOnPath } from './windows-gizzi-path.js';
import {
  editorForFile,
  extractOfficeFileArg,
  isOfficeTarget,
  type OfficeTarget,
} from './office-programs.js';
import {
  buildBotComputerWindowUrl,
  isBotComputerWindowUrl,
  isBotPhoneWindowUrl,
  buildBotPhoneWindowUrl,
  BOT_PHONE_WINDOW_SIZE,
} from './bot-computer-window.js';
import { systemOne } from './system-one-manager.js';
import { gizziManager } from './gizzi-manager.js';
import { connectorSidecarManager } from './connector-sidecar-manager.js';
import { subsGatewayManager, gatewayStateDir } from './subs-gateway-manager.js';
import { filesDriveWinManager } from './files-drive-win-manager.js';
import { gizziDaemonManager } from './gizzi-daemon-manager.js';
import { PORTS, URLS, devUiUrl, apiUrl, notebookUrl, staticUiUrl } from './config.js';
import { acceptsDeviceToken, isPublicCloudCatalogPath, rewriteCloudApiToProtocol, shouldInjectDesktopIdentity } from './api-protocol.js';
import { installMiniApp, startMiniApp, stopMiniApp, getMiniAppStatus, launchMiniAppDesktop, getMiniAppApproval, reviewAndApproveMiniApp, revokeMiniAppApproval, removeMiniAppRuntime, rollbackMiniAppRuntime, setMiniAppOAuthTokenResolver } from './mini-apps-manager.js';
import { installReleaseFromRegistry, rollbackReleaseInstall, removeReleaseInstall, listReleaseInstalls, getReleaseInstallState } from './mini-app-release-installer.js';
import { createMiniAppOAuthBroker, type MiniAppOAuthBroker, type MiniAppOAuthProvider } from './mini-app-oauth-broker.js';
import { setMiniAppSecret, listMiniAppSecrets, deleteMiniAppSecret } from './mini-app-secrets.js';
import { exportHermesRouting } from './hermes-routing-bridge.js';
import { OfficeAddinManager, type OfficeProductId } from './office-addin-manager.js';

import { tunnelManager } from './tunnel-manager.js';
import { ShareManager, DEFAULT_RELAY_API, type ShareStartRequest } from './share-manager.js';
import { authManager, FULL_CLERK_REFRESH_WAIT_MS } from './auth-manager.js';
import { APP_WINDOW_TITLE, hidesMenuBarBeforePairing, isPrePairingPage, mayOpenHud } from './window-chrome.js';
import { connectionSettingsTarget, isWorkspaceLoadFailure, OPEN_COMPUTERS_SETTINGS_SCRIPT } from './window-chrome.js';
// Side-effect import: constructing the manager registers the device-pairing:*
// IPC handlers. A named import that is never read gets elided by tsc, which
// left Settings → Devices failing with "No handler registered".
import './device-pairing-manager.js';
import { meshManager } from './mesh-manager.js';
import { filesDriveManager } from './files-drive-manager.js';
import { startMeshBridgeServer } from './mesh-bridge-server.js';
import { createStartupWindow } from './startup-window.js';
import { notebookManager } from './notebook-manager.js';
import { voiceManager } from './voice-manager.js';
import { installTeachRecorder, registerTeachHotkey, abortTeach } from './teach-recorder.js';
import { createGlobalHotkey, createHotkeyClaims, createIslandHotkey, createLiveTypeToggle, migrateIslandDefault, type HotkeyDeps, type HotkeyStatus, type IslandHotkeyStatus } from './island-hotkey.js';
import { installLiveNative } from './live-native.js';
import { createIslandBarWindow, isIslandBarDeepLink, islandBarDeepLinkQuery } from './island-bar-window.js';
import { clampControlBadge, controlTrayTitle, controlTrayTooltip, createControlTrayWindow, parseOpenControl, type OpenControlDetail } from './control-tray-window.js';
import { installVoiceFloat } from './voice-float.js';
import { barJobTrayLabel, createIslandPillWindow } from './island-pill-window.js';
import { onWebRequest } from './web-request-hub.js';
import { PLATFORM_MANIFEST, shouldUpdateBackend } from './manifest.js';
import { runtimePackages, runtimeResource } from './runtime-home.js';
import { isOsHost, OS_READY_LINE, OS_WINDOW_SHOWN_LINE, once, osHostLogLine, osHostWindowOptions, readBootLog, resolveOsHostPlan } from './os-host.js';
import { DEFAULT_RUNTIME_FEED, timerLateMs } from './runtime-package.js';
import {
  checkPermissions,
  presentGuide,
  dismissGuide,
  getGuideStatus,
  waitForGuideDismissed,
  runPermissionOnboarding,
  invalidatePermissionCache,
} from './permission-guide.js';
import { featureFlagManager } from './feature-flags.js';
import { persistedState } from './persisted-state.js';
import { workerBus } from './workers/worker-bus.js';
import { mcpHostManager } from './mcp-host-manager.js';
import { isLimaInstalled, installLima, startVM, stopVM, getVMStatus } from './lima.js';
import { computerUseDriverManager } from './computer-use-driver-manager.js';
import { createStopAllHotkey } from './stop-all-hotkey.js';
import { decisionRuntimeManager } from './decision-runtime-manager.js';
import { acuGatewayManager } from './acu-gateway-manager.js';
import { phoneRemoteManager } from './phone-remote-manager.js';
import { phoneService } from './phone-service.js';
import { registerPhoneIpc } from './phone-ipc.js';
import { registerMacHostIpc } from './mac-host-service.js';
import { registerWinHostIpc } from './win-host-service.js';
import { registerPhoneLinkIpc } from './phone-link-ipc.js';
import { registerVoiceKeysIpc } from './voice-keys-ipc.js';
import { registerSelfHostCredentialsIpc } from './selfhost-credentials-ipc.js';
import {
  createCaptureSession,
  stopCaptureSession,
  isCaptureAvailable,
} from './browser-capture-manager.js';
import { printHtmlToPdf, type PrintPdfRequest, type PrintWindow } from './print-to-pdf.js';
import { captureArtifactPreview, type CaptureWindow, type PreviewCaptureRequest } from './artifact-preview-capture.js';
import { hostPreview, PREVIEW_SCHEME, servePreview } from './artifact-preview-host.js';
import {
  configureSecurity,
  installSessionSecurityHandlers,
  installWillNavigateGuard,
  installWindowOpenGuard,
  openExternalAllowlisted,
  assertTrustedSender,
  isTrustedAppUrl,
} from './security.js';
import { resolveDevUserDataPath } from './desktop-data-dir.js';
import { coworkDeviceHeaders, coworkDeviceInfo, isInAppBrowsableUrl } from './cowork-device.js';
import { isProvisionedMode } from './provisioned-bootstrap.js';
import { startIdleApply } from './provisioned-runtime-apply.js';
import { buildAppMenu, type AppMenuCommand } from './app-menu.js';
import { registerScreenContextIpc } from './screen-context.js';
import { senderMainWindow, senderWindow } from './window-controls.js';
import {
  broadcastToMainWindows,
  getFocusedMainWindow,
  listMainWindows,
  mainWindowIdentity,
  getMainWindowEntry,
  sendMainWindowIdentities,
  noteMainWindowFocused,
  onMainWindowsChanged,
  registerMainWindow,
  unregisterMainWindow,
} from './main-windows.js';

// Fix PATH for macOS
fixPath();

// Unpackaged launches must not share the packaged app's Electron profile
// (`<appData>/@allternit/desktop`) — that SQLite is what worktree
// migrations kept rewriting. Not a second product: explicit scratch or
// an ephemeral temp dir. Must run before any getPath('userData').
{
  const decision = resolveDevUserDataPath({
    isPackaged: app.isPackaged,
    envUserData: process.env.ALLTERNIT_USER_DATA_DIR,
    argv: process.argv,
  });
  if (decision.kind === 'path') {
    app.setPath('userData', decision.path);
  } else if (decision.kind === 'ephemeral') {
    app.setPath('userData', fs.mkdtempSync(join(os.tmpdir(), 'allternit-desktop-')));
  }
}

// ============================================================================
// Connectivity helpers
// ============================================================================

function isUrlReachable(url: string, timeoutMs: number): Promise<boolean> {
  return new Promise((resolve) => {
    const parsed = new URL(url);
    const client = parsed.protocol === 'https:' ? https : http;
    const req = client.get(url, { timeout: timeoutMs }, (res: any) => {
      // 2xx/3xx mean something answered at this URL. 4xx (404/401) means the
      // server is up but the target is wrong — treat as unreachable so callers
      // fall back instead of reporting a dead backend as healthy.
      resolve(res.statusCode >= 200 && res.statusCode < 400);
      res.destroy();
    });
    req.on('error', () => resolve(false));
    req.on('timeout', () => { req.destroy(); resolve(false); });
    req.setTimeout(timeoutMs);
  });
}

/**
 * Reads resources/company.json's `selfHosted` flag. Self-hosted builds ship
 * with no Clerk credentials and are not meant to pair with Allternit Cloud at
 * all — the startup gate must skip runtime pairing entirely for them rather
 * than opening a browser to a cloud sign-in flow that self-hosted operators
 * never configured. Defaults to false (normal cloud-paired behavior) if the
 * file is missing or unreadable, matching every build before this flag existed.
 */
/**
 * Headless computers (the hosted-driver image sets ALLTERNIT_HEADLESS=1) run
 * the runtime on a screen agents drive, so the app must never put its own
 * windows (welcome, sign-in, platform) on that screen: they'd be the first
 * thing a developer's screenshot shows.
 */
const HEADLESS = process.env.ALLTERNIT_HEADLESS === '1';

/** Keep a window off screen for good on headless computers. */
function keepHiddenIfHeadless<T extends BrowserWindow>(win: T): T {
  if (!HEADLESS) return win;
  win.hide();
  win.show = () => {};
  win.showInactive = () => {};
  win.focus = () => {};
  return win;
}

function isSelfHostedBuild(): boolean {
  const repoRoot = resolve(__dirname, '..', '..', '..', '..');
  const companyConfigPath = app.isPackaged
    ? join(process.resourcesPath ?? '', 'company.json')
    : join(repoRoot, 'resources', 'company.json');
  try {
    const raw = fs.readFileSync(companyConfigPath, 'utf8');
    return JSON.parse(raw)?.selfHosted === true;
  } catch {
    return false;
  }
}

/** Locate a locally-built platform static export to use in bundled mode. */
function resolveLocalPlatformStaticPath(): string | null {
  // __dirname is dist/main; go up four levels to reach the repo root.
  const repoRoot = resolve(__dirname, '..', '..', '..', '..');
  // Unpackaged runs prefer resources/platform — the same output
  // prepare-platform-static.cjs builds for packaged apps, with
  // NEXT_PUBLIC_ALLTERNIT_DESKTOP_AUTH baked in so the desktop shell bypasses
  // Clerk instead of hitting its production-domain origin lock. The raw
  // ai.allternit.com/dist candidates are a last-resort fallback only:
  // whatever's sitting there could have been built by a plain `vite build`
  // with no desktop flags at all, which is exactly what broke this before.
  const candidates = app.isPackaged
    ? [runtimeResource('platform')]
    : [
        join(repoRoot, 'surfaces', 'allternit-desktop', 'resources', 'platform'),
        join(repoRoot, 'surfaces', 'ai.allternit.com', 'dist'),
        join(repoRoot, 'surfaces', 'ai.allternit.com', 'out'),
        join(repoRoot, 'surfaces', 'platform', 'dist'),
        join(repoRoot, 'surfaces', 'platform', 'out'),
      ];
  for (const candidate of candidates) {
    if (fs.existsSync(join(candidate, 'index.html'))) {
      return candidate;
    }
  }
  return null;
}

// Optional network QoS can fail outside fetch's rejection handler on macOS.
installSocketQosGuard(net.Socket.prototype);

// Configure logging
log.transports.file.resolvePath = () => join(app.getPath('userData'), 'main.log');
log.initialize();
log.transports.file.level = 'info';
// Kernel and gizzi output fill 1 MB in minutes; keep enough to see update errors.
log.transports.file.maxSize = 10 * 1024 * 1024;
// The bundled Pythons (driver, ACU gateway, decision runtime) inherit this:
// bytecode written inside the .app breaks its code signature seal.
if (app.isPackaged && !process.env.PYTHONPYCACHEPREFIX) {
  process.env.PYTHONPYCACHEPREFIX = join(app.getPath('userData'), 'pycache');
}
if (!app.isPackaged) {
  log.info(
    `[Main] unpackaged userData=${app.getPath('userData')} (scratch, not a product profile; packaged sqlite stays at @allternit/desktop)`,
  );
}

// Last-resort crash handlers: log everything, keep the process alive where
// Electron allows it, and surface a fatal dialog only once the app is ready.
process.on('uncaughtException', (error) => {
  log.error('[Main] Uncaught exception:', error);
  // A non-blocking box: showErrorBox runs a modal loop that holds quit
  // requests (AppleEvents) until someone dismisses it.
  if (app.isReady() && !(app as unknown as { isQuitting?: boolean }).isQuitting) {
    void dialog.showMessageBox({ type: 'error', message: 'Allternit Desktop encountered an error', detail: String(error?.stack ?? error) }).catch(() => undefined);
  }
});
process.on('unhandledRejection', (reason) => {
  log.error('[Main] Unhandled rejection:', reason);
});
const goneWebContents = new WeakSet<WebContents>();
app.on('render-process-gone', (_event, webContents, details) => {
  log.error('[Main] Renderer process gone:', details.reason, details.exitCode);
  if (details.reason === 'clean-exit' || details.reason === 'killed') return;
  if (goneWebContents.has(webContents) || webContents.isDestroyed()) return;
  goneWebContents.add(webContents);
  try {
    webContents.reload();
  } catch (error) {
    log.error('[Main] Failed to reload crashed renderer:', error);
  }
});

let appUpdateDownloaded = false;

// App updates: electron-updater on macOS, Windows and Linux (.deb), reading
// the Allternit/desktop GitHub releases (app-updater.ts). It checks at start
// and hourly, downloads in the background and reports on app:update-status,
// which the renderer turns into the restart prompt. null in dev builds and on
// Linux installs that cannot update themselves.
// AllternitOS host (ALLTERNIT_OS_HOST=1, plan D7): kiosk window, no tray/pill/companion/cursor
// windows, no app updater, no runtime packages. Inert (all true) everywhere else.
const osHostPlan = resolveOsHostPlan();
if (osHostPlan.ozonePlatform) app.commandLine.appendSwitch('ozone-platform', osHostPlan.ozonePlatform);
const appUpdater = !osHostPlan.appUpdater ? null : startAppUpdater({
  logger: log,
  broadcast: (status) => broadcastUpdateStatus(status),
  onDownloaded: () => { appUpdateDownloaded = true; },
});
let runtimeUpdateTimer: NodeJS.Timeout | null = null;

/**
 * Runtime packages (allternit-api, gizzi-code, screens) update in the
 * background from the signed runtime feed; a staged one applies on restart.
 * ALLTERNIT_RUNTIME_FEED overrides the feed; "off" disables it.
 */
const RUNTIME_CHECK_EVERY_MS = 6 * 60 * 60 * 1000;
/** After a failed check: retry in 1, 5, 15, then 60 minutes (a partial download resumes). */
const RUNTIME_RETRY_MS = [60_000, 5 * 60_000, 15 * 60_000, 60 * 60_000];
let runtimeFailures = 0;

function runtimeFeed(): string | null {
  if (!osHostPlan.runtimePackages) return null;
  const feed = process.env.ALLTERNIT_RUNTIME_FEED?.trim() || DEFAULT_RUNTIME_FEED;
  return !app.isPackaged || feed === 'off' ? null : feed;
}

/** One runtime check now; resolves to the staged version (or null), never throws. */
async function checkRuntimeNow(): Promise<string | null> {
  const feed = runtimeFeed();
  if (!feed) return null;
  try {
    const staged = await runtimePackages().checkForUpdate(feed);
    runtimeFailures = 0;
    if (staged) broadcastUpdateStatus({ state: 'downloaded', version: `runtime ${staged}` });
    return staged;
  } catch (err) {
    runtimeFailures += 1;
    log.error(`[Runtime] update check failed (${runtimeFailures} in a row):`, (err as Error).message ?? err);
    return null;
  }
}

let provisionedApplyStarted = false;

/** Cloud computer: nobody restarts the app, so apply a staged runtime once Gizzi is idle. */
function startProvisionedRuntimeApply() {
  if (provisionedApplyStarted || !isProvisionedMode()) return;
  provisionedApplyStarted = true;
  startIdleApply({
    hasPending: () => !appUpdateDownloaded && runtimePackages().hasPendingUpdate(),
    fetchStatuses: async () => {
      const res = await fetch(`${gizziManager.getUrl()}/v1/session/status`, { signal: AbortSignal.timeout(5000) });
      if (!res.ok) throw new Error(`session status ${res.status}`);
      return res.json();
    },
    apply: async () => {
      log.info('[Runtime] cloud computer idle: restarting to apply the staged runtime');
      await runQuitCleanup();
      app.relaunch();
      app.exit(0);
    },
  });
}

const RUNTIME_FIRST_CHECK_MS = 60 * 1000;
/** A runtime check timer this late means the main thread was blocked. */
const RUNTIME_LATE_WARN_MS = 30 * 1000;
let runtimeScheduleLogged = false;

function scheduleRuntimeUpdates() {
  startProvisionedRuntimeApply();
  if (runtimeUpdateTimer) return;
  if (!runtimeFeed()) {
    if (!runtimeScheduleLogged) {
      runtimeScheduleLogged = true;
      log.info(`[Runtime] background updates off (${app.isPackaged ? 'ALLTERNIT_RUNTIME_FEED=off' : 'unpackaged build'})`);
    }
    return;
  }
  let expectedAt = Date.now() + RUNTIME_FIRST_CHECK_MS;
  log.info(`[Runtime] first update check in ${RUNTIME_FIRST_CHECK_MS / 1000}s, then every ${RUNTIME_CHECK_EVERY_MS / 3_600_000}h (feed ${runtimeFeed()})`);
  runtimeUpdateTimer = setTimeout(async function tick() {
    const late = timerLateMs(expectedAt);
    if (late > RUNTIME_LATE_WARN_MS) {
      log.warn(`[Runtime] update check ran ${Math.round(late / 1000)}s late: the main process was blocked (often an unanswered Keychain prompt)`);
    }
    await checkRuntimeNow();
    const wait = runtimeFailures ? RUNTIME_RETRY_MS[Math.min(runtimeFailures, RUNTIME_RETRY_MS.length) - 1] : RUNTIME_CHECK_EVERY_MS;
    if (runtimeFailures) log.warn(`[Runtime] retrying the update check in ${Math.round(wait / 60_000)} min`);
    expectedAt = Date.now() + wait;
    runtimeUpdateTimer = setTimeout(tick, wait);
  }, RUNTIME_FIRST_CHECK_MS);
}

function broadcastUpdateStatus(status: UpdateStatus) {
  for (const win of BrowserWindow.getAllWindows()) {
    if (!win.isDestroyed()) {
      win.webContents.send('app:update-status', status);
    }
  }
}

type UpdateStatus =
  | { state: 'checking' }
  | { state: 'available' }
  | { state: 'up-to-date' }
  | { state: 'downloaded'; version?: string; releaseNotes?: string; updateURL?: string }
  | { state: 'error'; message: string };

const __dirname = dirname(fileURLToPath(import.meta.url));
const isDev = process.env.NODE_ENV === 'development';
const isMac = process.platform === 'darwin';

// ============================================================================
// State
// ============================================================================

/**
 * The main window the user is in (the last one focused), kept in step with the
 * window registry in main-windows.ts. With one window it is that window, as
 * before; with several, "act on the main window" means the focused one and
 * status that every window shows goes through broadcastToMainWindows().
 */
let mainWindow: BrowserWindow | null = null;
let designWindow: BrowserWindow | null = null;
let officeWindow: BrowserWindow | null = null;
let botsWindow: BrowserWindow | null = null;
let hudWindow: BrowserWindow | null = null;
let annotationWindow: BrowserWindow | null = null;
/** Startup has reached the global shortcuts (and the Island key has been migrated). */
let gizziHotkeyReady = false;
let remoteControlWindow: BrowserWindow | null = null;
/** Active session id reported by the HUD renderer for app-window handoff. */
let hudSessionId: string | null = null;
/**
 * Office opens are delivered to the main window's renderer, not to separate
 * office windows: the single office surface is the shell's ACI "Office &
 * Extensions" hub (in-shell editor views). Deliveries that arrive before the
 * main window has finished loading queue here and flush on did-finish-load.
 */
const pendingOfficeDeliveries: { channel: string; payload: unknown }[] = [];
let splashWindow: BrowserWindow | null = null;

// Send to the startup window only while it is alive. A destroyed BrowserWindow
// is not null — accessing .webContents throws "Object has been destroyed" —
// and an unguarded throw inside startup init (or its error path) used to skip
// the error dialog + quit, leaving a windowless zombie app ("app not
// rendering"). Every splash send goes through here.
function sendToSplash(channel: string, ...args: unknown[]): void {
  if (splashWindow && !splashWindow.isDestroyed()) {
    splashWindow.webContents.send(channel, ...args);
  }
}

// Service state for splash screen progress (module-level so IPC handlers can update it)
let serviceState = {
  api: { status: 'pending', detail: 'Starting…' },
  gateway: { status: 'pending', detail: 'Starting…' },
  gizzi: { status: 'pending', detail: 'Starting…' },
  fabricWorker: { status: 'pending', detail: 'Waiting…' },
  office: { status: 'pending', detail: 'Waiting…' },
  connector: { status: 'pending', detail: 'Waiting…' },
  platform: { status: 'pending', detail: 'Waiting…' },
  research: { status: 'pending', detail: 'Waiting…' },
};
let pushServiceState = () => {
  sendToSplash('services', serviceState);
};
let miniWindow: BrowserWindow | null = null;
let tray: Tray | null = null;
let trayMenu: Menu | null = null;
/** Calls Gizzi is in, as the app window last reported them (meetings:presence). */
let meetingPresence: MeetingPresence[] = [];
/** Pending control requests for this computer, as the Control tray page reports them (setBadge). */
let controlPending = 0;
let activePlatformUrl: string = isDev ? URLS.DEV_UI : URLS.PRODUCTION_UI;
// False until startup has picked the UI to load. Until then activePlatformUrl
// is only its default (the hosted ai.allternit.com), which the desktop shell
// must never load: its CSP blocks the local API and its chunks go stale on deploy.
let platformUiResolved = false;
/** The main window's last workspace load failed (the Connect page is showing). */
let workspaceLoadFailed = false;

/** Bundled Connect screen (choose local or VPS backend). */
const CONNECT_PAGE_PATH = join(__dirname, '../../static/connect.html');

// Central security policy for this process. App origins are the platform UI
// (remote or local static export), the HUD/office/design/session windows that
// load from the platform origin, and in dev the Vite dev server.
configureSecurity({
  isDev,
  getAppOrigins: () => {
    const origins = [activePlatformUrl, staticUiUrl(), URLS.PRODUCTION_UI];
    if (isDev) {
      origins.push(URLS.DEV_UI, 'http://127.0.0.1:3014');
    }
    return origins;
  },
  // The Connect screen (tray > Connection settings) is a bundled file page
  // that sets and tests the backend over guarded IPC.
  getAppFileUrls: () => [pathToFileURL(CONNECT_PAGE_PATH).href],
});

/**
 * Wrap an ipcMain.handle registration with a sender-trust check. Every
 * sensitive channel goes through this so a compromised/misbehaving renderer
 * (or any non-app frame) cannot invoke main-process powers. Read-only and
 * window-management channels stay unguarded for performance and compat.
 */
function handleGuarded(
  channel: string,
  fn: (event: Electron.IpcMainInvokeEvent, ...args: any[]) => unknown,
): void {
  ipcMain.handle(channel, (event, ...args) => {
    assertTrustedSender(event, channel);
    return fn(event, ...args);
  });
}

/**
 * handleGuarded for channels that read or write secure-store secrets (local
 * envelope in dev, OS encryption when packaged): waits for the Keychain unlock
 * first so a handler never hits an unlock that is still pending.
 */
function handleGuardedSecrets(
  channel: string,
  fn: (event: Electron.IpcMainInvokeEvent, ...args: any[]) => unknown,
): void {
  handleGuarded(channel, async (event, ...args) => {
    await secretsReady();
    return fn(event, ...args);
  });
}

/** handleGuarded for channels whose secrets use OS encryption in every build (mini-apps, OAuth vault). */
function handleGuardedKeychain(
  channel: string,
  fn: (event: Electron.IpcMainInvokeEvent, ...args: any[]) => unknown,
): void {
  handleGuarded(channel, async (event, ...args) => {
    await keychainSettled();
    return fn(event, ...args);
  });
}

const QUICK_CHAT_HOTKEY = 'CommandOrControl+Shift+A';
// Hermes Desktop uses ⌘/Ctrl+Shift+H for its global HUD toggle.  Register that
// as the primary shortcut and keep Alt+Shift+H as a fallback for users whose
// muscle memory expects it.
const HUD_HOTKEY = 'CommandOrControl+Shift+H';
const HUD_HOTKEY_FALLBACK = 'Alt+Shift+H';
const MINI_WINDOW_WIDTH = 520;
const MINI_WINDOW_HEIGHT = 600;
/** Resolved backend URL — set once the app initializes. Used by sdk:get-backend-url IPC. */
let activeBackendUrl: string = URLS.API;
/** Active TCP connection from the native messaging host (Chrome extension bridge) */
const extensionSockets = new Set<net.Socket>();

function getConnectedExtensionSockets(): net.Socket[] {
  return [...extensionSockets].filter((socket) => !socket.destroyed);
}

function sendToExtension(message: unknown): boolean {
  const sockets = getConnectedExtensionSockets();
  const line = JSON.stringify(message) + '\n';
  for (const socket of sockets) socket.write(line);
  return sockets.length > 0;
}
function updateSidecarConfig(gizziUrl: string) {
  const config = {
    apiUrl: gizziUrl,
    port: new URL(gizziUrl).port ? Number(new URL(gizziUrl).port) : PORTS.GIZZI,
  };
  persistedState.set('sidecar', config);
}

async function startGizziRuntime(): Promise<string> {
  const daemonStatus = await gizziDaemonManager.getStatus();
  let existingPassword = daemonStatus.installed && daemonStatus.running
    ? await gizziDaemonManager.getConnectionPassword()
    : null;
  // In development, allow adopting an existing password-protected runtime
  // launched outside the desktop shell (e.g. a stale binary with a known dev
  // password). The password never leaves the main process.
  if (!existingPassword && process.env.GIZZI_SERVER_PASSWORD) {
    existingPassword = process.env.GIZZI_SERVER_PASSWORD;
  }
  if (existingPassword) {
    // One-time migration from the former persistent local Basic credential.
    // If the service cannot be rewritten, adopt it for this launch so existing
    // users are not stranded; the password never reaches renderer code.
    try {
      log.info('[GizziManager] Migrating legacy daemon to loopback runtime identity');
      await gizziDaemonManager.install(null, activeBackendUrl);
      existingPassword = null;
    } catch (error) {
      log.warn('[GizziManager] Legacy daemon migration deferred:', error);
    }
  }
  const session = authManager.getSessionSnapshot();
  return gizziManager.start({
    existingPassword,
    apiToken: session?.accessToken,
    runtimeId: session?.runtimeId,
    extraEnv: {
      ...authManager.getConnectorSidecarEnvironment(),
      // Same token the API gets below: without it gizzi never registers the
      // bundled allternit-connectors / allternit-tools MCP servers.
      ...authManager.getInternalServiceLaunchEnvironment().gizzi,
    },
  });
}

async function installAlwaysOnGizziRuntime(): Promise<void> {
  // Hand port 4096 from the per-session child to launchd before installing.
  // The daemon remains loopback-only and uses the same credential-free local
  // boundary as the managed runtime.
  gizziManager.stop();
  try {
    await gizziDaemonManager.install(null, activeBackendUrl);
    const url = await startGizziRuntime();
    updateSidecarConfig(url);
  } catch (error) {
    // Best-effort recovery: restore a usable runtime if daemon installation
    // failed after the per-session process was stopped.
    await startGizziRuntime().catch((restartError) => {
      log.error('[GizziManager] Failed to restore runtime after daemon install error:', restartError);
    });
    throw error;
  }
}

/**
 * Managed Fabric Transport worker (consumer-packaged Cowork P1). One local
 * ensure call per launch rotates the gizzi principal credential (the API
 * returns it once; previous tokens die), the Keychain-backed secure store
 * holds it, and the bundled gizzi-code binary claims work as
 * `gizzi-code fabric-worker`. The worker manager handles crash-respawn and
 * graceful quit; failures surface in the engine status, never silently.
 */
async function startManagedFabricWorker(): Promise<void> {
  const headers = backendManager.getLocalAuthHeaders();
  const ensureRes = await fetch(`${URLS.API}/api/v1/fabric/transport/local/ensure-worker-principal`, {
    method: 'POST',
    headers: { ...headers, 'content-type': 'application/json' },
    body: JSON.stringify({ workspace: 'default' }),
  });
  if (!ensureRes.ok) {
    const body = await ensureRes.text().catch(() => '');
    throw new Error(`worker credential provision failed: ${ensureRes.status} ${body.slice(0, 200)}`);
  }
  const ensured = (await ensureRes.json()) as { principal_id: string; token: string };
  await secretsReady();
  writeSecret(FABRIC_WORKER_TOKEN_KEY, ensured.token);
  log.info(`[Main] Fabric worker credential provisioned for ${ensured.principal_id} (stored in Keychain)`);
  // P2.2/2.3: the worker's agentic jobs use the existing model router (the
  // api's operator key) and confine file tools to the granted folders.
  const prefsRes = await fetch(`${URLS.API}/api/v1/cowork-preferences`, { headers });
  const trustedFolders: string[] = prefsRes.ok
    ? (((await prefsRes.json().catch(() => ({}))) as { trusted_folders?: string[] }).trusted_folders ?? [])
    : [];
  const state = await fabricWorkerManager.start({
    token: ensured.token,
    apiUrl: URLS.API,
    operatorKey: backendManager.getApiKey(),
    trustedFolders,
  });
  serviceState.fabricWorker = { status: state.status === 'up' ? 'up' : state.status, detail: state.detail };
  pushServiceState();
}

/** Aggregate engine status for the shell indicator (API / gizzi / worker / office). */
async function getEngineStatus() {
  const worker = fabricWorkerManager.getStatus();
  const office = await officeEngineManager.getStatus().catch(() => null);
  return {
    api: serviceState.api,
    gizzi: serviceState.gizzi,
    fabricWorker: { status: worker.status, detail: worker.detail },
    office: office
      ? office.running
        ? { status: 'up', detail: `Connected on ${office.url}` }
        : { status: 'down', detail: 'Unavailable — restart the app' }
      : serviceState.office,
  };
}

async function pushEngineStatus(): Promise<void> {
  const status = await getEngineStatus();
  if (mainWindow && !mainWindow.isDestroyed()) {
    broadcastToMainWindows('engines:status', status);
  }
}

/** If set, the permission onboarding flow should start when the renderer signals readiness. */
let permissionOnboardingResolver: (() => void) | null = null;

/**
 * Folder-grant onboarding step (consumer-packaged Cowork P1). When the
 * profile has no trusted_folders yet, the startup window shows a grant step
 * (Electron directory picker → /cowork-preferences) and boot waits for the
 * save. The desktop-access local auth gate is used — no Clerk session
 * exists at this point in first-run onboarding.
 */
let folderGrantResolver: (() => void) | null = null;
/** True while the splash folder-grant step is waiting on the user. */
let folderGrantsPending = false;

async function maybeRequestFolderGrants(): Promise<void> {
  if (!splashWindow || splashWindow.isDestroyed()) return;
  const headers = { ...backendManager.getLocalAuthHeaders(), 'content-type': 'application/json' };
  const res = await fetch(`${URLS.API}/api/v1/cowork-preferences`, { headers });
  if (!res.ok) throw new Error(`preferences read failed: ${res.status}`);
  const prefs = (await res.json()) as { trusted_folders?: string[] };
  if (Array.isArray(prefs.trusted_folders) && prefs.trusted_folders.length > 0) return;
  log.info('[Main] No trusted folders yet — showing grant step in startup window');
  folderGrantsPending = true;
  sendToSplash('folders:show');
  await new Promise<void>((resolve) => {
    folderGrantResolver = resolve;
  });
  folderGrantResolver = null;
  folderGrantsPending = false;
}

type OfficeHostId = 'word' | 'excel' | 'powerpoint';

type OfficeHostRuntimeStatus = {
  installed: boolean;
  running: boolean;
  bundlePath: string | null;
};

const OFFICE_HOSTS: Record<OfficeHostId, { appName: string; bundleId: string; windowsExe: string; commonPaths: string[] }> = {
  word: {
    appName: 'Microsoft Word',
    bundleId: 'com.microsoft.Word',
    windowsExe: 'WINWORD.EXE',
    commonPaths: [
      '/Applications/Microsoft Word.app',
      join(os.homedir(), 'Applications/Microsoft Word.app'),
    ],
  },
  excel: {
    appName: 'Microsoft Excel',
    bundleId: 'com.microsoft.Excel',
    windowsExe: 'EXCEL.EXE',
    commonPaths: [
      '/Applications/Microsoft Excel.app',
      join(os.homedir(), 'Applications/Microsoft Excel.app'),
    ],
  },
  powerpoint: {
    appName: 'Microsoft PowerPoint',
    bundleId: 'com.microsoft.Powerpoint',
    windowsExe: 'POWERPNT.EXE',
    commonPaths: [
      '/Applications/Microsoft PowerPoint.app',
      join(os.homedir(), 'Applications/Microsoft PowerPoint.app'),
    ],
  },
};

function execFileText(file: string, args: string[]): Promise<string> {
  return new Promise((resolve) => {
    execFile(file, args, { timeout: 2500 }, (error, stdout) => {
      if (error) {
        resolve('');
        return;
      }
      resolve(String(stdout ?? '').trim());
    });
  });
}

async function detectOfficeHostStatus(): Promise<Record<OfficeHostId, OfficeHostRuntimeStatus>> {
  const result = {} as Record<OfficeHostId, OfficeHostRuntimeStatus>;

  await Promise.all((Object.entries(OFFICE_HOSTS) as Array<[OfficeHostId, typeof OFFICE_HOSTS[OfficeHostId]]>).map(async ([host, meta]) => {
    if (process.platform === 'win32') {
      const programRoots = [process.env.ProgramFiles, process.env['ProgramFiles(x86)']].filter((value): value is string => Boolean(value));
      const candidates = programRoots.flatMap((root) => [
        join(root, 'Microsoft Office', 'root', 'Office16', meta.windowsExe),
        join(root, 'Microsoft Office', 'Office16', meta.windowsExe),
      ]);
      const bundlePath = candidates.find((candidate) => fs.existsSync(candidate)) ?? null;
      const tasks = await execFileText('tasklist.exe', ['/FI', `IMAGENAME eq ${meta.windowsExe}`, '/FO', 'CSV', '/NH']);
      result[host] = { installed: Boolean(bundlePath), running: tasks.toUpperCase().includes(meta.windowsExe), bundlePath };
      return;
    }
    if (process.platform !== 'darwin') {
      result[host] = { installed: false, running: false, bundlePath: null };
      return;
    }
    let bundlePath = meta.commonPaths.find((candidate) => fs.existsSync(candidate)) ?? null;

    if (!bundlePath) {
      const found = await execFileText('/usr/bin/mdfind', [`kMDItemCFBundleIdentifier == "${meta.bundleId}"`]);
      bundlePath = found.split('\n').map((line) => line.trim()).find(Boolean) ?? null;
    }

    const runningOutput = await execFileText('/usr/bin/pgrep', ['-x', meta.appName]);

    result[host] = {
      installed: Boolean(bundlePath),
      running: runningOutput.length > 0,
      bundlePath,
    };
  }));

  return result;
}

function resolveOfficeManifestDir(): string {
  const candidates = [
    process.env.ALLTERNIT_OFFICE_MANIFEST_DIR,
    join(app.getAppPath(), 'surfaces', 'allternit-extensions', 'allternit-office-addin', 'manifests'),
    join(process.resourcesPath, 'office-addins', 'manifests'),
    join(process.cwd(), 'surfaces', 'allternit-extensions', 'allternit-office-addin', 'manifests'),
  ].filter((value): value is string => Boolean(value));
  return candidates.find((candidate) => fs.existsSync(candidate)) ?? candidates[0];
}

async function getOfficeAddinManager(): Promise<OfficeAddinManager> {
  return new OfficeAddinManager({ manifestDir: resolveOfficeManifestDir(), hostStatus: await detectOfficeHostStatus() });
}

interface StoreSchema {
  windowBounds: { width: number; height: number; x?: number; y?: number };
  /** HUD bounds per display id (hud-geometry.ts). Older builds stored one { width, height } here; it is ignored. */
  hudBounds: HudBoundsByDisplay;
  /** Settings → HUD: hide the HUD when it loses focus. Off by default (pinned). */
  hudHideOnBlur?: boolean;
  /** Settings → Shortcuts: the Island bar key, recorder spelling ("alt+space"). Unset = the default. */
  islandBarShortcut?: string;
  /** The picked Island bar key the "pick your shortcut" notice was shown for (island-hotkey.ts). */
  islandBarNoticeShownFor?: string;
  /** Settings → Shortcuts: the Call Gizzi key. Unset = the default. */
  gizziShortcut?: string;
  /** The picked Call Gizzi key the "pick your shortcut" notice was shown for. */
  gizziNoticeShownFor?: string;
  /** The one-time move of the Island bar's default key has run (migrateIslandDefault). */
  shortcutDefaultsV2?: boolean;
  theme: 'light' | 'dark' | 'system';
  backend: {
    mode: 'bundled' | 'remote' | 'development';
    remoteUrl?: string;
    lastLocalVersion?: string;
  };
  onboardingComplete: boolean;
  /** This computer's stable id in Settings → Cowork devices (cowork-device.ts). */
  coworkDeviceId?: string;
  /** Settings → Cowork "Open links in the built-in browser", mirrored from the API prefs. */
  openLinksInApp?: boolean;
  /** Settings "Allow new sessions from my other devices" (Start anywhere D6). Unset = on. */
  remoteStartEnabled?: boolean;
  /** Settings "Let my devices see and control this computer". Unset = off. */
  screenSharingEnabled?: boolean;
  /**
   * Quit keeps Allternit running in the background, reachable from the
   * user's other devices (Start anywhere D5). Unset = not asked yet: the
   * first quit asks once ("Stay reachable" is the default answer).
   */
  backgroundOnQuit?: boolean;
  /** Whether the startup onboarding wizard (welcome → sign-in) has been completed or skipped */
  startupWizardCompleted: boolean;
  permissions: {
    /** Whether the user has been shown the permission guide during onboarding */
    promptedDuringOnboarding: boolean;
    /** Last known permission status (cached for quick checks) */
    lastStatus?: {
      accessibility: 'granted' | 'denied' | 'unknown' | 'not-applicable';
      screenRecording: 'granted' | 'denied' | 'unknown' | 'not-applicable';
      checkedAt: string;
    };
  };
}

const store = new Store<StoreSchema>({
  defaults: {
    windowBounds: { width: 1400, height: 900 },
    hudBounds: {},
    theme: 'system',
    backend: {
      // Dev builds should default to development mode so a fresh profile opens
      // the local platform without the bundled-mode onboarding wizard.
      mode: isDev ? 'development' : 'bundled',
    },
    onboardingComplete: false,
    startupWizardCompleted: false,
    permissions: {
      promptedDuringOnboarding: false,
    },
  },
});

const coworkDevice = coworkDeviceInfo(store);

let meshBridgeUrl: Promise<string | null> | null = null;
/** Start the local mesh bridge once; null if it couldn't start. */
function ensureMeshBridge(): Promise<string | null> {
  meshBridgeUrl ??= startMeshBridgeServer({
    secret: () => backendManager.getDesktopAccessToken(),
    loopbackFor: (target) => meshManager.loopbackFor(target),
    screenAddress: () => meshManager.getScreenAddress(),
  })
    .then(({ url }) => url)
    .catch((error) => {
      log.warn('[MeshBridge] could not start:', error);
      return null;
    });
  return meshBridgeUrl;
}

/**
 * Direct screen connections: on the person's own network only while the screen
 * sharing switch is on and allternit-api is ready (and Desktop is signed in,
 * which mesh-manager checks). No port outside macOS, so nothing runs there.
 */
function syncScreenNode(): void {
  meshManager.setScreenForward(store.get('screenSharingEnabled') === true ? backendManager.screenDirectPort : null);
}
let openLinksInApp = store.get('openLinksInApp') ?? false;

/**
 * External link from an app window: with "Open links in the built-in
 * browser" on, the main window's renderer opens it as a browser tab;
 * otherwise (or with no main window to show it) it goes to the system browser.
 */
function openExternalLink(url: string): void {
  if (openLinksInApp && isInAppBrowsableUrl(url) && mainWindow && !mainWindow.isDestroyed()) {
    mainWindow.webContents.send('links:open-in-app', url);
    if (mainWindow.isMinimized()) mainWindow.restore();
    mainWindow.show();
    return;
  }
  openExternalAllowlisted(url);
}

// ============================================================================
// Main Window
// ============================================================================

/** Read another app's window through the bundled Allternit Driver. Rejects when it is not running. */
const companionDriver = (method: string, params: Record<string, unknown>, timeoutMs?: number): Promise<unknown> => {
  const endpoint = computerUseDriverManager.getAllternitDriverEndpoint();
  return endpoint ? driverCall(endpoint, method, params, timeoutMs) : Promise.reject(new Error('The Allternit Driver is not running.'));
};

const desktopCompanion = installDesktopCompanion({
  origin: () => activePlatformUrl,
  main: () => mainWindow,
  preload: join(__dirname, '../preload/index.js'),
  showMain: () => showOrReopenMainWindow(),
  openHud: (agentId, pet, toggle) => openHudForCompanion(agentId, pet, toggle),
  onPetLanded: (petBounds) => { petDrop = null; void sendBotCarryContext(windowUnder(petBounds)); },
  onPetDropped: (petBounds) => { petDrop = petBounds ? windowUnder(petBounds) : null; },
  // Where our Dock icon is (dock-spot.ts). A missing helper or permission just means no reading.
  dock: isMac && osHostPlan.companionWindow ? (onReading) => startDockWatcher({
    spawn,
    ...(app.isPackaged
      ? { binary: join(process.resourcesPath, 'native', 'dock-spot', 'DockSpot') }
      : { binary: join(app.getPath('userData'), 'dock-spot', 'DockSpot'), source: join(__dirname, '..', '..', 'native', 'dock-spot', 'DockSpot.swift') }),
    // Allternit.app/Contents/MacOS/<executable>
    bundlePath: resolve(process.execPath, '..', '..', '..'),
    onReading,
    log: (message) => log.debug(message),
  }) : undefined,
  onSystem: () => { void updateTrayMenu(); },
  // Call Gizzi works only while there is a Gizzi to call.
  onChange: () => syncGizziHotkey(),
  openSystem: (tab) => openSystemDrawer(tab),
  closeHud: () => hideHudWindow(),
  // Pet offers: the pet reads other apps' windows through the bundled
  // Allternit Driver (never Allternit's own windows). No driver = no reads.
  look: {
    windows: async () => {
      const list = await enumerateWindowsFrontToBack(process.pid, false);
      if (enumerationFailed(list)) return null;
      return list.filter((w) => w.pid !== process.pid)
        .map((w) => ({ app: w.app, appId: '', pid: w.pid, id: w.id, title: w.title, bounds: w.bounds }));
    },
    driver: (method, params) => companionDriver(method, params),
    // Agent cursors are up on any display while a computer-use run drives this computer.
    computerUseActive: () => agentCursorWindow.anyVisible(),
  },
  acceptOffer: (offer) => {
    petDrop = null;
    botCarryContext = offerCarryContext(offer);
    if (isHudAlive()) hudWindow!.webContents.send('shell:hud:carry-context', botCarryContext);
  },
  requestAccessibility: () => { void presentGuide('accessibility').catch((err) => log.warn('[Main] accessibility prompt failed', err)); },
  moveHudWithPet: (petBounds) => {
    if (hudCompanionAgentId === undefined || !isHudAlive() || !hudWindow!.isVisible()) return false;
    // A box the person moved, or that belongs to a mark, stays where it is.
    if (hudAnchor?.on === 'pet' && !hudAnchor.moved) anchorHud('pet', petBounds);
    return true;
  },
});

// The bot badge next to the real pointer while an agent drives this Mac
// (created hidden; its page shows it on the first action).
const agentCursorWindow = installAgentCursorWindow({
  origin: () => activePlatformUrl,
  preload: join(__dirname, '../preload/index.js'),
});

installVoiceFloat(() => mainWindow);

// Status pill on the agent's Safari window, Safari profile card, and the
// native "needs you" notices (also fed by the Chrome extension bridge).
const agentAttention = installAgentAttention({
  cursorWindow: () => agentCursorWindow.window(),
  openRoute: (route) => {
    if (!mainWindow || mainWindow.isDestroyed()) return;
    if (mainWindow.isMinimized()) mainWindow.restore();
    mainWindow.show();
    mainWindow.focus();
    if (!route) return;
    try { void mainWindow.loadURL(new URL(route, activePlatformUrl).toString()); }
    catch (error) { log.warn('[AgentAttention] bad route', error); }
  },
  safariWindows: async () => {
    const list = await enumerateWindowsFrontToBack(process.pid, false);
    if (enumerationFailed(list)) return [];
    return list.filter((w) => /safari/i.test(w.app)).map((w) => w.bounds);
  },
  sendToExtension: (message) => sendToExtension(message),
  broadcast: (channel, payload) => broadcastToMainWindows(channel, payload),
  isAppSender: (event) => BrowserWindow.fromWebContents(event.sender) === mainWindow,
});

// Vendor bot card: native consent before "Reopen app", and the lane sign-in window.
installVendorCard({
  mainWindow: () => mainWindow,
  isAppSender: (event) => BrowserWindow.fromWebContents(event.sender) === mainWindow,
  // The lane key is the account id; the bundled gateway moves that lane's off-screen Chrome
  // window onto the display (POST /v1/accounts/:id/window/show, geometry only). Local only.
  showLaneWindow: async (_sessionId, laneKey) => {
    const port = Number(subsGatewayManager.getApiEnvironment().ALLTERNIT_LOCAL_SUBS_GATEWAY_PORT);
    if (!Number.isInteger(port) || port <= 0) return false;
    try {
      const raw = fs.readFileSync(join(gatewayStateDir(), 'keychain.json'), 'utf8');
      const token = (JSON.parse(raw) as Record<string, unknown>)['cli-token'];
      if (typeof token !== 'string' || !token) return false;
      const res = await fetch(`http://127.0.0.1:${port}/v1/accounts/${encodeURIComponent(laneKey)}/window/show`, {
        method: 'POST',
        headers: { Authorization: `Bearer ${token}`, 'Content-Type': 'application/json' },
        body: '{}',
        signal: AbortSignal.timeout(8000),
      });
      return res.ok;
    } catch {
      return false;
    }
  },
});

// Terminal agents (gizzi, Claude Code, Codex, scripts) drive the same pet through a loopback hook port.
let petHookServer: PetHookServer | null = null;
// Editors block a close while they hold unsaved work. Electron would cancel it
// with no prompt, so ask here. A reload stays a reload this way.
app.on('web-contents-created', (_event, contents) => {
  contents.on('will-prevent-unload', (event) => {
    const options = {
      type: 'warning' as const,
      buttons: ['Leave', 'Stay'],
      defaultId: 1,
      cancelId: 1,
      message: 'Leave without saving?',
      detail: "Your latest changes haven't been saved.",
    };
    const owner = BrowserWindow.fromWebContents(contents);
    const choice = owner ? dialog.showMessageBoxSync(owner, options) : dialog.showMessageBoxSync(options);
    if (choice === 0) event.preventDefault();
  });
});

app.whenReady().then(async () => {
  try {
    petHookServer = await startPetHookServer({
      port: PORTS.PET_HOOK,
      dir: app.getPath('userData'),
      report: (client, state, ttlMs) => { desktopCompanion.reportActivity(`hook:${client}`, state, ttlMs); },
      bubble: (_client, text, ttlMs) => { desktopCompanion.showBubble(text, ttlMs); },
    });
    log.info(`[Main] desktop pet hook on ${petHookServer.url}`);
  } catch (err) {
    log.warn('[Main] desktop pet hook port not started', err);
  }
});
app.on('will-quit', () => { void petHookServer?.close(); });

// ─── Background mode on quit (Start anywhere D5) ───────────────────────────
// On a cloud-paired computer with Remote start on, Quit (Cmd+Q, the Dock,
// the app menu) closes every window, hides the Dock icon and keeps the main
// process, the local backends (gizzi serve, allternit-api, pane engine) and
// the cloud relay running, so the user's phone and other computers can still
// start and drive sessions here. The tray's "Quit and go offline" really
// quits. Not paired, switch off, or "Quit completely" chosen → normal quit.

/** Set by every quit that must really end the app (updates, restarts, startup failures, OS shutdown, "Quit and go offline"). */
let quitCompletely = false;
/** True while running with no app window: after a background quit, or a hidden login start. */
let backgroundMode = false;
let backgroundAskOpen = false;
/** Non-main windows (pet, HUD, …) that were visible when the app went to the background; shown again on return. */
let hiddenForBackground: BrowserWindow[] = [];

/** Really quit: no background mode, the backends and the relay stop. */
function quitCompletelyNow(): void {
  quitCompletely = true;
  app.quit();
}

/** Remote start switch (D6) and pairing: the two things background mode keeps reachable. */
function remoteStartReachable(): boolean {
  return authManagerReady && authManager.hasSession() && (store.get('remoteStartEnabled') ?? true);
}

/**
 * Quit may go to the background: paired with the cloud, Remote start on, a
 * tray icon to come back from, and a normal user computer (headless and
 * provisioned cloud computers are services; their quits are real).
 */
function backgroundModeAvailable(): boolean {
  return !quitCompletely && !HEADLESS && !isProvisionedMode() && app.isReady() && appWindowOpened
    && tray !== null && remoteStartReachable() && store.get('backgroundOnQuit') !== false;
}

/** Hidden login start: windows made while in background mode stay hidden until the user opens the app. */
function keepHiddenWhileInBackground<T extends BrowserWindow>(win: T): T {
  if (!backgroundMode) return win;
  win.hide();
  const show = win.show.bind(win);
  const showInactive = win.showInactive.bind(win);
  const focus = win.focus.bind(win);
  win.show = () => { if (!backgroundMode) show(); };
  win.showInactive = () => { if (!backgroundMode) showInactive(); };
  win.focus = () => { if (!backgroundMode) focus(); };
  return win;
}

function enterBackgroundMode(): void {
  if (backgroundMode) return;
  backgroundMode = true;
  // First: a window that is only hidden here would come back over the desktop later.
  pointOverlay.abort('background mode');
  syncGizziHotkey();
  log.info('[Background] Quit: windows closed; backends and the cloud relay keep running (reachable from other devices)');
  const mainWindows = new Set<BrowserWindow>(listMainWindows().map((entry) => entry.window));
  hiddenForBackground = [];
  for (const win of BrowserWindow.getAllWindows()) {
    if (win.isDestroyed()) continue;
    if (mainWindows.has(win)) {
      // Closed, not hidden: the renderer's memory goes back while idle; "Open Allternit" makes a new one.
      win.close();
    } else if (win.isVisible()) {
      hiddenForBackground.push(win);
      win.hide();
    }
  }
  if (isMac) app.dock?.hide();
  void updateTrayMenu();
}

/** Back from background mode (tray "Open Allternit", a notification, a relaunch). The caller shows the main window. */
function leaveBackgroundMode(): void {
  if (!backgroundMode) return;
  backgroundMode = false;
  log.info('[Background] Opening Allternit again');
  if (isMac && !persistedState.get('prefs').menuBarMode) void app.dock?.show();
  for (const win of hiddenForBackground) {
    if (!win.isDestroyed()) win.showInactive();
  }
  hiddenForBackground = [];
  syncGizziHotkey();
  desktopCompanion.start(); // the pet, if it is on and was never made (hidden login start)
  void updateTrayMenu();
}

/** Linux autostart Exec carries `--hidden` while background mode is on (macOS reads wasOpenedAtLogin). */
function refreshLinuxAutostart(enabled: boolean): void {
  if (process.platform !== 'linux') return;
  try {
    setLinuxAutostart(enabled, undefined, undefined, enabled && store.get('backgroundOnQuit') === true);
  } catch (error) {
    log.warn('[Background] Could not write the Linux autostart entry:', error);
  }
}

/** A quit that may go to the background: ask once, then go to the background or quit completely. */
async function quitToBackground(): Promise<void> {
  if (backgroundAskOpen) return;
  let stay = store.get('backgroundOnQuit');
  if (stay === undefined) {
    backgroundAskOpen = true;
    try {
      const where = isMac ? 'menu bar' : 'system tray';
      const { response } = await dialog.showMessageBox({
        type: 'question',
        message: 'Stay reachable from your other devices?',
        detail: `Allternit keeps running in the ${where} after you quit, so your phone and other computers can start and continue sessions on this computer. To stop it completely, choose Quit and go offline from the Allternit icon in the ${where}.`,
        buttons: ['Stay reachable', 'Quit completely'],
        defaultId: 0,
        cancelId: 0,
        noLink: true,
      });
      stay = response === 0;
      store.set('backgroundOnQuit', stay);
      log.info(`[Background] First quit: ${stay ? 'stay reachable' : 'quit completely'} (remembered)`);
      if (process.platform === 'linux' && persistedState.get('prefs').startupOnLogin) refreshLinuxAutostart(true);
    } finally {
      backgroundAskOpen = false;
    }
  }
  if (stay && backgroundModeAvailable()) enterBackgroundMode();
  else quitCompletelyNow();
}

// OS shutdown or logout, and a service manager's stop, must never be held by background mode.
// (powerMonitor is usable only once the app is ready.)
void app.whenReady().then(() => {
  powerMonitor.on('shutdown', () => {
    quitCompletely = true;
  });
  // D2-13a: lock-screen / unlock-screen / suspend / resume for the Desktop lock (preload presenceAPI).
  forwardPresenceSystemEvents(powerMonitor, (event) => {
    if (mainWindow && !mainWindow.isDestroyed()) mainWindow.webContents.send(PRESENCE_IPC.systemEvent, event);
  });
});
for (const signal of ['SIGTERM', 'SIGINT'] as const) {
  process.on(signal, () => {
    log.info(`[Main] ${signal}: quitting completely`);
    quitCompletelyNow();
  });
}

/**
 * Bring the main window up, recreating it if it was closed. With the desktop
 * companion (pet) window always open, "no windows" is never true after the
 * main window closes, so `mainWindow?.show()` alone left the app with no way
 * back from the Dock or tray.
 */
function showOrReopenMainWindow(): void {
  leaveBackgroundMode();
  if (mainWindow && !mainWindow.isDestroyed()) {
    if (mainWindow.isMinimized()) mainWindow.restore();
    mainWindow.show();
    mainWindow.focus();
    return;
  }
  if (!platformUiResolved) {
    // Dock / tray / second launch while still starting: show the startup
    // window; startup opens the main window itself once the UI is chosen.
    log.info('[Main] Still starting; showing the startup window instead of opening the main window early');
    if (splashWindow && !splashWindow.isDestroyed()) {
      splashWindow.show();
      splashWindow.focus();
    }
    return;
  }
  log.info('[Main] Main window was closed; reopening');
  mainWindow = createMainWindow();
  mainWindow.loadURL(activePlatformUrl);
}

/**
 * New Window: another workspace window on the same account and stores. Needs
 * the UI to be chosen (startup finished); before that it just brings the
 * startup window forward.
 */
function openNewMainWindow(): void {
  if (!platformUiResolved || listMainWindows().length === 0) {
    showOrReopenMainWindow();
    return;
  }
  const next = createMainWindow({ secondary: true });
  mainWindow = next;
  void next.loadURL(activePlatformUrl);
  next.show();
  next.focus();
}

function createMainWindow(options: { secondary?: boolean } = {}): BrowserWindow {
  const secondary = options.secondary === true;
  appWindowOpened = true;
  let bounds = store.get('windowBounds');
  
  // Ensure bounds are valid - if not, use defaults
  if (!bounds || !bounds.width || !bounds.height || bounds.width < 100 || bounds.height < 100) {
    bounds = { width: 1400, height: 900 };
  }

  // Never let the minimum size exceed the screen: a cloud computer's display
  // is 1280x720, and 1366x768 laptops lose height to the taskbar. Larger
  // minimums pushed the bottom of the app (composer, wizard buttons) off-screen.
  const workArea = screen.getPrimaryDisplay().workAreaSize;
  // Smallest window is 600 x 400 (Eoj 12-05); the shell slides the rail over the view at that width (ai #1706).
  const minWidth = Math.min(600, workArea.width);
  const minHeight = Math.min(400, workArea.height);

  log.info(`[Main] Creating window with bounds:`, bounds);

  const window = new BrowserWindow({
    width: Math.min(bounds.width, workArea.width),
    height: Math.min(bounds.height, workArea.height),
    // A new window steps down and right of the one it came from.
    x: secondary && bounds.x !== undefined ? bounds.x + 28 * listMainWindows().length : bounds.x,
    y: secondary && bounds.y !== undefined ? bounds.y + 28 * listMainWindows().length : bounds.y,
    minWidth,
    minHeight,
    title: APP_WINDOW_TITLE,
    titleBarStyle: isMac ? 'hiddenInset' : 'default',
    trafficLightPosition: { x: 16, y: 16 },
    show: true, // Show immediately
    backgroundColor: '#0F0C0A', // Match the app's dark background
    ...osHostWindowOptions(osHostPlan),
    webPreferences: {
      preload: join(__dirname, '../preload/index.js'),
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: true,
      // Browser Mode uses Electron webviews for real page isolation. Guest
      // preferences are locked down again in will-attach-webview below.
      webviewTag: true,
      // Secure by default: API calls are routed through the allternit-api
      // custom protocol handler (registered in app.whenReady) which proxies
      // to the local API without mixed-content issues.
      allowRunningInsecureContent: false,
      // Agents keep working in the open artifact while the window is hidden
      // or minimized; throttled timers/frames there made every pane_artifact
      // call time out ("the editor isn't responding") until it was shown.
      backgroundThrottling: false,
    },
  });

  if (osHostPlan.kiosk) {
    // Created hidden; print the console line CI greps when it first shows.
    const announce = once(() => process.stdout.write(`${OS_WINDOW_SHOWN_LINE}\n`));
    window.once('ready-to-show', () => { window.show(); });
    window.once('show', announce);
  }

  // A cloud computer's desktop exists only to show this app.
  if (isProvisionedMode()) {
    window.maximize();
  }

  installWillNavigateGuard(window.webContents);

  // Flush any office opens that were requested before the main window
  // finished loading (cold-start file associations, app-menu clicks).
  window.webContents.on('did-finish-load', () => {
    flushPendingOfficeDeliveries();
    // A hidden login start shows the pet when the user opens the app (leaveBackgroundMode).
    if (!backgroundMode && osHostPlan.companionWindow) desktopCompanion.start();
    if (osHostPlan.cursorWindow) agentCursorWindow.start();
  });

  registerMainWindow(window);
  window.on('focus', () => {
    mainWindow = window;
    noteMainWindowFocused(window);
  });
  window.webContents.on('page-title-updated', (event) => {
    // The Connect page keeps the product title; its <title> is not for the title bar.
    if (isPrePairingPage(window.webContents.getURL())) event.preventDefault();
    installAppMenu();
  });
  // Connect page and pairing error screens: no File/Edit/View bar on Linux and
  // Windows. The workspace keeps its menu (accelerators work either way).
  if (hidesMenuBarBeforePairing(process.platform)) {
    const syncMenuBar = () => {
      if (window.isDestroyed()) return;
      window.setMenuBarVisibility(!isPrePairingPage(window.webContents.getURL()));
    };
    window.webContents.on('did-navigate', syncMenuBar);
    window.webContents.on('did-finish-load', syncMenuBar);
  }

  // Route operator + cloud-api calls through the allternit-api custom protocol.
  // Local `/api/*` gets the paired device token. Cloud host `cloud` is a
  // CORS-free broker that MUST keep the renderer's Clerk JWT — swapping in the
  // desktop device token is what produced the billing 401s.
  const platformOrigin = activePlatformUrl;
  const publicApiOrigin = URLS.CLOUD_API;
  onWebRequest(window.webContents.session, 'onBeforeRequest', (details, callback) => {
    const cloudRedirect = rewriteCloudApiToProtocol(details.url, publicApiOrigin);
    if (cloudRedirect) {
      callback({ redirectURL: cloudRedirect });
      return;
    }
    if (details.url.startsWith(`${platformOrigin}/api/`)) {
      callback({
        redirectURL: details.url.replace(platformOrigin, `allternit-api://localhost:${PORTS.API}`),
      });
      return;
    }
    callback({});
  });

  onWebRequest(window.webContents.session, 'onBeforeSendHeaders', (details, callback) => {
    const session = authManager.getSessionSnapshot();
    const injectDesktop = shouldInjectDesktopIdentity(details.url, URLS.API, URLS.CLOUD_API);
    if (session && injectDesktop) {
      details.requestHeaders.Authorization = `Bearer ${session.accessToken}`;
      details.requestHeaders['X-Allternit-Desktop-Access-Token'] = session.accessToken;
      details.requestHeaders['X-Allternit-User-Id'] = session.userId;
      details.requestHeaders['X-Allternit-User-Email'] = session.userEmail;
      if (session.organizationId) {
        details.requestHeaders['X-Allternit-Tenant-Id'] = session.organizationId;
      }
    }
    // D16: the window's own person-act marker becomes Desktop's proof, only
    // on requests to this machine's API; stripped everywhere else.
    applyDesktopHumanProof(details.requestHeaders, injectDesktop ? backendManager.getHumanProof() : null);
    if (injectDesktop) {
      Object.assign(details.requestHeaders, coworkDeviceHeaders(coworkDevice));
    }
    callback({ requestHeaders: details.requestHeaders });
  });



  const saveBounds = () => {
    // Only the first window's size is remembered for the next launch.
    if (!secondary && window && !window.isDestroyed()) {
      store.set('windowBounds', window.getBounds());
    }
  };

  const emitWindowEvent = (event: string, data: unknown) => {
    if (window && !window.isDestroyed() && window.webContents) {
      window.webContents.send(`window:event:${event}`, data);
    }
  };

  window.on('resize', () => {
    saveBounds();
    emitWindowEvent('resize', window.getBounds());
  });
  window.on('move', () => {
    saveBounds();
    emitWindowEvent('move', window.getBounds());
  });
  window.on('focus', () => emitWindowEvent('focus', { focused: true }));
  window.on('blur', () => emitWindowEvent('blur', { focused: false }));
  window.on('maximize', () => emitWindowEvent('maximize', { maximized: true }));
  window.on('unmaximize', () => emitWindowEvent('unmaximize', { maximized: false }));
  window.on('minimize', () => emitWindowEvent('minimize', { minimized: true }));
  window.on('restore', () => emitWindowEvent('restore', { minimized: false }));
  // backgroundThrottling is off for this window (agents keep working while it
  // is hidden), which also keeps document.visibilityState "visible". The UI's
  // app-visibility module pauses idle decoration on these events instead.
  window.on('hide', () => emitWindowEvent('hide', { hidden: true }));
  window.on('show', () => emitWindowEvent('show', { hidden: false }));
  window.on('enter-full-screen', () => emitWindowEvent('enter-full-screen', { fullscreen: true }));
  window.on('leave-full-screen', () => emitWindowEvent('leave-full-screen', { fullscreen: false }));
  window.on('closed', () => {
    emitWindowEvent('closed', {});
    abortTeach();
    unregisterMainWindow(window);
    if (mainWindow === window) mainWindow = getFocusedMainWindow();
  });
  
  keepHiddenIfHeadless(window);
  keepHiddenWhileInBackground(window);
  // Ensure window is visible and focused
  window.once('ready-to-show', () => {
    log.info('[Main] ready-to-show event fired');
    window.show();
    window.focus();
  });

  window.webContents.setWindowOpenHandler(({ url }) => {
    try {
      const requestedUrl = new URL(url);
      const appUrl = new URL(window.webContents.getURL());

      if (requestedUrl.origin !== appUrl.origin) {
        openExternalLink(url);
        return { action: 'deny' };
      }

      if (requestedUrl.pathname === '/design') {
        return {
          action: 'allow',
          overrideBrowserWindowOptions: {
            width: 1440,
            height: 960,
            minWidth: 960,
            minHeight: 640,
            backgroundColor: '#0F0C0A',
            autoHideMenuBar: true,
            title: 'Allternit Design',
          },
        };
      }

      if (
        (requestedUrl.pathname === '/platform' || requestedUrl.pathname === '/shell') &&
        requestedUrl.searchParams.get('detachedSurface') === 'code'
      ) {
        return {
          action: 'allow',
          overrideBrowserWindowOptions: {
            width: 1180,
            height: 820,
            minWidth: 760,
            minHeight: 560,
            backgroundColor: '#0F0C0A',
            autoHideMenuBar: true,
            title: 'Allternit Code Session',
          },
        };
      }

      if (isBotPhoneWindowUrl(requestedUrl)) {
        return {
          action: 'allow',
          overrideBrowserWindowOptions: { ...BOT_PHONE_WINDOW_SIZE, backgroundColor: '#FFFFFF', autoHideMenuBar: true, title: 'Bot phone' },
        };
      }

      if (isBotComputerWindowUrl(requestedUrl)) {
        return {
          action: 'allow',
          overrideBrowserWindowOptions: {
            width: 1280,
            height: 840,
            minWidth: 820,
            minHeight: 560,
            backgroundColor: '#0F0C0A',
            autoHideMenuBar: true,
            title: requestedUrl.searchParams.get('title') || 'Bot computer',
          },
        };
      }
    } catch {
      // Invalid or non-standard URLs fall through to the external browser.
    }

    openExternalAllowlisted(url);
    return { action: 'deny' };
  });

  window.webContents.on('will-attach-webview', (event, webPreferences, params) => {
    let protocol: string;
    try {
      protocol = new URL(params.src).protocol;
    } catch {
      event.preventDefault();
      return;
    }
    if (!['http:', 'https:', 'about:'].includes(protocol)) {
      log.warn(`[Main] Blocked Browser Mode webview protocol: ${protocol}`);
      event.preventDefault();
      return;
    }
    delete webPreferences.preload;
    webPreferences.nodeIntegration = false;
    webPreferences.contextIsolation = true;
    webPreferences.sandbox = true;
    webPreferences.webSecurity = true;
    webPreferences.allowRunningInsecureContent = false;
  });

  window.webContents.on('did-attach-webview', (_event, guestContents) => {
    guestContents.setWindowOpenHandler(({ url }) => {
      try {
        const protocol = new URL(url).protocol;
        if (protocol === 'http:' || protocol === 'https:') {
          openExternalLink(url);
        }
      } catch {
        log.warn(`[Main] Ignored malformed Browser Mode popup URL: ${url}`);
      }
      return { action: 'deny' };
    });
  });

  // Auto-open DevTools only when flag is set
  if (featureFlagManager.get<boolean>('devtools.auto-open')) {
    window.webContents.openDevTools({ mode: 'detach' });
  }
  
  // Log console messages
  window.webContents.on('console-message', (event) => {
    log.info(`[Renderer] ${event.message} (${event.sourceId}:${event.lineNumber})`);
  });

  return window;
}

// ============================================================================
// App Initialization (Unified Flow)
// ============================================================================

// Initialize the app exactly once. `app.on('activate')` fires on every macOS
// launch (not just dock clicks) and can race `whenReady().then(initializeApp)`:
// if it lands before the startup window exists, window count is 0 and a second
// concurrent initializeApp ran — two initializeBundledMode passes fighting over
// the singleton BackendManager (spawn/kill/re-spawn ping-pong on :8013,
// destroyed startup window, "did not start within 30s" wedges). Guard all
// entry points through this single promise.
let initPromise: Promise<void> | null = null;
function initializeAppOnce(): Promise<void> {
  if (!initPromise) {
    initPromise = initializeApp()
      .catch((error) => {
        log.error('[Main] initializeApp failed:', error);
      })
      .finally(() => {
        // Reset once settled so a later dock-click with no windows can revive
        // the app (the original activate behavior) — only concurrent calls
        // during boot share the in-flight promise.
        initPromise = null;
      });
  }
  return initPromise;
}

async function initializeApp(): Promise<void> {
  log.info('[Main] Initializing Allternit Desktop v' + app.getVersion());
  // Reached from whenReady (after the Keychain gate) and from a dock click
  // (activate); either way nothing below may read a secret mid-unlock.
  await secretsReady();
  // Voice is an optional local capability: start it automatically, but never
  // prevent the rest of the desktop from opening if model initialization fails.
  if (!process.env.ALLTERNIT_DISABLE_VOICE) {
    void voiceManager.start().catch((error) => {
      log.warn('[Main] Voice service unavailable; continuing without Voice Mode:', error);
    });
  } else {
    log.info('[Main] Voice service disabled via ALLTERNIT_DISABLE_VOICE');
  }

  // Phones paired earlier reconnect in the background; nothing starts for users who never paired one.
  void phoneService.initIfPaired();

  // phone-remote server (Fabric desktop viewer proxies /frame + /hello to
  // 127.0.0.1:8477). Independent of auth — the viewer needs the server
  // regardless of sign-in state. Non-fatal: the app must still render if it
  // cannot start; a foreign :8477 listener is adopted, never killed.
  if (!process.env.ALLTERNIT_DISABLE_PHONE_REMOTE) {
    void phoneRemoteManager.setSharing(store.get('screenSharingEnabled') === true)
      .then(() => phoneRemoteManager.ensureStarted()).catch((error) => {
      log.warn('[Main] phone-remote unavailable; continuing without it:', error);
    });
  } else {
    log.info('[Main] phone-remote disabled via ALLTERNIT_DISABLE_PHONE_REMOTE');
  }
  
  const backendConfig = store.get('backend');
  
  // Local smoke-test convenience: force development mode to skip bundled backend boot.
  if (process.env.ALLTERNIT_FORCE_DEV_MODE === '1') {
    log.info('[Main] ALLTERNIT_FORCE_DEV_MODE=1 — forcing development mode');
    await initializeDevelopmentMode();
    return;
  }

  // Determine which mode to use
  const effectiveMode = backendConfig?.mode ?? (isDev ? 'development' : 'bundled');
  if (effectiveMode === 'development') {
    // Development mode - connect to the local Gizzi runtime
    await initializeDevelopmentMode();
  } else if (effectiveMode === 'remote' && backendConfig?.remoteUrl) {
    // Remote mode - connect to user VPS
    await initializeRemoteMode(backendConfig.remoteUrl);
  } else {
    // Bundled mode - manage local backend
    await initializeBundledMode();
  }
}

async function initializeBundledMode(): Promise<void> {
  log.info('[Main] Bundled mode - managing local backend');
  if (app.isPackaged && osHostPlan.runtimePackages) {
    // Pick the runtime package (allternit-api, gizzi-code, screens) before any of it starts.
    await runtimePackages().prepareForLaunch().catch((err) => log.warn('[Runtime] prepare failed, using bundled runtime:', err));
  }
  
  // Show startup window: full onboarding wizard on first launch / when signed
  // out, plain loading screen for returning signed-in users. Self-hosted
  // builds have no Clerk credentials and never pair with Allternit Cloud, so
  // they always skip straight to the loading screen and into the platform —
  // otherwise they'd sit at "Waiting for browser login..." forever.
  const selfHosted = isSelfHostedBuild();
  const showStartupWizard = osHostPlan.startupWizard && !selfHosted && !HEADLESS && (!store.get('startupWizardCompleted') || !authManager.hasSession());
  log.info(`[Main] Startup window: ${showStartupWizard ? 'onboarding wizard' : 'loading only'}${selfHosted ? ' (self-hosted)' : ''}${osHostPlan.osHost ? ' (OS host)' : ''}`);
  splashWindow = keepHiddenWhileInBackground(keepHiddenIfHeadless(createStartupWindow({ initialStep: showStartupWizard ? 'welcome' : 'loading' })));
  appWindowOpened = true;
  // Device pairing is independent of local service readiness. Start waiting
  // immediately so the user can approve in parallel while the runtime boots.
  // Headless computers skip the wizard but still sign in: the startup gate is
  // where a provisioned computer redeems /etc/allternit/bootstrap.json.
  const startupSignIn = showStartupWizard || (HEADLESS && !selfHosted)
    ? authManager.waitForStartupSignIn(splashWindow)
    : Promise.resolve(null);
  const updateSplash = (status: string, progress?: number) => {
    sendToSplash('status', status);
    if (progress !== undefined) {
      sendToSplash('progress', progress);
    }
  };
  // Reset service state at start of bundled mode initialization
  serviceState = {
    api: { status: 'pending', detail: 'Starting…' },
    gateway: { status: 'pending', detail: 'Starting…' },
    gizzi: { status: 'pending', detail: 'Starting…' },
    fabricWorker: { status: 'pending', detail: 'Waiting…' },
    office: { status: 'pending', detail: 'Waiting…' },
    connector: { status: 'pending', detail: 'Waiting…' },
    platform: { status: 'pending', detail: 'Waiting…' },
    research: { status: 'pending', detail: 'Waiting…' },
  };
  pushServiceState = () => {
    sendToSplash('services', serviceState);
  };
  pushServiceState();
  
  try {
    log.info('[Main] Starting initialization sequence...');
    // Step 1 — connector sidecar (open-connector, ephemeral loopback port).
    // allternit-api's connector routes proxy to this and gizzi-code's Lens
    // vault connectors call it directly — it must be up BEFORE both so
    // their env gets the real announced URL. Non-fatal if it fails
    // (connector-backed sources stay unavailable).
    {
      connectorSidecarManager.onDegraded(() => {
        serviceState.connector = { status: 'down', detail: 'Connector unavailable — restart the app' };
        pushServiceState();
      });
      const sidecarEnv = authManager.getConnectorSidecarEnvironment();
      try {
        const connectorUrl = await connectorSidecarManager.start({
          encryptionKey: authManager.getPlatformEncryptionEnvironment().ALLTERNIT_ENCRYPTION_KEY,
          adminToken: sidecarEnv.ALLTERNIT_CONNECTOR_SIDECAR_ADMIN_TOKEN,
          runtimeToken: sidecarEnv.ALLTERNIT_CONNECTOR_SIDECAR_RUNTIME_TOKEN,
        });
        log.info('[Main] Connector sidecar started successfully');
        serviceState.connector = { status: 'up', detail: `Connected on ${connectorUrl}` };
        pushServiceState();
      } catch (sidecarErr) {
        log.warn('[Main] Connector sidecar failed to start, continuing without it:', sidecarErr);
        serviceState.connector = { status: 'down', detail: 'Connector unavailable' };
        pushServiceState();
      }
    }

    // Step 1.5–1.7 — runtime sidecars, all CONCURRENTLY. The connector sidecar
    // above had to be first (API + gizzi env depend on its announced URL);
    // these five are independent of each other. Each task owns its
    // serviceState update, never throws, and resolves null when degraded —
    // the API below only needs gizziUrl, localEngineUrl, and the launch
    // environments from the driver/ACU managers.
    updateSplash('Starting services…', 10);
    // System One + Laya (Q28/Q29): S1 server now, Laya once installed (first run
    // installs it in the background). Never awaited: app start never waits on
    // it; failures land in system-one:get-status. Started this early so Laya is
    // ready for the first decisions (the API's "auto" S1 backend uses it once healthy).
    void systemOne.startWithApp();
    // Files drive (macOS): each computer as a Finder location. Never awaited;
    // it needs only the account, and failures land in files-drive:status.
    filesDriveManager.start();
    const gizziTask = (async (): Promise<string | null> => {
      try {
        const url = await startGizziRuntime();
        activeBackendUrl = url;
        updateSidecarConfig(url);
        log.info('[Main] Gizzi-code started successfully');
        serviceState.gizzi = { status: 'up', detail: `Connected on ${url}` };
        pushServiceState();
        void meshManager.start().catch((error) => {
          log.warn('[Mesh] Fabric mesh unavailable (relay still works):', error);
        });
        return url;
      } catch (gizziErr) {
        log.warn('[Main] Gizzi-code failed to start, continuing without AI runtime:', gizziErr);
        serviceState.gizzi = { status: 'down', detail: `Failed to start on ${PORTS.GIZZI}` };
        pushServiceState();
        return null;
      }
    })();
    const officeTask = (async (): Promise<void> => {
      try {
        const engineUrl = await officeEngineManager.start();
        if (engineUrl) {
          log.info(`[Main] Office engine ready (${officeEngineManager.getMode()}) at ${engineUrl}`);
          serviceState.office = { status: 'up', detail: `Connected on ${engineUrl}` };
        } else {
          log.warn('[Main] Office engine unavailable, continuing without it');
          serviceState.office = { status: 'down', detail: 'Unavailable — restart the app' };
        }
      } catch (officeErr) {
        log.warn('[Main] Office engine failed to start, continuing without it:', officeErr);
        serviceState.office = { status: 'down', detail: 'Unavailable — restart the app' };
      }
      pushServiceState();
    })();
    const driverTask = (async () => {
      try {
        // Spawn the embedded driver from the GUI app itself so macOS attributes
        // both privacy grants to Allternit, then give the backend only its socket.
        const driver = await computerUseDriverManager.start();
        if (!driver.running) {
          log.warn('[Main] Embedded computer-use driver unavailable:', driver.error);
        }
        return driver;
      } catch (driverErr) {
        log.warn('[Main] Computer-use driver failed to start, continuing without it:', driverErr);
        return null;
      }
    })();
    // Decision Runtime local scorer: binds at once, installs and downloads its
    // model on the first decision (decision-runtime-manager.ts).
    const decisionsTask = decisionRuntimeManager.start().catch((decisionsErr) => {
      log.warn('[Main] Decision runtime failed to start, continuing without it:', decisionsErr);
      return null;
    });
    const acuTask = (async (): Promise<string | null> => {
      try {
        acuGatewayManager.setDesktopTokenProvider(() => backendManager.ensureDesktopAccessToken());
        const acuUrl = await acuGatewayManager.start();
        if (acuUrl) {
          log.info(`[Main] ACU computer-use gateway ready at ${acuUrl}`);
        } else {
          log.warn('[Main] ACU computer-use gateway unavailable; Open computer will 502 until it is started');
        }
        return acuUrl;
      } catch (acuErr) {
        log.warn('[Main] ACU gateway failed to start, continuing without it:', acuErr);
        return null;
      }
    })();
    // Local engine: allternit-api reads LOCAL_ENGINE_URL at request time (it
    // proxies /api/local-engine/* per request), but readiness is ~1s with the
    // ECONNREFUSED fast-path, so it still starts in the parallel group.
    // A start failure is passed to the API as LOCAL_ENGINE_START_ERROR so Model
    // Lab shows why the engine is missing instead of a bare 502.
    let localEngineStartError = null as string | null;
    const localEngineTask = (async (): Promise<string | null> => {
      try {
        const url = await localEngineManager.ensureStarted();
        log.info(`[Main] Local engine ready at ${url}`);
        return url;
      } catch (engineErr) {
        log.warn('[Main] Local engine failed to start, continuing without it:', engineErr);
        localEngineStartError = (engineErr instanceof Error ? engineErr.message : String(engineErr)).slice(0, 500);
        return null;
      }
    })();
    // Windows: gizzi on PATH via a gizzi.cmd shim + per-user PATH entry
    // (windows-gizzi-path.ts). Independent of the Factory engine starting.
    if (app.isPackaged && process.platform === 'win32') {
      installWindowsGizziOnPath(process.resourcesPath)
        .then((r) => log.info('[Main] gizzi on PATH (Windows):', JSON.stringify(r)))
        .catch((err) => log.warn('[Main] Could not put gizzi on PATH (Windows):', err));
    }
    // Factory engine: allternit-api proxies /api/factory/* to it per request
    // (ALLTERNIT_FACTORY_URL), so it starts in the parallel group. A packaged
    // app also puts `gizzi` on PATH and removes the retired rails/ao tools.
    const factoryTask = (async (): Promise<void> => {
      try {
        const url = await factoryEngineManager.start();
        if (url) {
          log.info(`[Main] Factory engine ready (${factoryEngineManager.getMode()}) at ${url}`);
        } else {
          log.warn('[Main] Factory engine unavailable; /api/factory will answer 502 until it starts');
        }
        // Windows puts gizzi on PATH with a .cmd shim instead
        // (installWindowsGizziOnPath above); ~/.local/bin links are Unix-only.
        // The active runtime package's gizzi when there is one (a runtime
        // update ships a newer gizzi than the app bundle), else the bundled one.
        if (app.isPackaged && process.platform !== 'win32') {
          factoryEngineManager.installCli(bundledGizziBinary(dirname(dirname(runtimeResource('bin', 'gizzi-code')))));
        }
      } catch (factoryErr) {
        log.warn('[Main] Factory engine failed to start, continuing without it:', factoryErr);
      }
    })();
    // Subscription gateway (subs-gateway-manager.ts): phone and desktop-app
    // lanes on this computer. The API only needs its port, reserved here; the
    // gateway itself finishes starting in the background.
    const subsGatewayTask = subsGatewayManager.prepare().then(() => {
      void subsGatewayManager.start();
    });
    const [gizziUrl, , , , localEngineUrl] = await Promise.all([
      gizziTask,
      officeTask,
      driverTask,
      acuTask,
      localEngineTask,
      factoryTask,
      decisionsTask,
      subsGatewayTask,
    ]);

    // Step 2 — allternit-api (Rust operator API, port ${PORTS.API} — VM, rails, terminal)
    const apiStatus = await backendManager.getStatus();
    if (!apiStatus.installed) {
      updateSplash('Setting up Allternit Desktop for the first time…', 30);
    } else if (apiStatus.version && shouldUpdateBackend(apiStatus.version)) {
      updateSplash('Updating Allternit Desktop…', 30);
    } else {
      updateSplash('Starting operator backend…', 30);
    }

    // Remote computers on the mesh: the API reaches their VNC servers through
    // this loopback bridge (mesh-bridge-server.ts).
    const meshBridge = await ensureMeshBridge();

    try {
      await backendManager.ensureBackend({
        gizziUrl,
        gizziPassword: gizziManager.getPassword(),
        gizziUsername: 'gizzi',
        extraEnv: {
          ...(meshBridge ? { ALLTERNIT_MESH_BRIDGE_URL: meshBridge } : {}),
          ...(localEngineUrl ? { LOCAL_ENGINE_URL: localEngineUrl } : {}),
          ...(localEngineStartError ? { LOCAL_ENGINE_START_ERROR: localEngineStartError } : {}),
          ...computerUseDriverManager.getLaunchEnvironment(),
          ...decisionRuntimeManager.getLaunchEnvironment(),
          ...acuGatewayManager.getLaunchEnvironment(),
          ...authManager.getPlatformEncryptionEnvironment(),
          ...authManager.getConnectorSidecarEnvironment(),
          ...authManager.getInternalServiceLaunchEnvironment().api,
        },
      });
    } catch (apiErr) {
      if (osHostPlan.runtimePackages && runtimePackages().failTrial()) {
        // The just-updated runtime would not start: it is marked bad, so relaunch on the previous one.
        log.error('[Runtime] updated runtime failed to start; rolling back and relaunching:', apiErr);
        app.relaunch();
        app.exit(0);
        return;
      }
      const message = (apiErr as Error).message ?? String(apiErr);
      sendToSplash('error', message);
      serviceState.api = { status: 'down', detail: message.slice(0, 120) };
      serviceState.gateway = { status: 'down', detail: message.slice(0, 120) };
      pushServiceState();
      // A runtime update may be the fix for a backend that won't start.
      scheduleRuntimeUpdates();
      throw apiErr;
    }
    serviceState.api = { status: 'up', detail: `Connected on ${URLS.API}` };
    serviceState.gateway = { status: 'up', detail: `Connected on ${URLS.API}` };
    pushServiceState();
    if (osHostPlan.runtimePackages) runtimePackages().confirmHealthy();
    scheduleRuntimeUpdates();
    void registerThisComputer();
    // Again after every restart (crash, watchdog, backend:restart): the API shows
    // this Mac's screen only for the computer registered with the running process.
    backendManager.onReady = () => {
      void registerThisComputer();
      syncScreenNode();
    };
    backendManager.onDown = syncScreenNode;
    syncScreenNode();
    // Stop all hotkey: send a queued Stop all, read breaker.hotkey (stop-all-hotkey.ts).
    void stopAllHotkey.apiUp();
    store.set('backend.lastLocalVersion', PLATFORM_MANIFEST.backend.version);

    // Step 2.5 — managed Fabric Transport worker (consumer-packaged Cowork
    // P1). The desktop owns the worker lifecycle end-to-end: the loopback
    // ensure route mints the gizzi principal credential (returned once), the
    // desktop keeps it in the Keychain-backed secure store, and the bundled
    // gizzi-code binary runs `fabric-worker` with crash-respawn + graceful
    // SIGTERM quit. Degrades visibly, never silently.
    updateSplash('Starting fabric worker…', 60);
    try {
      await startManagedFabricWorker();
    } catch (workerErr) {
      log.warn('[Main] Fabric worker failed to start, continuing without it:', workerErr);
      serviceState.fabricWorker = { status: 'down', detail: 'Worker unavailable — restart the app' };
      pushServiceState();
    }

    updateSplash('Connecting to platform…', 80);

    // Step 3 — Platform URL
    // Dev:        local Next.js dev server on port ${PORTS.DEV_UI}
    // Dev(static): ALLTERNIT_DESKTOP_USE_STATIC_UI forces the dev build to load
    //              the local platform static export instead of the Vite server.
    // Bundled:    Prefer the local static UI build so the desktop app always
    //              ships with the matching platform version and is not at the
    //              mercy of a stale ai.allternit.com deployment. Fall back to
    //              the remote URL only when no local build is present.
    // Offline:    If remote URL is unreachable, fall back to local static files
    //              served by the Rust API at the local API URL.
    // Allow ALLTERNIT_PLATFORM_URL to override the platform URL in dev/bundled
    // mode so local worktree UI builds (e.g. Vite on a non-default port) can be
    // tested without repackaging the desktop.
    let platformUrl: string = process.env.ALLTERNIT_PLATFORM_URL?.trim()
      || (isDev ? URLS.DEV_UI : URLS.PRODUCTION_UI);

    if (isDev && process.env.ALLTERNIT_DESKTOP_USE_STATIC_UI) {
      const localStaticPath = resolveLocalPlatformStaticPath();
      if (localStaticPath) {
        log.info(`[Main] Dev mode forced to local platform static UI from ${localStaticPath}`);
        platformUrl = staticUiUrl();
        serviceState.platform = { status: 'up', detail: 'Local static UI (dev)' };
      } else {
        log.warn('[Main] ALLTERNIT_DESKTOP_USE_STATIC_UI set but no local static UI found; using dev server');
      }
      pushServiceState();
    }

    if (!isDev) {
      // If the operator explicitly set ALLTERNIT_PLATFORM_URL, honor it and
      // skip the local static UI preference. Only fall back to the bundled
      // static UI when no override is set, or when the override URL is
      // unreachable.
      const envPlatformUrl = process.env.ALLTERNIT_PLATFORM_URL;
      const localStaticPath = resolveLocalPlatformStaticPath();
      if (envPlatformUrl) {
        const remoteReachable = await isUrlReachable(envPlatformUrl, 5000);
        if (remoteReachable) {
          log.info(`[Main] Using ALLTERNIT_PLATFORM_URL override: ${envPlatformUrl}`);
          serviceState.platform = { status: 'up', detail: envPlatformUrl };
        } else {
          log.warn(`[Main] ALLTERNIT_PLATFORM_URL ${envPlatformUrl} is unreachable — falling back to local static UI`);
          platformUrl = staticUiUrl();
          serviceState.platform = { status: 'up', detail: 'Offline mode (local static)' };
        }
      } else if (localStaticPath) {
        log.info(`[Main] Using local platform static UI from ${localStaticPath}`);
        platformUrl = staticUiUrl();
        serviceState.platform = { status: 'up', detail: 'Local static UI' };
      } else {
        const remoteReachable = await isUrlReachable(platformUrl, 5000);
        if (!remoteReachable) {
          log.warn(`[Main] Remote platform ${platformUrl} is unreachable — falling back to local static UI`);
          platformUrl = staticUiUrl();
          serviceState.platform = { status: 'up', detail: 'Offline mode (local static)' };
        } else {
          log.warn(`[Main] No local platform static UI found; using remote ${platformUrl}`);
          serviceState.platform = { status: 'up', detail: 'ai.allternit.com' };
        }
      }
      pushServiceState();
    }

    if (isDev) {
      // Write gizzi credentials to a session file so the external dev server can read them.
      const sessionFile = join(os.homedir(), '.allternit', 'gizzi-dev-session.json');
      try {
        await fs.promises.mkdir(dirname(sessionFile), { recursive: true });
        await fs.promises.writeFile(sessionFile, JSON.stringify({
          gizziUrl: gizziUrl ?? URLS.GIZZI,
          gizziPassword: gizziManager.getPassword() ?? '',
          writtenAt: Date.now(),
        }), 'utf8');
        log.info(`[Main] Wrote gizzi dev session credentials to ${sessionFile}`);
      } catch (err) {
        log.warn('[Main] Failed to write gizzi dev session file:', err);
      }
    }

    // Preserve offline/static detail if we fell back; otherwise set the normal label.
    if (!['Offline mode (local static)', 'Local static UI', 'Local static UI (dev)'].includes(serviceState.platform.detail)) {
      serviceState.platform = { status: 'up', detail: isDev ? `Dev on port ${PORTS.DEV_UI}` : 'ai.allternit.com' };
      pushServiceState();
    }

    activePlatformUrl = process.env.ALLTERNIT_PLATFORM_URL || platformUrl;
    platformUiResolved = true;
    log.info(`[Main] Platform URL: ${activePlatformUrl}`);
    // Clerk authenticates the human in the browser. The desktop waits for the
    // separately scoped runtime pairing that was started alongside boot.
    if (showStartupWizard) {
      updateSplash('Waiting for sign-in…');
      await startupSignIn;
      store.set('startupWizardCompleted', true);
    }

    // Complete — the runtime is up. The main window loads immediately; the
    // splash stays on screen only until that window has finished loading AND
    // the folder-grant step (when shown) has resolved.
    sendToSplash('progress', 100);
    sendToSplash('complete');

    mainWindow = createMainWindow();

    log.info(`[Main] Loading platform URL: ${platformUrl}`);

    // Splash dismissal state. Grants never gate launch: the main window loads
    // underneath the splash, and a 15s force-close bounds the wait so the
    // splash (and boot) can never hang on the grant dialog.
    let mainWindowLoaded = false;
    let folderGrantsDone = false;
    let splashClosed = false;
    const maybeCloseSplash = (force = false) => {
      if (splashClosed || (!force && (!mainWindowLoaded || !folderGrantsDone || folderGrantsPending))) return;
      splashClosed = true;
      clearTimeout(splashForceClose);
      // Brief beat so the 'Ready' state paints before the window swaps.
      setTimeout(() => {
        if (splashWindow && !splashWindow.isDestroyed()) {
          splashWindow.close();
        }
        splashWindow = null;
      }, 150);
    };
    const splashForceClose = setTimeout(() => {
      // The force-close must win over a still-pending grant prompt, or the
      // always-on-top splash would sit on top of the loaded app forever when
      // the user walks away from the dialog. Ungranted profiles are simply
      // re-asked on the next launch.
      log.warn('[Main] Splash force-close timer fired (window load or folder grants still pending)');
      maybeCloseSplash(true);
    }, 15_000);

    // Log loading events for debugging
    mainWindow.webContents.on('did-start-loading', () => {
      log.info('[Main] Window started loading');
    });
    mainWindow.webContents.on('did-finish-load', () => {
      if (mainWindow && !isPrePairingPage(mainWindow.webContents.getURL())) workspaceLoadFailed = false;
      prewarmHudWindowSoon();
      pointOverlay.prewarm();
      prewarmControlTraySoon();
      mainWindowLoaded = true;
      log.info('[Main] Window finished loading');
      mainWindow?.show();
      maybeCloseSplash();
      sessionLinkReady = true;
      flushSessionLink();
    });
    mainWindow.webContents.on('did-fail-load', (event, errorCode, errorDescription, validatedURL, isMainFrame) => {
      log.error(`[Main] Window failed to load: ${errorDescription} (${errorCode}) at ${validatedURL}`);
      // The workspace can't open: show "Where Allternit runs" instead of a blank window.
      if (isWorkspaceLoadFailure(errorCode, isMainFrame, validatedURL) && mainWindow && !mainWindow.isDestroyed()) {
        workspaceLoadFailed = true;
        void mainWindow.loadFile(CONNECT_PAGE_PATH, { query: { reason: 'load-failed' } });
      }
    });
    mainWindow.webContents.on('did-navigate', (_event, url) => {
      log.info(`[Main] Window did-navigate: ${url}`);
    });
    mainWindow.webContents.on('did-navigate-in-page', (_event, url) => {
      log.info(`[Main] Window did-navigate-in-page: ${url}`);
    });
    mainWindow.on('close', (event) => {
      log.warn('[Main] mainWindow close event fired', { destroyed: mainWindow?.isDestroyed() });
    });
    mainWindow.webContents.on('dom-ready', () => {
      log.info('[Main] DOM ready');
    });
    
    mainWindow.loadURL(activePlatformUrl);

    // Step 2.9 — folder grants (consumer-packaged Cowork P1). Ask once, while
    // the platform loads underneath, when the profile has no trusted folders
    // yet. Awaited for bookkeeping only — the splash close above does not
    // depend on it beyond the force-close bound.
    void (async () => {
      try {
        await maybeRequestFolderGrants();
      } catch (folderErr) {
        log.warn('[Main] Folder-grant step skipped:', folderErr);
      }
      folderGrantsDone = true;
      maybeCloseSplash();
    })();

    // First launch: used for permission onboarding gating below
    const isFirstLaunch = !store.get('onboardingComplete');

    // Push tunnel state changes to the renderer
    tunnelManager.onStatusChange((state) => {
      broadcastToMainWindows('tunnel:state', state);
    });

    // Fallback: show window after a timeout even if ready-to-show doesn't fire
    setTimeout(() => {
      if (mainWindow && !mainWindow.isVisible()) {
        log.info('[Main] Showing window via timeout fallback');
        mainWindow.show();
      }
    }, 3000);

    // ── First-launch: macOS permission onboarding ─────────────────────────
    // Desktop automation requires Accessibility and Screen Recording.
    // On macOS, guide the user through granting these permissions.
    // The renderer signals readiness via permissionGuide.readyForCheck() when
    // its onboarding wizard reaches the permissions step. We also set a
    // fallback timeout so old platform versions still get guided. Headless
    // computers have nobody to grant anything and must stay windowless.
    if (isFirstLaunch && !HEADLESS) {
      mainWindow.webContents.once('did-finish-load', async () => {
        if (!store.get('permissions').promptedDuringOnboarding) {
          let onboardingStarted = false;
          const startPermissionOnboarding = async () => {
            if (onboardingStarted) return;
            onboardingStarted = true;
            try {
              const result = await runPermissionOnboarding((status) => {
                broadcastToMainWindows('permission-guide:status', status);
              });
              store.set('permissions.promptedDuringOnboarding', true);
              store.set('permissions.lastStatus', {
                accessibility: result.accessibility,
                screenRecording: result.screenRecording,
                checkedAt: new Date().toISOString(),
              });
            } catch (err) {
              log.error('[Main] Permission onboarding failed:', err);
            }
          };

          // Fallback: if the renderer never signals ready, start after 8s.
          setTimeout(() => startPermissionOnboarding(), 8000);

          // Register a one-shot resolver so the global permission-guide:ready-for-check
          // handler can trigger the onboarding flow when the renderer explicitly
          // signals it has reached the permissions step.
          permissionOnboardingResolver = () => {
            startPermissionOnboarding();
          };
        }
      });
    }

    // ── First-launch: optional always-on cloud scheduler daemon ────────────
    // Gizzi Code can run as a background daemon so scheduled tasks and cron
    // jobs survive app restarts. On first launch we ask once.
    if (isFirstLaunch) {
      mainWindow.webContents.once('did-finish-load', async () => {
        try {
          const daemonStatus = await gizziDaemonManager.getStatus();
          if (daemonStatus.installed) return;

          // An Allternit cloud computer autostarts this app and never closes
          // it, so the app's own gizzi runtime already keeps schedules running.
          // Installing the daemon there would only stop and restart gizzi.
          if (isProvisionedMode()) {
            log.info('[Main] Provisioned computer: the app is the always-on runtime; no daemon needed');
            return;
          }

          // The installer script isn't shipped with every build; don't offer
          // a choice that can only fail.
          if (!gizziDaemonManager.resolveInstallScript()) {
            log.info('[Main] Daemon install script not bundled; not offering Cloud Scheduling');
            return;
          }

          const { response } = await dialog.showMessageBox(mainWindow!, {
            type: 'info',
            title: 'Enable Cloud Scheduling?',
            message: 'Allow Allternit to install a small background daemon?',
            detail:
              'This lets Allternit run scheduled tasks and cron jobs even when the desktop app is closed. You can change this anytime in Settings.',
            buttons: ['Enable Scheduling', 'Not Now'],
            defaultId: 0,
            cancelId: 1,
          });

          if (response === 0) {
            await installAlwaysOnGizziRuntime();
          }
        } catch (err) {
          log.error('[Main] Daemon onboarding failed:', err);
        }
      });
    }

    // ── Service Watchdog: Maintain backend health ──────────────────────────
    setInterval(async () => {
      try {
        // A revoked or re-paired account has no event of its own.
        meshManager.syncScreenAccount();
        const status = await backendManager.getStatus();
        if (!status.running) {
          log.warn('[Watchdog] Backend services found stopped, attempting auto-recovery...');
          await backendManager.ensureBackend();
        }
      } catch (err) {
        log.error('[Watchdog] Health check failed:', err);
      }
    }, 30_000);
    
  } catch (error) {
    log.error('[Main] Failed to initialize bundled mode:', error);
    sendToSplash('error', (error as Error).message);

    dialog.showErrorBox(
      'Allternit Desktop Initialization Error',
      `Failed to start Allternit Backend:\n${(error as Error).message}\n\nPlease try again or contact support.`
    );
    
    quitCompletelyNow();
  }
}

async function initializeRemoteMode(remoteUrl: string): Promise<void> {
  log.info('[Main] Remote mode - connecting to', remoteUrl);
  
  // Check connection
  try {
    const response = await fetch(`${remoteUrl}/health`, {
      signal: AbortSignal.timeout(5000)
    });
    
    if (!response.ok) {
      throw new Error('Backend not responding');
    }
    
    // Check version compatibility
    const versionResponse = await fetch(`${remoteUrl}/version`);
    const versionData = await versionResponse.json() as { version: string };
    const version = versionData.version;
    
    if (shouldUpdateBackend(version)) {
      const result = await dialog.showMessageBox({
        type: 'warning',
        title: 'Allternit Desktop Backend Update Required',
        message: `Your remote backend (${version}) does not match Allternit Desktop ${PLATFORM_MANIFEST.backend.version}.`,
        detail:
          'Desktop cannot SSH into the remote host. Update allternit-api on that server to ' +
          `${PLATFORM_MANIFEST.backend.version}, then reconnect. You can keep this mismatched session or switch to the local backend.`,
        buttons: ['Continue Anyway', 'Switch to Local'],
        defaultId: 0,
        cancelId: 0,
      });
      if (result.response === 1) {
        store.set('backend.mode', 'bundled');
        await initializeBundledMode();
        return;
      }
    }
    
    // Track the resolved URL for SDK consumers
    activeBackendUrl = remoteUrl;
    activePlatformUrl = `${remoteUrl}/platform`;
    platformUiResolved = true;

    // Open main window
    mainWindow = createMainWindow();
    mainWindow.loadURL(`${remoteUrl}/platform`);
    mainWindow.show();
    
  } catch (error) {
    log.error('[Main] Remote connection failed:', error);
    
    const result = await dialog.showMessageBox({
      type: 'error',
      title: 'Connection Failed',
      message: `Cannot connect to Allternit Backend at ${remoteUrl}.`,
      buttons: ['Try Again', 'Switch to Local Mode', 'Quit'],
      defaultId: 0,
    });
    
    if (result.response === 0) {
      await initializeRemoteMode(remoteUrl);
    } else if (result.response === 1) {
      store.set('backend.mode', 'bundled');
      await initializeBundledMode();
    } else {
      quitCompletelyNow();
    }
  }
}

async function initializeDevelopmentMode(): Promise<void> {
  const platformUrl = process.env.ALLTERNIT_PLATFORM_URL?.trim() || URLS.DEV_UI;
  activePlatformUrl = platformUrl;
  platformUiResolved = true;
  log.info('[Main] Development mode', { platformUrl });
  activeBackendUrl = URLS.DEV_UI;

  // Show the platform window immediately so the UI is usable while optional
  // runtime services start in the background.
  mainWindow = createMainWindow();
  mainWindow.loadURL(URLS.DEV_UI);
  mainWindow.show();

  // Adopt or start the local Gizzi runtime so the sidecar can broker
  // credential-injected requests via the allternit-gizzi custom protocol.
  // In dev this is best-effort: if no runtime is available the rest of the
  // app still loads.
  try {
    const gizziUrl = await startGizziRuntime();
    updateSidecarConfig(gizziUrl);
    log.info('[Main] Gizzi runtime ready in development mode:', gizziUrl);
  } catch (error) {
    log.warn('[Main] No adoptable Gizzi runtime in development mode; continuing without brokered AI runtime:', error);
  }

  // Reuse the window opened above; a second one would be an orphan that the
  // window registry counts (and it would show tint dots with one window open).
  if (!mainWindow || mainWindow.isDestroyed()) mainWindow = createMainWindow();
  activePlatformUrl = process.env.ALLTERNIT_PLATFORM_URL || platformUrl;
  log.info(`[Main] Dev mode loading platform URL: ${activePlatformUrl}`);
  mainWindow.loadURL(activePlatformUrl);
  mainWindow.webContents.openDevTools();
  mainWindow.show();
}

// ============================================================================
// Extension Bridge — TCP server for native messaging host
// The Chrome extension connects via chrome.runtime.connectNative('com.allternit.desktop').
// Chrome spawns native-host/native-host as a child process; it then connects back
// here over TCP on port EXTENSION_BRIDGE to relay messages bidirectionally.
// ============================================================================

const EXTENSION_BRIDGE_PORT = PORTS.EXTENSION_BRIDGE;

/**
 * Pending HTTP relay requests waiting for a response from the extension.
 * Key = message id sent to the extension; value = resolver function.
 */
const pendingRelayResponses = new Map<string, (data: unknown) => void>();

function startExtensionBridge(): void {
  const server = net.createServer((socket) => {
    log.info('[ExtensionBridge] Native host connected');
    extensionSockets.add(socket);

    // Notify renderer that extension is now connected
    broadcastToMainWindows('extension:status', { connected: true });

    let buffer = '';
    socket.on('data', (data) => {
      buffer += data.toString();
      const lines = buffer.split('\n');
      buffer = lines.pop() ?? '';
      for (const line of lines) {
        if (!line.trim()) continue;
        try {
          const message = JSON.parse(line) as Record<string, unknown>;
          // Forward to renderer
          broadcastToMainWindows('extension:message', message);
          // A paused task: same in-app "needs you" state plus a notification.
          agentAttention.handleExtensionMessage(message);
          // Resolve any pending ACU relay request waiting on this id
          const id = message['id'] as string | undefined;
          if (id && pendingRelayResponses.has(id)) {
            pendingRelayResponses.get(id)!(message);
            pendingRelayResponses.delete(id);
          }
        } catch {
          log.warn('[ExtensionBridge] Unparseable message from native host:', line.slice(0, 100));
        }
      }
    });

    socket.on('close', () => {
      log.info('[ExtensionBridge] Native host disconnected');
      extensionSockets.delete(socket);
      broadcastToMainWindows('extension:status', {
        connected: getConnectedExtensionSockets().length > 0,
      });
    });

    socket.on('error', (err) => {
      log.warn('[ExtensionBridge] Socket error:', err.message);
    });
  });

  server.listen(EXTENSION_BRIDGE_PORT, '127.0.0.1', () => {
    log.info(`[ExtensionBridge] Listening on port ${EXTENSION_BRIDGE_PORT}`);
  });

  server.on('error', (err) => {
    log.warn('[ExtensionBridge] Server error (native host may not be registered):', err.message);
  });
}

// ============================================================================
// ACU Extension Relay — HTTP endpoint for the Computer-Use engine
//
// ACU (Python, port 8760) cannot connect to TCP EXTENSION_BRIDGE directly because that
// port is owned exclusively by this process as a server for the native host.
// Instead ACU POSTs to http://127.0.0.1:ACU_RELAY/extension/send and this handler
// forwards the message onto the extension socket.
//
// Port: ACU_EXTENSION_RELAY_PORT env var, default PORTS.ACU_RELAY
// ============================================================================

const ACU_RELAY_PORT = parseInt(process.env['ACU_EXTENSION_RELAY_PORT'] ?? String(PORTS.ACU_RELAY), 10);

function startAcuExtensionRelay(): void {
  const RELAY_TIMEOUT_MS = parseInt(process.env['ACU_EXTENSION_TIMEOUT_MS'] ?? '15000', 10);

  const server = http.createServer((req, res) => {
    if (req.method === 'POST' && req.url === '/extension/send') {
      let body = '';
      req.on('data', (chunk: Buffer) => { body += chunk.toString(); });
      req.on('end', () => {
        try {
          const message = JSON.parse(body) as Record<string, unknown>;
          if (getConnectedExtensionSockets().length === 0) {
            res.writeHead(503, { 'Content-Type': 'application/json' });
            res.end(JSON.stringify({ ok: false, error: 'extension_not_connected' }));
            return;
          }

          const msgId = message['id'] as string | undefined;
          sendToExtension(message);

          if (!msgId) {
            // Fire-and-forget: no id means caller doesn't expect a correlated response
            res.writeHead(200, { 'Content-Type': 'application/json' });
            res.end(JSON.stringify({ ok: true }));
            return;
          }

          // Wait for correlated response via pendingRelayResponses
          const timer = setTimeout(() => {
            if (pendingRelayResponses.has(msgId)) {
              pendingRelayResponses.delete(msgId);
              res.writeHead(504, { 'Content-Type': 'application/json' });
              res.end(JSON.stringify({ ok: false, error: 'extension_timeout' }));
            }
          }, RELAY_TIMEOUT_MS);

          pendingRelayResponses.set(msgId, (responseData) => {
            clearTimeout(timer);
            res.writeHead(200, { 'Content-Type': 'application/json' });
            res.end(JSON.stringify({ ok: true, data: responseData }));
          });
        } catch {
          res.writeHead(400, { 'Content-Type': 'application/json' });
          res.end(JSON.stringify({ ok: false, error: 'invalid_json' }));
        }
      });
    } else if (req.method === 'GET' && req.url === '/extension/status') {
      const connected = getConnectedExtensionSockets().length > 0;
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ connected }));
    } else {
      res.writeHead(404);
      res.end();
    }
  });

  server.listen(ACU_RELAY_PORT, '127.0.0.1', () => {
    log.info(`[AcuRelay] Extension relay HTTP server listening on port ${ACU_RELAY_PORT}`);
  });

  server.on('error', (err) => {
    log.warn('[AcuRelay] Failed to start extension relay server:', err.message);
  });
}

// ============================================================================
// Quick Chat Mini-Window (Cmd+Shift+A)
// ============================================================================

function createMiniWindow(): BrowserWindow {
  const { workArea } = screen.getPrimaryDisplay();
  const x = Math.round(workArea.x + (workArea.width - MINI_WINDOW_WIDTH) / 2);
  const y = Math.round(workArea.y + (workArea.height - MINI_WINDOW_HEIGHT) / 2);

  const win = new BrowserWindow({
    width: MINI_WINDOW_WIDTH,
    height: MINI_WINDOW_HEIGHT,
    x,
    y,
    minWidth: 480,
    minHeight: 400,
    show: false,
    frame: false,
    resizable: true,
    movable: true,
    alwaysOnTop: true,
    skipTaskbar: true,
    fullscreenable: false,
    maximizable: false,
    transparent: true,
    ...(isMac ? { vibrancy: 'under-window', visualEffectState: 'active' } : {}),
    webPreferences: {
      preload: join(__dirname, '../preload/index.js'),
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: false,
    },
    ...(isMac ? {
      titleBarStyle: 'hidden',
      trafficLightPosition: { x: -100, y: -100 },
      roundedCorners: true,
    } : {}),
  });

  installWillNavigateGuard(win.webContents);
  installWindowOpenGuard(win.webContents);

  const platformUrl = isDev
    ? devUiUrl('/?mini=1')
    : `${activePlatformUrl}/?mini=1`;

  win.loadURL(platformUrl);

  win.on('blur', () => {
    if (!win.webContents.isDevToolsFocused()) win.hide();
  });

  // Hide instead of closing, except when the app quits: a cancelled close
  // here used to swallow every quit once Quick Chat had been opened.
  win.on('close', (e) => {
    if ((app as unknown as { isQuitting?: boolean }).isQuitting) return;
    e.preventDefault();
    win.hide();
  });

  return win;
}

function toggleMiniWindow(): void {
  if (!mayOpenHud(authManager.hasSession())) {
    log.info('[QuickChat] Not opening before pairing');
    return;
  }
  if (!miniWindow || miniWindow.isDestroyed()) {
    miniWindow = createMiniWindow();
    miniWindow.once('ready-to-show', () => {
      miniWindow?.show();
      miniWindow?.focus();
    });
    return;
  }
  if (miniWindow.isVisible() && miniWindow.isFocused()) {
    miniWindow.hide();
  } else {
    miniWindow.show();
    miniWindow.focus();
  }
}

// ============================================================================
// Tray
// ============================================================================

function showConnectionSettings(): void {
  const currentUrl = mainWindow && !mainWindow.isDestroyed() ? mainWindow.webContents.getURL() : '';
  if (connectionSettingsTarget({ platformUiResolved, workspaceLoadFailed, currentUrl }) === 'computers-settings') {
    // Settings › Computers in the app: the one connect kit every surface uses.
    showOrReopenMainWindow();
    const win = mainWindow;
    if (!win || win.isDestroyed()) return;
    const open = () => {
      win.webContents.executeJavaScript(OPEN_COMPUTERS_SETTINGS_SCRIPT).catch((error) => {
        log.warn('[Tray] Could not open Settings › Computers:', error);
      });
    };
    // A window that is still loading mounts the shell after did-finish-load.
    if (win.webContents.isLoading()) win.webContents.once('did-finish-load', () => setTimeout(open, 1500));
    else open();
    return;
  }
  if (!mainWindow || mainWindow.isDestroyed()) {
    mainWindow = createMainWindow();
  }
  mainWindow.show();
  mainWindow.focus();
  mainWindow.loadFile(CONNECT_PAGE_PATH);
}

/** Send a workspace command from the app menu or tray to the main window. */
function sendMenuCommand(command: AppMenuCommand): void {
  showOrReopenMainWindow();
  const send = () => mainWindow?.webContents.send('window:event:menu-command', { command });
  if (mainWindow?.webContents.isLoading()) mainWindow.webContents.once('did-finish-load', send);
  else send();
}

function installAppMenu(): void {
  if (!osHostPlan.dockAndMenu) { Menu.setApplicationMenu(null); return; }
  Menu.setApplicationMenu(buildAppMenu({
    sendCommand: sendMenuCommand,
    quickChat: () => toggleMiniWindow(),
    toggleHud: () => toggleHudWindow(),
    checkForUpdates: () => {
      if (!app.isPackaged) return;
      appUpdater?.check(true);
      void checkRuntimeNow();
    },
    openUrl: (url) => openExternalAllowlisted(url),
    quickChatAccelerator: QUICK_CHAT_HOTKEY,
    hudAccelerator: HUD_HOTKEY,
    newWindow: openNewMainWindow,
    windows: listMainWindows().map((entry) => {
      const title = entry.window.webContents.getTitle().trim();
      const shownTitle = title.length > 40 ? `${title.slice(0, 39)}…` : title;
      return {
        id: entry.window.id,
        label: `${entry.tint} Window ${entry.number}${shownTitle ? ` · ${shownTitle}` : ''}`,
        focused: entry.window === getFocusedMainWindow(),
      };
    }),
    focusWindow: (id) => {
      const target = listMainWindows().find((entry) => entry.window.id === id)?.window;
      if (!target) return;
      if (target.isMinimized()) target.restore();
      target.show();
      target.focus();
    },
  }));
}

/**
 * Menu bar icon. The A:// mark is a template image (macOS tints it for light
 * and dark menu bars). With flag control.tray, click opens the Control popover (PLAN D9: who this
 * computer is, a waiting control request with Allow / Decline, pair with a
 * code); right-click (or Control-click) opens the status menu, which keeps
 * Toggle HUD (flag off: click opens the HUD as before). Menu bar mode keeps its own click: show or hide the main window.
 * Linux AppIndicator sends no click, so its menu has "Open Control".
 */
function createTray(): void {
  if (!osHostPlan.tray) return;
  const buildDir = join(__dirname, '../../build');
  // The black template only works on macOS; it vanishes on a dark Windows or
  // Linux taskbar, so those get the colour app icon.
  const candidates = process.platform === 'darwin'
    ? ['trayTemplate.png', 'tray-icon.png']
    : process.platform === 'win32' ? ['icon.ico', 'icon.png'] : ['icon.png'];
  const iconPath = candidates.map((name) => join(buildDir, name)).find((p) => fs.existsSync(p));
  if (!iconPath) {
    log.warn('[Tray] No tray icon in build/; menu bar icon not shown');
    return;
  }

  // icon.png is 1024 px; Linux status areas draw a tray image at its own size.
  tray = new Tray(iconPath.endsWith('icon.png') ? nativeImage.createFromPath(iconPath).resize({ width: 24, height: 24 }) : iconPath);
  tray.setToolTip('Allternit');
  tray.on('click', () => {
    const prefs = persistedState.get('prefs');
    if (prefs.menuBarMode) {
      // The main window is closed (not hidden) in background mode; a destroyed window throws on isVisible().
      if (mainWindow && !mainWindow.isDestroyed() && mainWindow.isVisible()) mainWindow.hide();
      else showOrReopenMainWindow();
      return;
    }
    // Control popover is behind `control.tray` until ai serves /tray/control.
    if (!featureFlagManager.get<boolean>('control.tray')) {
      toggleHudWindow();
      return;
    }
    // Before pairing there is no account to ask about: open the app (sign-in).
    if (!mayOpenHud(authManager.hasSession())) {
      showOrReopenMainWindow();
      return;
    }
    controlTray.toggle();
  });
  tray.on('right-click', () => {
    if (trayMenu) tray?.popUpContextMenu(trayMenu);
  });
  updateTrayMenu();
}

/** Show the app and open its system drawer (on `tab`, or where it was). */
function openSystemDrawer(tab?: SystemTab): void {
  showOrReopenMainWindow();
  mainWindow?.webContents.send('companion:system-open', tab ?? null);
}

// ─── Meetings presence (tray + macOS menu bar) ──────────────────────────────
// allternit-ai MeetingsHost polls the calls Gizzi is in and reports them
// through window.allternit.meetings.reportPresence; only the main window's top
// frame is trusted, and the payload is reduced to known states and short text.

type MeetingGizzi = 'launching' | 'joining' | 'waiting_admit' | 'live' | 'paused';
interface MeetingPresence { id: string; title: string; gizzi: MeetingGizzi }

const MEETING_STATE_LABEL: Record<MeetingGizzi, string> = {
  launching: 'Joining',
  joining: 'Joining',
  waiting_admit: 'Waiting to be let in',
  live: 'Live',
  paused: 'Not listening',
};
const MEETING_STATE_DOT: Record<MeetingGizzi, string> = {
  launching: '🟡',
  joining: '🟡',
  waiting_admit: '🟠',
  live: '🟢',
  paused: '⚪️',
};

function sanitizeMeetingPresence(value: unknown): MeetingPresence[] {
  const list = (value as { meetings?: unknown } | null)?.meetings;
  if (!Array.isArray(list)) return [];
  const out: MeetingPresence[] = [];
  for (const raw of list.slice(0, 5)) {
    const m = raw as { id?: unknown; title?: unknown; gizzi?: unknown };
    if (typeof m?.id !== 'string' || !/^[A-Za-z0-9-]{1,64}$/.test(m.id)) continue;
    if (typeof m.gizzi !== 'string' || !(m.gizzi in MEETING_STATE_LABEL)) continue;
    const title = typeof m.title === 'string' ? m.title.replace(/\s+/g, ' ').trim() : '';
    out.push({ id: m.id, gizzi: m.gizzi as MeetingGizzi, title: (title || 'Your call').slice(0, 60) });
  }
  return out;
}

/** "Waiting" beats "Live" beats "Joining": the state that needs the person first. */
function meetingMenuBarTitle(list: MeetingPresence[]): string {
  if (list.some((m) => m.gizzi === 'waiting_admit')) return 'Gizzi waiting';
  if (list.some((m) => m.gizzi === 'live' || m.gizzi === 'paused')) return 'Gizzi live';
  if (list.length) return 'Gizzi joining';
  return '';
}

function openMeetingFromTray(meetingId: string): void {
  showOrReopenMainWindow();
  mainWindow?.webContents.send('meetings:open', meetingId);
}

ipcMain.on('meetings:presence', (event, value: unknown) => {
  if (!mainWindow || mainWindow.isDestroyed() || event.sender !== mainWindow.webContents || event.senderFrame !== event.sender.mainFrame) return;
  const next = sanitizeMeetingPresence(value);
  if (JSON.stringify(next) === JSON.stringify(meetingPresence)) return;
  meetingPresence = next;
  void updateTrayMenu();
});

// ─── Presence bridge (D2-13a; preload presenceAPI, presence.ts) ─────────────
// The app window may ask for Touch ID / Windows Hello (lock card). It gets
// {ok, method} only; presence proofs stay in the protocol handler below.
registerPresenceIpc(ipcMain, (event) => Boolean(
  mainWindow && !mainWindow.isDestroyed()
  && event.sender === mainWindow.webContents
  && event.senderFrame === mainWindow.webContents.mainFrame,
));

async function updateTrayMenu(): Promise<void> {
  // Runs every 10 s and on every change of account, so a sign-in turns the key on here.
  syncGizziHotkey();
  if (!tray) return;

  const backend = store.get('backend');
  const status = await backendManager.getStatus();
  
  const statusIcon = status.running ? '🟢' : '🔴';
  const modeLabel = backend.mode === 'bundled' ? 'Local' : 
                    backend.mode === 'remote' ? 'VPS' : 'Dev';

  // Desktop permission status for tray indicator
  let permItem: Electron.MenuItemConstructorOptions | undefined;
  const perm = store.get('permissions')?.lastStatus;
  const hasIssue = perm && (perm.accessibility === 'denied' || perm.screenRecording === 'denied');
  const allOk = perm && perm.accessibility !== 'denied' && perm.screenRecording !== 'denied';
  permItem = {
    label: hasIssue ? '⚠️ Check Permissions' : allOk ? '✅ Permissions OK' : '🔍 Check Permissions',
    click: async () => {
      showOrReopenMainWindow();
      const status = await checkPermissions();
      store.set('permissions.lastStatus', { ...status, checkedAt: new Date().toISOString() });
      broadcastToMainWindows('permission-guide:status', status);
      if (status.accessibility === 'denied') {
        await presentGuide('accessibility');
      } else if (status.screenRecording === 'denied') {
        await presentGuide('screen-recording');
      }
    },
  };

  // System drawer (Settings → Developer): what needs you and what broke,
  // each opening the drawer on its tab. Only while that setting is on.
  const system = desktopCompanion.system();
  const systemSection: Electron.MenuItemConstructorOptions[] = system.enabled
    ? [
        { label: 'System', enabled: false },
        ...system.items.map((item): Electron.MenuItemConstructorOptions => ({
          label: `${item.tone === 'error' ? '🔴' : '🟠'} ${item.text}`,
          click: () => openSystemDrawer(item.tab),
        })),
        { label: 'Open System Drawer', accelerator: 'CmdOrCtrl+J', registerAccelerator: false, click: () => openSystemDrawer() },
        { type: 'separator' },
      ]
    : [];

  // Meetings (behind the web app's `meetings` flag; empty when it is off).
  const meetingsSection: Electron.MenuItemConstructorOptions[] = meetingPresence.length
    ? [
        { label: 'Meetings', enabled: false },
        ...meetingPresence.map((m): Electron.MenuItemConstructorOptions => ({
          label: `${MEETING_STATE_DOT[m.gizzi]} ${MEETING_STATE_LABEL[m.gizzi]}: ${m.title}`,
          click: () => openMeetingFromTray(m.id),
        })),
        { type: 'separator' },
      ]
    : [];

  // Live links: each running share with its own Stop. Stop revokes it.
  const liveShares = shareManager.list().filter((share) => share.state !== 'stopped');
  const liveLinksSection: Electron.MenuItemConstructorOptions[] = liveShares.length
    ? [
        { label: `Live links (${liveShares.length})`, enabled: false },
        ...liveShares.map((share): Electron.MenuItemConstructorOptions => ({
          label: `Stop ${share.label || share.subdomain}`,
          click: () => { void shareManager.stop(share.id); },
        })),
        { type: 'separator' },
      ]
    : [];

  // Island bar (flag bar.island): live jobs as dot rows, and "Open Island bar"
  // (the only way in on Linux Wayland without the hotkey, PLAN D14).
  const islandSection: Electron.MenuItemConstructorOptions[] = featureFlagManager.get<boolean>('bar.island') === true
    ? [
        ...islandPill.liveJobs().map((job): Electron.MenuItemConstructorOptions => ({
          label: barJobTrayLabel(job),
          click: () => islandBar.open(),
        })),
        { label: 'Open Island bar', click: () => islandBar.open() },
        { type: 'separator' },
      ]
    : [];

  // Start anywhere D5: while Quit keeps the app reachable, the tray says so and offers the real quit.
  const stayReachable = backgroundModeAvailable();
  const reachableSection: Electron.MenuItemConstructorOptions[] = stayReachable
    ? [
        { label: authManager.isRelayOpen() ? 'Reachable from your devices' : 'Connecting to your devices…', enabled: false },
        { type: 'separator' },
      ]
    : [];

  // Linux AppIndicator sends no tray click, so the popover opens from here
  // (PLAN D9). Other OSes open it with a left click.
  const controlSection: Electron.MenuItemConstructorOptions[] = process.platform === 'linux' && featureFlagManager.get<boolean>('control.tray') && mayOpenHud(authManager.hasSession())
    ? [
        {
          label: controlPending > 0 ? `Open Control (${controlPending} waiting)` : 'Open Control',
          click: () => controlTray.open(),
        },
        { type: 'separator' },
      ]
    : [];

  const template: Electron.MenuItemConstructorOptions[] = [
    { label: 'Allternit Desktop', enabled: false },
    { type: 'separator' },
    ...controlSection,
    ...reachableSection,
    ...islandSection,
    ...meetingsSection,
    ...systemSection,
    { label: `${statusIcon} ${status.running ? 'Running' : 'Stopped'}`, enabled: false },
    { label: `Mode: ${modeLabel}`, enabled: false },
    { type: 'separator' },
    {
      label: 'Connection Settings...',
      click: () => {
        showConnectionSettings();
      },
    },
    ...(permItem ? [permItem, { type: 'separator' as const }] : []),
    { label: 'Open Allternit', click: () => showOrReopenMainWindow() },
    ...liveLinksSection,
    { label: 'Show Desktop Pet', click: () => desktopCompanion.show() },
    { label: 'Desktop Pet Settings…', click: () => desktopCompanion.settings() },
    { label: 'Reset Pet Position', click: () => desktopCompanion.reset() },
    {
      // Opens the popped-out Allternit Office window (the ACI rail's bottom
      // tab) — the renderer routes the 'launcher' target there.
      label: 'Allternit Office',
      click: () => openOfficeTarget('launcher'),
    },
    { label: 'Quick Chat', accelerator: QUICK_CHAT_HOTKEY, click: () => toggleMiniWindow() },
    { label: 'Toggle HUD', accelerator: HUD_HOTKEY, click: () => toggleHudWindow() },
    // A global chord another app already owns never fires; say so here
    // instead of leaving the shortcut silently dead (Settings shows it too).
    ...hudHotkeyConflicts().map((accelerator) => ({
      label: `${accelerator.replace('CommandOrControl', isMac ? 'Cmd' : 'Ctrl')} is in use by another app`,
      enabled: false,
    })),
    { type: 'separator' },
    stayReachable
      ? { label: 'Quit and go offline', click: () => quitCompletelyNow() }
      : { label: 'Quit', click: () => app.quit() },
  ];

  trayMenu = Menu.buildFromTemplate(template);
  // macOS menu bar: a short word next to the icon while Gizzi is in a call.
  // A waiting control request puts its count first.
  if (process.platform === 'darwin') tray.setTitle(controlTrayTitle(controlPending, meetingMenuBarTitle(meetingPresence)));
  // Tray dot while a bar job runs or an ask waits: the tooltip on every OS
  // (the menu rows carry the coloured dot; there is no pill on Linux Wayland).
  const liveBarJobs = featureFlagManager.get<boolean>('bar.island') === true ? islandPill.liveJobs() : [];
  tray.setToolTip(controlTrayTooltip(controlPending, liveBarJobs.length ? `Allternit · ${barJobTrayLabel(liveBarJobs[0]!)}` : 'Allternit'));
  // macOS: left click is the Control popover, so the menu pops up on right-click only.
  if (process.platform !== 'darwin') tray.setContextMenu(trayMenu);
}

// ============================================================================
// App Lifecycle
// ============================================================================

const gotTheLock = app.requestSingleInstanceLock();
if (!gotTheLock) {
  app.quit();
  process.exit(0);
}

function extractProtocolUrl(argv: string[]): string | null {
  return argv.find((value) => value.startsWith('allternit://')) ?? null;
}

function registerProtocolHandler(): void {
  const success = process.defaultApp
    ? app.setAsDefaultProtocolClient('allternit', process.execPath, [process.argv[1]!])
    : app.setAsDefaultProtocolClient('allternit');

  log.info('[Main] Protocol handler registration attempted', {
    success,
    isDefaultProtocolClient: app.isDefaultProtocolClient('allternit'),
    defaultApp: process.defaultApp,
    execPath: process.execPath,
    argv1: process.argv[1] ?? null,
  });

  if (process.defaultApp) {
    return;
  }
}

// Register protocol handler as early as possible (before ready)
registerProtocolHandler();

// URLs received before authManager.initialize() completes are buffered here.
let earlyProtocolUrl: string | null = null;
let authManagerReady = false;

// A session link that arrived before the window finished loading opens once it has.
let pendingSessionLink: string | null = null;
let sessionLinkReady = false;
function flushSessionLink(): void {
  const id = pendingSessionLink;
  if (!id || !mainWindow || !sessionLinkReady) return;
  pendingSessionLink = null;
  void mainWindow.webContents
    .executeJavaScript(
      `window.dispatchEvent(new CustomEvent('allternit:open-session-link', { detail: { sessionId: ${JSON.stringify(id)} } }))`,
    )
    .catch((error) => log.warn('[Main] session link dispatch failed', error));
}

async function handleProtocolCallback(url: string | null): Promise<void> {
  if (!url) return;
  log.info('[Main] handleProtocolCallback:', url);

  // Platform deep links handled directly by the desktop shell.
  if (url === 'allternit://hud' || url === 'allternit://open/hud') {
    toggleHudWindow();
    return;
  }

  // Island bar (flag bar.island): allternit://bar toggles the bar;
  // allternit://bar?app=stripe&tool=create_refund&v.amount=320 opens it with
  // those blanks filled (only app, tool and v.<field> pass through). This is
  // the way in on Linux Wayland, where there is no global hotkey (PLAN D14).
  if (isIslandBarDeepLink(url)) {
    if (featureFlagManager.get<boolean>('bar.island') !== true) {
      log.info('[IslandBar] allternit://bar ignored: flag bar.island is off');
      return;
    }
    // The bar needs the session (pairing check); a cold-start link waits for it.
    if (!authManagerReady) {
      earlyProtocolUrl = url;
      return;
    }
    const query = islandBarDeepLinkQuery(url);
    if (query) islandBar.open(query);
    else islandBar.toggle();
    return;
  }

  // A:// Studio (Design mode) deep link from gizzi-code's `/design` command:
  // allternit://design?prompt=... (allternit-dev:// in dev builds). Opens the
  // design window at /design, carrying the prompt into the studio composer.
  if (
    url.startsWith('allternit://design') ||
    url.startsWith('allternit-dev://design')
  ) {
    let prompt: string | null = null;
    try {
      prompt = new URL(url).searchParams.get('prompt');
    } catch {
      prompt = null;
    }
    openDesignStudio(prompt);
    return;
  }

  // `/desktop` in a Gizzi terminal: allternit://session?id=ses_… opens that
  // live terminal session in the main window (the app's session-link event,
  // same as a `/?session=` link; see allternit-ai src/lib/session-deep-link.ts).
  if (url.startsWith('allternit://session') || url.startsWith('allternit-dev://session')) {
    let id: string | null = null;
    try {
      id = new URL(url).searchParams.get('id');
    } catch {
      id = null;
    }
    if (id && /^ses_[A-Za-z0-9]{1,64}$/.test(id)) {
      pendingSessionLink = id;
      if (mainWindow) {
        if (mainWindow.isMinimized()) mainWindow.restore();
        mainWindow.show();
        mainWindow.focus();
      }
      flushSessionLink();
    }
    return;
  }

  // Model deep links from a Freeweights page: allternit://open?model=<id> and
  // allternit://open?view=model-lab&model=<id>. Loaded into the main window as
  // the same ?model= / ?view= params the web app reads (model-link.ts). Bad
  // ids are dropped, never passed on.
  if (isModelLink(url)) {
    const target = modelLinkTarget(activePlatformUrl, url);
    if (!target) {
      log.warn('[Main] rejected model link');
      return;
    }
    if (!mainWindow || mainWindow.isDestroyed()) mainWindow = createMainWindow();
    void mainWindow.loadURL(target);
    if (mainWindow.isMinimized()) mainWindow.restore();
    mainWindow.show();
    mainWindow.focus();
    return;
  }

  // allternit://artifact/<id> (a plan or page link from Gizzi, a phone, a
  // share): focus the main window and load /?artifact=<id>. Bad ids are
  // dropped; see artifact-link.ts.
  if (isArtifactLink(url)) {
    const target = artifactLinkTarget(activePlatformUrl, url);
    if (!target) {
      log.warn('[Main] rejected artifact link');
      return;
    }
    if (!mainWindow || mainWindow.isDestroyed()) mainWindow = createMainWindow();
    void mainWindow.loadURL(target);
    if (mainWindow.isMinimized()) mainWindow.restore();
    mainWindow.show();
    mainWindow.focus();
    return;
  }

  // An installed app's launcher (Windows Start menu, Linux .desktop):
  // allternit://app/<slug>. Only the slug is used; see app-link.ts.
  if (isAppLink(url)) {
    const slug = appSlugFromLink(url);
    if (slug) void openInstalledApp(slug);
    else log.warn('[Main] rejected app link');
    return;
  }

  // `gizzi login` from a terminal on this Mac: allternit://pair?code=ABCD-1234
  // opens the pairing approval page in the signed-in app, so the terminal
  // uses the same account with one click instead of a second browser sign-in.
  if (isPairingLink(url)) {
    const code = pairingCodeFromUrl(url);
    if (code) openPairingApproval(code);
    return;
  }

  // Buffer if auth manager hasn't initialized yet — will be flushed after initialize()
  if (!authManagerReady) {
    log.info('[Main] Auth manager not yet initialized — buffering URL');
    earlyProtocolUrl = url;
    return;
  }

  try {
    await teardownAciImages();
    const handled = await authManager.handleCallbackUrl(url);
    log.info('[Main] handleCallbackUrl result:', handled);
    if (handled && mainWindow) {
      if (mainWindow.isMinimized()) mainWindow.restore();
      mainWindow.show();
      mainWindow.focus();
    }
  } catch (error) {
    log.error('[Main] Failed to handle auth callback URL:', error);
    dialog.showErrorBox('Authentication Error', (error as Error).message);
  }
}

// Register allternit-api as a privileged scheme so it supports fetch() and CORS.
// Must happen before app ready.
protocol.registerSchemesAsPrivileged([
  // Build-output previews (artifact-preview-host): a real origin of their
  // own so a page gets its own CSP instead of inheriting the app's.
  { scheme: PREVIEW_SCHEME, privileges: { standard: true, secure: true } },
  {
    scheme: 'allternit-api',
    privileges: {
      secure: true,
      supportFetchAPI: true,
      corsEnabled: true,
      standard: true,
    },
  },
  {
    scheme: 'allternit-gizzi',
    privileges: {
      secure: true,
      supportFetchAPI: true,
      corsEnabled: true,
      standard: true,
    },
  },
]);

// On macOS, open-url fires during will-finish-launching (before ready).
// Registering here is the documented correct place for this event.
app.on('will-finish-launching', () => {
  app.on('open-url', (event, url) => {
    log.info('[Main] open-url fired:', url);
    event.preventDefault();
    void handleProtocolCallback(url);
  });
});

app.on('second-instance', (_event, argv) => {
  const url = extractProtocolUrl(argv);
  log.info('[Main] second-instance fired, URL:', url);
  void handleProtocolCallback(url);
  // File-association launch (Windows/Linux pass the file in argv).
  const officeFile = extractOfficeFileArg(argv);
  if (officeFile) openOfficeWithFile(officeFile);
  // Opening the app again while it runs in the background brings it back.
  if (backgroundMode || (mainWindow && !mainWindow.isDestroyed())) showOrReopenMainWindow();
});

// macOS file association ("Open with Allternit").
app.on('open-file', (event, filePath) => {
  event.preventDefault();
  log.info('[Main] open-file:', filePath);
  if (app.isReady()) {
    openOfficeWithFile(filePath);
  } else {
    app.whenReady().then(() => openOfficeWithFile(filePath));
  }
});

const KEYCHAIN_PROMPT_TEXT = 'macOS is asking for permission. Click Always Allow.';
const KEYCHAIN_WINDOW_DELAY_MS = 1_500;
const KEYCHAIN_LOG_INTERVAL_MS = 10_000;
/** True while startup waits on the Keychain: nothing has started, so quit must not wait on cleanup. */
let keychainGateOpen = false;

/**
 * One Keychain unlock attempt. The addon reads the item on its own thread, so
 * the event loop (timers, windows, Quit) keeps running while macOS shows its
 * prompt. A small window explains the prompt if it hasn't resolved in 1.5 s.
 */
async function waitForKeychainUnlock(): Promise<'ready' | 'unavailable'> {
  const started = Date.now();
  let early: BrowserWindow | null = null;
  const showTimer = setTimeout(() => {
    early = keepHiddenIfHeadless(createStartupWindow({ initialStep: 'loading' }));
    // Never float above the macOS permission dialog.
    early.setAlwaysOnTop(false);
    early.webContents.on('did-finish-load', () => {
      if (early && !early.isDestroyed()) early.webContents.send('status', KEYCHAIN_PROMPT_TEXT);
    });
  }, KEYCHAIN_WINDOW_DELAY_MS);
  const heartbeat = setInterval(() => {
    log.info(`[Keychain] waiting for macOS permission (${Math.round((Date.now() - started) / 1000)}s)`);
  }, KEYCHAIN_LOG_INTERVAL_MS);
  try {
    return await osCryptReady();
  } finally {
    clearTimeout(showTimer);
    clearInterval(heartbeat);
    const win = early as BrowserWindow | null;
    if (win && !win.isDestroyed()) win.destroy();
  }
}

/**
 * Startup Keychain gate (packaged macOS only; dev and other platforms unlock
 * lazily). Returns false when the user chose Quit. When the Keychain stays
 * unavailable and sealed secrets exist, continuing would make them look
 * missing (re-pair, new keys), so the user picks Try again or Quit. With
 * nothing sealed on disk the app continues without OS encryption, as before.
 */
async function passKeychainGate(): Promise<boolean> {
  if (!app.isPackaged || !isMac) return true;
  keychainGateOpen = true;
  try {
    for (;;) {
      if ((await waitForKeychainUnlock()) === 'ready') return true;
      const state = osCryptState();
      if (!hasKeychainSealedSecrets()) {
        log.warn(`[Keychain] unavailable (${state}); nothing sealed on disk, continuing without OS encryption`);
        return true;
      }
      log.warn(`[Keychain] unavailable (${state}) with sealed secrets on disk; asking the user`);
      const { response } = await dialog.showMessageBox({
        type: 'warning',
        buttons: ['Try again', 'Quit'],
        defaultId: 0,
        cancelId: 1,
        message: 'Allternit needs access to the macOS Keychain',
        detail:
          'Your sign-in and saved keys are locked in the Keychain. Click Try again, then click Always Allow when macOS asks. Nothing has been changed.',
      });
      if (response !== 0) {
        quitCompletelyNow();
        return false;
      }
    }
  } finally {
    keychainGateOpen = false;
  }
}

app.whenReady().then(async () => {
  console.log('[Main] App is ready...');

  // Linux AppImage started without the Chromium sandbox (user namespaces
  // blocked): offer the AppArmor fix and relaunch, or keep going with one
  // notice. Before any window, so a relaunch never shows a half-started app.
  if (!(await passAppImageSandboxGate(log))) return;

  // Phase 0 convenience hook: open the Allternit Docs editor on startup
  // when explicitly requested (e.g. dev smoke test). Delivered to the main
  // window (queued until it has loaded).
  if (process.env.ALLTERNIT_OPEN_DOCS_ON_START) {
    openOfficeTarget('docs');
  }

  // Cold-start file association (Windows/Linux first instance).
  const officeFileArg = extractOfficeFileArg(process.argv);
  if (officeFileArg) {
    openOfficeWithFile(officeFileArg);
  }

  // Packaged macOS: unlock the Keychain (off the main thread) before anything
  // reads a sealed secret. Must precede authManager.initialize() and, through
  // initializeAppOnce(), runtimePackages().prepareForLaunch().
  if (!(await passKeychainGate())) return;

  console.log('[Main] Initializing auth manager...');
  await authManager.initialize();
  authManagerReady = true;
  // Files drive Explorer locations (Windows only, behind the files_drive flag).
  filesDriveWinManager.start();
  const startupBackend = store.get('backend');
  void authManager.updateBackendProfile({
    mode: startupBackend.mode,
    remoteUrl: startupBackend.remoteUrl,
  });

  // Flush any URL that arrived before initialize() completed
  const urlToProcess = earlyProtocolUrl ?? extractProtocolUrl(process.argv);
  earlyProtocolUrl = null;
  if (urlToProcess) {
    console.log('[Main] Processing buffered/startup protocol URL...');
    void handleProtocolCallback(urlToProcess);
  }

  console.log('[Main] Registering allternit-api protocol handler...');
  protocol.handle(PREVIEW_SCHEME, (request) => servePreview(request.url));

  protocol.handle('allternit-api', async (request) => {
    const url = new URL(request.url);
    const deleteCheck = request.method === 'OPTIONS' ? () => {} : guardProtocolDelete(request, url, isTrustedAppUrl);
    if (url.hostname === 'local' && url.pathname.startsWith('/aci-images/')) {
      const caller = request.headers.get('origin');
      const referrer = request.headers.get('referer');
      if (!(caller && caller !== 'null' && isTrustedAppUrl(caller)) && !(referrer && isTrustedAppUrl(referrer))) return new Response(null, { status: 403 });
      if (request.method !== 'GET') return new Response(null, { status: 405 });
      const identity = authManager.getSessionSnapshot()?.userId;
      const bytes = await readAciImageArtifact(url.pathname.slice('/aci-images/'.length), identity);
      if (!bytes || identity !== authManager.getSessionSnapshot()?.userId) return new Response(null, { status: 404 });
      return new Response(new Uint8Array(bytes), { headers: { 'Content-Type': 'image/png', 'Cache-Control': 'no-store', 'X-Content-Type-Options': 'nosniff', 'Access-Control-Allow-Origin': caller && caller !== 'null' ? caller : 'null', 'Vary': 'Origin' } });
    }
    // D16: the window's person-act marker rides in the URL because Chromium
    // drops custom headers on the /api redirect; never forwarded as-is.
    const personMarked = takeDesktopProofParam(url);
    const pathAndQuery = `${url.pathname}${url.search}`;
    const isCloud = url.hostname === 'cloud' || url.host === 'cloud';
    const targetUrl = isCloud ? `${URLS.CLOUD_API}${pathAndQuery}` : apiUrl(pathAndQuery);

    // CORS preflight for custom-protocol cross-origin requests
    if (request.method === 'OPTIONS') {
      return new Response(null, {
        status: 204,
        headers: {
          'Access-Control-Allow-Origin': '*',
          'Access-Control-Allow-Methods': 'GET, POST, PUT, DELETE, PATCH, OPTIONS',
          'Access-Control-Allow-Headers': '*',
          'Access-Control-Max-Age': '86400',
        },
      });
    }

    const headers = new Headers(request.headers);
    if (personMarked) headers.set(HUMAN_PROOF_HEADER, DESKTOP_PROOF_MARKER);
    // D16: Desktop's proof only goes to this machine's API, never the cloud.
    applyDesktopHumanProofTo(headers, isCloud ? null : backendManager.getHumanProof());
    if (isCloud) {
      // Pairing device tokens are not Clerk JWTs. Cloud-api rejects them with
      // 401. Public catalog routes take no bearer at all.
      headers.delete('X-Allternit-Desktop-Access-Token');
      headers.delete('X-Allternit-User-Id');
      headers.delete('X-Allternit-User-Email');
      headers.delete('X-Allternit-User-Name');
      headers.delete('X-Allternit-Tenant-Id');
      if (isPublicCloudCatalogPath(pathAndQuery)) {
        headers.delete('Authorization');
      } else {
        const clerk = await authManager.getClerkToken().catch((error) => {
          log.warn('[Protocol] Clerk JWT unavailable for cloud request:', error);
          return null;
        });
        const deviceSession = !clerk && acceptsDeviceToken(pathAndQuery)
          ? await authManager.getSession().catch(() => null)
          : null;
        if (clerk) {
          headers.set('Authorization', `Bearer ${clerk}`);
        } else if (deviceSession) {
          // Signed in by device pairing only: routes that accept the paired
          // device token (mesh enroll, computer pairing) get it instead.
          headers.set('Authorization', `Bearer ${deviceSession.accessToken}`);
        } else {
          headers.delete('Authorization');
        }
      }
    } else {
      const desktopSession = await authManager.getSession().catch((error) => {
        log.warn('[Protocol] Paired runtime identity is temporarily unavailable:', error);
        return null;
      });
      if (desktopSession) {
        // The renderer never receives this credential. Electron main brokers the
        // scoped identity plus user metadata to the loopback-only API.
        headers.set('Authorization', `Bearer ${desktopSession.accessToken}`);
        headers.set('X-Allternit-Desktop-Access-Token', desktopSession.accessToken);
        headers.set('X-Allternit-User-Id', desktopSession.userId);
        headers.set('X-Allternit-User-Email', desktopSession.userEmail);
        headers.set('X-Allternit-User-Name', desktopSession.userEmail);
        if (desktopSession.organizationId) {
          headers.set('X-Allternit-Tenant-Id', desktopSession.organizationId);
        }
      } else if (isDev && !headers.has('X-Allternit-Desktop-Access-Token')) {
        // Chromium strips the renderer's custom identity headers when
        // onBeforeRequest redirects /api/* across origins to this protocol.
        // Development-only bootstrap; packaged apps must have a paired runtime.
        headers.set('X-Allternit-Desktop-Access-Token', 'desktop-dev-bootstrap');
        headers.set('X-Allternit-User-Id', 'desktop-dev-user');
        headers.set('X-Allternit-User-Email', 'desktop@allternit.local');
        headers.set('X-Allternit-User-Name', 'Desktop Dev User');
      }
    }

    try {
      // Electron exposes the custom-protocol request body as a ReadableStream.
      // Passing that stream directly to Node's fetch requires a non-standard
      // `duplex` option and caused all Design POST requests to fail. Buffer the
      // payload first so ordinary RequestInit semantics work reliably.
      const requestBody = request.method === 'GET' || request.method === 'HEAD'
        ? undefined
        : await request.arrayBuffer();

      // CONTRACT.md 12.3: approving an AllternitOS kernel request from this
      // window needs an OS user-presence check (Touch ID / Windows Hello) on
      // top of the window proof. Only main can mint the presence proof.
      headers.delete(PRESENCE_PROOF_HEADER);
      const desktopProof = isCloud ? null : backendManager.getHumanProof();
      const approveId = desktopProof && headers.get(HUMAN_PROOF_HEADER) === desktopProof
        ? kernelApproveRequestId(request.method, url.pathname, requestBody)
        : null;
      if (approveId) {
        const presence = await checkUserPresence('approve an action an Allternit agent asked to take');
        if (!presence.ok) {
          log.info(`[Protocol] Kernel approve refused: presence ${presence.reason}`);
          return presenceRefusal(presence);
        }
        const proof = backendManager.getPresenceProof(approveId);
        if (proof) headers.set(PRESENCE_PROOF_HEADER, withOsPersonProof(proof, presence));
      }

      // D2-15e: a person changing the kernel autonomy level (PUT
      // /api/v1/kernel/autonomy, person-only) gets main's own Touch ID / Hello
      // prompt naming the new level; the proof is bound to method + path +
      // level. No Touch ID / Hello here: sent with no proof (allternit-api
      // records "no proof"). Cancelled or busy: the change is refused.
      const personWindow = Boolean(desktopProof) && headers.get(HUMAN_PROOF_HEADER) === desktopProof;
      const autonomyLevel = personWindow ? kernelAutonomyPutLevel(request.method, url.pathname, requestBody) : null;
      const presenceSecret = autonomyLevel ? presenceSecretFromHumanProof(desktopProof) : null;
      if (autonomyLevel && presenceSecret) {
        const outcome = await autonomyPresenceProof({
          secret: presenceSecret,
          method: request.method,
          pathname: url.pathname,
          level: autonomyLevel,
        });
        if (outcome.kind === 'refused') {
          log.info(`[Protocol] Autonomy change refused: presence ${outcome.result.reason}`);
          return autonomyPresenceRefusal(outcome.result);
        }
        if (outcome.kind === 'proof') headers.set(PRESENCE_PROOF_HEADER, outcome.proof);
        else log.info('[Protocol] Autonomy change sent without a presence proof: no Touch ID / Windows Hello');
      }

      // D9 (steps 126/131): giving AllternitOS control of a machine, or taking it
      // back, gets the same prompt; the proof is bound to
      // machine_control:<consent|revoke>:<machine_id> in the level's place.
      const machineChange = personWindow ? kernelMachineConsentPut(request.method, url.pathname, requestBody) : null;
      const machineSecret = machineChange ? presenceSecretFromHumanProof(desktopProof) : null;
      if (machineChange && machineSecret) {
        const outcome = await machineConsentPresenceProof({
          secret: machineSecret,
          method: request.method,
          pathname: url.pathname,
          change: machineChange,
        });
        if (outcome.kind === 'refused') {
          log.info(`[Protocol] Machine-control ${machineChange.event} refused: presence ${outcome.result.reason}`);
          return autonomyPresenceRefusal(outcome.result);
        }
        if (outcome.kind === 'proof') headers.set(PRESENCE_PROOF_HEADER, outcome.proof);
        else log.info(`[Protocol] Machine-control ${machineChange.event} sent without a presence proof`);
      }

      // D10 (step 144a): installing AllternitOS onto a disk (POST /api/v1/os/install
      // from the person window, OS host). Main asks for the device passcode and gets
      // an osp1 proof bound to os.install:<bare disk name>; the HMAC half is bound to
      // the same value. Without a passcode prompt the POST goes on without a proof and
      // allternit-api answers 403 person_required (with a receipt).
      const installTarget = personWindow && isOsHost() ? osInstallTarget(request.method, url.pathname, requestBody) : null;
      const installSecret = installTarget ? presenceSecretFromHumanProof(desktopProof) : null;
      if (installTarget && installSecret) {
        const outcome = await osInstallPresenceProof({ secret: installSecret, target: installTarget });
        if (outcome.kind === 'refused') {
          log.info(`[Protocol] OS install refused: presence ${outcome.result.reason}`);
          return osInstallPresenceRefusal(outcome.result);
        }
        if (outcome.kind === 'proof') headers.set(PRESENCE_PROOF_HEADER, outcome.proof);
        else log.info(`[Protocol] OS install sent without a presence proof: ${outcome.detail}`);
      }

      // Step 151a: applying a software update (POST /api/v1/os/update/apply from the
      // person window, OS host). Same flow as the install: passcode prompt, osp1 proof
      // bound to os.update:<version>, HMAC half bound to the same value.
      const updateVersion = personWindow && isOsHost() ? osUpdateVersion(request.method, url.pathname, requestBody) : null;
      const updateSecret = updateVersion ? presenceSecretFromHumanProof(desktopProof) : null;
      if (updateVersion && updateSecret) {
        const outcome = await osUpdatePresenceProof({ secret: updateSecret, version: updateVersion });
        if (outcome.kind === 'refused') {
          log.info(`[Protocol] OS update refused: presence ${outcome.result.reason}`);
          return osUpdatePresenceRefusal(outcome.result);
        }
        if (outcome.kind === 'proof') headers.set(PRESENCE_PROOF_HEADER, outcome.proof);
        else log.info(`[Protocol] OS update sent without a presence proof: ${outcome.detail}`);
      }

      // Step 156a: downloading the model pack (POST /api/v1/os/pack/start from the person
      // window, OS host). Same flow: passcode prompt, osp1 proof bound to
      // os.pack.install:<digest> (the digest in the request body), HMAC half bound to the same.
      const packDigest = personWindow && isOsHost() ? osPackDigest(request.method, url.pathname, requestBody) : null;
      const packSecret = packDigest ? presenceSecretFromHumanProof(desktopProof) : null;
      if (packDigest && packSecret) {
        const outcome = await osPackPresenceProof({ secret: packSecret, digest: packDigest });
        if (outcome.kind === 'refused') {
          log.info(`[Protocol] OS model pack refused: presence ${outcome.result.reason}`);
          return osPackPresenceRefusal(outcome.result);
        }
        if (outcome.kind === 'proof') headers.set(PRESENCE_PROOF_HEADER, outcome.proof);
        else log.info(`[Protocol] OS model pack sent without a presence proof: ${outcome.detail}`);
      }

      deleteCheck();
      const response = await fetch(targetUrl, {
        method: request.method,
        headers,
        body: requestBody,
      });

      const responseHeaders = new Headers(response.headers);
      responseHeaders.set('Access-Control-Allow-Origin', '*');

      return new Response(response.body, {
        status: response.status,
        statusText: response.statusText,
        headers: responseHeaders,
      });
    } catch (error) {
      log.error('[Protocol] Proxy error:', error);
      return new Response(JSON.stringify({ error: 'proxy_error', message: String(error) }), {
        status: 502,
        headers: { 'Content-Type': 'application/json', 'Access-Control-Allow-Origin': '*' },
      });
    }
  });

  // Gizzi remains loopback-only and keeps its internal process credential.
  // Renderer code receives only this broker URL; Electron main injects the
  // credential and streams the response without exposing the secret.
  protocol.handle('allternit-gizzi', async (request) => {
    const url = new URL(request.url);
    const boundDelete = url.searchParams.has('allternit_delete_binding');
    const deleteCheck = request.method === 'OPTIONS' ? () => {} : guardProtocolDelete(request, url, isTrustedAppUrl);
    const targetUrl = `${gizziManager.getUrl()}${url.pathname}${url.search}`;
    if (request.method === 'OPTIONS') {
      return new Response(null, {
        status: 204,
        headers: {
          'Access-Control-Allow-Origin': '*',
          'Access-Control-Allow-Methods': 'GET, POST, PUT, DELETE, PATCH, OPTIONS',
          'Access-Control-Allow-Headers': '*',
        },
      });
    }
    const headers = new Headers(request.headers);
    const authHeader = gizziManager.getAuthHeader();
    if (authHeader) headers.set('Authorization', authHeader);
    try {
      const body = request.method === 'GET' || request.method === 'HEAD'
        ? undefined
        : await request.arrayBuffer();
      deleteCheck();
      if (boundDelete && (targetUrl !== `${gizziManager.getUrl()}${url.pathname}${url.search}` || authHeader !== gizziManager.getAuthHeader())) throw new Error('DeleteContextError: the original Gizzi provider changed before dispatch');
      const response = await fetch(targetUrl, { method: request.method, headers, body });
      const responseHeaders = new Headers(response.headers);
      responseHeaders.set('Access-Control-Allow-Origin', '*');
      return new Response(response.body, {
        status: response.status,
        statusText: response.statusText,
        headers: responseHeaders,
      });
    } catch (error) {
      log.error('[GizziBroker] Request failed:', error);
      return new Response(JSON.stringify({ error: 'gizzi_unavailable' }), {
        status: 502,
        headers: { 'Content-Type': 'application/json', 'Access-Control-Allow-Origin': '*' },
      });
    }
  });

  console.log('[Main] Initializing foundation systems...');
  // Session-wide CSP + default-deny permission handler, scoped to app origins
  // so Browser Mode webviews and third-party content keep working untouched.
  installSessionSecurityHandlers(session.defaultSession);
  // Initialize foundation systems before everything else
  featureFlagManager.initialize();
  // Push flag changes to all renderer windows
  featureFlagManager.onChange((key, value) => {
    BrowserWindow.getAllWindows().forEach(w => {
      if (!w.isDestroyed()) w.webContents.send('featureFlags:changed', { key, value });
    });
  });

  // Apply startup-on-login from persisted prefs
  const prefs = persistedState.get('prefs');
  if (isMac) {
    app.setLoginItemSettings({ openAtLogin: prefs.startupOnLogin });
    if (prefs.menuBarMode) app.dock?.hide();
  } else if (process.platform === 'linux' && prefs.startupOnLogin) {
    refreshLinuxAutostart(true); // refresh Exec after an update; never delete on launch
  }
  void warnIfNoKeyring(log);

  // Initialize MCP host if enabled
  if (featureFlagManager.get<boolean>('mcp.enabled')) {
    mcpHostManager.initialize();
  }

  // Initialize worker bus if enabled
  if (featureFlagManager.get<boolean>('workers.enabled')) {
    const workerBase = new URL('../main/workers/', import.meta.url);
    workerBus.register('sqlite', new URL('sqlite-worker.js', workerBase), {
      dbPath: join(app.getPath('userData'), 'allternit.db'),
    });
    workerBus.register('search', new URL('transcript-search-worker.js', workerBase), {
      transcriptDir: join(app.getPath('userData'), 'transcripts'),
    });
    workerBus.register('shell-path', new URL('shell-path-worker.js', workerBase));
  }

  // Start anywhere D5: a login launch with background mode on opens no window
  // (macOS Login Items, Linux autostart `--hidden`); the tray brings it back.
  if (
    store.get('backgroundOnQuit') === true && store.get('startupWizardCompleted') && remoteStartReachable()
    && !HEADLESS && !isProvisionedMode()
    && (isMac ? macLaunchedAtLogin() : process.platform === 'linux' && launchedHidden())
  ) {
    log.info('[Background] Login launch: starting hidden, reachable from other devices');
    backgroundMode = true;
    if (isMac) app.dock?.hide();
  }
  initializeAppOnce();
  installAppMenu();
  onMainWindowsChanged(installAppMenu);
  onMainWindowsChanged(sendMainWindowIdentities);
  createTray();
  startExtensionBridge();
  startAcuExtensionRelay();

  // Global hotkey: Cmd+Shift+A → Quick Chat floating window. In OS host no window hotkeys:
  // under cage a new window covers D2 (os-host.ts windowHotkeys).
  if (osHostPlan.windowHotkeys) {
  const hotkeyRegistered = globalShortcut.register(QUICK_CHAT_HOTKEY, toggleMiniWindow);
  hudHotkeyStatus.set(QUICK_CHAT_HOTKEY, hotkeyRegistered);
  if (!hotkeyRegistered) {
    log.warn(`[Main] Failed to register global hotkey: ${QUICK_CHAT_HOTKEY}`);
  }

  // Global hotkey: ⌘/Ctrl+Shift+H (Hermes-style) → toggle floating HUD window
  const hudHotkeyRegistered = globalShortcut.register(HUD_HOTKEY, onHudHotkey);
  hudHotkeyStatus.set(HUD_HOTKEY, hudHotkeyRegistered);
  if (hudHotkeyRegistered) {
    log.info(`[Main] Registered global HUD hotkey: ${HUD_HOTKEY}`);
  } else {
    log.warn(`[Main] Failed to register global hotkey: ${HUD_HOTKEY}. On macOS this usually means Allternit needs Accessibility permission in System Settings > Privacy & Security > Accessibility.`);
  }

  }

  // Global hotkey: ⌃⌥⌘. (Ctrl+Alt+Shift+. off macOS) → Stop all agents (stop-all-hotkey.ts, Agents wall D6).
  // Halts this computer's driver first, then calls the API; queued when the API is down.
  {
    const stopAll = stopAllHotkey.start();
    noteShortcutResult(stopAll.accelerator, stopAll.reason === 'ok' || stopAll.reason === 'fallback');
    computerUseDriverManager.onControlChange((control, previous) => {
      stopAllHotkey.driverControlChanged(control, previous);
      liveNative.driverControlChanged(control, previous);
    });
  }

  if (osHostPlan.windowHotkeys) {
  // Global hotkey: ⌘/Ctrl+Shift+R → toggle Teach recording (+ floating record bar)
  registerTeachHotkey();

  // Global hotkeys, both changeable in Settings (island-hotkey.ts):
  // ⌥Space / Alt+Space → Call Gizzi (signed in, pet on); ⌥⇧Space / Alt+Shift+Space → Island bar (flag bar.island).
  // Whoever used the Island bar on ⌥Space before Gizzi got that key keeps it.
  const keepIslandKey = migrateIslandDefault({
    migrated: store.get('shortcutDefaultsV2') === true,
    barIslandOn: featureFlagManager.get<boolean>('bar.island') === true,
    saved: store.get('islandBarShortcut'),
  });
  if (keepIslandKey) store.set('islandBarShortcut', keepIslandKey);
  store.set('shortcutDefaultsV2', true);
  syncIslandBarWithFlag();
  gizziHotkeyReady = true;
  syncGizziHotkey();

  // Fallback global hotkey for users who expect the earlier Alt+Shift+H binding.
  const hudHotkeyFallbackRegistered = globalShortcut.register(HUD_HOTKEY_FALLBACK, onHudHotkey);
  hudHotkeyStatus.set(HUD_HOTKEY_FALLBACK, hudHotkeyFallbackRegistered);
  if (hudHotkeyFallbackRegistered) {
    log.info(`[Main] Registered fallback global HUD hotkey: ${HUD_HOTKEY_FALLBACK}`);
  } else {
    log.warn(`[Main] Failed to register fallback global HUD hotkey: ${HUD_HOTKEY_FALLBACK} (another app may own it)`);
  }
  }
  for (const [accel, ok] of hudHotkeyStatus) noteShortcutResult(accel, ok);
  // Settings and the tray show which chords are taken by another app.
  void updateTrayMenu();

  app.on('activate', () => {
    // Background mode: the backends already run; only the window comes back (never a second initializeApp).
    if (backgroundMode) {
      showOrReopenMainWindow();
      return;
    }
    if (BrowserWindow.getAllWindows().length === 0) {
      initializeAppOnce();
    } else {
      showOrReopenMainWindow();
    }
  });

  // Refresh tray every 10s
  setInterval(updateTrayMenu, 10000);

  // ── Permission re-check on app activation ────────────────────────────────
  // macOS users can revoke permissions in System Settings at any time.
  // Silently re-check when the app becomes active and push updates to renderer.
  app.on('did-become-active', async () => {
    if (!mainWindow || mainWindow.isDestroyed()) return;
    const status = await checkPermissions();
    const last = store.get('permissions')?.lastStatus;
    const changed = !last || last.accessibility !== status.accessibility || last.screenRecording !== status.screenRecording;
    if (changed) {
      store.set('permissions.lastStatus', { ...status, checkedAt: new Date().toISOString() });
      broadcastToMainWindows('permission-guide:status', status);
      log.info('[Main] Permission status changed on activation:', status);
    }
  });
}).catch((error) => {
  log.error('[Main] Startup failed:', error);
  if (error instanceof Error && error.message === 'Authentication cancelled') {
    quitCompletelyNow();
    return;
  }
  dialog.showErrorBox('Allternit Desktop Startup Error', error instanceof Error ? error.message : 'Unknown startup failure');
  quitCompletelyNow();
});

/**
 * Set once the app's own startup or main window exists. Before that the only
 * window can be the hidden Clerk sign-in window, and its timing out must not
 * quit the app (it did: a launch that verifies a staged runtime package takes
 * long enough for it to close, and the app quit on every start).
 */
let appWindowOpened = false;

app.on('window-all-closed', () => {
  if (isMac || !appWindowOpened || backgroundMode) return;
  // Keep running in the tray (Windows/Linux, opt-in): live links and app
  // helpers keep serving. Only with a tray icon to reopen from, else the app
  // would be running with no way back in. Quit from the tray still stops
  // and revokes every live link.
  if (persistedState.get('prefs').keepRunningInTray && tray) return;
  app.quit();
});

async function handoffInFlightToCloud(): Promise<void> {
  const headers = backendManager.getLocalAuthHeaders();
  const api = backendManager.getUrl();
  try {
    const ensureClerk = await authManager.getClerkToken(FULL_CLERK_REFRESH_WAIT_MS);
    if (ensureClerk) {
      const ensure = await fetch(`${URLS.CLOUD_API}/api/v1/continuation/ensure`, {
        method: 'POST',
        headers: { authorization: `Bearer ${ensureClerk}`, 'content-type': 'application/json' },
      });
      if (!ensure.ok) {
        log.error(`[Main] continuation ensure failed: ${ensure.status} ${await ensure.text().then((t) => t.slice(0, 300))}`);
      }
    }
    const res = await fetch(`${api}/api/v1/fabric/transport/continuation/handoff-all`, {
      method: 'POST',
      headers: { ...headers, 'content-type': 'application/json' },
    });
    const raw = await res.text();
    if (!res.ok) {
      log.error(`[Main] cloud continuation handoff failed: ${res.status} ${raw.slice(0, 400)}`);
      return;
    }
    const body = JSON.parse(raw) as {
      jobs?: Array<{ job_id: string; envelope?: unknown }>;
      files?: unknown[];
      forwarded?: number;
      target?: string;
    };
    const clerk = ensureClerk ?? (await authManager.getClerkToken(FULL_CLERK_REFRESH_WAIT_MS));
    let relayed = 0;
    if (clerk && body.jobs?.length) {
      for (const job of body.jobs) {
        if (!job.envelope) continue;
        const ingest = await fetch(`${URLS.CLOUD_API}/api/v1/fabric/transport/continuation/ingest`, {
          method: 'POST',
          headers: { authorization: `Bearer ${clerk}`, 'content-type': 'application/json' },
          body: JSON.stringify({ envelope: job.envelope, files: body.files ?? [] }),
        });
        if (ingest.ok) relayed += 1;
        else log.error(`[Main] continuation ingest ${ingest.status}: ${(await ingest.text()).slice(0, 200)}`);
      }
    }
    log.info(
      `[Main] cloud continuation local-forwarded ${body.forwarded ?? 0}, cloud-api relayed ${relayed}/${body.jobs?.length ?? 0}` +
        (body.target ? ` url=${body.target}` : ''),
    );
  } catch (err) {
    log.error('[Main] cloud continuation handoff failed', err);
  }
}

// Live links hosted by this computer (D5). The gate is allternit-api on loopback, so shares stop
// before it does on quit. A quit always ends them: the process that serves them is gone.
const shareManager = new ShareManager({
  isEnabled: () => featureFlagManager.get<boolean>('share.live') === true,
  cloudApi: () => (process.env.ALLTERNIT_CLOUD_API_URL || URLS.CLOUD_API).replace(/\/$/, ''),
  relayApi: () => process.env.ALLTERNIT_SHARE_RELAY_API || DEFAULT_RELAY_API,
  getClerkToken: () => authManager.getClerkToken(),
  getRuntimeDeviceId: () => authManager.getSessionSnapshot()?.runtimeId ?? null,
  gateBaseUrl: () => backendManager.getUrl(),
  gateUserId: () => authManager.getSessionSnapshot()?.userId ?? 'desktop-local',
  getDesktopAccessToken: () => backendManager.getDesktopAccessToken(),
  // D7: every Desktop service port is refused, not only allternit-api and gizzi.
  extraDeniedPorts: Object.values(PORTS) as readonly number[],
  emit: (event) => {
    broadcastToMainWindows('shares:event', event);
    void updateTrayMenu();
  },
});
authManager.setRelayHostHandler((method, path, body) => {
  if (method !== 'POST') return Promise.resolve(null);
  if (path === '/host/shares/start') return shareManager.handleHostStart(body);
  const command = /^\/host\/shares\/([A-Za-z0-9_-]{1,64})\/(resume|pause|stop)$/.exec(path);
  return command ? shareManager.handleHostCommand(command[2], command[1]) : Promise.resolve(null);
});

/**
 * allternit-api's own copy of the switch (platform #3188): it refuses relayed
 * starts while `remote_start_off_file()` exists. That is Rust
 * `dirs::data_dir()/allternit/remote-start-off`, the OS data dir, not the
 * ALLTERNIT_DATA_DIR Desktop passes (macOS ~/Library/Application Support,
 * Linux $XDG_DATA_HOME or ~/.local/share, Windows %APPDATA%).
 */
function apiRemoteStartOffMarker(): string {
  const home = os.homedir();
  let base: string;
  if (process.platform === 'darwin') base = join(home, 'Library', 'Application Support');
  else if (process.platform === 'win32') base = process.env.APPDATA || join(home, 'AppData', 'Roaming');
  else {
    const xdg = process.env.XDG_DATA_HOME;
    base = xdg && xdg.startsWith('/') ? xdg : join(home, '.local', 'share');
  }
  return join(base, 'allternit', 'remote-start-off');
}

/** Keep allternit-api's marker in step with the pref: present when off, absent when on. */
function syncApiRemoteStartMarker(enabled: boolean): void {
  const marker = apiRemoteStartOffMarker();
  try {
    if (enabled) {
      fs.rmSync(marker, { force: true });
    } else {
      fs.mkdirSync(dirname(marker), { recursive: true });
      fs.writeFileSync(marker, 'Remote start is off in Allternit Desktop Settings.\n');
    }
  } catch (error) {
    log.warn('[RemoteStart] Could not update allternit-api marker', marker, error);
  }
}

// Start anywhere (D6): the switch is read before authManager.initialize()
// opens the relay, so the first authenticate already carries it.
authManager.setRemoteStartEnabled(store.get('remoteStartEnabled') ?? true);
syncApiRemoteStartMarker(store.get('remoteStartEnabled') ?? true);
// Held until clicked or closed so the click handler is not garbage collected.
const remoteStartNotices = new Set<Notification>();
authManager.setRemoteStartListener(({ title, body }) => {
  if (!Notification.isSupported()) {
    log.info(`[RemoteStart] ${title}: ${body}`);
    return;
  }
  const notice = new Notification({ title, body });
  remoteStartNotices.add(notice);
  notice.on('click', () => {
    remoteStartNotices.delete(notice);
    showOrReopenMainWindow();
  });
  notice.on('close', () => remoteStartNotices.delete(notice));
  notice.show();
});

ipcMain.handle('remote-start:get', () => store.get('remoteStartEnabled') ?? true);

handleGuarded('remote-start:set', (_event, enabled: unknown) => {
  const value = enabled === true;
  store.set('remoteStartEnabled', value);
  authManager.setRemoteStartEnabled(value);
  syncApiRemoteStartMarker(value);
  broadcastToMainWindows('remote-start:changed', value);
  return value;
});

// Settings "Let my devices see and control this computer": live video and the older
// Fabric viewer. Off until turned on here.
authManager.setScreenSharingEnabled(store.get('screenSharingEnabled') === true);
ipcMain.handle('screen-sharing:get', () => store.get('screenSharingEnabled') === true);

handleGuarded('screen-sharing:set', async (_event, enabled: unknown) => {
  const value = enabled === true;
  store.set('screenSharingEnabled', value);
  authManager.setScreenSharingEnabled(value);
  syncScreenNode();
  await phoneRemoteManager.setSharing(value);
  broadcastToMainWindows('screen-sharing:changed', value);
  return value;
});

// Settings "Stay reachable after you quit". Unset (never asked) reads as on, like quitToBackground().
ipcMain.handle('background-on-quit:get', () => store.get('backgroundOnQuit') !== false);

handleGuarded('background-on-quit:set', (_event, enabled: unknown) => {
  const value = enabled === true;
  store.set('backgroundOnQuit', value);
  if (process.platform === 'linux' && persistedState.get('prefs').startupOnLogin) refreshLinuxAutostart(true);
  broadcastToMainWindows('background-on-quit:changed', value);
  return value;
});
featureFlagManager.onChange((key, value) => {
  if (key === 'share.live' && value !== true) void shareManager.disable();
});

// Windows/Linux with keep-in-tray off: live links end when the last window
// closes. Tell the renderer once per run, when a link starts, so it can show
// "Live links stop when Allternit closes" with a button that turns it on.
let trayHintSent = false;
handleGuarded('shares:start', async (_event, request: ShareStartRequest) => {
  const result = await shareManager.start(request);
  if (result.ok && !isMac && !trayHintSent && !persistedState.get('prefs').keepRunningInTray) {
    trayHintSent = true;
    broadcastToMainWindows('tray:keepRunningHint', { message: 'Live links stop when Allternit closes' });
  }
  return result;
});
handleGuarded('shares:list', () => shareManager.list());
handleGuarded('shares:pause', (_event, id: string) => shareManager.pause(String(id)));
handleGuarded('shares:resume', (_event, id: string) => shareManager.resume(String(id)));
handleGuarded('shares:stop', (_event, id: string) => shareManager.stop(String(id)));
handleGuarded('shares:rotate', (_event, id: string) => shareManager.rotate(String(id)));
handleGuarded('shares:status', () => ({ enabled: featureFlagManager.get<boolean>('share.live') === true }));

// Electron does not await before-quit, so an async handler that awaits
// before reaping lets the process exit with gizzi-code still running
// (spawned detached, reparented to launchd). Hold the first quit, run the
// full cleanup under a deadline, then quit for real.
const QUIT_CLEANUP_DEADLINE_MS = 10_000;
let quitCleanup: Promise<void> | null = null;
let quitCleanupDone = false;

function runQuitCleanup(): Promise<void> {
  quitCleanup ??= Promise.race([
    shutdownAllServices().catch((err) => log.error('[Main] quit cleanup failed', err)),
    new Promise<void>((resolve) => setTimeout(() => {
      log.warn(`[Main] quit cleanup exceeded ${QUIT_CLEANUP_DEADLINE_MS}ms; quitting anyway`);
      resolve();
    }, QUIT_CLEANUP_DEADLINE_MS)),
  ]).finally(() => {
    // Idempotent: guarantees the reap even if the deadline won the race.
    gizziManager.stop({ reapExternal: true });
    quitCleanupDone = true;
  });
  return quitCleanup;
}

app.on('before-quit', (event) => {
  if (quitCleanupDone) {
    // Cleanup already ran: nothing may hold this quit (a window's close handler, a dialog).
    setImmediate(() => app.exit(0));
    return;
  }
  // Start anywhere D5: a user quit on a reachable computer goes to the background instead.
  if (backgroundModeAvailable()) {
    event.preventDefault();
    if (!backgroundMode) void quitToBackground();
    return;
  }
  event.preventDefault();
  (app as unknown as { isQuitting?: boolean }).isQuitting = true;
  void runQuitCleanup().then(() => app.quit());
});

app.on('will-quit', () => {
  // Last line of defence for exits that skipped before-quit's cleanup.
  gizziManager.stop({ reapExternal: true });
});

async function shutdownAllServices(): Promise<void> {
  // Before authManager.initialize() (e.g. Quit while the Keychain prompt is
  // open) no backend or job exists to hand off, and the Clerk wait would hold
  // the quit for the full deadline.
  if (authManagerReady && !keychainGateOpen) await handoffInFlightToCloud();
  // Real quit (background mode never reaches here): gizzi's relay connector may take over (step 10).
  authManager.releaseRelayLock();
  gizziManager.stop({ reapExternal: true });
  try {
    gizziDaemonManager.stopSync();
  } catch (err) {
    log.warn('[Main] gizzi daemon stop on quit failed', err);
  }

  stopAllHotkey.stop();
  if (app.isReady()) {
    globalShortcut.unregisterAll();
  }
  // SIGTERM first — the worker finishes its in-flight claim and releases the
  // lease path via the sweeper. Must precede the API shutdown it claims from.
  await fabricWorkerManager.stop();
  persistedState.flush();
  featureFlagManager.destroy();
  mcpHostManager.shutdown();
  await workerBus.shutdown();
  // Before stopBackend: the share gate lives in allternit-api.
  await shareManager.stopAll().catch((err) => log.warn('[Main] live links stop on quit failed', err));
  tunnelManager.stop();
  await backendManager.stopBackend();
  await localEngineManager.stop();
  connectorSidecarManager.stop();
  subsGatewayManager.stop();
  filesDriveWinManager.stop();
  officeEngineManager.stop();
  factoryEngineManager.stop();
  meshManager.stop().catch(() => {}); // best-effort mesh sidecar shutdown
  filesDriveManager.stop();
  notebookManager.stop();
  voiceManager.stop();
  systemOne.stop();
  computerUseDriverManager.stop();
  decisionRuntimeManager.stop();
  acuGatewayManager.stop();
  phoneRemoteManager.stop();
  phoneService.shutdown();
  stopVM().catch(() => {}); // best-effort Lima VM shutdown
  // Remove dev session credentials file so stale credentials don't persist across restarts
  if (isDev) {
    const sessionFile = join(os.homedir(), '.allternit', 'gizzi-dev-session.json');
    fs.promises.unlink(sessionFile).catch(() => {});
  }
  // Ensure any floating permission-guide overlay is torn down before quit
  dismissGuide();
}

// ============================================================================
// IPC Handlers
// ============================================================================

// SDK — exposes the resolved backend URL so the renderer can init createAllternitClient()
ipcMain.handle('sdk:get-backend-url', () => activeBackendUrl);

// Voice call-mode native dictation bridge
voiceManager.registerIpcHandlers();
registerScreenContextIpc();

// Backend management
ipcMain.handle('backend:get-status', () => backendManager.getStatus());

// Engine status surface (consumer-packaged Cowork P1): one aggregate
// green/yellow/red indicator over API / gizzi / fabric worker / office engine.
ipcMain.handle('engines:get-status', async () => getEngineStatus());
fabricWorkerManager.onStateChange((state: FabricWorkerState) => {
  serviceState.fabricWorker =
    state.status === 'stopped'
      ? serviceState.fabricWorker.status === 'pending'
        ? { status: 'pending', detail: 'Waiting…' }
        : { status: 'down', detail: state.detail }
      : { status: state.status, detail: state.detail };
  pushServiceState();
  void pushEngineStatus();
});

// Folder-grant wizard bridges (startup window preload → main).
// Paired pairing card "Open Allternit": bring the workspace forward now; the
// startup window would otherwise close by itself once the workspace loads.
ipcMain.on('startup:open-app', () => {
  if (!mainWindow || mainWindow.isDestroyed() || folderGrantsPending) return;
  mainWindow.show();
  mainWindow.focus();
  if (splashWindow && !splashWindow.isDestroyed()) splashWindow.close();
  splashWindow = null;
});

ipcMain.handle('startup:pick-folder', async () => {
  if (!splashWindow || splashWindow.isDestroyed()) return null;
  const result = await dialog.showOpenDialog(splashWindow, {
    title: 'Grant a folder to Allternit Cowork',
    properties: ['openDirectory', 'createDirectory'],
  });
  return result.canceled || result.filePaths.length === 0 ? null : result.filePaths[0];
});
ipcMain.handle('startup:save-folders', async (_event, folders: unknown) => {
  const list = Array.isArray(folders) ? folders.filter((f): f is string => typeof f === 'string') : [];
  const headers = { ...backendManager.getLocalAuthHeaders(), 'content-type': 'application/json' };
  const res = await fetch(`${URLS.API}/api/v1/cowork-preferences`, {
    method: 'PUT',
    headers,
    body: JSON.stringify({ trusted_folders: list }),
  });
  if (!res.ok) {
    const body = await res.text().catch(() => '');
    throw new Error(`saving trusted folders failed: ${res.status} ${body.slice(0, 200)}`);
  }
  sendToSplash('folders:hide');
  folderGrantsPending = false;
  folderGrantResolver?.();
  return { saved: list.length };
});
handleGuarded('backend:restart', async () => {
  await secretsReady();
  await backendManager.stopBackend();

  await computerUseDriverManager.start();
  await decisionRuntimeManager.start();
  return backendManager.ensureBackend({
    extraEnv: {
      ...computerUseDriverManager.getLaunchEnvironment(),
      ...decisionRuntimeManager.getLaunchEnvironment(),
      ...authManager.getPlatformEncryptionEnvironment(),
      ...authManager.getConnectorSidecarEnvironment(),
      ...authManager.getInternalServiceLaunchEnvironment().api,
    },
  });
});

ipcMain.handle('computer-use-driver:get-status', () => computerUseDriverManager.getStatus());

/**
 * Stop all hotkey (Agents wall W9). Main owns it: the driver socket and the
 * local API's spawn-time secret live here. Settings → Computers → Safety
 * reads `stop-all-hotkey:status` and listens for `stop-all-hotkey:status-changed`.
 */
/** Local allternit-api auth plus this device's headers (`this-device` resolves to this computer). */
function localApiHeaders(): Record<string, string> {
  const session = authManager.getSessionSnapshot();
  return {
    ...backendManager.getLocalAuthHeaders(session?.userId),
    ...(session?.userEmail ? { 'x-allternit-user-email': session.userEmail } : {}),
    ...coworkDeviceHeaders(coworkDevice),
  };
}

const stopAllHotkey = createStopAllHotkey({
  platform: process.platform,
  sessionType: process.env.XDG_SESSION_TYPE,
  register: (accelerator, onPress) => globalShortcut.register(accelerator, onPress),
  unregister: (accelerator) => globalShortcut.unregister(accelerator),
  haltDriver: (reason) => computerUseDriverManager.haltAll(reason),
  resumeDriver: () => computerUseDriverManager.resume(),
  fetch: (url, init) => fetch(url, init),
  apiBase: () => URLS.API,
  authHeaders: () => localApiHeaders(),
  notify: (title, body) => { if (Notification.isSupported()) new Notification({ title, body }).show(); },
  onStatus: (status) => broadcastToMainWindows('stop-all-hotkey:status-changed', status),
  log,
});
handleGuarded('stop-all-hotkey:status', () => stopAllHotkey.status());
handleGuarded('stop-all-hotkey:resume-local-driver', () => stopAllHotkey.resumeLocalDriver());
ipcMain.handle('decision-runtime:get-status', () => decisionRuntimeManager.getStatus());

// Phones (Lane 2a): Android over Wi-Fi, no cable — see phone-device-manager.ts
// Phone, Phone Link, voice keys and self-host credentials all read secure-store
// secrets, so their handlers wait for the Keychain unlock first.
registerPhoneIpc(handleGuardedSecrets);
// This Mac device access (calendar, reminders, contacts, location): login item + permission request.
registerMacHostIpc(handleGuarded);
// This PC device access (calendar, contacts, location; native-mac step 17): identity package + host + switches.
registerWinHostIpc(handleGuarded);
// Phone Link: setup for using the AI apps signed in on the user's phone.
registerPhoneLinkIpc(handleGuardedSecrets);
// Voice provider keys (Settings › Voice) in secure-store, plus the Paste button's clipboard read.
registerVoiceKeysIpc(handleGuardedSecrets);
registerSelfHostCredentialsIpc(handleGuardedSecrets);

// System One (S1) + Laya (install / repair / lifecycle / checkpoint swap)
ipcMain.handle('system-one:get-status', () => systemOne.getStatus());
handleGuarded('system-one:install', () => systemOne.install());
handleGuarded('system-one:cancel-install', () => systemOne.cancelInstall());
handleGuarded('system-one:repair', () => systemOne.repair());
handleGuarded('system-one:remove', () => systemOne.remove());
handleGuarded('system-one:start', () => systemOne.startWithApp());
handleGuarded('system-one:stop', () => { systemOne.stop(); return true; });
handleGuarded('system-one:set-checkpoint', (_event, checkpoint: { revision?: string; path?: string } | null) =>
  systemOne.setCheckpoint(checkpoint));
handleGuarded('system-one:set-shadow-state', (_event, enabled: unknown) =>
  systemOne.setShadowState(enabled === true));
handleGuarded('system-one:set-live-mode', (_event, enabled: unknown) =>
  systemOne.setLiveMode(enabled === true));

// Research backend (notebook engine) — lazy start
ipcMain.handle('research:get-status', () => notebookManager.getStatus());
handleGuarded('research:start', async () => {
  const result = await notebookManager.start();
  serviceState.research = result
    ? { status: 'up', detail: `Connected on ${notebookUrl()}` }
    : { status: 'down', detail: 'Failed to start' };
  pushServiceState();
  return result;
});
handleGuarded('research:stop', () => {
  notebookManager.stop();
  serviceState.research = { status: 'down', detail: 'Stopped' };
  pushServiceState();
});

// Store
ipcMain.handle('store:get', (_event, key: keyof StoreSchema) => store.get(key));
handleGuarded('store:set', (_event, key: keyof StoreSchema, value: unknown) => {
  store.set(key, value);
});

// App info
function readBuildInfo(): Record<string, unknown> | null {
  try {
    const raw = fs.readFileSync(join(process.resourcesPath, 'build-info.json'), 'utf8');
    const parsed = JSON.parse(raw);
    return parsed && typeof parsed === 'object' ? parsed : null;
  } catch {
    return null;
  }
}
ipcMain.handle('app:get-info', () => ({
  version: app.getVersion(),
  platform: process.platform,
  isPackaged: app.isPackaged,
  manifest: PLATFORM_MANIFEST,
  buildInfo: readBuildInfo(),
}));

// OS host bridge (preload `window.allternit.os`). Answers false everywhere else.
ipcMain.on('os:is-host', (event) => { event.returnValue = osHostPlan.osHost; });
const announceReady = once(() => process.stdout.write(`${OS_READY_LINE}\n`));
ipcMain.on('os:ready', (event) => {
  if (!osHostPlan.osHost || BrowserWindow.fromWebContents(event.sender) !== mainWindow) return;
  announceReady();
});
ipcMain.on('os:log', (event, line: unknown) => {
  if (!osHostPlan.osHost || BrowserWindow.fromWebContents(event.sender) !== mainWindow) return;
  const ok = osHostLogLine(line);
  if (ok) process.stdout.write(`${ok}\n`);
});
ipcMain.handle('os:boot-log', (event) => {
  if (!osHostPlan.osHost || BrowserWindow.fromWebContents(event.sender) !== mainWindow) return [];
  return readBootLog();
});

// Device accounts + os_passcode presence (plan D8, os-accounts.ts). OS host only:
// nothing is registered elsewhere, so the channels do not exist off the image.
// Passcodes pass through these handlers to the authority socket and are never logged;
// person proofs stay in main (presence) and are never sent back to the renderer.
if (osHostPlan.osHost) {
  const osAccounts = createOsAccounts({
    client: createAuthorityClient(),
    requestPasscode: (req) => {
      if (!mainWindow || mainWindow.isDestroyed()) return false;
      mainWindow.webContents.send(OS_ACCOUNT_IPC.passcodeRequest, req);
      return true;
    },
  });
  setOsPasscodePresence((reason, bound) => osAccounts.presence(reason, bound));
  const fromMain = (event: Electron.IpcMainInvokeEvent | Electron.IpcMainEvent) =>
    Boolean(mainWindow && !mainWindow.isDestroyed() && BrowserWindow.fromWebContents(event.sender) === mainWindow);
  const refused = { ok: false as const, reason: 'refused' };
  ipcMain.handle(OS_ACCOUNT_IPC.list, (event) => (fromMain(event) ? osAccounts.list() : refused));
  ipcMain.handle(OS_ACCOUNT_IPC.create, (event, passcode: unknown, name: unknown) => (fromMain(event) ? osAccounts.create(passcode, name).then(toRendererCreate) : refused));
  ipcMain.handle(OS_ACCOUNT_IPC.verify, (event, passcode: unknown, accountId: unknown) => (fromMain(event) ? osAccounts.verify(passcode, accountId).then(toRendererVerify) : { ok: false }));
  ipcMain.handle(OS_ACCOUNT_IPC.setKeyboardLayout, (event, layout: unknown) => (fromMain(event) ? osAccounts.setKeyboardLayout(layout) : refused));
  ipcMain.handle(OS_ACCOUNT_IPC.machineId, (event) => (fromMain(event) ? machineIdFromSession(authManager.getSessionSnapshot()) : null));
  ipcMain.on(OS_ACCOUNT_IPC.passcodeCancel, (event, id: unknown) => { if (fromMain(event)) osAccounts.cancelPasscode(id); });
}

// Auto-update control plane (renderer observes status via app:update-status)
ipcMain.handle('app:check-for-updates', async () => {
  if (!app.isPackaged) {
    log.info('[appUpdater] Skipping update check in unpackaged dev build');
    return { ok: false, reason: 'dev-build' } as const;
  }
  try {
    appUpdater?.check(true);
    // The runtime (API, gizzi, screens) updates separately: check it too.
    void checkRuntimeNow();
    return { ok: true } as const;
  } catch (error) {
    log.error('[appUpdater] Manual check failed:', error);
    return { ok: false, reason: 'check-failed', message: String(error) } as const;
  }
});
handleGuarded('app:install-update', async () => {
  const updater = appUpdateDownloaded ? appUpdater : null;
  if (updater) {
    // Install BEFORE cleanup: a refused macOS bundle swap, a cancelled Linux
    // password prompt or a missing Windows installer leaves the app running,
    // and a notification opens the release page.
    if (!(await updater.install())) return;
  }
  // Clean up first so before-quit does not cancel the updater's own quit.
  await runQuitCleanup();
  if (!updater) {
    // Only the runtime changed (or nothing did): a restart promotes any
    // staged runtime package.
    app.relaunch();
    app.exit(0);
    return;
  }
  // quitAndInstall closes every window BEFORE before-quit runs, so the windows
  // that hide on close (HUD, Quick Chat) must already see a quit or they
  // cancel the close and the install never happens.
  (app as unknown as { isQuitting?: boolean }).isQuitting = true;
  // macOS: bundle swapped; Linux: .deb installed (relaunch scheduled by both).
  // Windows: runs the downloaded installer silently, then relaunches.
  updater.finish();
});
// Preload uses sendSync at module load; handle() only answers invoke().
ipcMain.on('app:get-platform-url', (event) => {
  event.returnValue = {
    platformUrl: activePlatformUrl,
    gatewayUrl: URLS.CLOUD_API,
  };
});

  // Shell
handleGuarded('shell:open-external', (_event, url: string) => {
  openExternalAllowlisted(url);
});
handleGuarded('shell:open-privacy-settings', (_event, pane: unknown) =>
  openPrivacySettingsHelper(pane, { platform: process.platform, openExternal: (u) => shell.openExternal(u) }),
);
handleGuarded('shell:messages-access-hint', () =>
  messagesAccessHintHelper({ platform: process.platform, exePath: app.getPath('exe'), appName: app.getName() }),
);
function openDesignStudio(prompt?: string | null): void {
  const target = new URL('/design', activePlatformUrl);
  if (prompt) target.searchParams.set('prompt', prompt);
  const targetUrl = target.toString();
  if (designWindow && !designWindow.isDestroyed()) {
    void designWindow.loadURL(targetUrl);
    designWindow.show();
    designWindow.focus();
    return;
  }

  designWindow = new BrowserWindow({
    width: 1440,
    height: 960,
    minWidth: 960,
    minHeight: 640,
    title: 'Allternit Design',
    titleBarStyle: isMac ? 'hiddenInset' : 'default',
    trafficLightPosition: { x: 16, y: 16 },
    show: false,
    backgroundColor: '#0F0C0A',
    webPreferences: {
      preload: join(__dirname, '../preload/index.js'),
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: true,
      // Same editors as the main window's pane: keep agent edits running
      // while this window is in the background.
      backgroundThrottling: false,
    },
  });

  installWillNavigateGuard(designWindow.webContents);

  designWindow.webContents.setWindowOpenHandler(({ url }) => {
    void openExternalAllowlisted(url);
    return { action: 'deny' };
  });
  designWindow.once('ready-to-show', () => designWindow?.show());
  designWindow.on('closed', () => { designWindow = null; });
  void designWindow.loadURL(targetUrl);
}

// ============================================================================
// Installed apps: own launcher, own window (plan v3 lane 38, E1 = B, D18)
// ============================================================================

const APP_HELPER_BINARY = app.isPackaged
  ? join(process.resourcesPath, 'native', 'app-helper', 'AllternitAppHelper')
  : join(__dirname, '..', '..', 'native', 'app-helper', 'build', 'AllternitAppHelper');
// Linux AppImage launches go through the AppImage file, not the mounted binary.
const APP_LAUNCH_EXEC = process.platform === 'linux' && process.env.APPIMAGE ? process.env.APPIMAGE : process.execPath;
const APP_LAUNCH_ARGS = process.defaultApp && process.argv[1] ? [process.argv[1]] : [];

const appLaunchers = createAppLaunchers({
  platform: process.platform,
  home: app.getPath('home'),
  userData: app.getPath('userData'),
  appData: app.getPath('appData'),
  helperBinary: process.platform === 'darwin' ? APP_HELPER_BINARY : null,
  execPath: APP_LAUNCH_EXEC,
  execArgs: APP_LAUNCH_ARGS,
  resizePng: (bytes, size) => {
    const image = nativeImage.createFromBuffer(bytes);
    if (image.isEmpty()) return null;
    return image.resize({ width: size, height: size, quality: 'best' }).toPNG();
  },
  writeShortcut: (lnkPath, opts) => shell.writeShortcutLink(lnkPath, 'create', { ...opts, iconIndex: 0 }),
  registerLinuxScheme: async () => {
    const { registerProtocolHandler: registerLinux } = await import('./platform-linux.js');
    await registerLinux();
  },
  log,
});

function appsInstallEnabled(): boolean {
  return featureFlagManager.get<boolean>('apps.install') === true;
}

// The Mac helper is its own process, so it needs an origin that is up when
// Desktop is not: never a loopback UI server outside dev.
function appHelperBaseUrl(): string {
  try {
    const host = new URL(activePlatformUrl).hostname;
    if (!isDev && (host === '127.0.0.1' || host === 'localhost')) return URLS.PLATFORM;
  } catch {
    return URLS.PLATFORM;
  }
  return activePlatformUrl;
}

/**
 * Opens an installed app: its own helper on macOS (own Dock tile), else a
 * Desktop window. `handoff` is the one-time token the app shell swaps for a
 * session (D15); the helper loads <url>?handoff=<token>.
 */
async function openInstalledApp(
  slug: string,
  handoff?: string | null,
  urlHint?: string | null,
): Promise<{ ok: boolean; mode?: 'helper' | 'window'; error?: string }> {
  if (!appsInstallEnabled()) {
    log.info('[Main] apps.install is off; ignoring app open', slug);
    return { ok: false, error: 'disabled' };
  }
  if (!isValidAppSlug(slug)) return { ok: false, error: 'bad_slug' };
  const installed = await appLaunchers.get(slug);
  const base = appHelperBaseUrl();
  // The stored app link, else a fresh one from the caller, else the old /app/<slug>.
  const appUrl = trustedAppUrl(installed?.url, base, slug) ?? resolveAppUrl(urlHint, base, slug);
  // One-time handoff from cloud-api; offline or signed out opens the plain link
  // and the app page shows its own sign-in.
  const token = await authManager.getClerkToken().catch(() => null);
  const openUrl = (await requestAppHandoff({ apiBase: URLS.CLOUD_API, slug, appUrl, token })) ?? appUrl;
  if (process.platform === 'darwin' && installed?.kind === 'mac-dock') {
    if (await appLaunchers.launchMacHelper(slug, openUrl, handoff)) {
      return { ok: true, mode: 'helper' };
    }
  }
  openAppWindow(
    { slug, name: installed?.name ?? null, iconPath: installed?.kind === 'windows-start-menu' ? installed.iconPath : null, url: openUrl },
    {
      preloadPath: join(__dirname, '../preload/index.js'),
      platformUrl: () => activePlatformUrl,
      installNavigationGuard: installWillNavigateGuard,
      openExternal: (next) => { void openExternalAllowlisted(next); },
      execPath: APP_LAUNCH_EXEC,
      execArgs: APP_LAUNCH_ARGS,
    },
  );
  return { ok: true, mode: 'window' };
}

handleGuarded('apps:install', async (_event, request: AppInstallRequest) => {
  if (!appsInstallEnabled()) return { ok: false, error: 'disabled', message: 'Installing apps is off (apps.install).' };
  const slug = request?.slug;
  if (!isValidAppSlug(slug)) return { ok: false, error: 'bad_slug', message: 'Bad app slug.' };
  return appLaunchers.install(request, resolveAppUrl(request.url, appHelperBaseUrl(), slug));
});

handleGuarded('apps:uninstall', async (_event, slug: string) => {
  if (!appsInstallEnabled()) return { ok: false, removed: false };
  if (isValidAppSlug(slug)) closeAppWindow(slug);
  return appLaunchers.uninstall(slug);
});

handleGuarded('apps:open', (_event, slug: string, options?: { handoff?: string | null; url?: string | null }) =>
  openInstalledApp(slug, options?.handoff ?? null, options?.url ?? null),
);

// The renderer supplies only a slug. Resolve the path from this device's local registry.
handleGuarded('apps:reveal', async (_event, slug: string) => {
  if (!appsInstallEnabled() || !isValidAppSlug(slug)) return { ok: false };
  const local = await appLaunchers.get(slug);
  if (!local) return { ok: false };
  shell.showItemInFolder(local.launcherPath);
  return { ok: true };
});

handleGuarded('apps:status', async (_event, slug: string) => {
  const enabled = appsInstallEnabled();
  const installed = enabled ? await appLaunchers.get(slug) : null;
  return { enabled, installed };
});

// Approves a terminal's `gizzi login` (see handleProtocolCallback): a native
// confirmation, then the account's Clerk token approves it; the hosted page
// in the browser when there is no Clerk token (see pairing-approval.ts).
function openPairingApproval(code: string): void {
  const session = authManager.getSessionSnapshot();
  void approvePairing(code, {
    cloudApiBase: process.env.ALLTERNIT_CLOUD_API_URL || URLS.CLOUD_API,
    hostedPairUrl: (c) => new URL(`/pair?code=${encodeURIComponent(c)}`, URLS.PLATFORM).toString(),
    getClerkToken: () => authManager.getClerkToken(FULL_CLERK_REFRESH_WAIT_MS),
    fetch: (input, init) => fetch(input, init),
    confirm: async (request) => {
      const parent = BrowserWindow.getFocusedWindow() ?? BrowserWindow.getAllWindows().find((w) => !w.isDestroyed() && w.isVisible());
      if (parent) {
        if (parent.isMinimized()) parent.restore();
        parent.show();
        parent.focus();
      }
      if (isMac) app.focus({ steal: true });
      const options = {
        type: 'question' as const,
        buttons: ['Approve', 'Cancel'],
        defaultId: 0,
        cancelId: 1,
        message: 'Sign in gizzi on this Mac?',
        detail: describePairingRequest(request),
      };
      const { response } = parent
        ? await dialog.showMessageBox(parent, options)
        : await dialog.showMessageBox(options);
      return response === 0;
    },
    openBrowser: (url) => { openExternalAllowlisted(url); },
    notify: (title, body) => {
      if (Notification.isSupported()) new Notification({ title, body }).show();
      else log.info(`[Pairing] ${title}: ${body}`);
    },
    account: { email: session?.userEmail },
  }).then((outcome) => log.info(`[Pairing] gizzi login ${code}: ${outcome}`));
}

// Real PDF export (Chromium printToPDF) of an HTML page: design/dashboard
// artifacts and the document templates. Hidden window, own in-memory session.
handleGuarded('shell:print-to-pdf', (_event, req: PrintPdfRequest) =>
  printHtmlToPdf(req, () =>
    new BrowserWindow({
      show: false,
      width: 816,
      height: 1056,
      webPreferences: {
        sandbox: true,
        contextIsolation: true,
        nodeIntegration: false,
        partition: `print-pdf-${Date.now()}`,
        backgroundThrottling: false,
      },
    }) as unknown as PrintWindow,
  ));

ipcMain.handle('shell:open-design', () => {
  openDesignStudio();
});

// The Allternit Office window — the ACI rail's bottom-tab surface. Same
// window profile as Design above (the popped-out office suite host).
ipcMain.handle('shell:open-office-window', () => {
  if (officeWindow && !officeWindow.isDestroyed()) {
    void officeWindow.loadURL(new URL('/office', activePlatformUrl).toString());
    officeWindow.show();
    officeWindow.focus();
    return;
  }

  officeWindow = new BrowserWindow({
    width: 1440,
    height: 960,
    minWidth: 960,
    minHeight: 640,
    title: 'Allternit Office',
    titleBarStyle: isMac ? 'hiddenInset' : 'default',
    trafficLightPosition: { x: 16, y: 16 },
    show: false,
    backgroundColor: '#0F0C0A',
    webPreferences: {
      preload: join(__dirname, '../preload/index.js'),
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: true,
      // Same editors as the main window's pane: keep agent edits running
      // while this window is in the background.
      backgroundThrottling: false,
    },
  });

  installWillNavigateGuard(officeWindow.webContents);

  officeWindow.webContents.setWindowOpenHandler(({ url }) => {
    void openExternalAllowlisted(url);
    return { action: 'deny' };
  });
  officeWindow.once('ready-to-show', () => officeWindow?.show());
  officeWindow.on('closed', () => { officeWindow = null; });
  void officeWindow.loadURL(new URL('/office', activePlatformUrl).toString());
});

// Allternit Bots — the bots-only app (/bots) in its own window, so it sits
// beside the full app like Duet beside Claude. Same profile as Office.
ipcMain.handle('shell:open-bots-window', () => {
  const url = new URL('/bots', activePlatformUrl).toString();
  if (botsWindow && !botsWindow.isDestroyed()) {
    botsWindow.show();
    botsWindow.focus();
    return;
  }

  botsWindow = new BrowserWindow({
    width: 1180,
    height: 860,
    minWidth: 760,
    minHeight: 560,
    title: 'Allternit Bots',
    titleBarStyle: isMac ? 'hiddenInset' : 'default',
    trafficLightPosition: { x: 16, y: 16 },
    show: false,
    backgroundColor: '#FFFFFF',
    webPreferences: {
      preload: join(__dirname, '../preload/index.js'),
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: true,
      // Bots keep talking while this window is in the background.
      backgroundThrottling: false,
    },
  });

  installWillNavigateGuard(botsWindow.webContents);

  botsWindow.webContents.setWindowOpenHandler(({ url: next }) => {
    void openExternalAllowlisted(next);
    return { action: 'deny' };
  });
  botsWindow.once('ready-to-show', () => botsWindow?.show());
  botsWindow.on('closed', () => { botsWindow = null; });
  void botsWindow.loadURL(url);
});

// "Open full Allternit" from the Bots window: bring the main window forward
// (reopen it on the platform URL if it was closed) instead of turning the
// Bots window into a second full app.
ipcMain.handle('shell:open-main-window', () => {
  if (!mainWindow || mainWindow.isDestroyed()) {
    mainWindow = createMainWindow();
    void mainWindow.loadURL(activePlatformUrl);
  }
  if (mainWindow.isMinimized()) mainWindow.restore();
  mainWindow.show();
  mainWindow.focus();
});

// HUD — a chrome-free floating panel. Geometry (default 620×220, 72 px above
// the bottom of the work area, clamping, per-display memory) lives in
// hud-geometry.ts; this section applies it to the window.
let hudCompanionAgentId: string | null | undefined;
/** OS/compositor profile: Wayland can't self-place, X11 can't restore ignore-mouse. */
const hudWindowing = resolveHudWindowing(process.platform, process.env, process.argv);
/** Global chord → whether registering it succeeded (Settings + tray show conflicts). */
const hudHotkeyStatus = new Map<string, boolean>();
function hudHotkeyConflicts(): string[] {
  return [...hudHotkeyStatus].filter(([, ok]) => !ok).map(([accelerator]) => accelerator);
}
/** Menus, pickers and dialogs open in the HUD (renderer counts them in). Blur-hide waits for 0. */
let hudSuppressBlur = 0;
let hudShownAt = 0;
/** Hotkey timestamp for the hotkey→shown timing log. */
let hudHotkeyAt: number | null = null;

function isHudAlive(win: BrowserWindow | null = hudWindow): win is BrowserWindow {
  return win !== null && !win.isDestroyed();
}

function fromHud(event: Electron.IpcMainEvent | Electron.IpcMainInvokeEvent): boolean {
  return isHudAlive() && event.sender === hudWindow!.webContents;
}

/** Send to the HUD renderer, after it has loaded if it is still loading. */
function sendToHud(channel: string, ...args: unknown[]): void {
  if (!isHudAlive()) return;
  const wc = hudWindow!.webContents;
  if (wc.isLoading()) wc.once('did-finish-load', () => { if (!wc.isDestroyed()) wc.send(channel, ...args); });
  else wc.send(channel, ...args);
}

// ── Geometry: cursor display on open, memory per display, clamping ─────────
function loadHudBoundsByDisplay(): HudBoundsByDisplay {
  return parseHudBoundsByDisplay(store.get('hudBounds'));
}

function workAreaFor(bounds: HudRect): HudRect {
  return screen.getDisplayMatching(bounds).workArea;
}

/** Where the HUD opens on the display under the cursor. */
function hudBoundsAtCursor(): HudRect {
  const display = screen.getDisplayNearestPoint(screen.getCursorScreenPoint());
  return hudBoundsForDisplay(display.workArea, loadHudBoundsByDisplay()[String(display.id)]);
}

/**
 * The box was opened from the pet or a mark and sits there until it closes.
 * That spot is never saved: the person's own spot stays theirs.
 */
let hudAnchor: {
  on: 'pet' | 'mark';
  grow: 'up' | 'down';
  top: number;
  /** The person dragged the box: it no longer follows, and grows from the bottom as ever. */
  moved: boolean;
  /** The person changed the width: the new size is kept, the saved spot is not touched. */
  resized: boolean;
} | null = null;

const persistHudBounds = debounce(() => {
  if (!isHudAlive() || (hudAnchor && !hudAnchor.resized)) return;
  const bounds = hudWindow!.getBounds();
  const display = screen.getDisplayMatching(bounds);
  const all = loadHudBoundsByDisplay();
  const key = String(display.id);
  if (hudAnchor) {
    const own = hudBoundsForDisplay(display.workArea, all[key]);
    store.set('hudBounds', { ...all, [key]: clampHudBounds({ x: own.x, y: own.y + own.height - bounds.height, width: bounds.width, height: bounds.height }, display.workArea) });
  } else {
    store.set('hudBounds', { ...all, [key]: bounds });
  }
}, 400);

/** Put the box beside the pet or a mark. Wayland places windows itself. */
function anchorHud(on: 'pet' | 'mark', rect: HudRect): void {
  if (!hudWindowing.clientPlacement) return;
  const display = screen.getDisplayMatching(rect);
  const size = isHudAlive() ? hudWindow!.getBounds() : hudBoundsForDisplay(display.workArea, loadHudBoundsByDisplay()[String(display.id)]);
  // A change of the person's own spot that is still waiting is saved first.
  if (!hudAnchor) persistHudBounds.flush();
  const { bounds, grow } = on === 'pet'
    ? hudBoundsFromPet(rect, size, display.workArea)
    : hudBoundsNearRect(rect, size, display.workArea, desktopCompanion.enabled() ? desktopCompanion.side() : 0);
  hudAnchor = { on, grow, top: bounds.y, moved: false, resized: hudAnchor?.resized ?? false };
  if (isHudAlive()) setHudBounds(bounds);
  else hudInitialBounds = bounds;
}

/** A box hanging below the pet or a mark grows downward: its top edge stays put. */
function growFromAnchor(next: HudRect): HudRect {
  return hudAnchor && !hudAnchor.moved && hudAnchor.grow === 'down' ? { ...next, y: hudAnchor.top } : next;
}

function setHudBounds(bounds: HudRect): void {
  if (isHudAlive()) applyHudBounds(hudWindow!, bounds);
}

/** Put the HUD on the cursor's display unless it is already sitting there. */
function placeHudOnCursorDisplay(): void {
  if (!isHudAlive() || !hudWindowing.clientPlacement) return;
  const cursorDisplay = screen.getDisplayNearestPoint(screen.getCursorScreenPoint());
  const current = hudWindow!.getBounds();
  if (screen.getDisplayMatching(current).id === cursorDisplay.id) {
    setHudBounds(clampHudBounds(current, cursorDisplay.workArea));
    return;
  }
  setHudBounds(hudBoundsAtCursor());
}

/** Displays changed: pull the HUD back onto whatever screen it now overlaps most. */
function reclampHud(): void {
  if (!isHudAlive()) return;
  const current = hudWindow!.getBounds();
  const next = clampHudBounds(current, workAreaFor(current));
  if (next.x !== current.x || next.y !== current.y || next.width !== current.width || next.height !== current.height) setHudBounds(next);
}
app.whenReady().then(() => {
  screen.on('display-removed', reclampHud);
  screen.on('display-metrics-changed', reclampHud);
}).catch(() => {});

// ── Linux cursor feed (click-through) and game-overlay watch ────────────────
// `setIgnoreMouseEvents(…, { forward: true })` is macOS/Windows only; on
// Linux mousemove stops while the window ignores the mouse, so main polls the
// cursor and pushes it in (`shell:hud:cursor`, CSS px or null when outside).
let stopHudCursorFeed: (() => void) | null = null;
function startHudCursorFeed(): void {
  if (process.platform !== 'linux' || stopHudCursorFeed || !isHudAlive()) return;
  let last: string | null = null;
  const timer = setInterval(() => {
    if (!isHudAlive() || !hudWindow!.isVisible()) return;
    const point = cursorPointInWindow(screen.getCursorScreenPoint(), hudWindow!.getBounds(), hudWindow!.webContents.getZoomFactor());
    const key = point ? `${Math.round(point.x)},${Math.round(point.y)}` : 'null';
    if (key === last) return;
    last = key;
    hudWindow!.webContents.send('shell:hud:cursor', point);
  }, 33);
  stopHudCursorFeed = () => { clearInterval(timer); stopHudCursorFeed = null; };
}

let stopHudGameOverlay: (() => void) | null = null;
function startHudGameOverlay(): void {
  if (stopHudGameOverlay || !isHudAlive()) return;
  stopHudGameOverlay = startHudGameOverlayWatch({
    enumerate: async () => {
      const windows = await enumerateWindowsFrontToBack(process.pid, false);
      return enumerationFailed(windows) ? null : windows;
    },
    displayBounds: () => (isHudAlive() ? screen.getDisplayMatching(hudWindow!.getBounds()).bounds : screen.getPrimaryDisplay().bounds),
    selfPid: process.pid,
    send: (state) => sendToHud('shell:hud:game-overlay', state),
  });
}
function stopHudWatches(): void {
  stopHudCursorFeed?.();
  if (stopHudGameOverlay) {
    stopHudGameOverlay();
    stopHudGameOverlay = null;
    sendToHud('shell:hud:game-overlay', INACTIVE_GAME_OVERLAY);
  }
}

// ── Show / hide ─────────────────────────────────────────────────────────────
function showHudWindow({ place = true }: { place?: boolean } = {}): void {
  if (!isHudAlive()) return;
  const wasVisible = hudWindow!.isVisible();
  if (place && !wasVisible) placeHudOnCursorDisplay();
  hudWindow!.show();
  hudWindow!.focus();
  hudWindow!.moveTop();
  // Window focus alone leaves the page without keyboard focus on a reopened
  // panel; focus the webContents and tell the renderer to put the caret back.
  hudWindow!.webContents.focus();
  hudWindow!.webContents.send('shell:hud:shown');
  hudShownAt = Date.now();
  if (hudHotkeyAt !== null) {
    log.debug(`[HUD] hotkey→shown ${(performance.now() - hudHotkeyAt).toFixed(1)} ms`);
    hudHotkeyAt = null;
  }
  if (hudCompanionAgentId !== undefined) desktopCompanion.attachPetToHud(hudWindow!.getBounds(), hudAnchor?.on === 'mark');
  startHudCursorFeed();
  startHudGameOverlay();
  pushHudState();
}

function hideHudWindow(): void {
  pointOverlay.hudHidden();
  if (isHudAlive()) {
    persistHudBounds.flush();
    hudWindow!.hide();
  }
  if (hudAnchor) {
    hudAnchor = null;
    // Back to the person's own spot, for the next plain open.
    if (isHudAlive()) setHudBounds(hudBoundsAtCursor());
  }
  hudSuppressBlur = 0;
  hudMoveOrigin = null;
  stopHudWatches();
  desktopCompanion.detachPetFromHud();
  pushHudState();
}

function hudUrl(): string {
  const url = new URL('/hud', activePlatformUrl);
  if (hudCompanionAgentId !== undefined) url.searchParams.set('companion', hudCompanionAgentId ?? 'first');
  return url.toString();
}

/**
 * Open Quick Work for the pet's bot, above or below where the pet stands.
 * `toggle` (a click on the pet) closes it when it is already open. The first
 * open after a drop attaches the window the pet was dropped on.
 */
function openHudForCompanion(agentId: string | null, pet?: Electron.Rectangle, toggle = false): void {
  if (!mayOpenHud(authManager.hasSession())) return;
  if (toggle && hudCompanionAgentId === agentId && isHudAlive() && hudWindow!.isVisible()) {
    hideHudWindow();
    return;
  }
  setHudCompanion(agentId);
  if (pet) anchorHud('pet', pet);
  openHudWindow({ place: !hudAnchor });
  if (toggle && petDrop) {
    const drop = petDrop;
    petDrop = null;
    void sendBotCarryContext(drop);
  }
}

/** Open the box beside what was just marked; the pet stands beside it. */
function openHudAtMark(rect: HudRect): void {
  if (!mayOpenHud(authManager.hasSession())) return;
  petDrop = null;
  setHudCompanion(desktopCompanion.agentId());
  anchorHud('mark', rect);
  openHudWindow({ place: !hudAnchor });
}

function setHudCompanion(agentId: string | null): void {
  if (hudCompanionAgentId === agentId) return;
  hudCompanionAgentId = agentId;
  botCarryContext = null;
  carryRead++;
  if (isHudAlive()) void hudWindow!.loadURL(hudUrl());
}

// What the pet is sitting on, for Quick Work (see bot-carry-context.ts). The
// HUD asks for the latest on load and gets each new one pushed.
let botCarryContext: BotCarryContext | null = null;
/** The window the pet was dropped on while the box was closed: attached at the next click, once. */
let petDrop: Promise<LookWindow | null> | null = null;

/** X11 reports physical pixels too; only the point version of the conversion exists there. */
function x11ToDip(rect: Electron.Rectangle): Electron.Rectangle {
  const from = screen.screenToDipPoint({ x: rect.x, y: rect.y });
  const to = screen.screenToDipPoint({ x: rect.x + rect.width, y: rect.y + rect.height });
  return { x: from.x, y: from.y, width: to.x - from.x, height: to.y - from.y };
}

/** Every window front to back, in points. Titles come only with a Screen Recording permission that is already there; never prompts. */
async function windowsInPoints(): Promise<LookWindow[] | null> {
  const titles = !isMac || systemPreferences.getMediaAccessStatus('screen') === 'granted';
  const list = await enumerateWindowsFrontToBack(process.pid, titles).catch(() => null);
  if (!list || enumerationFailed(list)) return null;
  return list.map((w) => ({
    app: w.app, appId: '', pid: w.pid, id: w.id, title: w.title,
    // Windows reports physical pixels; everything here is in points.
    bounds: process.platform === 'win32' ? screen.screenToDipRect(null, w.bounds)
      : process.platform === 'linux' && hudWindowing.clientPlacement ? x11ToDip(w.bounds) : w.bounds,
  }));
}

/** The other app's window under the middle of `rect`, or null: the desktop, or a window of our own. */
async function windowUnder(rect: Electron.Rectangle): Promise<LookWindow | null> {
  const x = rect.x + rect.width / 2;
  const y = rect.y + rect.height / 2;
  const hit = pointableWindows((await windowsInPoints()) ?? [])
    .find(({ bounds: b }) => x >= b.x && x < b.x + b.width && y >= b.y && y < b.y + b.height);
  return hit && hit.pid !== process.pid ? hit : null;
}

let carryRead = 0;
/** Attach a window to the box. The block list and private windows apply here as in every other read. */
async function sendBotCarryContext(found: Promise<LookWindow | null>): Promise<void> {
  const read = ++carryRead;
  const target = await found.catch(() => null);
  // It may have closed or changed its title since the drop.
  const now = target && (await windowsInPoints())?.find((w) => w.id === target.id && w.pid === target.pid);
  if (!now) return;
  const access = await windowAccess(now, desktopCompanion.blockList(), companionDriver);
  const named = (app: string, title: string) => offerCarryContext({ app, title, text: '', intent: '', computer: false, kind: '' });
  let context: BotCarryContext & { error?: string };
  if (access.access === 'blocked') context = { ...named(now.app, ''), error: 'this window is off limits' };
  else if (access.access === 'outline') context = named(access.app, '');
  else context = { ...named(access.app, access.title), image: await captureWindow(now.id, now.bounds) };
  // A newer drop, a closed box or another bot since: this one is stale.
  if (read !== carryRead || !isHudAlive() || !hudWindow!.isVisible()) return;
  botCarryContext = context;
  hudWindow!.webContents.send('shell:hud:carry-context', context);
}
// ── Point and ask (point-overlay.ts) ────────────────────────────────────────
const pointOverlay = installPointOverlay({
  origin: () => activePlatformUrl,
  preload: join(__dirname, '../preload/index.js'),
  supported: osHostPlan.windowHotkeys && !HEADLESS,
  clientPlacement: hudWindowing.clientPlacement,
  allowed: () => platformUiResolved && !backgroundMode && authManagerReady && mayOpenHud(authManager.hasSession())
    && (app as unknown as { isQuitting?: boolean }).isQuitting !== true,
  guardNavigation: installWillNavigateGuard,
  windows: windowsInPoints,
  driver: companionDriver,
  blockList: () => desktopCompanion.blockList(),
  hud: () => (isHudAlive() ? hudWindow : null),
  hideHud: () => hideHudWindow(),
  openHudAt: openHudAtMark,
  attachWindow: (target) => {
    petDrop = null;
    openHudForCompanion(desktopCompanion.agentId(), desktopCompanion.bounds() ?? undefined);
    if (target && target.pid !== process.pid) void sendBotCarryContext(Promise.resolve(target));
  },
  attachMark: (mark) => {
    botCarryContext = {
      ...offerCarryContext({ app: mark.app, title: mark.title, text: '', intent: '', computer: false, kind: '' }),
      ...(mark.image ? { image: mark.image } : {}),
    };
    sendToHud('shell:hud:carry-context', botCarryContext);
  },
  pet: { follow: () => desktopCompanion.startFollowing(), release: () => desktopCompanion.stopFollowing(), raise: () => desktopCompanion.raise() },
  log,
});

ipcMain.handle('shell:hud:carry-context', (event) => {
  if (!fromHud(event)) return null;
  return botCarryContext;
});

/** Broadcast the HUD's open/closed state and active session to the main window. */
function pushHudState() {
  const open = isHudAlive() && hudWindow!.isVisible();
  if (mainWindow && !mainWindow.isDestroyed()) {
    broadcastToMainWindows('shell:hud:state', { open, sessionId: hudSessionId });
  }
}

let hudInitialBounds: Electron.Rectangle | null = null;
function createHudWindow({ show }: { show: boolean }): BrowserWindow {
  const initial = hudInitialBounds ?? hudBoundsAtCursor();
  hudInitialBounds = null;
  const win = new BrowserWindow({
    ...initial,
    minWidth: HUD_MIN_WIDTH,
    minHeight: HUD_MIN_HEIGHT,
    maxWidth: HUD_MAX_WIDTH,
    maxHeight: HUD_MAX_HEIGHT,
    title: 'Allternit HUD',
    frame: false,
    transparent: true,
    // Keep resizable false so a transparent frameless window does not expose a
    // system-level edge-resize hot-zone (Windows grows a few px per drag when
    // this is true). Resizing is the renderer's handles over set-hud-bounds;
    // dragging is the renderer drag handle + IPC.
    resizable: false,
    movable: true,
    minimizable: false,
    maximizable: false,
    fullscreenable: false,
    skipTaskbar: !isMac,
    hasShadow: false,
    alwaysOnTop: true,
    // NSPanel on macOS keeps the HUD out of the cmd-tab anchor and lets it
    // float above fullscreen apps.
    type: isMac ? 'panel' : undefined,
    roundedCorners: true,
    visualEffectState: 'active',
    hiddenInMissionControl: isMac,
    // The pre-warmed window is created hidden; an on-demand one shows at once
    // so it gets a rendering surface (a hidden panel can delay ready-to-show,
    // e.g. under Playwright). The transparent background hides the pre-paint.
    show,
    backgroundColor: '#00000000',
    // No backgroundThrottling override: the HUD is pre-warmed hidden, and the
    // default throttling keeps its timers and rAF slow until it is shown.
    webPreferences: {
      preload: join(__dirname, '../preload/index.js'),
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: true,
    },
  });

  installWillNavigateGuard(win.webContents);

  // Float above normal windows on every Space, fullscreen apps included. macOS
  // keeps the panel at 'floating'; Windows/Linux use 'pop-up-menu' rather than
  // 'screen-saver', which also covered system UI (Start, notifications, UAC).
  win.setAlwaysOnTop(true, isMac ? 'floating' : 'pop-up-menu');
  try {
    win.setVisibleOnAllWorkspaces?.(true, { visibleOnFullScreen: true, skipTransformProcessType: true });
  } catch {
    // Best effort — not supported on every platform/configuration.
  }

  return win;
}

/** Create the HUD window and wire its handlers. `show:false` pre-warms it. */
function ensureHudWindow({ show }: { show: boolean }): BrowserWindow {
  if (isHudAlive()) return hudWindow!;
  if (!mayOpenHud(authManager.hasSession())) throw new Error('HUD is unavailable until this computer is paired');
  log.info('[HUD] Creating floating HUD window', { show });
  const win = createHudWindow({ show });
  hudWindow = win;
  win.webContents.setWindowOpenHandler(({ url }) => {
    void openExternalAllowlisted(url);
    return { action: 'deny' };
  });
  win.webContents.on('did-fail-load', (_event, errorCode, errorDescription) => {
    log.error('[HUD] Failed to load HUD window:', errorCode, errorDescription);
  });
  win.webContents.on('did-start-navigation', (details) => {
    if (details.isMainFrame && !details.isSameDocument) pointOverlay.hudNavigated();
  });
  win.webContents.on('did-finish-load', () => {
    log.info('[HUD] HUD window finished loading', { url: win.webContents.getURL() });
  });
  win.once('ready-to-show', () => {
    if (hudWindow === win && win.isVisible()) showHudWindow({ place: false });
  });
  // ⌘W / Alt+F4 hide the HUD like Escape does; destroying it would lose the
  // draft. Only a real quit closes it.
  win.on('close', (event) => {
    if ((app as unknown as { isQuitting?: boolean }).isQuitting) return;
    event.preventDefault();
    hideHudWindow();
  });
  win.on('closed', () => {
    log.info('[HUD] HUD window closed');
    if (annotationWindow && !annotationWindow.isDestroyed()) annotationWindow.close();
    persistHudBounds.cancel();
    if (hudWindow === win) hudWindow = null;
    hudSessionId = null;
    hideHudWindow();
  });
  win.on('blur', () => {
    if (store.get('hudHideOnBlur') !== true || hudSuppressBlur > 0 || hudMoveOrigin) return;
    // Pointing for the box takes the keyboard; the box stays.
    if (pointOverlay.active()) return;
    // A blur right after show is the OS settling focus, not the user leaving.
    if (Date.now() - hudShownAt < 200) return;
    if (annotationWindow && !annotationWindow.isDestroyed() && annotationWindow.isVisible()) return;
    if (win.webContents.isDevToolsFocused()) return;
    hideHudWindow();
  });
  const onGeometry = () => {
    if (!win.isVisible()) return;
    if (hudCompanionAgentId !== undefined) desktopCompanion.attachPetToHud(win.getBounds(), hudAnchor?.on === 'mark');
    persistHudBounds();
  };
  win.on('move', onGeometry);
  win.on('resize', onGeometry);
  void win.loadURL(hudUrl());
  return win;
}

function openHudWindow({ place = true }: { place?: boolean } = {}): void {
  if (!mayOpenHud(authManager.hasSession())) {
    log.info('[HUD] Not opening before pairing');
    return;
  }
  if (isHudAlive()) {
    showHudWindow({ place });
    return;
  }
  ensureHudWindow({ show: true });
  showHudWindow({ place: false });
}

/** Pre-create the HUD hidden once the main window is up, so the first summon is instant. */
let hudPrewarmTimer: ReturnType<typeof setTimeout> | null = null;
function prewarmHudWindowSoon(): void {
  if (HEADLESS || !mayOpenHud(authManager.hasSession()) || hudPrewarmTimer || isHudAlive()) return;
  hudPrewarmTimer = setTimeout(() => {
    if (isHudAlive() || (app as unknown as { isQuitting?: boolean }).isQuitting) return;
    try {
      ensureHudWindow({ show: false });
    } catch (error) {
      log.warn('[HUD] Pre-warm failed; the HUD will be created on first open:', error);
    }
  }, 1500);
}

function toggleHudWindow(): void {
  if (!mayOpenHud(authManager.hasSession())) {
    log.info('[HUD] Not opening before pairing');
    return;
  }
  if (isHudAlive()) {
    if (hudWindow!.isVisible() && hudWindow!.isFocused()) {
      hideHudWindow();
      return;
    }
  }
  openHudWindow();
}

/** Global chord handler: synchronous show+focus, timed for the debug log. */
function onHudHotkey(): void {
  hudHotkeyAt = performance.now();
  toggleHudWindow();
  if (!isHudAlive() || !hudWindow!.isVisible()) hudHotkeyAt = null;
}

/**
 * Plain open (not the pet's companion HUD). If the window still has a
 * `?companion=` URL loaded, reload the plain HUD. `sessionId` retargets the
 * HUD to that chat (`shell:hud:goto`).
 */
ipcMain.handle('shell:open-hud', (_event, options?: { sessionId?: unknown }) => {
  hudCompanionAgentId = undefined;
  if (isHudAlive() && new URL(hudWindow!.webContents.getURL() || 'about:blank').searchParams.has('companion')) {
    botCarryContext = null;
    void hudWindow!.loadURL(hudUrl());
  }
  openHudWindow();
  const sessionId = typeof options?.sessionId === 'string' && options.sessionId ? options.sessionId : null;
  if (sessionId) sendToHud('shell:hud:goto', sessionId);
});
ipcMain.handle('shell:close-hud', () => {
  // Hide, not close: closing would tear down its webContents and lose composer state.
  if (isHudAlive()) hideHudWindow();
});
/** "Open in app": hide the HUD (which hands its session to the main window) and bring the app forward. */
ipcMain.handle('shell:hud:handoff', () => {
  if (isHudAlive() && hudWindow!.isVisible()) hideHudWindow();
  showOrReopenMainWindow();
});
ipcMain.handle('shell:toggle-hud', () => toggleHudWindow());
ipcMain.handle('shell:show-hud', () => openHudWindow());

let hudMoveOrigin: { cursorX: number; cursorY: number; x: number; y: number; width: number; height: number } | null = null;
ipcMain.handle('shell:hud:begin-move', (event) => {
  if (!fromHud(event)) return;
  if (hudAnchor) hudAnchor.moved = true;
  const cursor = screen.getCursorScreenPoint();
  hudMoveOrigin = { cursorX: cursor.x, cursorY: cursor.y, ...hudWindow!.getBounds() };
  hudWindow!.setIgnoreMouseEvents(false);
});
ipcMain.handle('shell:hud:end-move', (event) => {
  if (!fromHud(event)) return;
  hudMoveOrigin = null;
  // Mid-drag the bar may hang off an edge; settle it fully on one screen.
  const current = hudWindow!.getBounds();
  setHudBounds(clampHudBounds(current, workAreaFor(current)));
});
ipcMain.handle('shell:move-hud', (event, delta: { dx?: number; dy?: number; x?: number; y?: number; width?: number; height?: number }) => {
  // Two renderer call sites send different shapes: HudApp's drag handler
  // sends {dx, dy}; composer-drag sends {x, y, width, height} deltas. Accept
  // both, and only apply a size change when width/height are provided.
  if (!fromHud(event)) return;
  const cursor = hudMoveOrigin ? screen.getCursorScreenPoint() : null;
  const dx = cursor && hudMoveOrigin ? cursor.x - hudMoveOrigin.cursorX : Number(delta?.dx ?? delta?.x ?? 0);
  const dy = cursor && hudMoveOrigin ? cursor.y - hudMoveOrigin.cursorY : Number(delta?.dy ?? delta?.y ?? 0);
  const [currentWidth, currentHeight] = hudWindow!.getSize();
  const width = delta?.width !== undefined ? Number(delta.width) : currentWidth;
  const height = delta?.height !== undefined ? Number(delta.height) : currentHeight;
  if (![dx, dy, width, height].every(Number.isFinite)) return;
  if (hudAnchor) hudAnchor.moved = true;
  const [x, y] = hudMoveOrigin ? [hudMoveOrigin.x, hudMoveOrigin.y] : hudWindow!.getPosition();
  const target = { x: Math.round(x + dx), y: Math.round(y + dy), width: Math.round(width), height: Math.round(height) };
  // During a drag stay lenient (cross displays, hang off an edge) against the
  // display under the cursor; end-move settles it. A one-shot move is strict.
  setHudBounds(cursor
    ? keepHudReachable(target, screen.getDisplayNearestPoint(cursor).workArea)
    : clampHudBounds(target, workAreaFor(target)));
});
ipcMain.handle('shell:resize-hud', (event, bounds: { height: number }) => {
  if (!fromHud(event)) return;
  const current = hudWindow!.getBounds();
  const requested = Number(bounds?.height);
  if (!Number.isFinite(requested)) return;
  // Bottom edge stays put so the bar grows/collapses upward, stopping at the
  // top of its own display's work area (not y=0 of the primary).
  // Below the pet or a mark the top edge stays put instead.
  const area = workAreaFor(current);
  const next = resizeHudFromBottom(current, requested, area);
  setHudBounds(clampHudBounds(growFromAnchor(next), area));
});
ipcMain.handle('shell:set-hud-bounds', (event, bounds: { x?: number; y?: number; width?: number; height?: number }) => {
  if (!fromHud(event)) return;
  const current = hudWindow!.getBounds();
  const next = growFromAnchor(mergeHudBounds(current, bounds));
  // Fitting the content only changes the height; a new width is the person's.
  if (hudAnchor && next.width !== current.width) hudAnchor.resized = true;
  setHudBounds(clampHudBounds(next, workAreaFor(next)));
});

/** Reset to the default size and spot on the display under the cursor. */
ipcMain.handle('shell:hud:reset-layout', () => {
  if (!isHudAlive()) return { ok: true };
  const display = screen.getDisplayNearestPoint(screen.getCursorScreenPoint());
  const { [String(display.id)]: _dropped, ...rest } = loadHudBoundsByDisplay();
  store.set('hudBounds', rest);
  hudAnchor = null;
  setHudBounds(defaultHudBounds(display.workArea));
  return { ok: true };
});

ipcMain.on('shell:hud:ignore-mouse', (event, ignore: boolean) => {
  if (!fromHud(event)) return;
  try {
    // X11 cannot reliably restore from ignore-mouse, so the HUD stays solid there.
    hudWindow!.setIgnoreMouseEvents(Boolean(ignore) && hudWindowing.ignoreMouse, { forward: true });
  } catch (error) {
    log.warn('[HUD] Failed to set ignore mouse events:', error);
  }
});

ipcMain.on('shell:hud:workspace-transfer', (event, transferring: boolean) => {
  if (!fromHud(event)) return;
  try {
    // The HUD lives on every workspace from creation. A drag may raise it
    // there again (transferring) but the end of the drag must restore that
    // baseline, not turn it off — turning it off stranded the HUD on one Space.
    void transferring;
    hudWindow!.setVisibleOnAllWorkspaces?.(true, { visibleOnFullScreen: true, skipTransformProcessType: true });
  } catch (error) {
    log.warn('[HUD] Failed to set workspace transfer:', error);
  }
});

ipcMain.on('shell:hud:session', (event, sessionId: string | null) => {
  if (!fromHud(event)) return;
  hudSessionId = typeof sessionId === 'string' ? sessionId : null;
  pushHudState();
});

/** Renderer counts menus/pickers/dialogs in and out so hide-on-blur leaves them alone. */
ipcMain.on('shell:hud:suppress-blur', (event, on: unknown) => {
  if (!fromHud(event)) return;
  hudSuppressBlur = Math.max(0, hudSuppressBlur + (on === true ? 1 : -1));
});

interface HudPrefs {
  hideOnBlur: boolean;
  hotkeys: Array<{ accelerator: string; registered: boolean }>;
}
function hudPrefs(): HudPrefs {
  return {
    hideOnBlur: store.get('hudHideOnBlur') === true,
    hotkeys: [...hudHotkeyStatus].map(([accelerator, registered]) => ({ accelerator, registered })),
  };
}
// ============================================================================
// Island bar (⌥⇧Space / Alt+Shift+Space; program "Island bar + Team map", lane 28)
// ============================================================================

const islandBar = createIslandBarWindow({
  isMac,
  preload: join(__dirname, '../preload/index.js'),
  platformUrl: () => activePlatformUrl,
  mayOpen: () => mayOpenHud(authManager.hasSession()),
  guardNavigation: installWillNavigateGuard,
  openExternal: (url) => { void openExternalAllowlisted(url); },
  isQuitting: () => (app as unknown as { isQuitting?: boolean }).isQuitting === true,
  log,
});

// ─── Control tray popover (Control plan B6a, PLAN D9) ───────────────────────
// Tray left click opens the ai page `/tray/control` (lane B5), behind flag `control.tray`, in a small
// window under the icon. Same session and preload as the main window.
const controlTray = createControlTrayWindow({
  isMac,
  preload: join(__dirname, '../preload/index.js'),
  platformUrl: () => activePlatformUrl,
  mayOpen: () => !HEADLESS && mayOpenHud(authManager.hasSession()),
  trayBounds: () => (tray ? tray.getBounds() : null),
  guardNavigation: installWillNavigateGuard,
  openExternal: (url) => { void openExternalAllowlisted(url); },
  isQuitting: () => (app as unknown as { isQuitting?: boolean }).isQuitting === true,
  log,
});

/** Create the popover page hidden once the app is up, so it keeps the request badge current. */
let controlTrayPrewarmTimer: ReturnType<typeof setTimeout> | null = null;
function prewarmControlTraySoon(): void {
  if (HEADLESS || !tray || controlTrayPrewarmTimer || !featureFlagManager.get<boolean>('control.tray')) return;
  controlTrayPrewarmTimer = setTimeout(() => {
    controlTrayPrewarmTimer = null;
    controlTray.prewarm();
  }, 2500);
}

/** Popover top frame, or a main window's top frame. */
function fromControlTrayOrApp(event: Electron.IpcMainInvokeEvent): boolean {
  if (event.senderFrame !== event.sender.mainFrame) return false;
  return controlTray.isFrom(event.sender, event.senderFrame)
    || listMainWindows().some((entry) => entry.window.webContents === event.sender);
}

/** Show the main window on the Control view (ai B1 listens on `control-tray:open-control`). */
function openControlInMainWindow(detail: OpenControlDetail): void {
  controlTray.hide();
  showOrReopenMainWindow();
  const win = mainWindow;
  if (!win || win.isDestroyed()) return; // Still starting: the startup window shows instead.
  const send = () => { if (!win.isDestroyed()) win.webContents.send('control-tray:open-control', detail); };
  if (win.webContents.isLoading()) win.webContents.once('did-finish-load', send);
  else send();
}

ipcMain.handle('control-tray:open-control', (event, raw: unknown) => {
  if (!fromControlTrayOrApp(event)) return;
  openControlInMainWindow(parseOpenControl(raw));
});
ipcMain.handle('control-tray:hide', (event) => {
  if (controlTray.isFrom(event.sender, event.senderFrame)) controlTray.hide();
});
ipcMain.handle('control-tray:set-badge', (event, count: unknown) => {
  if (!fromControlTrayOrApp(event)) return;
  const next = clampControlBadge(count);
  if (next === null || next === controlPending) return;
  controlPending = next;
  void updateTrayMenu();
});
// The popover footer's Quit does what the tray menu's last item does.
ipcMain.handle('control-tray:quit', (event) => {
  if (!controlTray.isFrom(event.sender, event.senderFrame)) return;
  if (backgroundModeAvailable()) quitCompletelyNow();
  else app.quit();
});

const islandPill = createIslandPillWindow({
  isMac,
  platform: process.platform,
  linuxBackend: linuxOzoneBackend(process.env, process.argv),
  preload: join(__dirname, '../preload/index.js'),
  platformUrl: () => activePlatformUrl,
  enabled: () => featureFlagManager.get<boolean>('bar.island') === true && mayOpenHud(authManager.hasSession()),
  guardNavigation: installWillNavigateGuard,
  openExternal: (url) => { void openExternalAllowlisted(url); },
  isQuitting: () => (app as unknown as { isQuitting?: boolean }).isQuitting === true,
  onJobsChanged: () => { void updateTrayMenu(); },
  log,
});

/** What the two changeable shortcuts share. */
const hotkeyDeps: Pick<HotkeyDeps, 'platform' | 'sessionType' | 'register' | 'unregister' | 'notify' | 'log'> = {
  platform: process.platform,
  sessionType: process.env.XDG_SESSION_TYPE,
  register: (accelerator, onPress) => globalShortcut.register(accelerator, onPress),
  unregister: (accelerator) => globalShortcut.unregister(accelerator),
  notify: (title, body) => { if (Notification.isSupported()) new Notification({ title, body }).show(); },
  log: (message) => log.warn(message),
};
/** One table, so Gizzi and the Island bar never hold the same key. */
const hotkeyClaims = createHotkeyClaims();

const islandHotkey = createIslandHotkey({
  ...hotkeyDeps,
  readSaved: () => store.get('islandBarShortcut'),
  save: (shortcut) => { if (shortcut) store.set('islandBarShortcut', shortcut); else store.delete('islandBarShortcut'); },
  readNoticeShownFor: () => store.get('islandBarNoticeShownFor'),
  saveNoticeShownFor: (shortcut) => { if (shortcut) store.set('islandBarNoticeShownFor', shortcut); else store.delete('islandBarNoticeShownFor'); },
  onPress: () => pressIslandHotkey(),
  onChange: (status: IslandHotkeyStatus) => {
    log.info('[IslandBar] hotkey', status);
    broadcastToMainWindows('island-bar:hotkey-changed', status);
  },
}, hotkeyClaims);

// ─── Call Gizzi (point and ask) ──────────────────────────────────────────────
const gizziHotkey = createGlobalHotkey({
  ...hotkeyDeps,
  owner: 'gizzi',
  claims: hotkeyClaims,
  readSaved: () => store.get('gizziShortcut'),
  save: (shortcut) => { if (shortcut) store.set('gizziShortcut', shortcut); else store.delete('gizziShortcut'); },
  readNoticeShownFor: () => store.get('gizziNoticeShownFor'),
  saveNoticeShownFor: (shortcut) => { if (shortcut) store.set('gizziNoticeShownFor', shortcut); else store.delete('gizziNoticeShownFor'); },
  onPress: () => pointOverlay.pressKey(),
  onChange: (status: HotkeyStatus) => {
    log.info('[Gizzi] hotkey', status);
    broadcastToMainWindows('point:hotkey-changed', status);
  },
});

/** Hold the key only while there is a Gizzi to call: signed in, pet on, app not in the background. */
function syncGizziHotkey(): void {
  if (gizziHotkeyReady && osHostPlan.windowHotkeys && !HEADLESS && !backgroundMode
    && authManagerReady && mayOpenHud(authManager.hasSession()) && desktopCompanion.enabled()) gizziHotkey.start();
  else gizziHotkey.stop();
}

/** Settings lives in the app windows; only their own page may read or change the key. */
function handleFromMainWindow(channel: string, fn: (value: unknown) => unknown): void {
  handleGuarded(channel, (event, value: unknown) => {
    if (event.senderFrame !== event.sender.mainFrame || !listMainWindows().some((entry) => entry.window.webContents === event.sender)) {
      throw new Error(`Untrusted IPC sender for channel "${channel}"`);
    }
    return fn(value);
  });
}
handleFromMainWindow('point:get-hotkey', () => gizziHotkey.status());
handleFromMainWindow('point:set-hotkey', (shortcut) => gizziHotkey.set(typeof shortcut === 'string' && shortcut.length <= 60 ? shortcut : null));
handleFromMainWindow('point:suspend-hotkey', (suspended) => { gizziHotkey.suspend(suspended === true); });

// ─── Allternit Live (PLAN steps 5, 7, 10; live-native.ts) ────────────────────
const liveFlagOn = () => featureFlagManager.get<boolean>('bar.island') === true && featureFlagManager.get<boolean>('live.island') === true;

// ⌘D switches Live between talking and typing; held only while Live is open.
const liveTypeToggle = createLiveTypeToggle({
  register: (accelerator, onPress) => globalShortcut.register(accelerator, onPress),
  unregister: (accelerator) => globalShortcut.unregister(accelerator),
  onToggle: () => islandPill.setTyping(!islandPill.typing()),
  log: (message) => log.warn(message),
});

function closeLive(): void {
  liveTypeToggle.disarm();
  islandPill.closeLive();
}

/**
 * The Island hotkey opens Live in the pill (a second press closes it). With
 * `live.island` turned off, on native Wayland (no pill window) or before
 * pairing it opens the Island bar, as before.
 */
function pressIslandHotkey(): void {
  if (liveFlagOn() && islandPill.hasWindow()) {
    if (islandPill.isLive()) { closeLive(); return; }
    if (islandPill.openLive()) { liveTypeToggle.arm(); return; }
  }
  islandBar.toggle();
}

/** Windows that show Live: main windows, agent cursor windows, the Island pill and bar. */
function isLiveWindow(sender: WebContents): boolean {
  return listMainWindows().some((entry) => entry.window.webContents === sender)
    || agentCursorWindow.windows().some((w) => w.webContents === sender)
    || islandPill.isFrom(sender)
    || islandBar.isFrom(sender);
}

function broadcastLive(channel: string, payload: unknown): void {
  broadcastToMainWindows(channel, payload);
  for (const win of [...agentCursorWindow.windows(), islandBar.window()]) {
    if (win && !win.isDestroyed()) win.webContents.send(channel, payload);
  }
  islandPill.send(channel, payload);
}

const liveNative = installLiveNative({
  ownScreen: (mode, target) => computerUseDriverManager.ownScreen(mode, target),
  stopAll: () => stopAllHotkey.stopAll(),
  agentsActive: () => agentCursorWindow.anyVisible() || computerUseDriverManager.getControl()?.acting === true,
  isTrusted: isLiveWindow,
  broadcast: broadcastLive,
  api: async <T,>(method: 'GET' | 'POST', path: string, body?: unknown): Promise<T | null> => {
    try {
      const res = await fetch(`${URLS.API}${path}`, {
        method,
        headers: { ...localApiHeaders(), ...(body === undefined ? {} : { 'Content-Type': 'application/json' }) },
        body: body === undefined ? undefined : JSON.stringify(body),
        signal: AbortSignal.timeout(3000),
      });
      return res.ok ? ((await res.json().catch(() => ({}))) as T) : null;
    } catch {
      return null;
    }
  },
  deviceId: () => coworkDevice.id,
  resumeDriver: () => stopAllHotkey.resumeLocalDriver(),
  log,
});

/** Hold the key only while the Desktop flag `bar.island` is on (default off). */
function syncIslandBarWithFlag(): void {
  if (osHostPlan.windowHotkeys && featureFlagManager.get<boolean>('bar.island') === true) islandHotkey.start();
  else {
    islandHotkey.stop();
    liveTypeToggle.disarm();
    islandBar.hide();
    islandPill.reset();
  }
  void updateTrayMenu();
}
featureFlagManager.onChange((key) => {
  if (key === 'bar.island' && app.isReady()) syncIslandBarWithFlag();
});

ipcMain.handle('island-bar:get-hotkey', () => islandHotkey.status());
ipcMain.handle('island-bar:set-hotkey', (_event, shortcut: unknown) =>
  islandHotkey.set(typeof shortcut === 'string' ? shortcut : null));
ipcMain.handle('island-bar:suspend-hotkey', (_event, suspended: unknown) => {
  islandHotkey.suspend(suspended === true);
});
ipcMain.handle('island-bar:open', () => {
  if (islandHotkey.status().reason !== 'off') islandBar.open();
});
ipcMain.handle('island-bar:toggle', () => {
  if (islandHotkey.status().reason !== 'off') islandBar.toggle();
});
ipcMain.handle('island-bar:hide', (event) => {
  if (islandBar.isFrom(event.sender)) islandBar.hide();
});
ipcMain.handle('island-bar:set-height', (event, height: unknown) => {
  if (islandBar.isFrom(event.sender)) islandBar.setHeight(height);
});
// Bar jobs for the pill (lane 29). The main process does not hold the bar job
// stream, so each ai window that follows jobs reports its whole list here:
// main windows, the bar window and the pill page; top frame only.
ipcMain.on('island-bar:jobs', (event, jobs: unknown) => {
  if (event.senderFrame !== event.sender.mainFrame) return;
  const trusted = islandBar.isFrom(event.sender)
    || islandPill.isFrom(event.sender)
    || listMainWindows().some((entry) => entry.window.webContents === event.sender);
  if (!trusted) return;
  islandPill.report(event.sender, jobs);
});
ipcMain.handle('island-bar:set-pill-size', (event, size: unknown) => {
  islandPill.setSize(event.sender, size);
});
// Live (pill page only): the parts that take clicks, closing Live, and the talk/type switch.
ipcMain.handle('island-bar:set-pill-hit', (event, regions: unknown) => {
  islandPill.setHitRegions(event.sender, regions);
});
ipcMain.handle('island-live:set-open', (event, open: unknown, typing: unknown) => {
  if (event.senderFrame === event.sender.mainFrame) islandPill.setLiveOpen(event.sender, open, typing);
});
ipcMain.handle('island-live:close', (event) => {
  if (islandPill.isFrom(event.sender)) closeLive();
});
ipcMain.handle('island-live:set-typing', (event, typing: unknown) => {
  if (islandPill.isFrom(event.sender)) islandPill.setTyping(typing === true);
});

ipcMain.handle('shell:hud:get-prefs', () => hudPrefs());
ipcMain.handle('shell:hud:set-prefs', (_event, prefs: { hideOnBlur?: unknown }) => {
  if (typeof prefs?.hideOnBlur === 'boolean') store.set('hudHideOnBlur', prefs.hideOnBlur);
  return hudPrefs();
});

/**
 * The HUD's screenshot button uses getDisplayMedia, which Electron rejects
 * unless main answers the request. Grant the HUD the screen it sits on; deny
 * every other frame (unchanged behavior). Failures answer with no source, so
 * the renderer's promise rejects and it can show the error instead of
 * silently doing nothing.
 */
app.whenReady().then(() => {
  session.defaultSession.setDisplayMediaRequestHandler((request, callback) => {
    const requester = request.frame ? webContents.fromFrame(request.frame) : undefined;
    // "Their screen, live": a Live window armed this request (live:preview-arm).
    if (liveNative.answerPreview(requester, request.videoRequested, callback)) return;
    if (!isHudAlive() || !requester || requester !== hudWindow!.webContents || !request.videoRequested) {
      callback({});
      return;
    }
    const displayId = String(screen.getDisplayMatching(hudWindow!.getBounds()).id);
    desktopCapturer.getSources({ types: ['screen'], thumbnailSize: { width: 0, height: 0 } })
      .then((sources) => {
        const source = sources.find((s) => s.display_id === displayId) ?? sources[0];
        if (!source) {
          log.warn('[HUD] Screenshot: no screen source (Screen Recording permission?)');
          callback({});
          return;
        }
        callback({ video: source });
      })
      .catch((error) => {
        log.warn('[HUD] Screenshot: capture source lookup failed:', error);
        callback({});
      });
  });
}).catch(() => {});

ipcMain.on('device:info', (event) => {
  // Sync IPC must always set returnValue or the renderer blocks.
  try {
    assertTrustedSender(event, 'device:info');
    event.returnValue = coworkDevice;
  } catch {
    event.returnValue = null;
  }
});

/**
 * Settings → Cowork devices: record this computer as trusted. Only main holds
 * the local API's spawn-time secret (backend-manager), and the API trusts a
 * desktop registration only when that secret is present, so a renderer
 * request can't do it. Runs once the backend is up and again from the
 * renderer after sign-in (`device:register`).
 */
async function registerThisComputer(): Promise<boolean> {
  const session = authManager.getSessionSnapshot();
  if (!session || !backendManager.getDesktopAccessToken()) return false;
  try {
    const response = await fetch(`${URLS.API}/api/v1/cowork/devices/register`, {
      method: 'POST',
      headers: {
        ...backendManager.getLocalAuthHeaders(session.userId),
        'x-allternit-user-email': session.userEmail,
        ...coworkDeviceHeaders(coworkDevice),
        'content-type': 'application/json',
      },
      body: JSON.stringify(coworkDevice),
    });
    if (!response.ok) log.warn(`[Cowork] Registering this computer failed (${response.status})`);
    // The same Mac as a computer (ACI P4): sessions show it as their
    // computer, and control / hand-offs apply to it like any other.
    const computer = await fetch(`${URLS.API}/api/v1/computers/this-device`, {
      method: 'POST',
      headers: {
        ...backendManager.getLocalAuthHeaders(session.userId),
        'x-allternit-user-email': session.userEmail,
        'content-type': 'application/json',
      },
      body: JSON.stringify(coworkDevice),
    });
    if (!computer.ok) log.warn(`[Computers] Registering this computer failed (${computer.status})`);
    return response.ok && computer.ok;
  } catch (error) {
    log.warn('[Cowork] Registering this computer failed:', error);
    return false;
  }
}

handleGuarded('device:register', () => {
  syncScreenNode();
  return registerThisComputer();
});

handleGuarded('links:set-open-in-app', (_event, enabled: unknown) => {
  openLinksInApp = enabled === true;
  store.set('openLinksInApp', openLinksInApp);
});

// The slice of the HUD windowing profile the renderer may see. nativeDrag is
// true on Wayland: the compositor ignores setBounds positions there, so the
// renderer declares an app-region drag strip and the compositor moves it.
ipcMain.on('shell:hud:windowing', (event) => {
  event.returnValue = hudWindowingView(hudWindowing);
});

/** Broadcast the annotation overlay's open/closed state to the HUD window. */
function pushAnnotationState() {
  const open = annotationWindow !== null && !annotationWindow.isDestroyed() && annotationWindow.isVisible();
  hudWindow?.webContents.send('shell:hud:annotation:state', { open });
}

function createAnnotationWindow(): BrowserWindow {
  const hudBounds = hudWindow && !hudWindow.isDestroyed() ? hudWindow.getBounds() : undefined;
  const display = hudBounds
    ? screen.getDisplayNearestPoint({ x: hudBounds.x + hudBounds.width / 2, y: hudBounds.y + hudBounds.height / 2 })
    : screen.getPrimaryDisplay();
  const { x, y, width, height } = display.bounds;

  const win = new BrowserWindow({
    x,
    y,
    width,
    height,
    title: 'Allternit Annotation',
    frame: false,
    transparent: true,
    resizable: false,
    movable: false,
    minimizable: false,
    maximizable: false,
    fullscreenable: false,
    skipTaskbar: !isMac,
    hasShadow: false,
    alwaysOnTop: true,
    type: isMac ? 'panel' : undefined,
    roundedCorners: false,
    visualEffectState: 'active',
    hiddenInMissionControl: isMac,
    show: true,
    backgroundColor: '#00000000',
    webPreferences: {
      preload: join(__dirname, '../preload/index.js'),
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: true,
    },
  });

  installWillNavigateGuard(win.webContents);

  win.setAlwaysOnTop(true, isMac ? 'floating' : 'screen-saver');
  try {
    win.setVisibleOnAllWorkspaces?.(true, { visibleOnFullScreen: true, skipTransformProcessType: true });
  } catch {
    // Best effort — not supported on every platform/configuration.
  }

  return win;
}

function openAnnotationWindow(): void {
  if (annotationWindow && !annotationWindow.isDestroyed()) {
    annotationWindow.show();
    annotationWindow.focus();
    annotationWindow.moveTop();
    pushAnnotationState();
    return;
  }

  annotationWindow = createAnnotationWindow();

  annotationWindow.webContents.setWindowOpenHandler(({ url }) => {
    void openExternalAllowlisted(url);
    return { action: 'deny' };
  });
  annotationWindow.on('closed', () => {
    annotationWindow = null;
    pushAnnotationState();
  });
  annotationWindow.once('ready-to-show', () => {
    annotationWindow?.show();
    annotationWindow?.focus();
    annotationWindow?.moveTop();
    pushAnnotationState();
  });

  const url = new URL('/hud/annotate', activePlatformUrl).toString();
  log.info('[Annotation] Loading annotation window URL:', url);
  void annotationWindow.loadURL(url);
}

ipcMain.handle('shell:hud:annotation:open', openAnnotationWindow);
ipcMain.handle('shell:hud:annotation:close', () => {
  if (annotationWindow && !annotationWindow.isDestroyed()) {
    annotationWindow.close();
  }
});
ipcMain.on('shell:hud:annotation:clear', () => {
  annotationWindow?.webContents.send('shell:hud:annotation:clear');
});
handleGuarded('shell:hud:annotation:save', async (_event, base64Png: string) => {
  if (!base64Png || typeof base64Png !== 'string') {
    return { success: false, error: 'No image data provided' };
  }
  const saveOptions = {
    title: 'Save Annotation',
    defaultPath: 'annotation.png',
    filters: [{ name: 'PNG Images', extensions: ['png'] }],
  };
  const result = annotationWindow && !annotationWindow.isDestroyed()
    ? await dialog.showSaveDialog(annotationWindow, saveOptions)
    : await dialog.showSaveDialog(saveOptions);
  if (result.canceled || !result.filePath) {
    return { success: false };
  }
  try {
    const data = base64Png.replace(/^data:image\/png;base64,/, '');
    await fs.promises.writeFile(result.filePath, Buffer.from(data, 'base64'));
    return { success: true, path: result.filePath };
  } catch (error) {
    log.warn('[Annotation] Failed to save image:', error);
    return { success: false, error: String(error) };
  }
});

function openFabricSessionWindow(runtimeId?: string): void {
  if (remoteControlWindow && !remoteControlWindow.isDestroyed()) {
    remoteControlWindow.show();
    remoteControlWindow.focus();
    return;
  }

  remoteControlWindow = new BrowserWindow({
    width: 1280,
    height: 840,
    minWidth: 820,
    minHeight: 560,
    title: 'Allternit Fabric Transport',
    titleBarStyle: isMac ? 'hiddenInset' : 'default',
    trafficLightPosition: { x: 16, y: 16 },
    show: false,
    backgroundColor: '#FFFFFF',
    webPreferences: {
      preload: join(__dirname, '../preload/index.js'),
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: true,
    },
  });

  installWillNavigateGuard(remoteControlWindow.webContents);

  remoteControlWindow.webContents.setWindowOpenHandler(({ url }) => {
    void openExternalAllowlisted(url);
    return { action: 'deny' };
  });
  remoteControlWindow.once('ready-to-show', () => remoteControlWindow?.show());
  remoteControlWindow.on('closed', () => { remoteControlWindow = null; });
  const dashboardUrl = process.env.ALLTERNIT_FABRIC_SESSION_URL
    ? new URL('/', process.env.ALLTERNIT_FABRIC_SESSION_URL)
    : new URL('/fabric-session.html', activePlatformUrl);
  if (runtimeId) {
    dashboardUrl.searchParams.set('runtime', runtimeId);
  }
  void remoteControlWindow.loadURL(dashboardUrl.toString());
}

ipcMain.handle('shell:open-remote-control', (_event, runtimeId?: string) => {
  openFabricSessionWindow(typeof runtimeId === 'string' ? runtimeId : undefined);
});

ipcMain.handle('shell:open-fabric-session', (_event, runtimeId?: string) => {
  openFabricSessionWindow(typeof runtimeId === 'string' ? runtimeId : undefined);
});

/**
 * Deliver an office payload to the main window's renderer over a preload
 * channel (`office:open-target` / `office:open-file`). The renderer's office
 * desktop bridge routes it into the shell's office surface (in-shell editor
 * view when the shell is mounted, otherwise the editor route).
 *
 * Queues while the main window is missing or still loading; the queue flushes
 * on did-finish-load (registered in createMainWindow). There are no separate
 * office windows anymore — one office surface, one window.
 */
function deliverToMainWindow(channel: string, payload: unknown): void {
  if (!mainWindow || mainWindow.isDestroyed() || mainWindow.webContents.isLoading()) {
    pendingOfficeDeliveries.push({ channel, payload });
    return;
  }
  if (mainWindow.isMinimized()) mainWindow.restore();
  mainWindow.show();
  mainWindow.focus();
  mainWindow.webContents.send(channel, payload);
}

function flushPendingOfficeDeliveries(): void {
  const pending = pendingOfficeDeliveries.splice(0, pendingOfficeDeliveries.length);
  for (const delivery of pending) {
    deliverToMainWindow(delivery.channel, delivery.payload);
  }
}

/** Open an office target in the main window (hub launcher target included). */
function openOfficeTarget(target: OfficeTarget, artifactId?: string): void {
  deliverToMainWindow('office:open-target', { target, artifactId: artifactId ?? null });
}

/**
 * Open a file from a file-association ("Open with Allternit") in its editor.
 * The bytes are delivered to the main window over IPC after load; the
 * web app's office desktop bridge stashes and routes them (file-handoff).
 */
function openOfficeWithFile(filePath: string): void {
  const editor = editorForFile(filePath);
  if (!editor) {
    log.warn('[Office] Unsupported file association:', filePath);
    return;
  }
  let bytes: Buffer;
  try {
    bytes = fs.readFileSync(filePath);
  } catch (error) {
    log.error('[Office] Failed to read associated file:', filePath, error);
    return;
  }
  deliverToMainWindow('office:open-file', { name: basename(filePath), bytes });
}

ipcMain.handle('shell:open-docs', (_event, artifactId?: unknown) => {
  openOfficeTarget('docs', typeof artifactId === 'string' && artifactId ? artifactId : undefined);
});

const openOfficeFromIpc = (target?: unknown, artifactId?: unknown) => {
  openOfficeTarget(
    isOfficeTarget(target) ? target : 'launcher',
    typeof artifactId === 'string' && artifactId ? artifactId : undefined,
  );
};

ipcMain.handle('shell:open-office', (_event, target?: unknown, artifactId?: unknown) => {
  openOfficeFromIpc(target, artifactId);
});

// `ipcMain.handle` registers an invoke-handler, not an EventEmitter listener,
// so tests (and fire-and-forget senders) use the `ipcMain.on` path.
ipcMain.on('shell:open-office', (_event, target?: unknown, artifactId?: unknown) => {
  openOfficeFromIpc(target, artifactId);
});

const codeSessionWindows = new Map<string, BrowserWindow>();
const botComputerWindows = new Map<string, BrowserWindow>();
const botPhoneWindows = new Map<string, BrowserWindow>();

ipcMain.handle('shell:open-bot-phone', (_event, options: { botId: string; title?: string }) => {
  if (!options?.botId) throw new Error('A bot ID is required');
  const existing = botPhoneWindows.get(options.botId);
  if (existing && !existing.isDestroyed()) {
    existing.show();
    existing.focus();
    return;
  }
  const phoneWindow = new BrowserWindow({
    ...BOT_PHONE_WINDOW_SIZE,
    title: options.title || 'Bot phone',
    titleBarStyle: isMac ? 'hiddenInset' : 'default',
    trafficLightPosition: { x: 16, y: 12 },
    show: false,
    backgroundColor: '#FFFFFF',
    webPreferences: {
      preload: join(__dirname, '../preload/index.js'),
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: true,
    },
  });
  installWillNavigateGuard(phoneWindow.webContents);
  botPhoneWindows.set(options.botId, phoneWindow);
  phoneWindow.once('ready-to-show', () => phoneWindow.show());
  phoneWindow.on('closed', () => { botPhoneWindows.delete(options.botId); });
  phoneWindow.webContents.setWindowOpenHandler(({ url: target }) => {
    void openExternalAllowlisted(target);
    return { action: 'deny' };
  });
  void phoneWindow.loadURL(buildBotPhoneWindowUrl(activePlatformUrl, options.botId));
});

ipcMain.handle('shell:open-session', (_event, options: { sessionId: string; workspaceId?: string; title?: string }) => {
  if (!options?.sessionId) throw new Error('A session ID is required');

  const existing = codeSessionWindows.get(options.sessionId);
  if (existing && !existing.isDestroyed()) {
    existing.show();
    existing.focus();
    return;
  }

  const sessionWindow = new BrowserWindow({
    width: 1180,
    height: 820,
    minWidth: 760,
    minHeight: 560,
    title: options.title || 'Allternit Code Session',
    titleBarStyle: isMac ? 'hiddenInset' : 'default',
    trafficLightPosition: { x: 16, y: 16 },
    show: false,
    backgroundColor: '#0F0C0A',
    webPreferences: {
      preload: join(__dirname, '../preload/index.js'),
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: true,
      webviewTag: true,
    },
  });

  installWillNavigateGuard(sessionWindow.webContents);

  codeSessionWindows.set(options.sessionId, sessionWindow);

  // Use /shell so the detached session query params are consumed by ShellApp.
  // The old /platform path no longer exists as a routed page.
  const url = new URL('/shell', activePlatformUrl);
  url.searchParams.set('detachedSurface', 'code');
  url.searchParams.set('detachedSessionId', options.sessionId);
  if (options.workspaceId) url.searchParams.set('detachedWorkspaceId', options.workspaceId);

  sessionWindow.once('ready-to-show', () => sessionWindow.show());
  sessionWindow.on('closed', () => { codeSessionWindows.delete(options.sessionId); });
  sessionWindow.webContents.setWindowOpenHandler(({ url: target }) => {
    void openExternalAllowlisted(target);
    return { action: 'deny' };
  });
  void sessionWindow.loadURL(url.toString());
});

ipcMain.handle('shell:open-bot-computer', (_event, options: { botId: string; title?: string; sandboxId?: string }) => {
  if (!options?.botId) throw new Error('A bot ID is required');

  const existing = botComputerWindows.get(options.botId);
  if (existing && !existing.isDestroyed()) {
    existing.show();
    existing.focus();
    return;
  }

  const computerWindow = new BrowserWindow({
    width: 1280,
    height: 840,
    minWidth: 820,
    minHeight: 560,
    title: options.title || 'Bot computer',
    titleBarStyle: isMac ? 'hiddenInset' : 'default',
    trafficLightPosition: { x: 16, y: 16 },
    show: false,
    backgroundColor: '#0F0C0A',
    webPreferences: {
      preload: join(__dirname, '../preload/index.js'),
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: true,
      backgroundThrottling: false,
    },
  });

  installWillNavigateGuard(computerWindow.webContents);
  computerWindow.webContents.setBackgroundThrottling(false);
  botComputerWindows.set(options.botId, computerWindow);

  const url = buildBotComputerWindowUrl(activePlatformUrl, options);
  computerWindow.once('ready-to-show', () => computerWindow.show());
  computerWindow.on('closed', () => { botComputerWindows.delete(options.botId); });
  computerWindow.webContents.setWindowOpenHandler(({ url: target }) => {
    void openExternalAllowlisted(target);
    return { action: 'deny' };
  });
  void computerWindow.loadURL(url);
});

ipcMain.handle('shell:get-office-host-status', async () => detectOfficeHostStatus());
ipcMain.handle('office-addins:get-status', async () => {
  const manager = await getOfficeAddinManager();
  return Object.fromEntries((['word', 'excel', 'powerpoint'] as OfficeProductId[]).map((product) => [product, manager.getStatus(product)]));
});
handleGuarded('office-addins:install', async (_event, product: OfficeProductId) => (await getOfficeAddinManager()).install(product));
handleGuarded('office-addins:repair', async (_event, product: OfficeProductId) => (await getOfficeAddinManager()).repair(product));
handleGuarded('office-addins:remove', async (_event, product: OfficeProductId, binding?: HostDeleteBinding) => { const check = guardHostDelete(binding); const manager = await getOfficeAddinManager(); check(); return manager.remove(product); });

// Desktop auth
ipcMain.handle('auth:get-session', async () => {
  const session = await authManager.getSession();
  if (!session) {
    return null;
  }

  return {
    userId: session.userId,
    userEmail: session.userEmail,
    deletionEpoch: authManager.getDeletionSessionEpoch(),
    deletionSessionId: authManager.getDeletionSessionIdentity()?.sessionId ?? null,
    expiresAt: session.expiresAt,
    runtimeId: session.runtimeId,
    organizationId: session.organizationId,
    capabilities: session.capabilities,
  };
});
ipcMain.handle('auth:list-accounts', async () => authManager.listAccounts());
handleGuarded('auth:forget-account', async (_event, userId: string) => {
  await authManager.forgetAccount(userId);
});
handleGuarded('aci-image:run', (event, request: unknown) => runAciImage(event.sender, request, () => authManager.getSessionSnapshot()?.userId));
handleGuarded('aci-image:read', async (_event, id: unknown) => {
  const identity = authManager.getSessionSnapshot()?.userId;
  const bytes = await readAciImageArtifact(id, identity);
  return bytes && identity === authManager.getSessionSnapshot()?.userId ? `data:image/png;base64,${bytes.toString('base64')}` : null;
});
handleGuarded('aci-image:show', () => showAciImageBrowser());
handleGuarded('aci-image:cancel', (event, requestId: string) => cancelAciImage(event.sender, requestId));

handleGuarded('auth:sign-out', async (_event, nextAccountId?: string) => {
  pointOverlay.abort('sign-out');
  gizziHotkeyReady = false;
  syncGizziHotkey();
  await teardownAciImages();
  // First, while the Clerk session can still revoke the Files key: removes
  // every Finder location of the account and the files macOS kept for them.
  await filesDriveManager.signOut();
  await authManager.signOut(nextAccountId);
  // The mesh node state is enrolled to the signed-out user's mesh identity.
  // Drop it so the next account enrolls its own node instead of reusing it.
  await meshManager.stop().catch(() => {});
  await fs.promises.rm(join(app.getPath('userData'), 'mesh'), { recursive: true, force: true }).catch((error) => {
    log.warn('[Auth] Could not clear mesh node state on sign-out:', error);
  });
  app.relaunch();
  quitCompletelyNow();
});

// ============================================================================
// IPC: Window Controls
// ============================================================================

// D2-15e-ipc: every window-control call acts on the window that sent it, from its main frame
// (window-controls.ts). The renderer only reads state, identity and full screen; minimize, maximize,
// close, always-on-top, bounds, center, hide, show and minimize-to-tray had no caller and are gone.
const fromSender = (sender: never): BrowserWindow | null => BrowserWindow.fromWebContents(sender);
const isWorkspaceWindow = (win: BrowserWindow): boolean => getMainWindowEntry(win) !== undefined;

ipcMain.handle('window:set-full-screen', (event, on: unknown) => {
  const win = senderMainWindow(event, fromSender, isWorkspaceWindow);
  if (!win) return false;
  win.setFullScreen(on === true);
  return on === true;
});
ipcMain.handle('window:is-full-screen', (event) => senderMainWindow(event, fromSender, isWorkspaceWindow)?.isFullScreen() ?? false);

ipcMain.handle('window:get-identity', (event) => mainWindowIdentity(senderWindow(event, fromSender)));

ipcMain.handle('window:get-state', (event) => {
  const win = senderWindow(event, fromSender);
  if (!win) return null;
  return {
    maximized: win.isMaximized(),
    minimized: win.isMinimized(),
    fullscreen: win.isFullScreen(),
    focused: win.isFocused(),
    bounds: win.getBounds(),
  };
});

ipcMain.on('mini-window:hide', () => { miniWindow?.hide(); });
ipcMain.on('mini-window:toggle', () => toggleMiniWindow());

// ============================================================================
// IPC: Theme
// ============================================================================

ipcMain.handle('theme:get', () =>
  nativeTheme.shouldUseDarkColors ? 'dark' : 'light'
);

handleGuarded('theme:set', (_event, theme: 'light' | 'dark' | 'system') => {
  nativeTheme.themeSource = theme;
  store.set('theme', theme);
});

// Push theme changes to all renderer windows
nativeTheme.on('updated', () => {
  const isDark = nativeTheme.shouldUseDarkColors;
  BrowserWindow.getAllWindows().forEach((w) => {
    if (!w.isDestroyed()) w.webContents.send('theme:updated', isDark);
  });
});

// ============================================================================
// IPC: Dialogs
// ============================================================================

handleGuarded('dialog:show-save', async (_event, options: Electron.SaveDialogOptions) => {
  const win = mainWindow ?? BrowserWindow.getFocusedWindow();
  if (!win) return { canceled: true };
  return dialog.showSaveDialog(win, options ?? {});
});

handleGuarded('dialog:show-open', async (_event, options: Electron.OpenDialogOptions) => {
  const win = mainWindow ?? BrowserWindow.getFocusedWindow();
  if (!win) return { canceled: true, filePaths: [] };
  return dialog.showOpenDialog(win, options ?? {});
});

// ============================================================================
// IPC: Sidecar — gizzi-code AI runtime (port ${PORTS.GIZZI})
// The platform uses window.allternitSidecar to discover the backend URL.
// ============================================================================

ipcMain.handle('sidecar:get-status', async (): Promise<'running' | 'stopped' | 'error'> => {
  if (!gizziManager.isRunning()) return 'stopped';
  try {
    const res = await fetch(`${gizziManager.getUrl()}/v1/global/health`, {
      headers: gizziManager.getAuthHeader()
        ? { Authorization: gizziManager.getAuthHeader()! }
        : undefined,
      signal: AbortSignal.timeout(1000),
    });
    return res.ok || res.status === 401 || res.status === 404 ? 'running' : 'error';
  } catch {
    return 'error';
  }
});

ipcMain.handle('sidecar:get-api-url', () => (
  gizziManager.isRunning() ? 'allternit-gizzi://runtime' : undefined
));

handleGuarded('sidecar:start', async () => {
  try {
    const url = await startGizziRuntime();
    updateSidecarConfig(url);
    return true;
  } catch {
    return false;
  }
});

handleGuarded('sidecar:stop', () => { gizziManager.stop(); return true; });

handleGuarded('sidecar:restart', async () => {
  try {
    gizziManager.stop();
    const url = await startGizziRuntime();
    updateSidecarConfig(url);
    return true;
  } catch {
    return false;
  }
});

// ============================================================================
// IPC: Connection settings
// ============================================================================

ipcMain.handle('connection:test', async (event, target?: { remoteUrl?: string }) => {
  const backend = store.get('backend');
  let url = activeBackendUrl;
  let mode: string = backend.mode;
  // The Connect page checks a typed server address before it is saved.
  if (target?.remoteUrl) {
    assertTrustedSender(event, 'connection:test');
    let parsed: URL;
    try {
      parsed = new URL(target.remoteUrl);
    } catch {
      return { mode: 'remote', url: target.remoteUrl, status: 'invalid' };
    }
    if (parsed.protocol !== 'https:' && parsed.protocol !== 'http:') {
      return { mode: 'remote', url: target.remoteUrl, status: 'invalid' };
    }
    url = parsed.origin;
    mode = 'remote';
  }
  const started = Date.now();
  try {
    const res = await fetch(`${url}/health`, {
      signal: AbortSignal.timeout(3000),
    });
    return { mode, url, status: res.ok ? 'connected' : 'error', latencyMs: Date.now() - started };
  } catch {
    return { mode, url, status: 'disconnected' };
  }
});

ipcMain.handle('connection:get-backend', () => {
  const backend = store.get('backend');
  return { mode: backend.mode, url: activeBackendUrl };
});

handleGuarded('connection:set-backend', async (_event, input: { mode: 'bundled' | 'remote' | 'development'; remoteUrl?: string; restart?: boolean }) => {
  const { restart, ...config } = input;
  const nextBackend = { ...store.get('backend'), ...config };
  store.set('backend', nextBackend);
  void authManager.updateBackendProfile({
    mode: nextBackend.mode,
    remoteUrl: nextBackend.remoteUrl,
  });

  // Resolve the new active backend URL so subsequent connection tests and
  // SDK consumers point at the right place.
  if (nextBackend.mode === 'remote' && nextBackend.remoteUrl) {
    activeBackendUrl = nextBackend.remoteUrl;
  } else if (nextBackend.mode === 'development') {
    activeBackendUrl = URLS.DEV_UI;
  } else {
    activeBackendUrl = URLS.API;
  }

  broadcastToMainWindows('connection:state', { mode: nextBackend.mode, url: activeBackendUrl });
  // Connect page "Save and restart": the engine choice applies on the next launch.
  if (restart) {
    setTimeout(() => {
      app.relaunch();
      quitCompletelyNow();
    }, 300);
  }
});

// ============================================================================
// IPC: VM Setup (onboarding) — Lima-based
// Lima manages the Ubuntu VM lifecycle via `limactl`. No custom images needed.
// Install: brew install lima
// ============================================================================

ipcMain.handle('vm-setup:check-connectivity', async () => {
  const [internet, github, services] = await Promise.allSettled([
    fetch('https://1.1.1.1', { signal: AbortSignal.timeout(3000) }),
    fetch('https://github.com', { signal: AbortSignal.timeout(3000) }),
    fetch('https://allternit.com', { signal: AbortSignal.timeout(3000) }),
  ]);
  return {
    internet: internet.status === 'fulfilled',
    github: github.status === 'fulfilled',
    allternitServices: services.status === 'fulfilled',
  };
});

// "check-images-exist" now means "is Lima installed and the VM provisioned?"
ipcMain.handle('vm-setup:check-images-exist', async () => {
  const limaReady = await isLimaInstalled();
  log.info(`[VM Setup] Lima installed: ${limaReady}`);
  return limaReady;
});

// "download-images" now means "install Lima via brew if not present"
handleGuarded('vm-setup:download-images', async (event) => {
  const alreadyInstalled = await isLimaInstalled();
  if (alreadyInstalled) {
    event.sender.send('vm-setup:download-progress', {
      stage: 'complete',
      fileName: 'lima',
      bytesDownloaded: 1,
      totalBytes: 1,
      speed: 0,
      eta: 0,
    });
    return true;
  }

  log.info('[VM Setup] Installing Lima...');
  await installLima();
  event.sender.send('vm-setup:download-progress', {
    stage: 'complete',
    fileName: 'lima',
    bytesDownloaded: 1,
    totalBytes: 1,
    speed: 0,
    eta: 0,
  });
  return true;
});

handleGuarded('vm-setup:initialize-vm', async (event) => {
  const sendProgress = (stage: string, message: string, progress: number) => {
    event.sender.send('vm-setup:init-progress', { stage, message, progress });
  };

  try {
    sendProgress('verifying', 'Checking Lima installation...', 10);
    const limaReady = await isLimaInstalled();
    if (!limaReady) {
      throw new Error('Lima is not installed. Run vm-setup:download-images first.');
    }

    await startVM(sendProgress);
    log.info('[VM Setup] Lima VM started successfully');
    return true;
  } catch (error) {
    log.error('[VM Setup] Failed to start Lima VM:', error);
    throw new Error(`Failed to start VM: ${(error as Error).message}`);
  }
});

ipcMain.handle('vm-setup:get-vm-status', async (): Promise<'running' | 'stopped' | 'error'> => {
  const status = await getVMStatus();
  if (status === 'running') return 'running';
  if (status === 'error') return 'error';
  return 'stopped';
});

// ============================================================================
// IPC: Extension Bridge
// Lets the renderer subscribe to Chrome extension messages and send responses.
// ============================================================================

ipcMain.handle('extension:get-status', () => ({
  connected: getConnectedExtensionSockets().length > 0,
}));

ipcMain.handle('extension:send', (_event, message: unknown) => {
  return sendToExtension(message);
});

// ============================================================================
// IPC: Tunnel (Cloudflare Web Access)
// ============================================================================

handleGuarded('tunnel:enable', async () => {
  try {
    const url = await tunnelManager.enableWebAccess();
    return { success: true, url };
  } catch (error) {
    log.error('[Tunnel] Failed to enable web access:', error);
    return { success: false, error: (error as Error).message };
  }
});

// Start tunnel only — no browser redirect. Used by the in-app onboarding wizard
// so it can register the backend directly without opening a system browser tab.
handleGuarded('tunnel:start', async () => {
  try {
    const url = await tunnelManager.start();
    const token = tunnelManager.getToken();
    return { success: true, url, token };
  } catch (error) {
    log.error('[Tunnel] Failed to start:', error);
    return { success: false, error: (error as Error).message };
  }
});

handleGuarded('tunnel:disable', () => {
  tunnelManager.stop();
  return { success: true };
});

ipcMain.handle('tunnel:get-url', () => tunnelManager.getUrl());

ipcMain.handle('tunnel:get-status', () => tunnelManager.getState());

// ============================================================================
// IPC: Onboarding
// ============================================================================

ipcMain.handle('app:is-first-launch', () => !store.get('onboardingComplete'));

ipcMain.handle('app:complete-onboarding', () => {
  store.set('onboardingComplete', true);
  return true;
});

// ============================================================================
// IPC: Permission Guide — macOS permission detection + native overlay
// ============================================================================

ipcMain.handle('permission-guide:check', async () => checkPermissions());

handleGuarded('permission-guide:present', async (_event, panel: 'accessibility' | 'screen-recording') => {
  // The guide and System Settings must not open under a window that takes every click.
  pointOverlay.abort('permission guide');
  return presentGuide(panel);
});

ipcMain.handle('permission-guide:dismiss', () => dismissGuide());

ipcMain.handle('permission-guide:get-status', () => getGuideStatus());

ipcMain.handle('permission-guide:request-check', async () => {
  invalidatePermissionCache();
  const status = await checkPermissions();
  store.set('permissions.lastStatus', { ...status, checkedAt: new Date().toISOString() });
  broadcastToMainWindows('permission-guide:status', status);
  return status;
});

ipcMain.handle('permission-guide:ready-for-check', async () => {
  // Called by the renderer's onboarding wizard when it reaches the permissions step.
  // This allows the platform UI to control exact timing instead of relying on a fixed delay.
  log.info('[Main] Renderer signaled ready for permission check');
  invalidatePermissionCache();
  const status = await checkPermissions();
  store.set('permissions.lastStatus', { ...status, checkedAt: new Date().toISOString() });
  broadcastToMainWindows('permission-guide:status', status);
  // If this is the first launch and onboarding hasn't started yet, kick it off now.
  if (permissionOnboardingResolver) {
    const resolver = permissionOnboardingResolver;
    permissionOnboardingResolver = null;
    resolver();
  }
  return status;
});

// ============================================================================
// IPC: Feature Flags
// ============================================================================

ipcMain.handle('featureFlags:get', (_event, key?: string) =>
  key ? featureFlagManager.get(key) : featureFlagManager.getAll()
);

handleGuarded('featureFlags:set', (_event, key: string, value: unknown) => {
  featureFlagManager.set(key, value as import('./feature-flags.js').FlagValue);
  return true;
});

// ============================================================================
// IPC: Persisted State
// ============================================================================

ipcMain.handle('state:get', (_event, key: string) => persistedState.get(key as never));

handleGuarded('state:set', (_event, key: string, value: unknown) => {
  persistedState.set(key as never, value as never);
  // Push to all renderer windows
  BrowserWindow.getAllWindows().forEach(w => {
    if (!w.isDestroyed()) w.webContents.send('state:changed', { key, value });
  });
  return true;
});

handleGuarded('state:patch', (_event, key: string, partial: unknown) => {
  persistedState.patch(key as never, partial as never);
  return true;
});

// ============================================================================
// IPC: Find in Page
// ============================================================================

ipcMain.handle('window:find-in-page', (_event, text: string | undefined, options?: Electron.FindInPageOptions) => {
  if (!mainWindow) return;
  if (!text && !options?.findNext) return;
  mainWindow.webContents.findInPage(text ?? '', options);
});

ipcMain.handle('window:find-stop', (_event, keepSelection?: boolean) => {
  mainWindow?.webContents.stopFindInPage(keepSelection ? 'keepSelection' : 'clearSelection');
});

// Forward find results to renderer
app.whenReady().then(() => {
  // Attach find-in-page result forwarding whenever a new window is created
  app.on('browser-window-created', (_e, win) => {
    win.webContents.on('found-in-page', (_event, result) => {
      win.webContents.send('window:find-result', result);
    });
  });
});

// ============================================================================
// IPC: Locale / i18n
// ============================================================================

ipcMain.handle('locale:get', () => {
  const stored = persistedState.get('prefs').locale;
  return stored ?? app.getLocale();
});

handleGuarded('locale:set', (_event, locale: string) => {
  persistedState.patch('prefs', { locale });
  BrowserWindow.getAllWindows().forEach(w => {
    if (!w.isDestroyed()) w.webContents.send('locale:changed', locale);
  });
  return true;
});

// ============================================================================
// IPC: Menu Bar Mode + Startup on Login
// ============================================================================

ipcMain.handle('menuBar:getMode', () => persistedState.get('prefs').menuBarMode);

handleGuarded('menuBar:setMode', (_event, enabled: boolean) => {
  persistedState.patch('prefs', { menuBarMode: enabled });
  if (isMac) {
    if (enabled) {
      app.dock?.hide();
    } else {
      app.dock?.show();
    }
  }
  broadcastToMainWindows('menuBar:modeChanged', enabled);
  return true;
});

ipcMain.handle('tray:getKeepRunning', () => persistedState.get('prefs').keepRunningInTray);

handleGuarded('tray:setKeepRunning', (_event, enabled: boolean) => {
  persistedState.patch('prefs', { keepRunningInTray: enabled === true });
  broadcastToMainWindows('tray:keepRunningChanged', enabled === true);
  return true;
});

ipcMain.handle('startup:getOnLogin', () => (process.platform === 'linux' ? isLinuxAutostartEnabled() : persistedState.get('prefs').startupOnLogin));

handleGuarded('startup:setOnLogin', (_event, enabled: boolean) => {
  persistedState.patch('prefs', { startupOnLogin: enabled });
  if (isMac) app.setLoginItemSettings({ openAtLogin: enabled });
  else if (process.platform === 'linux') setLinuxAutostart(enabled, undefined, undefined, enabled && store.get('backgroundOnQuit') === true);
  return true;
});

// ============================================================================
// IPC: Context Menu (native right-click for webview)
// ============================================================================

app.whenReady().then(() => {
  app.on('browser-window-created', (_e, win) => {
    win.webContents.on('context-menu', (_event, params) => {
      const menuItems: Electron.MenuItemConstructorOptions[] = [];

      if (params.selectionText) {
        menuItems.push(
          { label: 'Copy', role: 'copy' },
          { type: 'separator' },
        );
      }
      if (params.isEditable) {
        menuItems.push(
          { label: 'Cut', role: 'cut' },
          { label: 'Copy', role: 'copy' },
          { label: 'Paste', role: 'paste' },
          { type: 'separator' },
          { label: 'Select All', role: 'selectAll' },
        );
      }
      if (!params.selectionText && !params.isEditable) {
        menuItems.push(
          { label: 'Back', enabled: win.webContents.canGoBack(), click: () => win.webContents.goBack() },
          { label: 'Forward', enabled: win.webContents.canGoForward(), click: () => win.webContents.goForward() },
          { label: 'Reload', click: () => win.webContents.reload() },
        );
      }
      if (isDev) {
        menuItems.push(
          { type: 'separator' },
          { label: 'Inspect Element', click: () => win.webContents.inspectElement(params.x, params.y) },
        );
      }

      if (menuItems.length > 0) {
        Menu.buildFromTemplate(menuItems).popup({ window: win });
      }
    });
  });
});

// ============================================================================
// IPC: MCP Host
// ============================================================================

ipcMain.handle('mcp:list-servers', () => mcpHostManager.listServers());

ipcMain.handle('mcp:list-tools', (_event, serverId?: string) => mcpHostManager.listTools(serverId));

handleGuarded('mcp:call-tool', async (_event, serverId: string, toolName: string, args: unknown) => {
  try {
    const result = await mcpHostManager.callTool(serverId, toolName, args);
    return { success: true, result };
  } catch (err) {
    return { success: false, error: (err as Error).message };
  }
});

handleGuarded('mcp:add-server', async (_event, id: string, config: unknown) => {
  try {
    await mcpHostManager.addServer(id, config as import('./mcp-host-manager.js').McpServerConfig);
    return { success: true };
  } catch (err) {
    return { success: false, error: (err as Error).message };
  }
});

handleGuarded('mcp:remove-server', async (_event, id: string) => {
  try {
    await mcpHostManager.removeServer(id);
    return { success: true };
  } catch (err) {
    return { success: false, error: (err as Error).message };
  }
});

// ============================================================================
// IPC: Worker Bus
// ============================================================================

ipcMain.handle('worker:send', async (_event, workerName: string, message: unknown) => {
  try {
    const result = await workerBus.send(workerName, message as import('./workers/worker-bus.js').WorkerMessage);
    return { success: true, result };
  } catch (err) {
    return { success: false, error: (err as Error).message };
  }
});

ipcMain.handle('worker:list', () =>
  ['sqlite', 'search', 'shell-path'].filter(name => workerBus.isAlive(name))
);

// ============================================================================
// IPC: HyperFrames — render HTML artifacts as MP4/MOV/WebM video
// Requires: npx hyperframes (install via `npx skills add heygen-com/hyperframes`)
// ============================================================================

ipcMain.handle('hyperframes:check', async () => {
  return new Promise<{ available: boolean; version?: string }>((resolve) => {
    execFile('npx', ['hyperframes', '--version'], { timeout: 5000 }, (err, stdout) => {
      if (err) resolve({ available: false });
      else resolve({ available: true, version: stdout.trim() });
    });
  });
});

handleGuarded('hyperframes:render', async (event, html: string, options: {
  format?: 'mp4' | 'mov' | 'webm';
  fps?: number;
  width?: number;
  height?: number;
}) => {
  const { format = 'mp4', fps = 30, width = 1920, height = 1080 } = options;
  const tmpDir = os.tmpdir();
  const stamp = Date.now();
  const srcFile = join(tmpDir, `allternit-hf-${stamp}.html`);
  const outFile = join(tmpDir, `allternit-hf-${stamp}.${format}`);

  try {
    fs.writeFileSync(srcFile, html, 'utf-8');

    const renderResult = await new Promise<{ success: boolean; error?: string }>((resolve) => {
      const proc = execFile(
        'npx',
        ['hyperframes', 'render', srcFile,
          '--output', outFile,
          '--fps', String(fps),
          '--width', String(width),
          '--height', String(height),
        ],
        { timeout: 180_000 },
        (err) => {
          if (err) resolve({ success: false, error: err.message });
          else resolve({ success: true });
        }
      );
      proc.stdout?.on('data', (d: Buffer) => event.sender.send('hyperframes:progress', d.toString().trim()));
      proc.stderr?.on('data', (d: Buffer) => event.sender.send('hyperframes:progress', d.toString().trim()));
    });

    try { fs.unlinkSync(srcFile); } catch { /* ignore */ }

    if (!renderResult.success) return { success: false, error: renderResult.error };
    if (!fs.existsSync(outFile)) return { success: false, error: 'Render completed but output file not found' };

    // Native save dialog — let user choose where to save
    const win = BrowserWindow.getFocusedWindow();
    const saveResult = await dialog.showSaveDialog(win ?? BrowserWindow.getAllWindows()[0], {
      title: 'Save Video',
      defaultPath: `allternit-video-${stamp}.${format}`,
      filters: [
        { name: 'Video', extensions: [format] },
        { name: 'All Files', extensions: ['*'] },
      ],
    });

    if (saveResult.canceled || !saveResult.filePath) {
      try { fs.unlinkSync(outFile); } catch { /* ignore */ }
      return { success: false, error: 'Cancelled' };
    }

    fs.copyFileSync(outFile, saveResult.filePath);
    try { fs.unlinkSync(outFile); } catch { /* ignore */ }

    return { success: true, savedPath: saveResult.filePath };

  } catch (err) {
    try { fs.unlinkSync(srcFile); } catch { /* ignore */ }
    try { fs.unlinkSync(outFile); } catch { /* ignore */ }
    return { success: false, error: (err as Error).message };
  }
});

// ─── Motion artifacts: frames from the app → local ffmpeg → MP4 ──────────────

const motionRender = createMotionRender({
  chooseSavePath: async (defaultName) => {
    const win = BrowserWindow.getFocusedWindow() ?? BrowserWindow.getAllWindows()[0];
    const saved = await dialog.showSaveDialog(win, {
      title: 'Save Video',
      defaultPath: defaultName,
      filters: [{ name: 'MP4 video', extensions: ['mp4'] }],
    });
    return saved.canceled || !saved.filePath ? null : saved.filePath;
  },
});
handleGuarded('motion:check', () => motionRender.check());
handleGuarded('motion:begin', (_event, opts) => motionRender.begin(opts));
handleGuarded('motion:frame', (_event, id: string, index: number, jpeg: ArrayBuffer) => motionRender.frame(id, index, jpeg));
handleGuarded('motion:finish', (_event, id: string, opts: { title: string }) => motionRender.finish(id, opts));
handleGuarded('motion:abort', (_event, id: string) => motionRender.abort(id));

// ─── Mini-apps: install / start / stop / status ───────────────────────────────

handleGuardedKeychain('miniApps:install', async (event, id: string) => {
  return installMiniApp(id, (progress) => {
    event.sender.send('miniApps:install-progress', progress);
  });
});

handleGuardedKeychain('miniApps:start', async (event, id: string) => {
  return startMiniApp(id, (progress) => {
    event.sender.send('miniApps:install-progress', progress);
  });
});

handleGuarded('miniApps:stop', (_event, id: string) => {
  stopMiniApp(id);
  return { success: true };
});

ipcMain.handle('miniApps:getStatus', (_event, id: string) => getMiniAppStatus(id));
ipcMain.handle('miniApps:launchDesktop', async (_event, id: string) => {
  await keychainSettled();
  return launchMiniAppDesktop(id);
});
ipcMain.handle('miniApps:getApproval', (_event, id: string, registration) => getMiniAppApproval(id, registration));
handleGuarded('miniApps:reviewAndApprove', (_event, registration) => reviewAndApproveMiniApp(registration));
handleGuarded('miniApps:revokeApproval', (_event, id: string) => {
  revokeMiniAppApproval(id);
  return { success: true };
});
handleGuardedKeychain('miniApps:setSecret', (_event, id: string, name: string, value: string) => setMiniAppSecret(id, name, value));
ipcMain.handle('miniApps:listSecrets', (_event, id: string) => listMiniAppSecrets(id));
// ACI export bridge: write a gateway-generated provider_routing section into
// the Hermes mini-app's ~/.hermes/config.yaml (backs up the previous file).
handleGuarded('hermesRouting:export', (_event, routingYaml: string) => exportHermesRouting(routingYaml));
handleGuarded('miniApps:deleteSecret', (_event, id: string, name: string) => deleteMiniAppSecret(id, name));
handleGuarded('miniApps:removeRuntime', (_event, id: string) => removeMiniAppRuntime(id));
handleGuardedKeychain('miniApps:rollbackRuntime', (_event, id: string) => rollbackMiniAppRuntime(id));

// Versioned marketplace releases (atomic install / rollback / uninstall)
handleGuardedKeychain('miniApps:installRelease', async (event, options: { registryUrl: string; id: string; version?: string }) => {
  return installReleaseFromRegistry(options, (progress) => {
    event.sender.send('miniApps:install-progress', progress);
  });
});
handleGuardedKeychain('miniApps:rollbackRelease', (_event, id: string, registryUrl?: string) => rollbackReleaseInstall(id, registryUrl));
handleGuarded('miniApps:removeRelease', (_event, id: string, registryUrl?: string) => {
  stopMiniApp(id);
  return removeReleaseInstall(id, registryUrl);
});
ipcMain.handle('miniApps:listReleaseInstalls', () => listReleaseInstalls());
ipcMain.handle('miniApps:getReleaseInstall', (_event, id: string) => getReleaseInstallState(id));

// ─── OAuth broker (main-process token vault; tokens never cross IPC) ────────

let miniAppOAuthBroker: MiniAppOAuthBroker | null = null;
function oauthBroker(): MiniAppOAuthBroker {
  if (miniAppOAuthBroker) return miniAppOAuthBroker;
  const broker = createMiniAppOAuthBroker({
    // Callers await keychainSettled() first; a locked Keychain throws
    // KeychainUnavailableError from os-crypt instead of looking like bad data.
    encrypt: (value) => {
      if (!isEncryptionAvailable()) throw new Error('Operating-system encryption is unavailable');
      return encryptString(value).toString('base64');
    },
    decrypt: (value) => decryptString(Buffer.from(value, 'base64')),
    openExternal: (url) => {
      openExternalAllowlisted(url);
    },
    storagePath: () => join(app.getPath('userData'), 'mini-app-oauth-tokens.json'),
    logger: (message) => log.info(message),
  });
  broker.onFlowComplete((result) => {
    for (const window of BrowserWindow.getAllWindows()) {
      if (!window.isDestroyed()) window.webContents.send('miniApps:oauth-complete', result);
    }
  });
  miniAppOAuthBroker = broker;
  return broker;
}

// Sandboxed runtimes receive fresh OAuth tokens as environment variables at
// start time. Resolution happens entirely in the main process: the broker
// refreshes when needed, and a missing/unauthorized account simply means the
// variable is absent — tokens never cross IPC.
setMiniAppOAuthTokenResolver(async (appId, providerId) => {
  await keychainSettled();
  const result = await oauthBroker().getValidAccessToken(appId, providerId, 'default');
  return result.token ?? null;
});

handleGuardedKeychain('miniApps:oauthStart', (_event, appId: string, providerId: string, provider: MiniAppOAuthProvider, accountId: string) =>
  oauthBroker().startFlow(appId, providerId, provider, accountId));
ipcMain.handle('miniApps:oauthCancel', (_event, flowId: string) => oauthBroker().cancelFlow(flowId));
ipcMain.handle('miniApps:oauthAccounts', async (_event, appId: string) => {
  await keychainSettled();
  return oauthBroker().listAccounts(appId);
});
handleGuardedKeychain('miniApps:oauthDisconnect', (_event, appId: string, providerId: string, accountId: string) =>
  oauthBroker().disconnect(appId, providerId, accountId));

// ─── Artifact preview capture ────────────────────────────────────────────────
// A session agent looks at the site it built (pane_artifact → Build output):
// rendered for real in a throwaway offscreen window, in its own in-memory
// session so it shares no cookies or storage with the app.
handleGuarded('artifact-preview:host', (_event, html: string) => hostPreview(html));
handleGuarded('artifact-preview:capture', (_event, req: PreviewCaptureRequest) =>
  captureArtifactPreview(req, ({ width, height }) =>
    new BrowserWindow({
      show: false,
      width,
      height,
      useContentSize: true,
      webPreferences: {
        offscreen: true,
        sandbox: true,
        contextIsolation: true,
        nodeIntegration: false,
        partition: `artifact-preview-${Date.now()}`,
        backgroundThrottling: false,
      },
    }) as unknown as CaptureWindow,
  ));

// ─── Browser API Capture (HAR-derived API client) ───────────────────────────
// Records network traffic from the default Electron session and returns a HAR
// archive that the platform ingests to derive reusable API contracts.

// Teach v2: HAR + action timeline + snapshots + narration (see teach-recorder.ts).
installTeachRecorder({
  getMainWindow: () => mainWindow,
  isInternalWebContents: (wc) => {
    try {
      const u = wc.getURL();
      if (!u || u.startsWith('file:') || u.startsWith('devtools:')) return true;
      return new URL(u).origin === new URL(activePlatformUrl).origin;
    } catch {
      return true;
    }
  },
});

ipcMain.handle('browser-capture:is-available', () => isCaptureAvailable());
handleGuarded('browser-capture:start', (_event, options?: { filterUrls?: string[] }) => {
  try {
    const { sessionId } = createCaptureSession(options);
    return { success: true as const, sessionId };
  } catch (error) {
    log.error('[BrowserCapture] Failed to start session:', error);
    return { success: false as const, error: error instanceof Error ? error.message : 'Unknown error' };
  }
});
ipcMain.handle('browser-capture:stop', (_event, sessionId: string) => {
  const result = stopCaptureSession(sessionId);
  if (!result) {
    return { success: false as const, error: 'Session not found' };
  }
  return { success: true as const, har: result.har };
});
