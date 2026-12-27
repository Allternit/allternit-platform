import { describe, expect, it, vi, afterEach } from 'vitest';
import { ClerkTokenBroker, cloudSessionState, RECONNECT_AFTER_FAILURES } from './clerk-token-broker.js';

const expiryOf = (token: string) => Number(token.split(':')[1]);

function never(): Promise<string> {
  return new Promise(() => undefined);
}

afterEach(() => {
  vi.useRealTimers();
});

describe('ClerkTokenBroker', () => {
  it('returns a fresh cached token without refreshing', async () => {
    const refresh = vi.fn(never);
    const broker = new ClerkTokenBroker({ refresh, expiresAt: expiryOf, now: () => 0 });
    broker.remember('a:100000');
    await expect(broker.get(4000)).resolves.toBe('a:100000');
    expect(refresh).not.toHaveBeenCalled();
  });

  it('returns a near-expiry token at once and refreshes in the background', async () => {
    let t = 0;
    let finish!: (token: string) => void;
    const refresh = vi.fn(() => new Promise<string>((resolve) => { finish = resolve; }));
    const broker = new ClerkTokenBroker({ refresh, expiresAt: expiryOf, now: () => t });
    broker.remember('old:15000');
    t = 10_000; // inside the 10s skew, not yet expired
    await expect(broker.get(4000)).resolves.toBe('old:15000');
    expect(refresh).toHaveBeenCalledTimes(1);
    finish('new:900000');
    await new Promise((resolve) => setTimeout(resolve, 0));
    await expect(broker.get(4000)).resolves.toBe('new:900000');
  });

  it('never makes a caller wait out a slow refresh (the 20s app-wide stall)', async () => {
    vi.useFakeTimers();
    const broker = new ClerkTokenBroker({ refresh: never, expiresAt: expiryOf, now: () => 0 });
    const got = broker.get(1500);
    await vi.advanceTimersByTimeAsync(1500);
    await expect(got).resolves.toBeNull();
  });

  it('shares one refresh between callers', async () => {
    let finish!: (token: string) => void;
    const refresh = vi.fn(() => new Promise<string>((resolve) => { finish = resolve; }));
    const broker = new ClerkTokenBroker({ refresh, expiresAt: expiryOf, now: () => 0 });
    const a = broker.get(10_000);
    const b = broker.get(10_000);
    finish('t:900000');
    await expect(Promise.all([a, b])).resolves.toEqual(['t:900000', 't:900000']);
    expect(refresh).toHaveBeenCalledTimes(1);
  });

  it('backs off exponentially from 30s after failures and resets on success', async () => {
    let t = 0;
    const onFailure = vi.fn();
    const refresh = vi.fn((): Promise<string> => Promise.reject(new Error('Clerk session timed out')));
    const broker = new ClerkTokenBroker({ refresh, expiresAt: expiryOf, now: () => t, onFailure });

    await expect(broker.get(100)).resolves.toBeNull();
    expect(onFailure).toHaveBeenLastCalledWith(expect.any(Error), 30_000);
    // Inside the backoff: no new attempt, answers immediately.
    t = 15_000;
    await expect(broker.get(100)).resolves.toBeNull();
    expect(refresh).toHaveBeenCalledTimes(1);
    expect(broker.snapshot()).toMatchObject({ usable: false, failures: 1, retryAt: 30_000 });

    t = 31_000;
    await broker.get(100);
    expect(onFailure).toHaveBeenLastCalledWith(expect.any(Error), 60_000);

    t = 31_000 + 60_001;
    refresh.mockImplementationOnce(() => Promise.resolve('ok:99999999'));
    await expect(broker.get(100)).resolves.toBe('ok:99999999');
    expect(broker.snapshot()).toMatchObject({ usable: true, failures: 0, retryAt: null });
  });

  it('caps the default backoff at 5 minutes (was a 15-minute null window)', async () => {
    let t = 0;
    const onFailure = vi.fn();
    const broker = new ClerkTokenBroker({
      refresh: () => Promise.reject(new Error('down')),
      expiresAt: expiryOf,
      now: () => t,
      onFailure,
    });
    for (let i = 0; i < 6; i++) {
      await broker.get(0);
      await new Promise((resolve) => setTimeout(resolve, 0));
      t += 60 * 60_000;
    }
    expect(onFailure.mock.calls.map((c) => c[1])).toEqual([30_000, 60_000, 120_000, 240_000, 300_000, 300_000]);
  });

  it('retries on its own after the backoff and recovers without a caller asking', async () => {
    vi.useFakeTimers();
    const fresh = `ok:${Date.now() + 10 * 60_000}`;
    let calls = 0;
    const refresh = vi.fn((): Promise<string> => (calls++ === 0 ? Promise.reject(new Error('Clerk session timed out')) : Promise.resolve(fresh)));
    const onChange = vi.fn();
    const broker = new ClerkTokenBroker({ refresh, expiresAt: expiryOf, retryInBackground: () => true, onChange });
    await broker.get(0);
    await vi.advanceTimersByTimeAsync(0);
    expect(broker.snapshot().failures).toBe(1);
    await vi.advanceTimersByTimeAsync(30_000);
    expect(refresh).toHaveBeenCalledTimes(2);
    expect(broker.snapshot()).toMatchObject({ usable: true, failures: 0 });
    expect(onChange).toHaveBeenCalled();
  });

  it('does not retry in the background when not allowed (signed out)', async () => {
    vi.useFakeTimers();
    const refresh = vi.fn((): Promise<string> => Promise.reject(new Error('down')));
    const broker = new ClerkTokenBroker({ refresh, expiresAt: expiryOf, retryInBackground: () => false });
    await broker.get(0);
    await vi.advanceTimersByTimeAsync(10 * 60_000);
    expect(refresh).toHaveBeenCalledTimes(1);
  });

  it('reset forgets the token, failures and the scheduled retry', async () => {
    vi.useFakeTimers();
    const refresh = vi.fn((): Promise<string> => Promise.reject(new Error('down')));
    const broker = new ClerkTokenBroker({ refresh, expiresAt: expiryOf, retryInBackground: () => true });
    await broker.get(0);
    await vi.advanceTimersByTimeAsync(0);
    broker.reset();
    expect(broker.snapshot()).toEqual({ usable: false, refreshing: false, failures: 0, retryAt: null });
    await vi.advanceTimersByTimeAsync(10 * 60_000);
    expect(refresh).toHaveBeenCalledTimes(1);
  });

  it('hands every stored token to onToken (to keep its session id)', () => {
    const onToken = vi.fn();
    const broker = new ClerkTokenBroker({ refresh: never, expiresAt: expiryOf, now: () => 0, onToken });
    broker.remember('a:100000');
    expect(onToken).toHaveBeenCalledWith('a:100000');
  });

  it('caps the backoff', async () => {
    let t = 0;
    const onFailure = vi.fn();
    const broker = new ClerkTokenBroker({
      refresh: () => Promise.reject(new Error('down')),
      expiresAt: expiryOf,
      now: () => t,
      onFailure,
      maxBackoffMs: 15 * 60_000,
    });
    for (let i = 0; i < 8; i++) {
      await broker.get(0).catch(() => null);
      await Promise.resolve();
      t += 60 * 60_000;
    }
    const waits = onFailure.mock.calls.map((c) => c[1]);
    expect(Math.max(...waits)).toBe(15 * 60_000);
  });
});

describe('cloudSessionState', () => {
  it('is signed_out without a paired device, whatever the token says', () => {
    expect(cloudSessionState({ paired: false, usable: true, failures: 0 })).toBe('signed_out');
  });

  it('is signed_in with a usable token', () => {
    expect(cloudSessionState({ paired: true, usable: true, failures: 5 })).toBe('signed_in');
  });

  it('is renewing (never signed_out) while a paired device has no token yet', () => {
    expect(cloudSessionState({ paired: true, usable: false, failures: 0 })).toBe('renewing');
    expect(cloudSessionState({ paired: true, usable: false, failures: RECONNECT_AFTER_FAILURES - 1 })).toBe('renewing');
  });

  it('asks for a reconnect once refresh has failed repeatedly', () => {
    expect(cloudSessionState({ paired: true, usable: false, failures: RECONNECT_AFTER_FAILURES })).toBe('reconnect');
  });
});

describe('account changes during refresh', () => {
  it('drops a previous session refresh after reset and new sign-in', async () => {
    let finish!: (token: string) => void;
    const refresh = () => new Promise<string>(resolve => { finish = resolve; });
    const broker = new ClerkTokenBroker({ refresh, expiresAt: expiryOf, now: () => 0 });
    const previous = broker.get(4000);
    broker.reset();
    broker.remember('new:100000');
    finish('old:100000');
    await expect(previous).resolves.toBeNull();
    expect(broker.cachedToken()).toBe('new:100000');
  });

  it('clears a rejected token and requires reconnect', () => {
    const broker = new ClerkTokenBroker({ refresh: never, expiresAt: expiryOf, now: () => 0 });
    broker.remember('old:100000');
    broker.requireReconnect();
    expect(broker.cachedToken()).toBeNull();
    expect(cloudSessionState({ paired: true, ...broker.snapshot() })).toBe('reconnect');
  });
});
