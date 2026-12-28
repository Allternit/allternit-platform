/**
 * Mesh connectivity manager (Allternit tailnet client).
 *
 * Gives the desktop app reachability to gizzi instances registered on the
 * Allternit tailnet with `http://100.x.y.z:4096` URLs — the same problem the
 * iOS app solves with its embedded tsnet + loopback proxy. There is no
 * system VPN here: the mesh-node tsnet sidecar (infrastructure/mesh/tsnet-ios/
 * cmd/mesh-node) joins the tailnet in pure userspace and, in `--reverse`
 * mode, listens on 127.0.0.1:<ephemeral> and dials one fixed tailnet target
 * per connection. One sidecar per instance target; the renderer rewrites
 * 100.64.0.0/10 URLs to the returned loopback URL.
 *
 * Follows the DevicePairingManager pattern: the runtime device credential
 * never leaves Electron main — enrollment (`POST /api/v1/mesh/enroll`,
 * dual-auth with the device token) is brokered here and the renderer only
 * sees state and loopback URLs.
 *
 * macOS also runs one `--forward` sidecar, the screen node: it lets the
 * person's other devices reach allternit-api's direct screen listener (and
 * nothing else) over the tailnet. It shares no state with the reverse nodes.
 *
 * Sidecar stdout contract (scraped like gizzi's mesh.ts):
 *   MESH_READY ip=<100.x addr>   — node is up on the tailnet
 *   PROXY_READY port=<n>         — reverse-mode loopback listener is bound
 *   MESH_ERROR reason=...        — stderr, fatal (non-zero exit follows)
 */

import { app, ipcMain } from 'electron';
import { type ChildProcess } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { dirname } from 'node:path';
import { fileURLToPath } from 'node:url';
import log from 'electron-log';
import { authManager } from './auth-manager.js';
import { URLS } from './config.js';
import { spawnSidecar } from './process-lifeline.js';

const __dirname = dirname(fileURLToPath(import.meta.url));

export type MeshState = 'stopped' | 'starting' | 'running' | 'error';

export interface MeshProxyInfo {
  target: string;
  url: string;
}

export interface MeshStatus {
  state: MeshState;
  meshIp?: string;
  error?: string;
  proxies: MeshProxyInfo[];
}

interface MeshEnrollment {
  controlUrl: string;
  authKey: string;
  expiresAt: string;
  meshUser: string;
}

interface MeshNode {
  target: string;
  proc: ChildProcess;
  port: number;
  restarting?: NodeJS.Timeout;
}

/** One lifetime of the screen node, across its restarts, for one account and port. */
interface ScreenRun {
  userId: string;
  port: number;
  abort: AbortController;
  /** Its mesh address while it is up. */
  ip?: string;
  /** Settles once no process of this run is left. */
  finished: Promise<void>;
}

const MESH_HOSTNAME = 'allternit-desktop';
const SCREEN_HOSTNAME = 'allternit-desktop-screen';
/** The screen node's port on the mesh (CONTRACT-computer-stream, section 9). */
const SCREEN_LISTEN_PORT = 8478;
/** Every attempt mints a key, so a screen node that keeps failing slows down further than a proxy. */
const SCREEN_MAX_RESTART_DELAY_MS = 5 * 60_000;
/** Up this long counts as working: the next restart is quick again. */
const SCREEN_STABLE_MS = 60_000;
const READY_TIMEOUT_MS = 60_000;
const MAX_RESTART_DELAY_MS = 30_000;
const STOP_GRACE_MS = 3_000;

function cloudApiBaseUrl(): string {
  return (process.env.ALLTERNIT_CLOUD_API_URL || URLS.CLOUD_API).replace(/\/$/, '');
}

/** True for IPv4 hosts in the Tailscale CGNAT range (100.64.0.0/10). */
export function isMeshHost(host: string): boolean {
  const match = /^100\.(\d{1,3})\.\d{1,3}\.\d{1,3}$/.exec(host);
  return !!match && Number(match[1]) >= 64 && Number(match[1]) <= 127;
}

class MeshManager {
  private state: MeshState = 'stopped';
  private meshIp?: string;
  private lastError?: string;
  private nodes = new Map<string, MeshNode>();
  /** Spawns still waiting for PROXY_READY, so concurrent callers share one sidecar per target. */
  private spawning = new Map<string, Promise<MeshNode>>();
  /** Every live sidecar process, ready or not: stop() must reach the ones not in `nodes` yet. */
  private procs = new Set<ChildProcess>();
  private starting?: Promise<void>;
  private stopping = false;
  private restartAttempts = new Map<string, number>();
  /** The loopback port the screen node should forward to; null = it must not run. */
  private screenPort: number | null = null;
  /** Between stop() and the next start(). */
  private screenPaused = false;
  /** Who Desktop was signed in as when the screen node was last decided on. */
  private screenUser: string | null = null;
  /** The newest run. It can be over or still ending; the next one waits for it. */
  private screen: ScreenRun | null = null;

  constructor() {
    ipcMain.handle('mesh:start', async () => {
      await this.start();
      return this.getStatus();
    });
    ipcMain.handle('mesh:stop', async () => {
      await this.stop();
      return this.getStatus();
    });
    ipcMain.handle('mesh:status', () => this.getStatus());
    ipcMain.handle('mesh:proxy-for', async (_event, instanceUrl: string) =>
      this.proxyFor(instanceUrl),
    );
  }

  getStatus(): MeshStatus {
    return {
      state: this.state,
      meshIp: this.meshIp,
      error: this.lastError,
      proxies: [...this.nodes.values()].map((node) => ({
        target: node.target,
        url: `http://127.0.0.1:${node.port}`,
      })),
    };
  }

  /**
   * Verify the mesh can be used: sidecar binary present, desktop paired,
   * enrollment accepted. Actual sidecars start lazily on the first
   * `proxyFor` — enrollment keys are single-use, so we mint them per node.
   */
  async start(): Promise<void> {
    if (this.state === 'running' || this.state === 'starting') return this.starting ?? Promise.resolve();
    this.stopping = false;
    if (this.screenPaused) {
      this.screenPaused = false;
      this.syncScreen();
    }
    this.setState('starting');
    this.starting = (async () => {
      const binary = this.resolveBinaryPath();
      if (!binary) {
        throw new Error(
          'mesh-node sidecar not found. Set ALLTERNIT_MESH_NODE_BIN, or rebuild the sidecar (infrastructure/mesh/tsnet-ios/build-sidecar.sh).',
        );
      }
      const session = await authManager.getSession();
      if (!session) {
        throw new Error('This desktop is not paired with an Allternit account.');
      }
      // Validate enrollment end-to-end now so `start` fails fast with a
      // useful error; proxyFor re-enrolls per sidecar (keys are single-use).
      await this.enroll();
      this.setState('running');
      log.info('[Mesh] Mesh available (sidecar starts on first mesh URL use)');
    })().catch((err) => {
      this.setError(err);
      throw err;
    });
    return this.starting;
  }

  /**
   * Resolve a mesh instance URL (http://100.x.y.z:4096/...) to a loopback URL
   * (http://127.0.0.1:<port>/...) bridged into the tailnet, preserving the
   * path and query. Lazily starts the mesh on first use. Non-mesh URLs are
   * returned unchanged.
   */
  async proxyFor(instanceUrl: string): Promise<string> {
    let parsed: URL;
    try {
      parsed = new URL(instanceUrl);
    } catch {
      throw new Error(`Invalid instance URL: ${instanceUrl}`);
    }
    if (!isMeshHost(parsed.hostname)) {
      return instanceUrl;
    }
    await this.start();
    const target = `${parsed.hostname}:${parsed.port || '4096'}`;
    const node = await this.nodeFor(target);
    const rewritten = new URL(instanceUrl);
    rewritten.protocol = 'http:';
    rewritten.hostname = '127.0.0.1';
    rewritten.port = String(node.port);
    return rewritten.toString();
  }

  /**
   * A loopback `127.0.0.1:<port>` that reaches a raw TCP target on the mesh
   * (for example a paired computer's VNC server at 100.x.y.z:5900). Same
   * reverse sidecars as `proxyFor`, without the URL rewriting.
   */
  async loopbackFor(target: string): Promise<string> {
    const [host, port] = target.split(':');
    if (!host || !port || !isMeshHost(host) || !/^\d+$/.test(port)) {
      throw new Error(`${target} is not a mesh address`);
    }
    await this.start();
    const node = await this.nodeFor(target);
    return `127.0.0.1:${node.port}`;
  }

  /**
   * Replace the proxy sidecar for one mesh target: its node can stay up while
   * every connection through it fails (seen 2026-10-19: Headscale listed it
   * offline and it ignored SIGTERM), so it is killed outright and the next
   * proxyFor/loopbackFor spawns a fresh one. False when there was none.
   */
  restartProxy(target: string): boolean {
    const node = this.nodes.get(target);
    if (!node) return false;
    this.nodes.delete(target);
    if (node.restarting) clearTimeout(node.restarting);
    try {
      node.proc.kill('SIGKILL');
    } catch {
      // already gone
    }
    log.info(`[Mesh] Replaced the mesh-node proxy for ${target}`);
    return true;
  }

  /**
   * Run the screen node, forwarding to this loopback port, or stop it at once
   * (null). Call it again on anything that may let it run now: quietly off
   * without a sidecar binary or a signed-in account.
   */
  setScreenForward(port: number | null): void {
    this.screenPort = port;
    this.syncScreen();
  }

  /** Where the person's other devices reach this Mac's screen; null while the screen node is not up. */
  getScreenAddress(): { host: string; port: number } | null {
    this.syncScreenAccount();
    const run = this.screen;
    return run?.ip && !run.abort.signal.aborted ? { host: run.ip, port: SCREEN_LISTEN_PORT } : null;
  }

  /** Move the screen node when Desktop is now signed in as someone else, or nobody. Cheap: call it often. */
  syncScreenAccount(): void {
    if (this.screenPort !== null && this.screenUserId() !== this.screenUser) this.syncScreen();
  }

  async stop(): Promise<void> {
    this.stopping = true;
    this.screenPaused = true;
    this.syncScreen();
    for (const node of this.nodes.values()) {
      if (node.restarting) clearTimeout(node.restarting);
    }
    const stopped = [...this.procs];
    for (const proc of stopped) {
      try {
        proc.kill('SIGTERM');
      } catch {
        // already gone
      }
    }
    // A hung or still-joining mesh-node ignores SIGTERM.
    setTimeout(() => {
      for (const proc of stopped) {
        if (this.procs.has(proc)) proc.kill('SIGKILL');
      }
    }, STOP_GRACE_MS).unref();
    this.nodes.clear();
    this.spawning.clear();
    this.restartAttempts.clear();
    this.meshIp = undefined;
    this.starting = undefined;
    this.setState('stopped');
    log.info('[Mesh] Stopped all mesh-node sidecars');
    // Sign-out deletes the state folders next: let the killed screen node be gone first.
    await Promise.race([
      this.screen?.finished,
      new Promise<void>((resolve) => setTimeout(resolve, STOP_GRACE_MS).unref()),
    ]);
  }

  resolveSidecarPath(): string | null {
    return this.resolveBinaryPath();
  }

  async enrollForGizzi(): Promise<{ authKey: string; controlUrl: string } | null> {
    const session = await authManager.getSession();
    if (!session) return null;
    const enrollment = await this.enroll();
    return { authKey: enrollment.authKey, controlUrl: enrollment.controlUrl };
  }

  /** Binary discovery mirrors gizzi-manager: packaged resources/bin first, then the repo vendor tree, then an env override. */
  private resolveBinaryPath(): string | null {
    if (process.env.ALLTERNIT_MESH_NODE_BIN && fs.existsSync(process.env.ALLTERNIT_MESH_NODE_BIN)) {
      return process.env.ALLTERNIT_MESH_NODE_BIN;
    }
    const binaryName = process.platform === 'win32' ? 'mesh-node.exe' : 'mesh-node';
    const platformArch = `${process.platform}-${process.arch}`;
    const candidates = app.isPackaged
      ? [path.join(process.resourcesPath ?? '', 'bin', binaryName)]
      : [
          path.join(process.resourcesPath ?? '', 'bin', binaryName),
          path.join(
            app.getAppPath(), '..', '..', 'cmd', 'gizzi-code', 'vendor', 'mesh-node', platformArch, binaryName,
          ),
          path.join(__dirname, '..', '..', 'resources', 'bin', binaryName),
        ];
    for (const candidate of candidates) {
      if (fs.existsSync(candidate)) return candidate;
    }
    log.error('[Mesh] mesh-node binary not found. Searched:', candidates);
    return null;
  }

  /**
   * Mint a fresh Headscale pre-auth key for this device's owner. Keys are
   * single-use and expire after 24h, so every new sidecar enrolls for
   * itself; a sidecar with existing tsnet state never consumes its key.
   */
  private async enroll(): Promise<MeshEnrollment> {
    const session = await authManager.getSession();
    if (!session) {
      throw new Error('This desktop is not paired with an Allternit account.');
    }
    const response = await fetch(`${cloudApiBaseUrl()}/api/v1/mesh/enroll`, {
      method: 'POST',
      headers: { Authorization: `Bearer ${session.accessToken}` },
    });
    const payload = await response.json().catch(() => ({})) as {
      message?: string;
      error?: string;
    } & Partial<MeshEnrollment>;
    if (!response.ok) {
      throw new Error(payload.message || payload.error || `Mesh enrollment failed (${response.status})`);
    }
    if (!payload.controlUrl || !payload.authKey) {
      throw new Error('Mesh enrollment returned an incomplete response');
    }
    return payload as MeshEnrollment;
  }

  /**
   * The sidecar for a target: the ready one, the one already starting, or a
   * new one. Without the in-flight step, two callers arriving together each
   * spawned a sidecar and `nodes` kept only the last; the other ran untracked
   * until quit (seen 2026-12-21: ~680 of them after 22 hours of mesh heals).
   */
  private nodeFor(target: string): Promise<MeshNode> {
    const ready = this.nodes.get(target);
    if (ready) return Promise.resolve(ready);
    const pending = this.spawning.get(target);
    if (pending) return pending;
    const spawn = this.spawnNode(target).finally(() => {
      if (this.spawning.get(target) === spawn) this.spawning.delete(target);
    });
    this.spawning.set(target, spawn);
    return spawn;
  }

  private async spawnNode(target: string, retriedWithFreshKey = false): Promise<MeshNode> {
    const binary = this.resolveBinaryPath();
    if (!binary) {
      throw new Error('mesh-node sidecar not found (set ALLTERNIT_MESH_NODE_BIN)');
    }
    const enrollment = await this.enroll();
    if (this.stopping) throw new Error('Mesh is stopping');
    const dataDir = path.join(app.getPath('userData'), 'mesh', target.replace(/[^a-zA-Z0-9.-]+/g, '_'));
    const args = [
      '--hostname', MESH_HOSTNAME,
      '--control-url', enrollment.controlUrl,
      '--data-dir', dataDir,
      '--reverse', target,
    ];
    log.info(`[Mesh] Spawning mesh-node sidecar for ${target}`, { binary, dataDir });
    // The key goes in the environment, never argv: `ps` shows argv to every local user.
    const proc = spawnSidecar(binary, args, {
      stdio: ['ignore', 'pipe', 'pipe'],
      env: { ...process.env, MESH_AUTH_KEY: enrollment.authKey },
    });
    this.procs.add(proc);
    proc.once('exit', () => this.procs.delete(proc));
    proc.once('close', () => this.procs.delete(proc)); // A failed spawn may never emit exit.

    try {
      const { ip, port } = await this.waitReady(proc, 'PROXY_READY');
      if (this.stopping) throw new Error('Mesh is stopping');
      const node: MeshNode = { target, proc, port };
      this.nodes.set(target, node);
      this.meshIp = ip;
      this.restartAttempts.delete(target);
      this.setState('running');
      log.info(`[Mesh] Proxy ready for ${target} at 127.0.0.1:${port} (mesh ip ${ip})`);
      proc.once('exit', (code) => this.onNodeExit(node, code));
      return node;
    } catch (err) {
      // SIGKILL: mesh-node ignores SIGTERM until it has joined, so a sidecar
      // that never got ready would otherwise stay up for good.
      try {
        // An early exit also rejects waitReady, including an exit caused by stop().
        if (this.procs.has(proc)) proc.kill('SIGKILL');
      } catch {
        // already gone
      }
      // Auth keys are single-use and short-lived: if the sidecar was
      // rejected, re-enroll once with a fresh key before giving up.
      if (!retriedWithFreshKey && err instanceof Error && /auth.?key|unauthorized|401/i.test(err.message)) {
        log.warn('[Mesh] Auth key rejected; re-enrolling with a fresh key');
        return this.spawnNode(target, true);
      }
      throw err;
    }
  }

  private screenUserId(): string | null {
    const session = authManager.getSessionSnapshot();
    return session?.accessToken ? session.userId : null;
  }

  /** Make the screen node match what is wanted now: right port, right account, or off. */
  private syncScreen(): void {
    const port = this.screenPaused ? null : this.screenPort;
    const userId = port === null ? null : this.screenUserId();
    this.screenUser = userId;
    const current = this.screen;
    if (current && !current.abort.signal.aborted) {
      if (current.port === port && current.userId === userId) return;
      current.abort.abort();
    }
    if (port === null || userId === null) return;
    // Two processes must never share the state folder, so wait for the last one to be gone.
    const previous = current?.finished ?? Promise.resolve();
    const run: ScreenRun = { userId, port, abort: new AbortController(), finished: previous };
    this.screen = run;
    run.finished = previous
      .then(() => this.runScreen(run))
      .catch((err) => log.error('[Mesh] Screen node failed:', err))
      .finally(() => run.abort.abort());
  }

  /** Keep the screen node up until the run is aborted, which kills its process at once. */
  private async runScreen(run: ScreenRun): Promise<void> {
    const { signal } = run.abort;
    const aborted = new Promise<null>((resolve) => signal.addEventListener('abort', () => resolve(null), { once: true }));
    let failures = 0;
    let retriedWithFreshKey = false;
    while (!signal.aborted) {
      const binary = this.resolveBinaryPath();
      if (!binary) return;
      let reason: string;
      let keyRejected = false;
      try {
        const enrollment = await Promise.race([this.enroll(), aborted]);
        if (!enrollment || signal.aborted) return;
        if (this.screenUserId() !== run.userId) {
          // The key may belong to the new account. Aborts this run and starts the right one.
          this.syncScreen();
          return;
        }
        const startedAt = Date.now();
        const outcome = await this.runScreenProcess(run, binary, enrollment);
        reason = outcome.reason;
        if (outcome.wasReady) {
          retriedWithFreshKey = false;
          if (Date.now() - startedAt >= SCREEN_STABLE_MS) failures = 0;
        } else {
          keyRejected = /auth.?key|unauthorized|401/i.test(reason);
        }
      } catch (err) {
        reason = err instanceof Error ? err.message : String(err);
      }
      if (signal.aborted) return;
      if (keyRejected && !retriedWithFreshKey) {
        retriedWithFreshKey = true;
        log.warn('[Mesh] Screen node could not join; trying once more with a fresh key');
        continue;
      }
      const delay = Math.min(1000 * 2 ** failures, SCREEN_MAX_RESTART_DELAY_MS);
      failures += 1;
      log.warn(`[Mesh] Screen node is down (${reason}); trying again in ${delay}ms`);
      let timer: NodeJS.Timeout | undefined;
      await Promise.race([new Promise<void>((resolve) => { timer = setTimeout(resolve, delay); }), aborted]);
      clearTimeout(timer);
    }
  }

  /** One screen node process, from spawn until it is gone. */
  private async runScreenProcess(
    run: ScreenRun,
    binary: string,
    enrollment: MeshEnrollment,
  ): Promise<{ wasReady: boolean; reason: string }> {
    const { signal } = run.abort;
    // One folder per account: a node with saved state rejoins as whoever saved it, whatever key it gets.
    const dataDir = path.join(
      app.getPath('userData'), 'mesh', `screen-${run.userId.replace(/[^a-zA-Z0-9.-]+/g, '_')}`,
    );
    const proc = spawnSidecar(binary, [
      '--hostname', SCREEN_HOSTNAME,
      '--control-url', enrollment.controlUrl,
      '--data-dir', dataDir,
      '--forward', String(run.port),
      '--listen', String(SCREEN_LISTEN_PORT),
    ], {
      stdio: ['ignore', 'pipe', 'pipe'],
      env: { ...process.env, MESH_AUTH_KEY: enrollment.authKey },
    });
    const gone = new Promise<number | null>((resolve) => {
      proc.once('exit', resolve);
      proc.once('close', resolve); // A failed spawn may never emit exit.
    });
    // SIGKILL: "off" must cut open screens now, and mesh-node ignores SIGTERM until it has joined.
    // Aborting a join also rejects waitReady. Send the signal only once.
    let killSent = false;
    const kill = () => {
      if (killSent || proc.exitCode != null || proc.signalCode != null) return;
      killSent = proc.kill('SIGKILL');
    };
    signal.addEventListener('abort', kill, { once: true });
    try {
      const { ip } = await this.waitReady(proc, 'MESH_READY');
      if (!signal.aborted) {
        run.ip = ip;
        log.info(`[Mesh] Screen node ready at ${ip}:${SCREEN_LISTEN_PORT}`);
      }
      return { wasReady: true, reason: `mesh-node exited (code ${await gone})` };
    } catch (err) {
      kill();
      await gone;
      return { wasReady: false, reason: err instanceof Error ? err.message : String(err) };
    } finally {
      run.ip = undefined;
      signal.removeEventListener('abort', kill);
    }
  }

  /**
   * Scrape the MESH_READY / PROXY_READY contract lines (or fail on MESH_ERROR / early exit).
   * `last` is the line that completes the mode: forward mode never prints PROXY_READY.
   */
  private waitReady(proc: ChildProcess, last: 'MESH_READY' | 'PROXY_READY'): Promise<{ ip: string; port: number }> {
    return new Promise((resolve, reject) => {
      let settled = false;
      let ip: string | undefined;
      let port: number | undefined = last === 'MESH_READY' ? 0 : undefined;
      const done = () => {
        if (settled || !ip || port === undefined) return;
        settled = true;
        clearTimeout(timeout);
        resolve({ ip, port });
      };
      const fail = (err: Error) => {
        if (settled) return;
        settled = true;
        clearTimeout(timeout);
        reject(err);
      };
      const timeout = setTimeout(
        () => fail(new Error(`mesh-node did not report ${last} within 60 seconds`)),
        READY_TIMEOUT_MS,
      );
      proc.stdout?.on('data', (chunk: Buffer) => {
        const text = chunk.toString();
        const ready = /^MESH_READY ip=(\S+)$/m.exec(text);
        if (ready) ip = ready[1];
        const proxy = /^PROXY_READY port=(\d+)$/m.exec(text);
        if (proxy) port = Number(proxy[1]);
        done();
      });
      proc.stderr?.on('data', (chunk: Buffer) => {
        for (const line of chunk.toString().split('\n')) {
          if (!line.trim()) continue;
          if (line.startsWith('MESH_ERROR')) {
            fail(new Error(line.replace(/^MESH_ERROR\s+reason=/, '').trim() || 'mesh-node failed'));
          } else {
            log.debug('[Mesh] mesh-node:', line.trim());
          }
        }
      });
      proc.once('error', (err) => fail(new Error(`failed to spawn mesh-node: ${err.message}`)));
      proc.once('exit', (code) => fail(new Error(`mesh-node exited (code ${code}) before reporting ${last}`)));
    });
  }

  /** Unexpected sidecar exit: drop the proxy and respawn with backoff unless we're stopping. */
  private onNodeExit(node: MeshNode, code: number | null): void {
    if (this.nodes.get(node.target) !== node) return;
    this.nodes.delete(node.target);
    if (this.stopping) return;
    const attempts = (this.restartAttempts.get(node.target) ?? 0) + 1;
    this.restartAttempts.set(node.target, attempts);
    const delay = Math.min(1000 * 2 ** (attempts - 1), MAX_RESTART_DELAY_MS);
    log.warn(`[Mesh] mesh-node for ${node.target} exited (code ${code}); restarting in ${delay}ms`);
    node.restarting = setTimeout(() => {
      if (this.stopping) return;
      this.nodeFor(node.target).catch((err) => {
        log.error(`[Mesh] Restart of mesh-node for ${node.target} failed:`, err);
        this.setError(err);
      });
    }, delay);
  }

  private setState(state: MeshState): void {
    this.state = state;
    if (state !== 'error') this.lastError = undefined;
  }

  private setError(err: unknown): void {
    this.state = 'error';
    this.lastError = err instanceof Error ? err.message : String(err);
    log.error('[Mesh]', this.lastError);
  }
}

export const meshManager = new MeshManager();
