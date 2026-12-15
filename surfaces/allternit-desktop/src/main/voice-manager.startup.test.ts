import { EventEmitter } from 'node:events';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const sidecar = vi.hoisted(() => ({ spawn: vi.fn() }));
vi.mock('electron', () => ({
  app: { isPackaged: false, getPath: () => '/tmp/allternit-voice-test', getAppPath: () => '/tmp' },
  BrowserWindow: { getAllWindows: () => [] },
  ipcMain: { handle: vi.fn() },
}));
vi.mock('electron-log', () => ({ default: { info: vi.fn(), warn: vi.fn(), error: vi.fn() } }));
vi.mock('./process-lifeline.js', () => ({ spawnSidecar: sidecar.spawn }));

describe('voice startup recovery', () => {
  beforeEach(() => { vi.resetModules(); vi.useFakeTimers(); sidecar.spawn.mockReset(); });
  afterEach(() => { vi.useRealTimers(); vi.unstubAllGlobals(); });

  it('keeps concurrent callers waiting until the spawned service is healthy', async () => {
    const child = new EventEmitter();
    Object.assign(child, { stdout: null, stderr: null, kill: vi.fn() });
    sidecar.spawn.mockReturnValue(child);
    let healthy = false;
    vi.stubGlobal('fetch', vi.fn(async () => new Response('{}', { status: healthy ? 200 : 503 })));
    const { voiceManager } = await import('./voice-manager.js');
    // Command discovery is the filesystem edge; all startup behavior stays real.
    vi.spyOn(voiceManager as unknown as { resolveCommand: () => unknown }, 'resolveCommand')
      .mockReturnValue({ file: '/bin/voice', args: [] });
    const first = voiceManager.start();
    const second = voiceManager.start();
    let ready = false;
    void second.then(() => { ready = true; });
    await vi.advanceTimersByTimeAsync(10);
    expect(ready).toBe(false);
    expect(sidecar.spawn).toHaveBeenCalledTimes(1);
    healthy = true;
    await vi.advanceTimersByTimeAsync(350);
    await expect(first).resolves.toBe('http://127.0.0.1:8001');
    await expect(second).resolves.toBe('http://127.0.0.1:8001');
    voiceManager.stop();
  });

  it('reports a failed spawn to callers rather than an unhandled process error', async () => {
    const child = new EventEmitter();
    Object.assign(child, { stdout: null, stderr: null, kill: vi.fn() });
    sidecar.spawn.mockReturnValue(child);
    vi.stubGlobal('fetch', vi.fn(async () => new Response('{}', { status: 503 })));
    const { voiceManager } = await import('./voice-manager.js');
    vi.spyOn(voiceManager as unknown as { resolveCommand: () => unknown }, 'resolveCommand')
      .mockReturnValue({ file: '/missing/voice', args: [] });
    const outcome = voiceManager.start().then(() => 'unexpected-ready', (error: Error) => error.message);
    await vi.advanceTimersByTimeAsync(10);
    child.emit('error', new Error('spawn ENOENT'));
    await vi.advanceTimersByTimeAsync(350);
    await expect(outcome).resolves.toBe('spawn ENOENT');
    voiceManager.stop();
  });

  it('does not spawn after stop while the initial health request is pending', async () => {
    let respond!: (response: Response) => void;
    vi.stubGlobal('fetch', vi.fn(() => new Promise<Response>((resolve) => { respond = resolve; })));
    const { voiceManager } = await import('./voice-manager.js');
    const outcome = voiceManager.start().then(() => 'unexpected-ready', (error: Error) => error.message);
    voiceManager.stop();
    respond(new Response('{}', { status: 503 }));
    await expect(outcome).resolves.toBe('Voice service startup was cancelled.');
    expect(sidecar.spawn).not.toHaveBeenCalled();
  });
});
