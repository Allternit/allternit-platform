import { EventEmitter } from 'node:events';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

class FakeProc extends EventEmitter {
  stdout = new EventEmitter();
  stderr = new EventEmitter();
  signals: string[] = [];
  /** Like a hung mesh-node: only SIGKILL ends it. */
  kill(signal: string) {
    this.signals.push(signal);
    if (signal === 'SIGKILL') this.emit('exit', null);
    return true;
  }
  ready(port: number) {
    this.stdout.emit('data', Buffer.from(`MESH_READY ip=100.64.0.1\nPROXY_READY port=${port}\n`));
  }
}

const { procs } = vi.hoisted(() => ({ procs: [] as unknown[] }));
const spawned = procs as FakeProc[];

vi.mock('electron', () => ({
  app: { isPackaged: false, getPath: () => '/tmp/allternit-mesh-test', getAppPath: () => '/tmp' },
  ipcMain: { handle: vi.fn() },
}));
vi.mock('electron-log', () => ({ default: { info: vi.fn(), warn: vi.fn(), error: vi.fn(), debug: vi.fn() } }));
vi.mock('./auth-manager.js', () => ({ authManager: { getSession: async () => ({ accessToken: 't' }) } }));
vi.mock('./config.js', () => ({ URLS: { CLOUD_API: 'https://cloud.test' } }));
vi.mock('./process-lifeline.js', () => ({
  spawnSidecar: () => {
    const proc = new FakeProc();
    procs.push(proc);
    return proc;
  },
}));

import { meshManager } from './mesh-manager.js';

const TARGET = '100.64.0.17:8200';
const settle = () => vi.advanceTimersByTimeAsync(0);

describe('mesh-manager sidecar lifetime', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.stubEnv('ALLTERNIT_MESH_NODE_BIN', process.execPath);
    vi.stubGlobal('fetch', async () => new Response(JSON.stringify({ controlUrl: 'https://c', authKey: 'k' })));
    spawned.length = 0;
  });
  afterEach(async () => {
    await meshManager.stop();
    await vi.advanceTimersByTimeAsync(5_000);
    vi.useRealTimers();
    vi.unstubAllGlobals();
    vi.unstubAllEnvs();
  });

  it('callers that arrive together share one sidecar, and a replace leaves none behind', async () => {
    const both = Promise.all([meshManager.loopbackFor(TARGET), meshManager.proxyFor(`http://${TARGET}`)]);
    await settle();
    expect(spawned).toHaveLength(1);
    spawned[0].ready(5001);
    expect(await both).toEqual(['127.0.0.1:5001', 'http://127.0.0.1:5001/']);

    expect(meshManager.restartProxy(TARGET)).toBe(true);
    expect(spawned[0].signals).toEqual(['SIGKILL']);
    const next = meshManager.loopbackFor(TARGET);
    await settle();
    expect(spawned).toHaveLength(2);
    spawned[1].ready(5002);
    expect(await next).toBe('127.0.0.1:5002');
  });

  it('kills a sidecar that never becomes ready, even though it ignores SIGTERM', async () => {
    const result = meshManager.loopbackFor(TARGET).catch((e: Error) => e.message);
    await vi.advanceTimersByTimeAsync(60_000);
    expect(await result).toMatch(/did not report PROXY_READY/);
    expect(spawned[0].signals).toContain('SIGKILL');
  });

  it('stop() ends a sidecar that is still starting', async () => {
    const result = meshManager.loopbackFor(TARGET).catch((e: Error) => e.message);
    await settle();
    await meshManager.stop();
    await vi.advanceTimersByTimeAsync(3_000);
    expect(spawned[0].signals).toEqual(['SIGTERM', 'SIGKILL']);
    expect(await result).toMatch(/exited/);
  });
});
