import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { afterEach, describe, expect, it } from 'vitest';
import { DeviceTools, type MacHoldApi } from './device-tools.js';
import { createWinHostClient, WinHostError, type WinHostClient } from './win-host-client.js';

const SERIAL = 'win:7d1e2c3b-0000-4000-8000-000000000001';

/** A stand-in for native/device-win on the other end of the pipe (the edge), speaking the contract's JSON lines. */
function fakeHost(answer: (req: { id: unknown; method: string; params: Record<string, unknown> }) => { result?: unknown; error?: { code: string; message: string }; delayMs?: number }) {
  const where = process.platform === 'win32' ? `\\\\.\\pipe\\allternit-device-test-${process.pid}-${Date.now()}` : path.join(os.tmpdir(), `allternit-wh-${process.pid}-${Date.now()}.sock`);
  const seen: Array<{ id: unknown; method: string; params: Record<string, unknown> }> = [];
  const server = net.createServer((s) => {
    let buf = '';
    s.setEncoding('utf8');
    s.on('data', (chunk: string) => {
      buf += chunk;
      let nl: number;
      while ((nl = buf.indexOf('\n')) >= 0) {
        const req = JSON.parse(buf.slice(0, nl));
        buf = buf.slice(nl + 1);
        seen.push(req);
        const { delayMs = 0, ...reply } = answer(req);
        setTimeout(() => s.write(`${JSON.stringify({ id: req.id, ...reply })}\n`), delayMs);
      }
    });
  });
  return {
    where,
    seen,
    listen: () => new Promise<void>((r) => server.listen(where, () => r())),
    close: () =>
      new Promise<void>((r) => {
        server.close(() => r());
        if (process.platform !== 'win32') fs.rmSync(where, { force: true });
      }),
  };
}

const describeReply = {
  ok: true,
  route: 'official',
  verified: true,
  version: 1,
  detail: {
    device: 'windows',
    platform: 'windows',
    serial: SERIAL,
    access: { calendar: true, contacts: false, location: true },
    capabilities: { calendar: { methods: ['device.calendar.list', 'device.calendar.create', 'device.calendar.delete'], available: true } },
  },
};

let host: ReturnType<typeof fakeHost> | null = null;
let client: WinHostClient | null = null;
afterEach(async () => {
  client?.disconnect();
  await host?.close();
  host = null;
  client = null;
});

describe('win-host-client envelope', () => {
  it('sends {id, method, params} lines and matches replies that come back out of order; host errors keep their code', async () => {
    host = fakeHost((req) =>
      req.method === 'device.calendar.list'
        ? { result: { events: [{ id: 'e1' }] }, delayMs: 60 }
        : req.method === 'device.contacts.search'
          ? { error: { code: 'device_access_off', message: 'contacts is off' } }
          : { result: describeReply },
    );
    await host.listen();
    client = createWinHostClient({ pipePath: () => host!.where, connectBackoffMs: [] });

    const slow = client.call('device.calendar.list', { from: 'a', to: 'b', principal: 'runtime:desktop' });
    const fast = client.call('device.describe');
    expect(await fast).toEqual(describeReply);
    expect(await slow).toEqual({ events: [{ id: 'e1' }] });
    const err = (await client.call('device.contacts.search', { query: 'x' }).catch((e: unknown) => e)) as WinHostError;
    expect(err).toBeInstanceOf(WinHostError);
    expect(err.code).toBe('device_access_off');

    expect(host.seen.map((r) => r.method)).toEqual(['device.calendar.list', 'device.describe', 'device.contacts.search']);
    for (const r of host.seen) expect(typeof r.id).toBe('number');
    expect(new Set(host.seen.map((r) => r.id)).size).toBe(3);
    expect(host.seen[0].params).toEqual({ from: 'a', to: 'b', principal: 'runtime:desktop' });
    expect(host.seen[1].params).toEqual({});
  });

  it('answers device_offline when the host never ran (no pipe in its state file)', async () => {
    client = createWinHostClient({ pipePath: () => null, connectBackoffMs: [] });
    const err = await client.call('device.describe').catch((e) => e);
    expect(err).toMatchObject({ code: 'device_offline' });
  });
});

describe('device.* tools with this PC', () => {
  it('lists the PC, sends reads to its host with the Desktop principal, turns writes into holds and refuses reminders', async () => {
    host = fakeHost((req) => (req.method === 'device.describe' ? { result: describeReply } : { result: { events: [{ id: 'w1', title: 'On the PC' }] } }));
    await host.listen();
    client = createWinHostClient({ pipePath: () => host!.where, connectBackoffMs: [] });
    const created: Array<Record<string, unknown>> = [];
    const holds: MacHoldApi = {
      create: async (body) => {
        created.push(body);
        return { holdId: 'h1', inboxId: 'i1', payloadHash: 'x', expiresAt: '2026-12-13T12:30:00.000Z' };
      },
      state: async () => 'denied',
      claim: async () => ({ error: 'gone', message: 'gone' }),
      report: async () => true,
    };
    const tools = new DeviceTools({ mac: () => null, win: () => client, holds: () => holds, apps: () => null, phoneCall: async () => ({ ok: false, error: 'unknown_tool', message: '' }), sleep: async () => {} });

    expect(await tools.call('device.list', {})).toEqual({
      ok: true,
      devices: [{ serial: SERIAL, platform: 'windows', name: 'This PC', online: true, access: describeReply.detail.access, capabilities: describeReply.detail.capabilities }],
    });
    // One online device that can list events: no `device` needed.
    expect(await tools.call('device.calendar.list', { from: '2026-12-13T00:00:00Z', to: '2026-12-14T00:00:00Z' })).toEqual({ ok: true, events: [{ id: 'w1', title: 'On the PC' }] });
    expect(host.seen.find((r) => r.method === 'device.calendar.list')?.params).toMatchObject({ principal: 'runtime:desktop' });

    const before = host.seen.length;
    const held = await tools.call('device.calendar.create', { device: SERIAL, title: 'Dinner', start: '2026-12-13T19:00:00Z' });
    expect(held).toMatchObject({ ok: true, held: true, holdId: 'h1' });
    expect(created[0]).toMatchObject({ deviceSerial: SERIAL, deviceName: 'This PC', method: 'device.calendar.create' });
    await Promise.all(tools.waiters);
    expect(host.seen.slice(before).some((r) => r.method === 'device.calendar.create')).toBe(false);

    expect(await tools.call('device.reminders.list', { device: SERIAL })).toMatchObject({ ok: false, error: 'not_supported' });
    expect(await tools.call('device.location.get', { device: 'win:someone-else' })).toMatchObject({ ok: false, error: 'device_offline' });
  });
});
