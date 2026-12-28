import { EventEmitter } from 'node:events';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

class FakeProc extends EventEmitter {
  stdout = new EventEmitter();
  stderr = new EventEmitter();
  signals: string[] = [];
  args: string[] = [];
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

const { procs, account } = vi.hoisted(() => ({ procs: [] as unknown[], account: { userId: 'user_A' } }));
const spawned = procs as FakeProc[];

vi.mock('electron', () => ({
  app: { isPackaged: false, getPath: () => '/tmp/allternit-mesh-test', getAppPath: () => '/tmp' },
  ipcMain: { handle: vi.fn() },
}));
vi.mock('electron-log', () => ({ default: { info: vi.fn(), warn: vi.fn(), error: vi.fn(), debug: vi.fn() } }));
vi.mock('./auth-manager.js', () => ({
  authManager: {
    getSession: async () => ({ accessToken: 't' }),
    getSessionSnapshot: () => ({ accessToken: 't', userId: account.userId }),
  },
}));
vi.mock('./config.js', () => ({ URLS: { CLOUD_API: 'https://cloud.test' } }));
vi.mock('./process-lifeline.js', () => ({
  spawnSidecar: (_binary: string, args: string[]) => {
    const proc = new FakeProc();
    proc.args = args;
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

describe('screen node', () => {
  /** A run waits for the one before it, so give the chain a few turns. */
  const flush = async () => { for (let i = 0; i < 5; i++) await settle(); };
  const alive = () => spawned.filter((proc) => !proc.signals.includes('SIGKILL'));
  const joined = (proc: FakeProc, ip: string) => proc.stdout.emit('data', Buffer.from(`MESH_READY ip=${ip}\n`));

  beforeEach(async () => {
    vi.useFakeTimers();
    vi.stubEnv('ALLTERNIT_MESH_NODE_BIN', process.execPath);
    vi.stubGlobal('fetch', async () => new Response(JSON.stringify({ controlUrl: 'https://c', authKey: 'k' })));
    account.userId = 'user_A';
    await meshManager.start(); // after an earlier stop(), only start() lets the screen node run again
    spawned.length = 0;
  });
  afterEach(async () => {
    meshManager.setScreenForward(null);
    await meshManager.stop();
    await vi.advanceTimersByTimeAsync(5_000);
    vi.useRealTimers();
    vi.unstubAllGlobals();
    vi.unstubAllEnvs();
  });

  it('switched off while joining: the process is killed and none comes back', async () => {
    meshManager.setScreenForward(20_001);
    await flush();
    expect(spawned).toHaveLength(1);
    meshManager.setScreenForward(null);
    await vi.advanceTimersByTimeAsync(10 * 60_000);
    expect(spawned).toHaveLength(1);
    expect(alive()).toHaveLength(0);
    expect(meshManager.getScreenAddress()).toBeNull();
  });

  it('off and on again while joining ends with one live process', async () => {
    meshManager.setScreenForward(20_001);
    await flush();
    meshManager.setScreenForward(null);
    meshManager.setScreenForward(20_001);
    meshManager.setScreenForward(null);
    meshManager.setScreenForward(20_001);
    await flush();
    expect(alive()).toHaveLength(1);
    joined(alive()[0], '100.64.0.9');
    await flush();
    expect(meshManager.getScreenAddress()).toEqual({ host: '100.64.0.9', port: 8478 });
  });

  it('stop() during the join kills it even when start() follows at once', async () => {
    meshManager.setScreenForward(20_001);
    await flush();
    const first = spawned[0];
    const stopped = meshManager.stop();
    await Promise.all([stopped, meshManager.start()]);
    await flush();
    expect(first.signals).toEqual(['SIGKILL']);
    expect(alive()).toHaveLength(1);
  });

  it('another account gets its own node; the old one is never reported', async () => {
    meshManager.setScreenForward(20_001);
    await flush();
    joined(spawned[0], '100.64.0.9');
    await flush();
    account.userId = 'user_B';
    expect(meshManager.getScreenAddress()).toBeNull();
    await flush();
    expect(spawned[0].signals).toEqual(['SIGKILL']);
    expect(alive()).toHaveLength(1);
    const folder = (proc: FakeProc) => proc.args[proc.args.indexOf('--data-dir') + 1];
    expect(folder(alive()[0])).not.toBe(folder(spawned[0]));
  });
});
