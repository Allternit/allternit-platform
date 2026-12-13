import { app, BrowserWindow, ipcMain } from 'electron';
import { spawn, type ChildProcess } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import * as fs from 'node:fs';
import * as path from 'node:path';
import { fileURLToPath } from 'node:url';
import { dirname } from 'node:path';
import log from 'electron-log';
import { PORTS, URLS } from './config.js';
import { spawnSidecar } from './process-lifeline.js';

const __dirname = dirname(fileURLToPath(import.meta.url));
const HEALTH_TIMEOUT_MS = 90_000;
const DICTATION_HELPER_NAME = 'DictationHelper';
const SESSION_PATH = '/v1/voice/session';

/** What the renderer needs to open a Voice Session on the local sidecar. */
export interface VoiceSessionEndpoint {
  httpUrl: string;
  wsUrl: string;
  port: number;
  /** Set only when this app run spawned the sidecar (it was started with it). */
  token?: string;
}

class VoiceManager {
  private proc: ChildProcess | null = null;
  private stopping = false;
  private starting: Promise<string> | null = null;
  private startupGeneration = 0;
  private startupError: Error | null = null;
  private restartTimer: ReturnType<typeof setTimeout> | null = null;
  private dictationProc: ChildProcess | null = null;
  private restartAttempts = 0;
  private static readonly MAX_RESTARTS = 1;
  /**
   * Per-run secret for the sidecar's Voice Session WebSocket
   * (ALLTERNIT_VOICE_TOKEN). Only the renderer gets it, over IPC; without it
   * the sidecar accepts loopback connections only.
   */
  private readonly sessionToken = randomBytes(32).toString('base64url');

  async start(): Promise<string> {
    // All first callers await the same health check, never a merely spawned process.
    if (this.starting) return this.starting;
    this.stopping = false;
    const generation = this.startupGeneration;
    const pending = this.startService(generation);
    this.starting = pending;
    try {
      return await pending;
    } finally {
      if (this.starting === pending) this.starting = null;
    }
  }

  private async startService(generation: number): Promise<string> {
    const healthy = await this.isHealthy();
    if (generation !== this.startupGeneration || this.stopping) {
      throw new Error('Voice service startup was cancelled.');
    }
    if (healthy) return URLS.VOICE;
    if (this.proc) {
      await this.waitUntilReady(this.proc, generation);
      return URLS.VOICE;
    }

    const command = this.resolveCommand();
    if (!command) {
      throw new Error('Bundled voice service not found. Run scripts/build-desktop.sh to stage it.');
    }

    this.startupError = null;
    const binDir = path.join(process.resourcesPath ?? '', 'bin');
    const env = {
      ...process.env,
      PORT: String(PORTS.VOICE),
      ALLTERNIT_VOICE_TOKEN: this.sessionToken,
      PATH: `${binDir}${path.delimiter}${process.env.PATH ?? ''}`,
    };

    log.info(`[VoiceManager] Starting voice service: ${command.file} ${command.args.join(' ')}`);
    const child = spawnSidecar(command.file, command.args, {
      env,
      stdio: ['ignore', 'pipe', 'pipe'],
      windowsHide: true,
    });
    this.proc = child;
    child.stdout?.on('data', (data: Buffer) => log.info('[Voice]', data.toString().trim()));
    child.stderr?.on('data', (data: Buffer) => log.warn('[Voice]', data.toString().trim()));
    child.on('error', (error: Error) => {
      // spawn() reports ENOENT/EACCES through this event, which must be consumed.
      log.error('[VoiceManager] voice service process error:', error);
      if (this.proc !== child) return;
      this.startupError = error;
      this.proc = null;
      child.kill('SIGTERM');
    });
    child.on('exit', (code) => {
      log.warn(`[VoiceManager] exited (code ${code})`);
      if (this.proc !== child) return;
      this.proc = null;
      if (this.stopping) return;
      if (!app.isPackaged) return;
      if (this.restartAttempts >= VoiceManager.MAX_RESTARTS) {
        log.warn('[VoiceManager] Voice service failed to start; leaving Voice Mode unavailable');
        return;
      }
      this.restartAttempts += 1;
      this.restartTimer = setTimeout(() => {
        this.restartTimer = null;
        if (this.stopping || generation !== this.startupGeneration || this.proc) return;
        void this.start().catch((error) => log.error('[VoiceManager] restart failed:', error));
      }, 1500);
    });

    await this.waitUntilReady(child, generation);
    log.info(`[VoiceManager] Ready at ${URLS.VOICE}`);
    return URLS.VOICE;
  }

  stop(): void {
    this.stopping = true;
    this.startupGeneration += 1;
    this.starting = null;
    if (this.restartTimer) clearTimeout(this.restartTimer);
    this.restartTimer = null;
    const child = this.proc;
    this.proc = null;
    child?.kill('SIGTERM');
  }

  private async isHealthy(): Promise<boolean> {
    try {
      const response = await fetch(`${URLS.VOICE}/health`, { signal: AbortSignal.timeout(1500) });
      return response.ok;
    } catch {
      return false;
    }
  }

  private async waitUntilReady(child: ChildProcess, generation: number): Promise<void> {
    const deadline = Date.now() + HEALTH_TIMEOUT_MS;
    while (Date.now() < deadline) {
      const healthy = await this.isHealthy();
      if (generation !== this.startupGeneration || this.stopping) {
        throw new Error('Voice service startup was cancelled.');
      }
      if (this.startupError) throw this.startupError;
      if (this.proc === child && healthy) return;
      // PyInstaller/pyexpat mismatch exits immediately. Don't sit on the 90s
      // health timeout — Voice Mode is optional and the UI already shows
      // "service not running".
      if (this.proc !== child) {
        throw new Error(
          'Voice service exited before becoming ready (Rust sidecar missing; Voice Mode unavailable)',
        );
      }
      await new Promise((resolve) => setTimeout(resolve, 300));
    }
    if (generation === this.startupGeneration && this.proc === child) this.stop();
    throw new Error(`Voice service did not start within ${HEALTH_TIMEOUT_MS / 1000}s`);
  }

  private resolveCommand(): { file: string; args: string[] } | null {
    const names =
      process.platform === 'win32'
        ? ['allternit-voice-service.exe', 'voice-service.exe']
        : ['allternit-voice-service', 'voice-service'];
    const dirs: string[] = [];
    if (process.resourcesPath) dirs.push(path.join(process.resourcesPath, 'bin'));
    dirs.push(path.join(app.getAppPath(), '..', '..', 'target', 'release'));
    dirs.push(path.join(app.getAppPath(), '..', '..', 'services', 'voice', 'dist'));
    for (const dir of dirs) {
      for (const name of names) {
        const full = path.join(dir, name);
        if (fs.existsSync(full)) return { file: full, args: [] };
      }
    }
    return null;
  }

  /**
   * Returns whether a native on-device dictation helper is available.
   * Currently macOS-only; non-macOS platforms return false so the renderer
   * falls back to Web Speech.
   *
   * In development the Swift source is compiled on first use and cached in the
   * app's userData directory. In packaged builds a prebuilt binary is expected
   * under `Resources/native/dictation-helper/DictationHelper`.
   */
  async transcribe(
    wav: Buffer | ArrayBuffer | Uint8Array,
  ): Promise<{ text?: string; error?: string; status?: 'downloading' }> {
    const bytes = Buffer.isBuffer(wav)
      ? wav
      : Buffer.from(wav instanceof ArrayBuffer ? new Uint8Array(wav) : wav);
    try {
      if (!(await this.isHealthy())) {
        await this.start();
      }
      const body = new FormData();
      body.append('audio', new Blob([new Uint8Array(bytes)], { type: 'audio/wav' }), 'utterance.wav');
      body.append('language', 'en');
      const response = await fetch(`${URLS.VOICE}/v1/stt`, {
        method: 'POST',
        body,
        // The first request downloads the small voice pack (~39 MB) into
        // ~/.allternit/models/voice/, so allow well over a minute.
        signal: AbortSignal.timeout(300_000),
      });
      if (!response.ok) {
        const detail = (await response.json().catch(() => ({}))) as { error?: string; code?: string };
        // First use: the sidecar started the pack download and answered with a
        // retryable 503. Hand its message to the UI verbatim ("Downloading the
        // voice pack (39 MB)…") instead of a generic failure.
        if (detail.code === 'voice_pack_downloading') {
          return {
            error: detail.error || 'Downloading the voice pack (39 MB)… try again in a moment.',
            status: 'downloading',
          };
        }
        return { error: `Voice sidecar HTTP ${response.status}${detail.error ? `: ${detail.error}` : ''}` };
      }
      const json = (await response.json()) as { text?: string };
      return { text: (json.text ?? '').trim() };
    } catch (err) {
      const message = err instanceof Error ? err.message : String(err);
      log.error('[VoiceManager] transcribe failed:', message);
      return { error: message };
    }
  }

  isNativeDictationAvailable(): boolean {
    if (process.platform !== 'darwin') return false;
    try {
      const helperPath = this.resolveDictationHelperPath();
      return helperPath !== null && fs.existsSync(helperPath);
    } catch {
      return false;
    }
  }

  /**
   * Start native dictation. Spawns the Swift helper, parses its stdout JSON,
   * and forwards finalized transcripts to the active renderer window via
   * `voice:transcript`. Falls back to Web Speech when the helper cannot be
   * staged or started.
   */
  async startNativeDictation(): Promise<{ success: boolean; error?: string }> {
    if (this.dictationProc) {
      return { success: true };
    }

    const helperPath = await this.ensureDictationHelper();
    if (!helperPath) {
      return { success: false, error: 'native-dictation-not-available' };
    }

    this.dictationProc = spawn(helperPath, [app.getLocale()], {
      stdio: ['pipe', 'pipe', 'pipe'],
      windowsHide: true,
    });

    let ready = false;
    const readyTimeout = setTimeout(() => {
      if (!ready) {
        log.warn('[VoiceManager] Dictation helper did not report ready; falling back to Web Speech.');
        this.stopNativeDictation();
      }
    }, 8_000);

    this.dictationProc.stdout?.on('data', (data: Buffer) => {
      for (const raw of data.toString().split('\n')) {
        const line = raw.trim();
        if (!line) continue;
        try {
          const event = JSON.parse(line) as Record<string, unknown>;
          if (event.type === 'ready') {
            ready = true;
            clearTimeout(readyTimeout);
            log.info('[VoiceManager] Native dictation helper ready.');
            continue;
          }
          if (event.type === 'transcript' && typeof event.text === 'string') {
            this.sendToRenderer('voice:transcript', {
              text: event.text,
              isFinal: event.isFinal === true,
            });
            continue;
          }
          if (event.type === 'error' && typeof event.error === 'string') {
            log.error('[VoiceManager] Dictation helper error:', event.error);
            this.sendToRenderer('voice:transcript-error', event.error);
          }
        } catch {
          log.warn('[VoiceManager] Unparseable dictation output:', line);
        }
      }
    });

    this.dictationProc.stderr?.on('data', (data: Buffer) => {
      log.warn('[VoiceManager] Dictation helper stderr:', data.toString().trim());
    });

    this.dictationProc.on('exit', (code) => {
      log.info(`[VoiceManager] Dictation helper exited (code ${code}).`);
      clearTimeout(readyTimeout);
      this.dictationProc = null;
    });

    this.dictationProc.on('error', (err) => {
      log.error('[VoiceManager] Dictation helper spawn error:', err);
      clearTimeout(readyTimeout);
      this.dictationProc = null;
    });

    // Wait briefly for the helper to become ready before telling the renderer
    // to switch to native dictation.
    const deadline = Date.now() + 5_000;
    while (Date.now() < deadline) {
      if (ready) return { success: true };
      await new Promise((resolve) => setTimeout(resolve, 100));
    }

    this.stopNativeDictation();
    return { success: false, error: 'native-dictation-ready-timeout' };
  }

  async stopNativeDictation(): Promise<void> {
    if (!this.dictationProc) return;

    const proc = this.dictationProc;
    this.dictationProc = null;

    // Send a newline on stdin to ask the helper to stop gracefully.
    try {
      proc.stdin?.write('\n');
      proc.stdin?.end();
    } catch {
      // Ignore if stdin is already closed.
    }

    // Force-kill if it does not exit promptly.
    const killTimer = setTimeout(() => {
      try {
        proc.kill('SIGKILL');
      } catch {
        // Already gone.
      }
    }, 2_000);

    proc.on('exit', () => clearTimeout(killTimer));
    try {
      proc.kill('SIGTERM');
    } catch {
      // Already gone.
    }
  }

  private sendToRenderer(channel: string, ...args: unknown[]): void {
    const window = BrowserWindow.getFocusedWindow() ?? BrowserWindow.getAllWindows()[0];
    if (window && !window.isDestroyed()) {
      window.webContents.send(channel, ...args);
    }
  }

  private async ensureDictationHelper(): Promise<string | null> {
    const bundled = this.resolveDictationHelperPath();
    if (bundled && fs.existsSync(bundled)) return bundled;

    const sourcePath = this.resolveDictationHelperSourcePath();
    if (!sourcePath || !fs.existsSync(sourcePath)) return null;

    const cacheDir = path.join(app.getPath('userData'), 'dictation-helper');
    const cachedBinary = path.join(cacheDir, DICTATION_HELPER_NAME);

    // Recompile if the source is newer than the cached binary.
    const sourceStat = fs.statSync(sourcePath);
    let binaryStat: fs.Stats | undefined;
    try {
      binaryStat = fs.statSync(cachedBinary);
    } catch {
      // Binary does not exist yet.
    }

    if (binaryStat && binaryStat.mtimeMs >= sourceStat.mtimeMs) {
      return cachedBinary;
    }

    fs.mkdirSync(cacheDir, { recursive: true });
    const tempBinary = path.join(cacheDir, `${DICTATION_HELPER_NAME}.building`);

    return new Promise((resolve) => {
      log.info(`[VoiceManager] Compiling dictation helper: ${sourcePath}`);
      const compile = spawn('swiftc', [
        '-O',
        '-o', tempBinary,
        sourcePath,
      ], {
        stdio: ['ignore', 'pipe', 'pipe'],
      });

      let stderr = '';
      compile.stderr?.on('data', (data: Buffer) => {
        stderr += data.toString();
      });

      compile.on('exit', (code) => {
        if (code !== 0) {
          log.error('[VoiceManager] Failed to compile dictation helper:', stderr);
          resolve(null);
          return;
        }
        try {
          fs.renameSync(tempBinary, cachedBinary);
          fs.chmodSync(cachedBinary, 0o755);
          resolve(cachedBinary);
        } catch (err) {
          log.error('[VoiceManager] Failed to stage compiled dictation helper:', err);
          resolve(null);
        }
      });

      compile.on('error', (err) => {
        log.error('[VoiceManager] Could not spawn swiftc:', err);
        resolve(null);
      });
    });
  }

  private resolveDictationHelperPath(): string | null {
    if (app.isPackaged && process.resourcesPath) {
      return path.join(process.resourcesPath, 'native', 'dictation-helper', DICTATION_HELPER_NAME);
    }
    return path.join(app.getPath('userData'), 'dictation-helper', DICTATION_HELPER_NAME);
  }

  private resolveDictationHelperSourcePath(): string | null {
    // In development the compiled main code lives at
    // surfaces/allternit-desktop/dist/main/voice-manager.js, so the Swift
    // source is two levels up under native/dictation-helper.
    const relativeToDist = path.join(__dirname, '..', '..', 'native', 'dictation-helper', 'DictationHelper.swift');
    if (fs.existsSync(relativeToDist)) return relativeToDist;

    // Fallback to the app path when running unpackaged via electron .
    const relativeToApp = path.join(app.getAppPath(), 'native', 'dictation-helper', 'DictationHelper.swift');
    if (fs.existsSync(relativeToApp)) return relativeToApp;

    return null;
  }

  /**
   * The Voice Session endpoint for the renderer. A sidecar this run didn't
   * spawn (already running from elsewhere) never got our token, so none is
   * returned and the app relies on the loopback rule.
   */
  getSessionEndpoint(): VoiceSessionEndpoint {
    return {
      httpUrl: URLS.VOICE,
      wsUrl: `${URLS.VOICE.replace(/^http/, 'ws')}${SESSION_PATH}`,
      port: PORTS.VOICE,
      ...(this.proc ? { token: this.sessionToken } : {}),
    };
  }

  registerIpcHandlers(): void {
    ipcMain.handle('voice:is-available', () => this.isHealthy());
    ipcMain.handle('voice:session-endpoint', () => this.getSessionEndpoint());
    ipcMain.handle('voice:start-dictation', () => this.startNativeDictation());
    ipcMain.handle('voice:stop-dictation', () => this.stopNativeDictation());
    ipcMain.handle('voice:transcribe', (_event, wav: ArrayBuffer | Uint8Array | Buffer) =>
      this.transcribe(wav),
    );
  }
}

export const voiceManager = new VoiceManager();
