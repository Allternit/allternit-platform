/**
 * AllternitOS authority socket client (PLAN-2026-12-19 D8, step 126). OS host only.
 *
 * The in-image authority (os/authority, uid 900) serves device accounts on
 * /run/allternit/authority.sock with the framed protocol (os contracts
 * section 2.0): a 4-byte big-endian length, then one JSON envelope
 * `{v:1, id, call, caller, body}`; the reply is `{v, id, ok, body?, error?}`.
 * Only SO_PEERCRED uid 903 (this Desktop) may make account calls.
 * Schema: spec/Contracts/os/v1/schemas/device-account.schema.json.
 *
 * The passcode only ever travels in a request body over this socket. Nothing
 * here logs a request body.
 */
import * as net from 'net';

export const AUTHORITY_SOCKET_PATH = '/run/allternit/authority.sock';
/** The authority refuses frames over 1 MiB (`frame_too_large`). */
export const MAX_FRAME_BYTES = 1024 * 1024;
const DEFAULT_TIMEOUT_MS = 10_000;

export type DeviceAccountCall = 'account.list' | 'account.create' | 'account.verify';

export interface AuthorityEnvelope {
  v: number;
  id: string;
  ok: boolean;
  body?: Record<string, unknown>;
  error?: { code?: string; message?: string };
}

/** One frame: 4-byte big-endian length + UTF-8 JSON. */
export function encodeFrame(value: unknown): Buffer {
  const json = Buffer.from(JSON.stringify(value), 'utf8');
  if (json.length > MAX_FRAME_BYTES) throw new Error(`authority frame too large (${json.length} bytes)`);
  const head = Buffer.alloc(4);
  head.writeUInt32BE(json.length, 0);
  return Buffer.concat([head, json]);
}

/**
 * Incremental frame reader. `push` chunks as they arrive; it returns every
 * complete frame decoded so far. Throws on a frame over MAX_FRAME_BYTES or
 * one that is not JSON.
 */
export class FrameDecoder {
  private buf: Buffer = Buffer.alloc(0);

  push(chunk: Buffer): unknown[] {
    this.buf = this.buf.length === 0 ? chunk : Buffer.concat([this.buf, chunk]);
    const out: unknown[] = [];
    while (this.buf.length >= 4) {
      const len = this.buf.readUInt32BE(0);
      if (len > MAX_FRAME_BYTES) throw new Error(`authority frame too large (${len} bytes)`);
      if (this.buf.length < 4 + len) break;
      const json = this.buf.subarray(4, 4 + len).toString('utf8');
      this.buf = this.buf.subarray(4 + len);
      out.push(JSON.parse(json));
    }
    return out;
  }
}

export class AuthorityError extends Error {
  constructor(readonly code: string, message: string) {
    super(message);
    this.name = 'AuthorityError';
  }
}

export interface AuthorityClient {
  call(call: DeviceAccountCall, body: Record<string, unknown>): Promise<Record<string, unknown>>;
}

let nextId = 0;

/**
 * One request per connection (the authority serves many, but account calls are
 * rare and a fresh connection keeps a dead authority from wedging a queue).
 * Resolves with the ok:true `body`; rejects with AuthorityError on ok:false,
 * a timeout, or a socket error (code `kernel_unavailable`).
 */
export function createAuthorityClient(opts: { socketPath?: string; timeoutMs?: number } = {}): AuthorityClient {
  const socketPath = opts.socketPath ?? AUTHORITY_SOCKET_PATH;
  const timeoutMs = opts.timeoutMs ?? DEFAULT_TIMEOUT_MS;
  return {
    call: (call, body) => new Promise((resolve, reject) => {
      const id = `desktop-${process.pid}-${++nextId}`;
      // The transport sets the real caller from SO_PEERCRED; the envelope still names one.
      const frame = encodeFrame({ v: 1, id, call, caller: { kind: 'service', principal: 'desktop' }, body });
      const decoder = new FrameDecoder();
      const socket = net.createConnection(socketPath);
      let settled = false;
      const finish = (fn: () => void) => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        socket.destroy();
        fn();
      };
      const timer = setTimeout(
        () => finish(() => reject(new AuthorityError('kernel_unavailable', `authority did not answer ${call} in ${timeoutMs} ms`))),
        timeoutMs,
      );
      socket.on('connect', () => socket.write(frame));
      socket.on('data', (chunk: Buffer) => {
        let frames: unknown[];
        try {
          frames = decoder.push(chunk);
        } catch (error) {
          finish(() => reject(new AuthorityError('bad_response', (error as Error).message)));
          return;
        }
        for (const raw of frames) {
          const env = raw as AuthorityEnvelope;
          if (!env || typeof env !== 'object' || (env.id !== id && env.id !== '')) continue;
          if (env.ok === true && env.body && typeof env.body === 'object') {
            finish(() => resolve(env.body as Record<string, unknown>));
          } else {
            const code = env.error?.code ?? 'kernel_unavailable';
            finish(() => reject(new AuthorityError(code, env.error?.message ?? `authority refused ${call}`)));
          }
          return;
        }
      });
      socket.on('error', (error) => finish(() => reject(new AuthorityError('kernel_unavailable', `authority socket: ${error.message}`))));
      socket.on('close', () => finish(() => reject(new AuthorityError('kernel_unavailable', 'authority closed the connection'))));
    }),
  };
}
