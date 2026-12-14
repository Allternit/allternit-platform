/**
 * Client for the Windows device host (native/device-win, native-mac step 17):
 * newline-delimited JSON over the per-user named pipe
 * `\\.\pipe\allternit-device-<SID>-<key>` (key: random per install) (contract section 2, same envelope as
 * mac-host-client.ts). Request {id, method, params}; reply {id, result} or
 * {id, error:{code,message}}; replies may come out of order.
 *
 * The pipe path is read from the host's own state file
 * (%LOCALAPPDATA%\Allternit\device-host.json, key `pipe`), which the host
 * writes when it starts, so Desktop never derives the SID itself.
 *
 * Rules (same as the Mac): 5 s reads, 20 s writes and device.location.get; a
 * connect is retried 3 times (250 ms, 1 s, 3 s) then fails `device_offline`;
 * calls in flight when the pipe closes are rejected and a write is never
 * resent; a write that timed out (or lost its connection) fails
 * `unknown_outcome`.
 */
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';

const CONNECT_TIMEOUT_MS = 5000;
const READ_TIMEOUT_MS = 5000;
const WRITE_TIMEOUT_MS = 20000;
const CONNECT_BACKOFF_MS = [250, 1000, 3000];
const MAX_LINE = 1 << 20;

export type WinCapability = 'calendar' | 'contacts' | 'location';
export const WIN_CAPABILITIES: readonly WinCapability[] = ['calendar', 'contacts', 'location'];

/** %LOCALAPPDATA%\Allternit\device-host.json (written by the host). */
export function winHostStatePath(): string {
  const local = process.env.LOCALAPPDATA || path.join(os.homedir(), 'AppData', 'Local');
  return path.join(local, 'Allternit', 'device-host.json');
}

export interface WinHostStateFile {
  installId?: string;
  pipe?: string;
  access?: Partial<Record<WinCapability, boolean>>;
}

/** The host's state file, or null when the host never ran for this user. */
export function readWinHostState(file = winHostStatePath()): WinHostStateFile | null {
  try {
    const parsed = JSON.parse(fs.readFileSync(file, 'utf8')) as unknown;
    return parsed && typeof parsed === 'object' ? (parsed as WinHostStateFile) : null;
  } catch {
    return null;
  }
}

/** The pipe this user's host listens on; only a `\\.\pipe\allternit-device-…` path is trusted. */
export function winHostPipePath(): string | null {
  const pipe = readWinHostState()?.pipe;
  return typeof pipe === 'string' && /^\\\\\.\\pipe\\allternit-device-[A-Za-z0-9-]+$/.test(pipe) ? pipe : null;
}

export class WinHostError extends Error {
  constructor(
    message: string,
    readonly code?: string | number,
  ) {
    super(message);
    this.name = 'WinHostError';
  }
}

const isWrite = (method: string): boolean => /\.(create|update|delete|set)$/.test(method);
const timeoutFor = (method: string, t: { read: number; write: number }): number =>
  isWrite(method) || method === 'device.location.get' ? t.write : t.read;

interface Pending {
  resolve: (value: unknown) => void;
  reject: (err: Error) => void;
  timer: NodeJS.Timeout;
  write: boolean;
}

export interface WinHostClientOptions {
  /** Where to connect; null = the host never ran (device_offline). Default: the path in device-host.json. */
  pipePath?: () => string | null;
  connectBackoffMs?: number[];
  readTimeoutMs?: number;
  writeTimeoutMs?: number;
}

export interface WinHostClient {
  call<T = unknown>(method: string, params?: Record<string, unknown>): Promise<T>;
  disconnect(): void;
}

export function createWinHostClient(opts: WinHostClientOptions = {}): WinHostClient {
  const pipePath = opts.pipePath ?? winHostPipePath;
  const backoff = opts.connectBackoffMs ?? CONNECT_BACKOFF_MS;
  const timeouts = { read: opts.readTimeoutMs ?? READ_TIMEOUT_MS, write: opts.writeTimeoutMs ?? WRITE_TIMEOUT_MS };
  let socket: net.Socket | null = null;
  let connecting: Promise<net.Socket> | null = null;
  let buffer = '';
  let nextId = 1;
  const pending = new Map<number, Pending>();

  const failAll = (err: Error): void => {
    for (const [id, p] of pending) {
      clearTimeout(p.timer);
      p.reject(p.write ? new WinHostError('device host connection lost during a write', 'unknown_outcome') : err);
      pending.delete(id);
    }
  };

  const onData = (s: net.Socket, chunk: string): void => {
    buffer += chunk;
    let nl: number;
    while ((nl = buffer.indexOf('\n')) >= 0) {
      const line = buffer.slice(0, nl).trim();
      buffer = buffer.slice(nl + 1);
      if (!line) continue;
      let msg: { id?: unknown; result?: unknown; error?: { code?: string | number; message?: string } };
      try {
        msg = JSON.parse(line);
      } catch {
        continue;
      }
      if (typeof msg.id !== 'number') continue;
      const p = pending.get(msg.id);
      if (!p) continue;
      pending.delete(msg.id);
      clearTimeout(p.timer);
      if (msg.error) p.reject(new WinHostError(msg.error.message ?? 'device host error', msg.error.code));
      else p.resolve(msg.result);
    }
    if (buffer.length > MAX_LINE) s.destroy(); // contract: a line over 1 MB closes the connection
  };

  const connectOnce = (target: string): Promise<net.Socket> =>
    new Promise<net.Socket>((resolve, reject) => {
      const s = net.createConnection(target);
      s.setEncoding('utf8');
      let settled = false;
      const timer = setTimeout(() => {
        s.destroy();
        if (!settled) {
          settled = true;
          reject(new WinHostError('device host connect timed out', 'ETIMEDOUT'));
        }
      }, CONNECT_TIMEOUT_MS);
      s.once('connect', () => {
        clearTimeout(timer);
        settled = true;
        buffer = '';
        socket = s;
        resolve(s);
      });
      s.on('data', (chunk: string) => onData(s, chunk));
      s.on('error', (err) => {
        clearTimeout(timer);
        if (socket === s) socket = null;
        failAll(new WinHostError(err.message, 'device_offline'));
        if (!settled) {
          settled = true;
          reject(err);
        }
      });
      s.on('close', () => {
        if (socket === s) socket = null;
        failAll(new WinHostError('device host connection closed', 'device_offline'));
      });
    });

  const connectWithRetry = async (): Promise<net.Socket> => {
    for (let attempt = 0; attempt <= backoff.length; attempt++) {
      const target = pipePath();
      if (target) {
        try {
          return await connectOnce(target);
        } catch {
          // retry below
        }
      }
      if (attempt < backoff.length) await new Promise((r) => setTimeout(r, backoff[attempt]));
    }
    throw new WinHostError('The Allternit device host on this PC is not running.', 'device_offline');
  };

  const connect = (): Promise<net.Socket> => {
    if (socket && !socket.destroyed) return Promise.resolve(socket);
    if (connecting) return connecting;
    connecting = connectWithRetry().finally(() => {
      connecting = null;
    });
    return connecting;
  };

  return {
    async call<T = unknown>(method: string, params: Record<string, unknown> = {}): Promise<T> {
      const s = await connect();
      const id = nextId++;
      const write = isWrite(method);
      return new Promise<T>((resolve, reject) => {
        const timer = setTimeout(() => {
          pending.delete(id);
          reject(
            write
              ? new WinHostError(`device host write "${method}" timed out; outcome unknown`, 'unknown_outcome')
              : new WinHostError(`device host call "${method}" timed out`, 'ETIMEDOUT'),
          );
        }, timeoutFor(method, timeouts));
        pending.set(id, { resolve: resolve as (v: unknown) => void, reject, timer, write });
        s.write(`${JSON.stringify({ id, method, params })}\n`, (err) => {
          if (err) {
            pending.delete(id);
            clearTimeout(timer);
            reject(write ? new WinHostError(err.message, 'unknown_outcome') : err);
          }
        });
      });
    },
    disconnect(): void {
      socket?.destroy();
      socket = null;
    },
  };
}

let shared: WinHostClient | null = null;

/** One host call over the shared client (Desktop main). */
export function winHostCall<T = unknown>(method: string, params: Record<string, unknown> = {}): Promise<T> {
  shared ??= createWinHostClient();
  return shared.call<T>(method, params);
}

/** Drops the shared connection (host restart). */
export function winHostDisconnect(): void {
  shared?.disconnect();
}
