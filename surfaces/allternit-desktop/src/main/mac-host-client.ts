/**
 * Client for the native Mac host (native/mac-host): newline-delimited JSON
 * over a Unix socket. Request {id, method, params}; reply {id, result} or
 * {id, error:{code,message}}. Reconnects on the next call after a drop.
 * Lifecycle (launching the host) is wired in a later step.
 */
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';

export const MAC_HOST_SOCKET = path.join(os.homedir(), 'Library', 'Application Support', 'Allternit', 'native-host.sock');
const CALL_TIMEOUT_MS = 5000;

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
}

let socket: net.Socket | null = null;
let connecting: Promise<net.Socket> | null = null;
let buffer = '';
let nextId = 1;
const pending = new Map<number, Pending>();

function failAll(err: Error): void {
  for (const [id, p] of pending) {
    clearTimeout(p.timer);
    p.reject(err);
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

function connect(): Promise<net.Socket> {
  if (socket && !socket.destroyed) return Promise.resolve(socket);
  if (connecting) return connecting;
  connecting = new Promise<net.Socket>((resolve, reject) => {
    const s = net.createConnection(MAC_HOST_SOCKET);
    s.setEncoding('utf8');
    const timer = setTimeout(() => {
      s.destroy();
      reject(new MacHostError('mac host connect timed out', 'ETIMEDOUT'));
    }, CALL_TIMEOUT_MS);
    s.once('connect', () => {
      clearTimeout(timer);
      buffer = '';
      socket = s;
      resolve(s);
    });
    s.on('data', onData);
    s.on('error', (err) => {
      clearTimeout(timer);
      if (socket === s) socket = null;
      failAll(err);
      reject(err);
    });
    s.on('close', () => {
      if (socket === s) socket = null;
      failAll(new MacHostError('mac host connection closed', 'ECONNRESET'));
    });
  }).finally(() => {
    connecting = null;
  });
  return connecting;
}

/** Calls one host method; rejects on a host error, a closed socket, or after 5 s. */
export async function macHostCall<T = unknown>(method: string, params: Record<string, unknown> = {}): Promise<T> {
  const s = await connect();
  const id = nextId++;
  return new Promise<T>((resolve, reject) => {
    const timer = setTimeout(() => {
      pending.delete(id);
      reject(new MacHostError(`mac host call "${method}" timed out`, 'ETIMEDOUT'));
    }, CALL_TIMEOUT_MS);
    pending.set(id, { resolve: resolve as (v: unknown) => void, reject, timer });
    s.write(`${JSON.stringify({ id, method, params })}\n`, (err) => {
      if (err) {
        pending.delete(id);
        clearTimeout(timer);
        reject(err);
      }
    });
  });
}

/** Drops the connection (tests, host restart). */
export function macHostDisconnect(): void {
  socket?.destroy();
  socket = null;
}
