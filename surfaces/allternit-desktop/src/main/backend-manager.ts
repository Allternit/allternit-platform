/**
 * Allternit Backend Manager
 *
 * Spawns and manages the unified Rust API backend.
 *   - Rust API on port 8013 (allternit-api binary) in the packaged app,
 *     port 18013 in unpackaged launches so cargo cannot steal 8013
 *     (see API_PORT below). 18013 is a fuse, not a second Desktop.
 *   - SQLite under userData/allternit. Unpackaged never uses the
 *     packaged profile; explicit ALLTERNIT_DATA_DIR or ephemeral
 *     scratch (see desktop-data-dir.ts).
 *
 * The legacy Python gateway and Memory Agent sidecars have been removed;
 * the Rust API now proxies directly to Gizzi (port 4096).
 */

import { app } from 'electron';
import { execFileSync, ChildProcess } from 'child_process';
import * as crypto from 'crypto';
import * as fs from 'fs';
import * as net from 'net';
import * as os from 'os';
import * as path from 'path';
import { fileURLToPath } from 'node:url';
import { dirname } from 'node:path';
import log from 'electron-log';
import { runtimeResource } from './runtime-home.js';
import { PORTS, URLS, factoryEngineUrl, webhookReceiverUrl } from './config.js';
import { resolveApiDataDir } from './desktop-data-dir.js';
import { KERNEL_KEY_SECRET, KERNEL_KEY_STDIN_ENV, KernelKeyLostError, kernelKeyMarkerPath, kernelSeedLine, legacyKernelKeyPath, loadOrCreateKernelSeed } from './kernel-key.js';
import { mintPresenceProof, PRESENCE_TTL_SECS } from './presence.js';
import { keychainSettled, readSecret, writeSecret } from './secure-store.js';
import { allternitDriverPython } from './computer-use-driver-manager.js';
import { spawnSidecar } from './process-lifeline.js';
import { screenStreamEnv } from './screen-stream-key.js';
import { systemOne } from './system-one-manager.js';
import { subsGatewayManager } from './subs-gateway-manager.js';
import { factoryEngineManager } from './factory-engine-manager.js';

const __dirname = dirname(fileURLToPath(import.meta.url));

/** ALLTERNIT_FACTORY_BIN for allternit-api: the engine this Desktop ships. */
function factoryBinEnv(): { ALLTERNIT_FACTORY_BIN?: string } {
  const bin = process.env.ALLTERNIT_FACTORY_BIN || factoryEngineManager.getBinaryPath();
  return bin ? { ALLTERNIT_FACTORY_BIN: bin } : {};
}

/**
 * Computer Cloud (tart host) credentials. Operators keep them in
 * ~/.allternit/tart-host.env — the same file the e2e harness reads. When the
 * process environment does not set them, inject from that file so bot-computer
 * provisioning works on a plain app launch instead of 503ing with
 * "Configure INCUS_URL or TART_HOST_URL for Computer Cloud." Never logged.
 */
export function loadTartHostEnv(env: Record<string, string>, file = path.join(os.homedir(), '.allternit', 'tart-host.env')): void {
  if (env.TART_HOST_URL && env.TART_HOST_TOKEN) return;
  try {
    const parsed: Record<string, string> = {};
    for (const line of fs.readFileSync(file, 'utf8').split('\n')) {
      const m = /^\s*(?:export\s+)?([A-Za-z_][A-Za-z0-9_]*)=(.*)$/.exec(line);
      if (!m) continue;
      parsed[m[1]] = m[2].trim().replace(/^["']|["']$/g, '');
    }
    if (!env.TART_HOST_URL && parsed.TART_HOST_URL) env.TART_HOST_URL = parsed.TART_HOST_URL;
    if (!env.TART_HOST_TOKEN && parsed.TART_HOST_TOKEN) env.TART_HOST_TOKEN = parsed.TART_HOST_TOKEN;
    if (env.TART_HOST_URL && parsed.TART_HOST_URL) {
      log.info('[BackendManager] Tart host config loaded from ~/.allternit/tart-host.env');
    }
  } catch {
    // tart-host.env absent — Computer Cloud stays unconfigured; the API
    // already surfaces an actionable 503 for that case.
  }
}

/**
 * Incus (dedicated Computer Cloud box) substrate config. Same operator-file
 * pattern as tart-host.env: keep INCUS_URL, the client cert/key paths, and
 * stream hosts in ~/.allternit/incus-host.env and inject whatever is not
 * already in the environment, so a plain app launch routes bot desktops to
 * the box instead of falling back to whatever other substrate is configured.
 * Never logged.
 */
const INCUS_ENV_KEYS = [
  'INCUS_URL',
  'INCUS_URLS',
  'INCUS_CLIENT_CERT',
  'INCUS_CLIENT_KEY',
  'INCUS_CA_CERT',
  'INCUS_INSECURE_SKIP_VERIFY',
  'INCUS_VNC_HOST',
  'INCUS_CDP_HOST',
] as const;

export function loadIncusHostEnv(env: Record<string, string>, file = path.join(os.homedir(), '.allternit', 'incus-host.env')): void {
  try {
    const parsed: Record<string, string> = {};
    for (const line of fs.readFileSync(file, 'utf8').split('\n')) {
      const m = /^\s*(?:export\s+)?([A-Za-z_][A-Za-z0-9_]*)=(.*)$/.exec(line);
      if (!m) continue;
      parsed[m[1]] = m[2].trim().replace(/^["']|["']$/g, '');
    }
    let injected = false;
    for (const key of INCUS_ENV_KEYS) {
      if (!env[key] && parsed[key]) {
        env[key] = parsed[key];
        injected = true;
      }
    }
    if (injected && env.INCUS_URL) {
      log.info('[BackendManager] Incus host config loaded from ~/.allternit/incus-host.env');
    }
  } catch {
    // incus-host.env absent — no Incus substrate; the Tart path (or the
    // API's actionable 503 when neither is configured) still applies.
  }
}

/**
 * The Node allternit-api runs the Meetings bot with (ALLTERNIT_MEETING_NODE).
 * A real Node >= 20 on PATH or in a common install dir wins: on macOS,
 * @livekit/rtc-node under Electron logs duplicate ObjC WebRTC classes (Electron
 * links its own WebRTC), which can crash. Otherwise Electron's own Node, run
 * with ELECTRON_RUN_AS_NODE=1 (`electron: true`; allternit-api sets that on the
 * child only, never on itself). An exported ALLTERNIT_MEETING_NODE wins.
 */
export interface MeetingNode {
  node: string;
  electron: boolean;
}

export function nodeCandidates(
  platform: NodeJS.Platform = process.platform,
  env: NodeJS.ProcessEnv = process.env,
  home: string = os.homedir(),
  readdir: (dir: string) => string[] = (dir) => fs.readdirSync(dir),
): string[] {
  const exe = platform === 'win32' ? 'node.exe' : 'node';
  const dirs = (env.PATH ?? env.Path ?? '').split(platform === 'win32' ? ';' : ':').filter(Boolean);
  if (platform === 'win32') {
    for (const base of [env.ProgramFiles, env['ProgramFiles(x86)'], env.LOCALAPPDATA && path.join(env.LOCALAPPDATA, 'Programs')]) {
      if (base) dirs.push(path.join(base, 'nodejs'));
    }
    if (env.NVM_SYMLINK) dirs.push(env.NVM_SYMLINK);
  } else {
    dirs.push('/opt/homebrew/bin', '/usr/local/bin', '/usr/bin', path.join(home, '.volta', 'bin'));
    // nvm installs, newest first.
    try {
      const nvm = path.join(home, '.nvm', 'versions', 'node');
      const versions = readdir(nvm).filter((v) => /^v\d+/.test(v));
      versions.sort((a, b) => b.localeCompare(a, undefined, { numeric: true }));
      for (const v of versions) dirs.push(path.join(nvm, v, 'bin'));
    } catch {
      // no nvm
    }
  }
  const join = platform === 'win32' ? path.win32.join : path.posix.join;
  return [...new Set(dirs.map((d) => join(d, exe)))];
}

let meetingNodeCache: MeetingNode | null = null;

export function resolveMeetingNode(
  deps: {
    env?: NodeJS.ProcessEnv;
    candidates?: string[];
    exists?: (file: string) => boolean;
    version?: (node: string) => string;
    execPath?: string;
  } = {},
): MeetingNode {
  const env = deps.env ?? process.env;
  if (env.ALLTERNIT_MEETING_NODE) {
    return { node: env.ALLTERNIT_MEETING_NODE, electron: env.ALLTERNIT_MEETING_NODE_ELECTRON === '1' };
  }
  const exists = deps.exists ?? ((f: string) => fs.existsSync(f));
  const version =
    deps.version ??
    ((node: string) => execFileSync(node, ['--version'], { encoding: 'utf8', timeout: 3000, windowsHide: true }).trim());
  let tried = 0;
  for (const node of deps.candidates ?? nodeCandidates(process.platform, env)) {
    if (!exists(node)) continue;
    // Each probe blocks the main process briefly; stop after a few.
    if (++tried > 6) break;
    try {
      const m = /^v(\d+)\./.exec(version(node));
      if (m && Number(m[1]) >= 20) return { node, electron: false };
    } catch {
      // not runnable (a broken shim, a timeout)
    }
  }
  return { node: deps.execPath ?? process.execPath, electron: true };
}

function meetingNodeEnv(): Record<string, string> {
  meetingNodeCache ??= resolveMeetingNode();
  return {
    ALLTERNIT_MEETING_NODE: meetingNodeCache.node,
    ALLTERNIT_MEETING_NODE_ELECTRON: meetingNodeCache.electron ? '1' : '0',
  };
}

/**
 * The staged Meetings bot (scripts/prepare-meeting-bot.cjs): the active runtime
 * package's meeting-bot/ when it has one, else the app's bundled copy. Dev runs
 * fall back to resources/meeting-bot, then services/meeting-bot once built.
 * Empty when none has dist/runner.js; allternit-api then reports bot_missing.
 */
function resolveMeetingBotDir(): string {
  if (process.env.ALLTERNIT_MEETING_BOT_DIR) return process.env.ALLTERNIT_MEETING_BOT_DIR;
  const repoRoot = path.resolve(__dirname, '..', '..', '..', '..');
  const candidates = app.isPackaged
    ? [runtimeResource('meeting-bot')]
    : [
        runtimeResource('meeting-bot'),
        path.join(__dirname, '..', '..', 'resources', 'meeting-bot'),
        path.join(repoRoot, 'services', 'meeting-bot'),
      ];
  return candidates.find((dir) => fs.existsSync(path.join(dir, 'dist', 'runner.js'))) ?? '';
}

/**
 * Allternit Tune's source folder (services/model-training, staged by the
 * electron-builder extraResources entry `model-training`, source only): the
 * active runtime package's copy when it has one, else the app's bundled copy.
 * Dev runs fall back to the repo folder. allternit-api's Studio host installs
 * the engine's venv from it (cmd/allternit-api/src/studio/engines.rs); empty
 * leaves allternit-api to look next to its own binary.
 */
function resolveTuneSourceDir(): string {
  if (process.env.ALLTERNIT_TUNE_SOURCE) return process.env.ALLTERNIT_TUNE_SOURCE;
  const repoRoot = path.resolve(__dirname, '..', '..', '..', '..');
  const candidates = app.isPackaged
    ? [runtimeResource('model-training')]
    : [runtimeResource('model-training'), path.join(repoRoot, 'services', 'model-training')];
  return (
    candidates.find(
      (dir) => fs.existsSync(path.join(dir, 'allternit_tune')) && fs.existsSync(path.join(dir, 'requirements.txt')),
    ) ?? ''
  );
}

/**
 * The CPython 3.12 the app ships for the Allternit Driver
 * (prepare-allternit-driver.cjs stages it per OS), reused so Studio can build its
 * engine venv on a machine with no Python. An explicit ALLTERNIT_STUDIO_PYTHON
 * wins; every candidate must exist, otherwise '' and the host falls back to the
 * first Python 3.10+ on PATH.
 */
export function resolveStudioPython(opts: {
  env?: NodeJS.ProcessEnv;
  platform?: NodeJS.Platform;
  arch?: string;
  resourcesPath?: string;
  packaged?: boolean;
  repoRoot?: string;
  exists?: (file: string) => boolean;
} = {}): string {
  const env = opts.env ?? process.env;
  const platform = opts.platform ?? process.platform;
  const exists = opts.exists ?? fs.existsSync;
  const candidates: string[] = [];
  if (env.ALLTERNIT_STUDIO_PYTHON) candidates.push(env.ALLTERNIT_STUDIO_PYTHON);
  const resourcesPath = opts.resourcesPath ?? process.resourcesPath;
  if (resourcesPath) candidates.push(allternitDriverPython(path.join(resourcesPath, 'computer-use', 'driver'), platform));
  if (!(opts.packaged ?? app.isPackaged) && opts.repoRoot) {
    const staged = path.join(opts.repoRoot, 'surfaces', 'allternit-desktop', 'resources', 'computer-use', 'driver-python', `${platform}-${opts.arch ?? process.arch}`);
    candidates.push(platform === 'win32' ? path.join(staged, 'python.exe') : path.join(staged, 'bin', 'python3'));
  }
  return candidates.find((file) => exists(file)) ?? '';
}

// Port ownership: the packaged app owns the production gateway port (8013)
// and reclaims it on launch. A dev desktop (worktree Electron, npm run dev)
// binds the dev port instead, so a dev build can run side by side with the
// installed app without displacing its gateway. An explicit
// ALLTERNIT_API_PORT export always wins.
const API_PORT = app.isPackaged
  ? PORTS.API
  : process.env.ALLTERNIT_API_PORT
    ? Number(process.env.ALLTERNIT_API_PORT)
    : PORTS.API_DEV;
// Cold starts can edge past 30s (JWKS fetch against Clerk on a slow link,
// gizzi/voice sidecar bring-up all serialize before /health answers); the
// packaged app must survive that too, not just dev. Env override wins.
const HEALTH_TIMEOUT_MS = process.env.ALLTERNIT_API_HEALTH_TIMEOUT_MS
  ? Number(process.env.ALLTERNIT_API_HEALTH_TIMEOUT_MS)
  : 90_000;

/**
 * A free loopback port for allternit-api's direct screen listener. Below the range
 * macOS hands out by itself (49152+), so nothing takes it while the API restarts.
 */
async function reserveScreenDirectPort(): Promise<number | null> {
  for (let attempt = 0; attempt < 20; attempt++) {
    const port = 20_000 + crypto.randomInt(20_000);
    const free = await new Promise<boolean>((resolve) => {
      const server = net.createServer();
      server.once('error', () => resolve(false));
      server.listen(port, '127.0.0.1', () => server.close(() => resolve(true)));
    });
    if (free) return port;
  }
  log.warn('[BackendManager] No free port for direct screen connections; screens use the relay');
  return null;
}

export interface BackendStatus {
  installed: boolean;
  running: boolean;
  url: string;
  version?: string;
}

export interface BackendLaunchConfig {
  gizziPassword?: string | null;
  gizziUsername?: string | null;
  gizziUrl?: string | null;
  extraEnv?: Record<string, string>;
}

export class BackendManager {
  private static instance: BackendManager;
  private kernelProc: ChildProcess | null = null;
  private apiKey: string | null = null;
  private desktopAccessToken: string | null = null;
  /**
   * D16 human proof: per-launch secret handed to allternit-api on its stdin,
   * never in the environment or on disk, where a same-user agent could read
   * it. Electron main attaches it only to a person's own acts in the window.
   */
  private humanProofSecret: string | null = null;
  /**
   * CONTRACT.md 12.3: the authority kernel's Ed25519 seed, read from the OS
   * keystore (kernel-key.ts) and written to allternit-api's stdin after the
   * human-proof line. Held in main's memory only; never in env or on disk.
   */
  private kernelSeedHex: string | null = null;
  private lastConfig: BackendLaunchConfig | null = null;
  /**
   * Crash-respawn state. Respawns use capped exponential backoff with jitter
   * so a binary that fails instantly on startup cannot hot-loop the machine.
   * A run that stays up longer than STABLE_RUN_MS resets the attempt count.
   */
  private static readonly BACKOFF_STEPS_MS = [1000, 2000, 5000, 10000, 30000];
  private static readonly STABLE_RUN_MS = 60_000;
  private respawnAttempts = 0;
  /** One-shot self-heal: restart the sidecar if it came up without the platform static export. */
  private staticRespawnAttempted = false;
  private spawnTimestamp = 0;
  private respawnTimer: ReturnType<typeof setTimeout> | null = null;
  /** True while a shutdown was requested — exit events from that kill must not respawn. */
  private intentionalStop = false;
  /** Called each time a newly started API is healthy: what it only knew in memory is gone. */
  onReady: (() => void) | null = null;
  /** Called when the API this app started stops or crashes. */
  onDown: (() => void) | null = null;
  /** macOS: chosen once per launch, so the port is the same after every API restart. */
  private reservedScreenPort: Promise<number | null> | null = null;
  /** The direct screen listener's loopback port while the API this app started is ready; otherwise null. */
  screenDirectPort: number | null = null;
  /** Ring buffer of recent stderr lines for crash diagnostics (startup fail-fast). */
  private stderrLines: string[] = [];

  static getInstance(): BackendManager {
    if (!BackendManager.instance) {
      BackendManager.instance = new BackendManager();
    }
    return BackendManager.instance;
  }

  /** Start the unified Rust API. Returns the base URL. */
  async ensureBackend(config: BackendLaunchConfig = {}): Promise<string> {
    this.lastConfig = {
      ...(this.lastConfig ?? {}),
      ...config,
      extraEnv: {
        ...(this.lastConfig?.extraEnv ?? {}),
        ...(config.extraEnv ?? {}),
      },
    };
    config = this.lastConfig;
    if (this.kernelProc) {
      return this.getUrl();
    }
    if (this.respawnTimer) {
      // A crash respawn is already scheduled; the health-check reuse path
      // below would otherwise race it with a second spawn.
      log.info('[BackendManager] Respawn already scheduled; skipping duplicate ensureBackend');
      return this.getUrl();
    }

    const existing = await this.probeExistingBackend();
    if (existing === 'usable') {
      log.info(`[BackendManager] Reusing existing allternit-api at ${this.getUrl()}`);
      return this.getUrl();
    }
    if (existing === 'misbehaving') {
      if (app.isPackaged) {
        log.warn(
          '[BackendManager] Existing allternit-api is healthy but is not serving the platform UI ' +
            '(GET / is not HTML). Replacing it so the shell does not boot onto a 501 JSON stub.',
        );
        this.terminateListenerOnPort();
        await new Promise((r) => setTimeout(r, 400));
      } else {
        log.warn(
          `[BackendManager] Existing process on ${this.getUrl()} is not serving the platform UI, ` +
            'but a dev desktop does not own the gateway port — leaving it alone and starting our own on the dev port.',
        );
      }
    }

    let binaryPath = this.resolveBinaryPath();
    let developmentCargoProject: string | null = null;
    if (!binaryPath) {
      const isDev = process.env.NODE_ENV === 'development' || !app.isPackaged;
      if (isDev) {
        // __dirname is surfaces/allternit-desktop/dist/main: four levels up is the repo root.
        const candidate = path.resolve(__dirname, '../../../../cmd/allternit-api');
        if (!fs.existsSync(path.join(candidate, 'Cargo.toml'))) {
          throw new Error(`allternit-api is unavailable: no binary and no development Cargo project at ${candidate}`);
        }
        developmentCargoProject = candidate;
        binaryPath = 'cargo';
        log.info(`[BackendManager] allternit-api binary not found; using cargo run from ${candidate}`);
      } else {
        throw new Error(
          'allternit-api is not bundled in this install. ' +
          'Windows and Linux binaries are produced on a native CI runner ' +
          '(cargo build --release -p allternit-api). Desktop does not download the API at runtime.'
        );
      }
    }

    this.apiKey = crypto.randomBytes(32).toString('hex');
    // Spawn-time secret for the managed-runtime local endpoints (fabric
    // worker auto-provision). Per-boot random; consumed by the API's
    // desktop-bootstrap auth path via the environment. When absent there
    // (non-desktop deployments) the endpoints are disabled, not open.
    // Once per app run (not per backend restart): the ACU gateway sidecar holds
    // the same token to call the computer toolset executor for the user.
    this.ensureDesktopAccessToken();
    this.humanProofSecret = crypto.randomBytes(32).toString('hex');

    const dataDir = resolveApiDataDir({
      isPackaged: app.isPackaged,
      userData: app.getPath('userData'),
      envDataDir: process.env.ALLTERNIT_DATA_DIR,
    });
    fs.mkdirSync(dataDir, { recursive: true });
    log.info(`[BackendManager] ALLTERNIT_DATA_DIR=${dataDir}`);
    await this.loadKernelSeed(dataDir);

    // Screens over the person's own network (CONTRACT-computer-stream, section 9).
    // Only macOS has the live screen stream it carries.
    if (process.platform === 'darwin') this.reservedScreenPort ??= reserveScreenDirectPort();
    const screenDirectPort = await this.reservedScreenPort;

    const vmDir = path.join(process.resourcesPath ?? '', 'vm');

    // Resolve platform static files path
    const platformStatic = this.resolvePlatformStaticPath();
    if (platformStatic) {
      log.info(`[BackendManager] Platform static files: ${platformStatic}`);
    }

    const env: Record<string, string> = {
      ...Object.fromEntries(
        Object.entries(process.env).filter(([, v]) => v !== undefined) as [string, string][]
      ),
      ALLTERNIT_API_PORT: String(API_PORT),
      ALLTERNIT_API_HOST: '127.0.0.1',
      // Control plane is api.allternit.com. Device tokens from pairing are
      // introspected there; forcing self-hosted=true skipped that and left
      // the local API with no cloud gateway, so the UI never came up.
      ALLTERNIT_CLOUD_API_URL: process.env.ALLTERNIT_CLOUD_API_URL || URLS.CLOUD_API,
      ALLTERNIT_SELF_HOSTED: process.env.ALLTERNIT_SELF_HOSTED || 'false',
      ALLTERNIT_OPERATOR_API_KEY: this.apiKey,
      ALLTERNIT_DESKTOP_ACCESS_TOKEN: this.ensureDesktopAccessToken(),
      // The human-proof secret itself goes on stdin (below), not here.
      ALLTERNIT_HUMAN_PROOF_STDIN: '1',
      // The kernel signing seed follows on the next stdin line (CONTRACT.md
      // 12.3). Always set on Desktop, so allternit-api never falls back to a
      // key file; with no seed it keeps kernel approvals unavailable.
      [KERNEL_KEY_STDIN_ENV]: '1',
      // HMAC secret for short-lived desktop VNC WebSocket tokens (bot-desktop
      // Observe/Take Over). Without it the api returns unsigned ws_urls the
      // /ws/* auth rejects, and the computer pane renders nothing. An explicit
      // env export wins (dev/test flows); otherwise generate per boot like the
      // operator key — minted tokens are 5-minute-lived, so per-boot rotation
      // only invalidates in-flight viewers across a restart.
      ALLTERNIT_DESKTOP_WS_SECRET: process.env.ALLTERNIT_DESKTOP_WS_SECRET ?? crypto.randomBytes(32).toString('hex'),
      ALLTERNIT_DATA_DIR: dataDir,
      ALLTERNIT_VM_DIR: fs.existsSync(vmDir) ? vmDir : '',
      ALLTERNIT_PLATFORM_STATIC: platformStatic ?? '',
      ALLTERNIT_WEBHOOK_RECEIVER_PORT: process.env.ALLTERNIT_WEBHOOK_RECEIVER_PORT ?? String(PORTS.WEBHOOK_RECEIVER),
      ALLTERNIT_WEBHOOK_RECEIVER_URL: process.env.ALLTERNIT_WEBHOOK_RECEIVER_URL ?? webhookReceiverUrl(),
      // The Factory engine Desktop runs (factory-engine-manager): the
      // /api/factory proxy forwards here. Not the engine's default 3011,
      // which is Desktop's extension bridge.
      ALLTERNIT_FACTORY_URL: process.env.ALLTERNIT_FACTORY_URL ?? factoryEngineUrl(),
      // The /terminal routes run every terminal on this engine's pane engine
      // (`allternit-factory pane tty ensure` finds or starts it).
      ...factoryBinEnv(),
      TERMINAL_SERVER_URL: config.gizziUrl ?? process.env.TERMINAL_SERVER_URL ?? URLS.GIZZI,
      GIZZI_USERNAME: config.gizziUsername ?? process.env.GIZZI_USERNAME ?? 'gizzi',
      GIZZI_PASSWORD: config.gizziPassword ?? process.env.GIZZI_PASSWORD ?? '',
      RUST_LOG: 'info',
      NODE_ENV: 'production',
      // Local S1 (Q28/Q29): ALLTERNIT_S1_URL, shared shadow ledger dir; the S1
      // backend is "auto" (Laya while healthy) unless exported explicitly.
      ...systemOne.getApiEnvironment(),
      // Desktop's own subscription gateway, the fallback when no Sessions
      // computer answers (empty on a cloud computer, whose image sets its own).
      ...subsGatewayManager.getApiEnvironment(),
      // Meetings: the bot runs on this computer (the runtime's
      // /webhooks/meeting-bot/* routes spawn `<node> <dir>/dist/runner.js`).
      ALLTERNIT_MEETING_BOT_DIR: resolveMeetingBotDir(),
      // Studio: the Allternit Tune engine source the host installs and runs.
      ALLTERNIT_TUNE_SOURCE: resolveTuneSourceDir(),
      ALLTERNIT_STUDIO_PYTHON: resolveStudioPython({ repoRoot: path.resolve(__dirname, '..', '..', '..', '..') }),
      ...meetingNodeEnv(),
      // allternit-api presents this to phone-remote's /stream.
      ...screenStreamEnv(),
      ...(screenDirectPort ? { ALLTERNIT_SCREEN_DIRECT_ADDR: `127.0.0.1:${screenDirectPort}` } : {}),
      ...(config.extraEnv ?? {}),
    };
    loadTartHostEnv(env);
    loadIncusHostEnv(env);

    log.info(`[BackendManager] Starting allternit-api on port ${API_PORT} from ${binaryPath}`);
    const spawned = spawnSidecar(binaryPath, developmentCargoProject ? ['run', '--manifest-path', path.join(developmentCargoProject, 'Cargo.toml')] : [], {
      cwd: developmentCargoProject ?? undefined,
      env,
      stdio: ['pipe', 'pipe', 'pipe'],
      windowsHide: true,
    });
    spawned.stdin?.on('error', () => {});
    spawned.stdin?.end(`${this.humanProofSecret}\n${kernelSeedLine(this.kernelSeedHex)}`);
    this.kernelProc = spawned;
    this.intentionalStop = false;
    this.spawnTimestamp = Date.now();

    spawned.stdout?.on('data', (d: Buffer) =>
      log.info('[Kernel]', d.toString().trim())
    );
    spawned.stderr?.on('data', (d: Buffer) => {
      log.warn('[Kernel]', d.toString().trim());
      this.pushStderrLine(d.toString());
    });
    spawned.on('exit', (code) => {
      log.warn(`[BackendManager] allternit-api exited (code ${code})`);
      // A newer spawn (e.g. a manual restart) may already own kernelProc; do
      // not clobber its state from this stale exit event.
      if (this.kernelProc !== spawned) return;
      this.kernelProc = null;
      this.apiKey = null;
      this.markDown();

      if (this.intentionalStop) return;

      if (app.isPackaged || process.env.NODE_ENV === 'production') {
        const stableRun = Date.now() - this.spawnTimestamp > BackendManager.STABLE_RUN_MS;
        if (stableRun) this.respawnAttempts = 0;
        const step = Math.min(this.respawnAttempts, BackendManager.BACKOFF_STEPS_MS.length - 1);
        const baseDelay = BackendManager.BACKOFF_STEPS_MS[step];
        // ±20% jitter avoids thundering-herd restarts when many desktops
        // restart a backend at once.
        const delay = Math.round(baseDelay * (0.8 + Math.random() * 0.4));
        this.respawnAttempts += 1;
        log.info(`[BackendManager] allternit-api crashed unexpectedly, respawning in ${delay}ms (attempt ${this.respawnAttempts})...`);
        this.respawnTimer = setTimeout(() => {
          this.respawnTimer = null;
          if (this.lastConfig) {
            this.ensureBackend(this.lastConfig).catch(e =>
              log.error('[BackendManager] Failed to auto-restart allternit-api:', e)
            );
          }
        }, delay);
        this.respawnTimer.unref?.();
      }
    });

    await this.waitForUrl(`${this.getUrl()}/health`, 'allternit-api', spawned);

    // Self-heal a missed platform static export (seen on the first launch
    // after a fresh install): the api answers /health but serves the 501 stub
    // at / because ALLTERNIT_PLATFORM_STATIC resolved empty at spawn time.
    // If a static export is resolvable now, restart the sidecar once with it.
    if (!this.staticRespawnAttempted && !(await this.servesPlatformStatic())) {
      const staticPath = this.resolvePlatformStaticPath();
      if (staticPath) {
        this.staticRespawnAttempted = true;
        log.warn(
          `[BackendManager] allternit-api is up but serves no platform UI at /; ` +
            `restarting once with static export from ${staticPath}`,
        );
        this.intentionalStop = true;
        this.kernelProc?.kill('SIGTERM');
        this.kernelProc = null;
        this.apiKey = null;
        await new Promise((r) => setTimeout(r, 500));
        this.intentionalStop = false;
        return this.ensureBackend(config);
      }
    }

    log.info(`[BackendManager] Ready at ${this.getUrl()}`);
    // Stopped or crashed since it answered: the next start reports ready.
    if (this.kernelProc === spawned) {
      this.screenDirectPort = screenDirectPort;
      this.onReady?.();
    }
    return this.getUrl();
  }

  private markDown(): void {
    this.screenDirectPort = null;
    this.onDown?.();
  }

  async stopBackend(): Promise<void> {
    if (this.respawnTimer) {
      clearTimeout(this.respawnTimer);
      this.respawnTimer = null;
    }
    this.intentionalStop = true;
    this.respawnAttempts = 0;
    if (this.kernelProc) {
      log.info('[BackendManager] Stopping allternit-api…');
      this.kernelProc.kill('SIGTERM');
      this.kernelProc = null;
      this.apiKey = null;
    }
    this.markDown();
  }

  getUrl(): string {
    return `http://127.0.0.1:${API_PORT}`;
  }

  getApiKey(): string | null {
    return this.apiKey;
  }

  /** Spawn-time secret for managed-runtime local API endpoints (never logged). */
  getDesktopAccessToken(): string | null {
    return this.desktopAccessToken;
  }

  /** The per-run desktop access token, created on first use. */
  ensureDesktopAccessToken(): string {
    if (!this.desktopAccessToken) this.desktopAccessToken = crypto.randomBytes(32).toString('hex');
    return this.desktopAccessToken;
  }

  /**
   * The value Electron main puts in `X-Allternit-Human-Proof` for a person's
   * act made in the app window (see human-proof.ts). Null before the API runs.
   */
  getHumanProof(): string | null {
    return this.humanProofSecret ? `desktop:${this.humanProofSecret}` : null;
  }

  /**
   * CONTRACT.md 12.3: the `X-Allternit-Presence-Proof` value for approving
   * kernel request `requestId`, minted only after the OS presence check passed
   * (presence.ts). Null before the API runs.
   */
  getPresenceProof(requestId: string): string | null {
    if (!this.humanProofSecret) return null;
    return mintPresenceProof(this.humanProofSecret, requestId, Math.floor(Date.now() / 1000) + PRESENCE_TTL_SECS);
  }

  /** Read (or import, or create) the kernel seed in the OS keystore. Never logs the seed. */
  private async loadKernelSeed(dataDir: string): Promise<void> {
    if (this.kernelSeedHex) return;
    try {
      if (app.isPackaged) await keychainSettled();
      const result = loadOrCreateKernelSeed({ read: readSecret, write: writeSecret }, legacyKernelKeyPath(dataDir), kernelKeyMarkerPath(dataDir));
      this.kernelSeedHex = result.seedHex;
      log.info(`[BackendManager] Kernel signing key: ${result.source === 'file-fallback' ? 'old key file (OS keystore unavailable; import retried next launch)' : `OS keystore (${result.source})`}`);
    } catch (error) {
      // Fail closed: allternit-api gets no seed and refuses kernel approvals (kernel_unavailable).
      if (error instanceof KernelKeyLostError) {
        log.error(`[BackendManager] ${error.message}. AllternitOS approvals are off. Restore the "${KERNEL_KEY_SECRET}" keystore entry (or remove ${kernelKeyMarkerPath(dataDir)} to accept a new key; old receipts then read as signed by a previous key).`);
        return;
      }
      log.warn('[BackendManager] Kernel signing key unavailable from the OS keystore; AllternitOS approvals are off until it unlocks:', error instanceof Error ? error.message : String(error));
    }
  }

  /** Authenticated headers for managed-runtime local API calls from main. */
  getLocalAuthHeaders(userId = 'desktop-local'): Record<string, string> {
    return {
      'x-allternit-desktop-access-token': this.desktopAccessToken ?? '',
      'x-allternit-user-id': userId,
      'x-allternit-user-email': `${userId}@desktop.allternit.local`,
    };
  }

  async getStatus(): Promise<BackendStatus> {
    const binaryPath = this.resolveBinaryPath(false);
    const installed = binaryPath !== null;
    let running = false;
    let version: string | undefined;

    try {
      const res = await fetch(`${this.getUrl()}/health`, {
        signal: AbortSignal.timeout(1000),
      });
      const body = await res.clone().json().catch(() => null) as { version?: string; live?: boolean } | null;
      if (res.ok || body?.live === true) {
        running = true;
        version = body?.version;
      }
    } catch {
      running = false;
    }

    return { installed, running, url: this.getUrl(), version };
  }

  async reset(): Promise<void> {
    log.info('[BackendManager] Performing hard reset of backend...');
    await this.stopBackend();
    if (this.lastConfig) {
      await this.ensureBackend(this.lastConfig);
    }
  }

  /** True when GET / returns the packaged platform HTML, not the 501 stub. */
  private async servesPlatformStatic(): Promise<boolean> {
    try {
      const res = await fetch(`${this.getUrl()}/`, { signal: AbortSignal.timeout(2000) });
      if (!res.ok) return false;
      const contentType = res.headers.get('content-type') || '';
      if (contentType.includes('text/html')) return true;
      const body = await res.text();
      return /<!doctype html/i.test(body) || /<html[\s>]/i.test(body);
    } catch {
      return false;
    }
  }

  /**
   * SIGTERM whatever is listening on the operator API port. Packaged Desktop
   * owns :8013 and is the only caller — dev desktops must never kill the
   * installed app's gateway listener.
   */
  private terminateListenerOnPort(): void {
    try {
      const out = execFileSync(
        'lsof',
        ['-nP', `-iTCP:${API_PORT}`, '-sTCP:LISTEN', '-t'],
        { encoding: 'utf8' },
      );
      for (const pidText of out.trim().split(/\s+/).filter(Boolean)) {
        const pid = Number(pidText);
        if (!Number.isFinite(pid) || pid <= 0 || pid === process.pid) continue;
        log.warn(`[BackendManager] Stopping leftover listener pid ${pid} on :${API_PORT}`);
        try {
          process.kill(pid, 'SIGTERM');
        } catch (error) {
          log.warn(`[BackendManager] Could not stop pid ${pid}:`, error);
        }
      }
    } catch {
      // lsof missing or nothing listening
    }
  }

  /**
   * Classify whatever is on the API port before we spawn a backend.
   * - 'usable': an existing allternit-api is up and serving the platform UI —
   *   reuse it.
   * - 'misbehaving': something answers /health but serves no platform UI —
   *   caller replaces it.
   * - 'none': nothing usable on the port — caller spawns normally.
   *
   * Fast path: a single probe that fails with ECONNREFUSED means nothing is
   * (or will be) listening, so we return 'none' immediately instead of
   * burning the full HEALTH_TIMEOUT_MS polling a closed port on every cold
   * boot. Other probe failures (timeouts, resets) may be a backend mid-start,
   * so those fall through to the patient probe.
   */
  async probeExistingBackend(): Promise<'usable' | 'misbehaving' | 'none'> {
    try {
      await fetch(`${this.getUrl()}/health`, { signal: AbortSignal.timeout(1_000) });
      return (await this.servesPlatformStatic()) ? 'usable' : 'misbehaving';
    } catch (probeErr) {
      if ((probeErr as { cause?: { code?: string } })?.cause?.code === 'ECONNREFUSED') {
        return 'none';
      }
    }
    try {
      await this.waitForUrl(`${this.getUrl()}/health`, 'existing allternit-api');
      return (await this.servesPlatformStatic()) ? 'usable' : 'misbehaving';
    } catch {
      return 'none';
    }
  }

  /**
   * Poll a health URL until it answers OK. Cold starts can edge past 30s, so
   * the full HEALTH_TIMEOUT_MS stays the ceiling for a slow-but-alive backend.
   * When a freshly spawned child is provided, its exit fails the wait
   * immediately instead of burning that timeout against a process that
   * already crashed, and the exit listener is removed as soon as health wins.
   */
  private async waitForUrl(url: string, label: string, child?: ChildProcess): Promise<void> {
    const deadline = Date.now() + HEALTH_TIMEOUT_MS;
    const crashState = { crashed: false, code: null as number | null };
    const onExit = (code: number | null) => {
      crashState.crashed = true;
      crashState.code = code;
    };
    if (child) child.once('exit', onExit);

    try {
      while (Date.now() < deadline) {
        if (crashState.crashed) {
          throw new Error(
            `${label} exited during startup (code ${crashState.code}): ${this.recentStderr().join(' | ')}`,
          );
        }
        try {
          const res = await fetch(url, { signal: AbortSignal.timeout(500) });
          if (res.ok || res.status === 401) {
            return;
          }
          if (url.endsWith('/health')) {
            const health = await res.json().catch(() => null) as { live?: boolean } | null;
            if (health?.live === true) {
              log.warn(`[BackendManager] ${label} is live but degraded; continuing startup`);
              return;
            }
          }
        } catch {
          // Not ready yet.
        }
        await new Promise((r) => setTimeout(r, 200));
      }

      throw new Error(`${label} did not start within ${HEALTH_TIMEOUT_MS / 1000}s`);
    } finally {
      if (child) child.removeListener('exit', onExit);
    }
  }

  private pushStderrLine(text: string): void {
    for (const line of text.split('\n')) {
      const trimmed = line.trim();
      if (!trimmed) continue;
      this.stderrLines.push(trimmed);
      if (this.stderrLines.length > 20) this.stderrLines.shift();
    }
  }

  private recentStderr(): string[] {
    return this.stderrLines.slice(-5);
  }

  // Not cached: callers can run before the runtime package is chosen at launch,
  // and a cached bundled path would keep the app on the bundled binary.
  private resolveBinaryPath(logDiscovery = true): string | null {
    const binaryName = process.platform === 'win32' ? 'allternit-api.exe' : 'allternit-api';

    // __dirname is dist/main; go up four levels to reach the repo root.
    const repoRoot = path.resolve(__dirname, '..', '..', '..', '..');
    const candidates = app.isPackaged
      ? [
          runtimeResource('bin', binaryName),
        ]
      : [
          path.join(repoRoot, 'target', 'debug', binaryName),
          path.join(repoRoot, 'target', 'release', binaryName),
          runtimeResource('bin', binaryName),
          path.join(__dirname, '..', '..', 'resources', 'bin', binaryName),
        ];

    for (const candidate of candidates) {
      if (fs.existsSync(candidate)) {
        if (logDiscovery) {
          log.info(`[BackendManager] Found binary at: ${candidate}`);
        }
        return candidate;
      }
    }

    log.error('[BackendManager] allternit-api binary not found. Searched:', candidates);
    return null;
  }

  private resolvePlatformStaticPath(): string | null {
    // __dirname is dist/main; go up four levels to reach the repo root.
    const repoRoot = path.resolve(__dirname, '..', '..', '..', '..');
    const candidates = app.isPackaged
      ? [
          runtimeResource('platform'),
        ]
      : [
          path.join(repoRoot, 'surfaces', 'ai.allternit.com', 'dist'),
          path.join(repoRoot, 'surfaces', 'ai.allternit.com', 'out'),
          path.join(repoRoot, 'surfaces', 'platform', 'dist'),
          path.join(repoRoot, 'surfaces', 'platform', 'out'),
        ];

    for (const candidate of candidates) {
      if (fs.existsSync(path.join(candidate, 'index.html'))) {
        return candidate;
      }
    }

    return null;
  }
}

export const backendManager = BackendManager.getInstance();
