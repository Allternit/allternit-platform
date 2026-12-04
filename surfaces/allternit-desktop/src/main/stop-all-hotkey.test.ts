import * as fs from 'node:fs';
import * as net from 'node:net';
import * as os from 'node:os';
import * as path from 'node:path';
import { afterEach, describe, expect, it, vi } from 'vitest';

import type { DriverControl } from './computer-use-driver-manager.js';
import { driverCall } from './driver-rpc.js';
import { createStopAllHotkey, STOP_ALL_RETRY_EVERY_MS } from './stop-all-hotkey.js';

// The edges are faked: the driver process (a line JSON-RPC socket answering
// `halt` as allternit_driver/server.py does), the network (fetch) and the
// clock. The hotkey module and the driver RPC client are the real ones.

const cleanups: Array<() => Promise<void> | void> = [];
afterEach(async () => {
  vi.useRealTimers();
  for (const c of cleanups.splice(0)) await c();
});

async function fakeDriver(events: string[]): Promise<string> {
  const server = net.createServer((socket) => {
    let buffer = '';
    socket.setEncoding('utf8');
    socket.on('data', (chunk: string) => {
      buffer += chunk;
      const i = buffer.indexOf('\n');
      if (i === -1) return;
      const req = JSON.parse(buffer.slice(0, i));
      buffer = buffer.slice(i + 1);
      events.push(`driver:${req.method}`);
      const control: DriverControl = { state: 'halted', halt: { reason: req.params.reason, since: 1 }, person: null };
      socket.write(`${JSON.stringify({ jsonrpc: '2.0', id: req.id, result: control })}\n`);
    });
  });
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'stopall-'));
  const sock = path.join(dir, 'd.sock');
  await new Promise<void>((r) => server.listen(sock, r));
  cleanups.push(() => new Promise<void>((r) => server.close(() => r())), () => fs.rmSync(dir, { recursive: true, force: true }));
  return `unix:${sock}`;
}

describe('Stop all hotkey', () => {
  it('halts the driver first with the API down, then sends the queued Stop all once the API is back', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'Date'] });
    const events: string[] = [];
    const endpoint = await fakeDriver(events);
    const notices: string[] = [];
    let apiUp = false;
    const bodies: unknown[] = [];
    const fakeFetch = async (url: string, init: RequestInit) => {
      events.push(`api:${new URL(url).pathname}`);
      if (!apiUp) throw new TypeError('fetch failed: connect ECONNREFUSED 127.0.0.1:8013');
      bodies.push(JSON.parse(String(init?.body)));
      return new Response(JSON.stringify({ stopped: 2, run_ids: ['r1', 'r2'], epoch: 7 }), { status: 200 });
    };
    const key: { press?: () => void } = {};

    const hotkey = createStopAllHotkey({
      platform: 'darwin',
      register: (_accel, press) => { key.press = press; return true; },
      unregister: () => {},
      haltDriver: async (reason) => ({ result: 'halted', control: await driverCall<DriverControl>({ endpoint, token: null }, 'halt', { reason }) }),
      resumeDriver: async () => null,
      fetch: fakeFetch,
      apiBase: () => 'http://127.0.0.1:8013',
      authHeaders: () => ({}),
      notify: (_title, body) => notices.push(body),
      onStatus: () => {},
      log: { info: () => {}, warn: () => {} },
    });
    expect(hotkey.start()).toMatchObject({ accelerator: 'Control+Alt+Command+.', active: 'Control+Alt+Command+.', reason: 'ok' });

    // Press the key with allternit-api down.
    key.press?.();
    const outcome = await hotkey.stopAll(); // Shares the press's run.
    expect(outcome).toEqual({ api: 'queued', driver: 'halted' });
    expect(events).toEqual(['driver:halt', 'api:/api/v1/computer-agents/stop-all']);
    expect(notices).toEqual(["Stopped this Mac's agent. Couldn't reach Allternit; will retry."]);
    expect(hotkey.status()).toMatchObject({ retrying: true, localDriver: 'halted' });

    // Still down at the first retry: nothing new to say.
    await vi.advanceTimersByTimeAsync(STOP_ALL_RETRY_EVERY_MS);
    expect(notices).toHaveLength(1);
    expect(hotkey.status().retrying).toBe(true);

    // The API comes back; the next retry reaches it.
    apiUp = true;
    await vi.advanceTimersByTimeAsync(STOP_ALL_RETRY_EVERY_MS);
    expect(bodies).toEqual([{ reason: 'Stop all hotkey', source: 'hotkey' }]);
    expect(notices.at(-1)).toBe('Stopped 2 agents');
    expect(hotkey.status().retrying).toBe(false);
    // The driver was halted once, before any API call; retries never wait on it.
    expect(events.filter((e) => e === 'driver:halt')).toHaveLength(1);
    expect(events[0]).toBe('driver:halt');

    // No more retries after it got through.
    await vi.advanceTimersByTimeAsync(STOP_ALL_RETRY_EVERY_MS * 3);
    expect(bodies).toHaveLength(1);
    hotkey.stop();
  });
});
