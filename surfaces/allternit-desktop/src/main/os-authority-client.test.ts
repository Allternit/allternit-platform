import * as fs from 'node:fs';
import * as net from 'node:net';
import * as os from 'node:os';
import * as path from 'node:path';
import { afterEach, describe, expect, it } from 'vitest';
import { AuthorityError, createAuthorityClient, encodeFrame, FrameDecoder, MAX_FRAME_BYTES } from './os-authority-client.js';

describe('authority framing', () => {
  it('round-trips frames split at any byte and several in one chunk', () => {
    const a = { v: 1, id: 'x', ok: true, body: { decision: 'ALLOW', accounts: [] } };
    const b = { v: 1, id: 'y', ok: false, error: { code: 'bad_request', message: 'no' } };
    const wire = Buffer.concat([encodeFrame(a), encodeFrame(b)]);
    expect(wire.readUInt32BE(0)).toBe(Buffer.byteLength(JSON.stringify(a)));
    for (let cut = 0; cut <= wire.length; cut++) {
      const d = new FrameDecoder();
      const got = [...d.push(wire.subarray(0, cut)), ...d.push(wire.subarray(cut))];
      expect(got).toEqual([a, b]);
    }
  });

  it('refuses a frame over 1 MiB in both directions', () => {
    expect(() => encodeFrame({ pad: 'x'.repeat(MAX_FRAME_BYTES) })).toThrow(/too large/);
    const head = Buffer.alloc(4);
    head.writeUInt32BE(MAX_FRAME_BYTES + 1, 0);
    expect(() => new FrameDecoder().push(head)).toThrow(/too large/);
  });
});

describe('authority socket client', () => {
  let dir: string;
  let server: net.Server | null = null;
  afterEach(async () => {
    await new Promise<void>((r) => (server ? server.close(() => r()) : r()));
    server = null;
    if (dir) fs.rmSync(dir, { recursive: true, force: true });
  });

  /** A real unix socket speaking the framed protocol; `answer` builds the reply envelope. */
  async function serve(answer: (req: Record<string, unknown>) => unknown): Promise<{ sock: string; seen: Record<string, unknown>[] }> {
    dir = fs.mkdtempSync(path.join(os.tmpdir(), 'oa-'));
    const sock = path.join(dir, 's');
    const seen: Record<string, unknown>[] = [];
    server = net.createServer((c) => {
      const d = new FrameDecoder();
      c.on('data', (chunk: Buffer) => {
        for (const req of d.push(chunk) as Record<string, unknown>[]) {
          seen.push(req);
          const reply = answer(req);
          if (reply !== undefined) c.write(encodeFrame(reply));
        }
      });
    });
    await new Promise<void>((r) => server!.listen(sock, () => r()));
    return { sock, seen };
  }

  it('sends the contract envelope and resolves the ok body', async () => {
    const { sock, seen } = await serve((req) => ({ v: 1, id: req.id, ok: true, body: { decision: 'ALLOW', accounts: [] } }));
    const body = await createAuthorityClient({ socketPath: sock }).call('account.list', {});
    expect(body).toEqual({ decision: 'ALLOW', accounts: [] });
    expect(seen[0]).toMatchObject({ v: 1, call: 'account.list', caller: { kind: 'service', principal: 'desktop' }, body: {} });
  });

  it('rejects an ok:false frame with its error code', async () => {
    const { sock } = await serve((req) => ({ v: 1, id: req.id, ok: false, error: { code: 'kernel_unavailable', message: 'device accounts are off' } }));
    const err = await createAuthorityClient({ socketPath: sock }).call('account.verify', { account_id: 'acct_0123456789abcdef', passcode: 'abcd' }).catch((e) => e);
    expect(err).toBeInstanceOf(AuthorityError);
    expect(err.code).toBe('kernel_unavailable');
  });

  it('fails closed on no socket and on silence', async () => {
    const missing = await createAuthorityClient({ socketPath: '/nonexistent/authority.sock' }).call('account.list', {}).catch((e) => e);
    expect(missing.code).toBe('kernel_unavailable');
    const { sock } = await serve(() => undefined);
    const silent = await createAuthorityClient({ socketPath: sock, timeoutMs: 50 }).call('account.list', {}).catch((e) => e);
    expect(silent.code).toBe('kernel_unavailable');
  });
});
