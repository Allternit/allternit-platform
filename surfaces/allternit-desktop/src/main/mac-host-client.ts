/**
 * Client for the native Mac host (native/mac-host): newline-delimited JSON
 * over a Unix socket (contract section 2). Request {id, method, params};
 * reply {id, result} or {id, error:{code,message}}.
 *
 * Rules: App Group socket first, then the spike path; 5 s reads, 20 s writes
 * and device.location.get; a connect is retried 3 times (250 ms, 1 s, 3 s)
 * then fails `device_offline`; calls in flight when the socket closes are
 * rejected and a write is never resent; a write that timed out (or lost its
 * connection) fails `unknown_outcome`.
 */
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';

export const MAC_HOST_SOCKET = path.join(os.homedir(), 'Library', 'Application Support', 'Allternit', 'native-host.sock');
const SOCKET_NAME = 'native-host.sock';
/** Apple Developer Team ID that signs Allternit Desktop and the host. */
const ALLTERNIT_TEAM_ID = 'MQ85968PQP';
const CONNECT_TIMEOUT_MS = 5000;
const READ_TIMEOUT_MS = 5000;
const WRITE_TIMEOUT_MS = 20000;
const CONNECT_BACKOFF_MS = [250, 1000, 3000];

export type MacCapability = 'calendar' | 'reminders' | 'contacts' | 'location';

/** Socket paths to try, in order: App Group container (id still unverified, so scan), then the spike path. */
export function macHostSocketCandidates(): string[] {
  const out: string[] = [];
  const groups = path.join(os.homedir(), 'Library', 'Group Containers');
  try {
    for (const name of fs.readdirSync(groups)) {
      // Only our own team-prefixed group: macOS keeps other developers' apps out of it,
      // so no other app can plant a socket there and pose as the host.
      if (!name.startsWith(`${ALLTERNIT_TEAM_ID}.`)) continue;
      const p = path.join(groups, name, SOCKET_NAME);
      if (fs.existsSync(p)) out.push(p);
    }
  } catch {
    // no Group Containers folder: fall through to the spike path
  }
  out.push(MAC_HOST_SOCKET);
  return out;
}

/** Writes and location get the long timeout; writes are never resent. */
function isWrite(method: string): boolean {
  return /\.(create|update|delete|set)$/.test(method);
}
function timeoutFor(method: string): number {
  return isWrite(method) || method === 'device.location.get' ? WRITE_TIMEOUT_MS : READ_TIMEOUT_MS;
}


export class MacHostError extends Error {
  constructor(
    message: string,
    readonly code?: string | number,
  ) {
    super(message);
    this.name = 'MacHostError';
  }
}

interface Pending {
  resolve: (value: unknown) => void;
  reject: (err: Error) => void;
  timer: NodeJS.Timeout;
  write: boolean;
}

let socket: net.Socket | null = null;
let connecting: Promise<net.Socket> | null = null;
let buffer = '';
let nextId = 1;
const pending = new Map<number, Pending>();

function failAll(err: Error): void {
  for (const [id, p] of pending) {
    clearTimeout(p.timer);
    // A write may have reached the host before the drop: its outcome is unknown.
    p.reject(p.write ? new MacHostError('mac host connection lost during a write', 'unknown_outcome') : err);
    pending.delete(id);
  }
}

function onData(chunk: string): void {
  buffer += chunk;
  let nl: number;
  while ((nl = buffer.indexOf('\n')) >= 0) {
    const line = buffer.slice(0, nl).trim();
    buffer = buffer.slice(nl + 1);
    if (!line) continue;
    let msg: { id?: number; result?: unknown; error?: { code?: string | number; message?: string } };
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
    if (msg.error) p.reject(new MacHostError(msg.error.message ?? 'mac host error', msg.error.code));
    else p.resolve(msg.result);
  }
}

function connectOnce(socketPath: string): Promise<net.Socket> {
  return new Promise<net.Socket>((resolve, reject) => {
    const s = net.createConnection(socketPath);
    s.setEncoding('utf8');
    let settled = false;
    const timer = setTimeout(() => {
      s.destroy();
      if (!settled) {
        settled = true;
        reject(new MacHostError('mac host connect timed out', 'ETIMEDOUT'));
      }
    }, CONNECT_TIMEOUT_MS);
    s.once('connect', () => {
      clearTimeout(timer);
      settled = true;
      buffer = '';
      socket = s;
      resolve(s);
    });
    s.on('data', onData);
    s.on('error', (err) => {
      clearTimeout(timer);
      if (socket === s) socket = null;
      failAll(new MacHostError(err.message, 'device_offline'));
      if (!settled) {
        settled = true;
        reject(err);
      }
    });
    s.on('close', () => {
      if (socket === s) socket = null;
      failAll(new MacHostError('mac host connection closed', 'device_offline'));
    });
  });
}

async function connectWithRetry(): Promise<net.Socket> {
  for (let attempt = 0; attempt <= CONNECT_BACKOFF_MS.length; attempt++) {
    for (const candidate of macHostSocketCandidates()) {
      try {
        return await connectOnce(candidate);
      } catch {
        // try the next path
      }
    }
    if (attempt < CONNECT_BACKOFF_MS.length) await new Promise((r) => setTimeout(r, CONNECT_BACKOFF_MS[attempt]));
  }
  throw new MacHostError('The Mac host is not running.', 'device_offline');
}

function connect(): Promise<net.Socket> {
  if (socket && !socket.destroyed) return Promise.resolve(socket);
  if (connecting) return connecting;
  connecting = connectWithRetry().finally(() => {
    connecting = null;
  });
  return connecting;
}

/** Calls one host method (timeouts per contract section 2); a write is sent once and never resent. */
export async function macHostCall<T = unknown>(method: string, params: Record<string, unknown> = {}): Promise<T> {
  const s = await connect();
  const id = nextId++;
  const write = isWrite(method);
  return new Promise<T>((resolve, reject) => {
    const timer = setTimeout(() => {
      pending.delete(id);
      reject(
        write
          ? new MacHostError(`mac host write "${method}" timed out; outcome unknown`, 'unknown_outcome')
          : new MacHostError(`mac host call "${method}" timed out`, 'ETIMEDOUT'),
      );
    }, timeoutFor(method));
    pending.set(id, { resolve: resolve as (v: unknown) => void, reject, timer, write });
    s.write(`${JSON.stringify({ id, method, params })}\n`, (err) => {
      if (err) {
        pending.delete(id);
        clearTimeout(timer);
        reject(write ? new MacHostError(err.message, 'unknown_outcome') : err);
      }
    });
  });
}

/** Turns one "This Mac" switch on or off in the host (the host owns the state). */
export function setAccess(capability: MacCapability, enabled: boolean): Promise<unknown> {
  return macHostCall('device.access.set', { capability, enabled });
}

/** Drops the connection (tests, host restart). */
export function macHostDisconnect(): void {
  socket?.destroy();
  socket = null;
}
