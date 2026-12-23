/**
 * Clerk session-token cache for Electron main that never makes a caller wait
 * out a slow refresh.
 *
 * A refresh loads a hidden auth window and can take up to its 20s timeout.
 * Before this, every caller of getClerkToken awaited that attempt: the
 * renderer's fetch interceptor (every runtime API call, via IPC) and the
 * allternit-api://cloud protocol. When the hidden refresh kept failing, the
 * whole app's network froze for 20s every 80s (20s attempt + 60s backoff),
 * which timed out the Bots list at launch and left users on local-only bots.
 *
 * Rules:
 * - a fresh token is returned immediately;
 * - a stale-but-unexpired token is returned immediately and refreshed in the
 *   background (stale-while-revalidate);
 * - with no usable token, a caller waits at most `maxWaitMs` for a refresh;
 * - failures back off exponentially (30s → 5min) and reset on success; when
 *   `retryInBackground` allows it, the retry runs on its own timer, so the
 *   session recovers without a caller having to ask at the right moment;
 * - `snapshot()` + `cloudSessionState()` say whether the cloud session is
 *   usable, renewing, or needs a reconnect, instead of a silent null.
 */

/** The renderer-facing cloud (Clerk) sign-in state of a Desktop app. */
export type CloudSessionState = 'signed_in' | 'renewing' | 'reconnect' | 'signed_out';

/** Consecutive failed refreshes after which the session needs a visible reconnect. */
export const RECONNECT_AFTER_FAILURES = 2;

export interface ClerkTokenSnapshot {
  /** An unexpired token is cached. */
  usable: boolean;
  refreshing: boolean;
  /** Consecutive failed refreshes since the last success. */
  failures: number;
  /** When the next refresh may run (epoch ms), or null outside a backoff. */
  retryAt: number | null;
}

/**
 * - not paired: signed_out;
 * - an unexpired token: signed_in;
 * - paired, no token, refresh failed RECONNECT_AFTER_FAILURES times in a row:
 *   reconnect (stays there through later background retries, so a prompt
 *   does not flicker; a success goes straight back to signed_in);
 * - otherwise paired with no token yet: renewing.
 */
export function cloudSessionState(input: { paired: boolean } & Pick<ClerkTokenSnapshot, 'usable' | 'failures'>): CloudSessionState {
  if (!input.paired) return 'signed_out';
  if (input.usable) return 'signed_in';
  return input.failures >= RECONNECT_AFTER_FAILURES ? 'reconnect' : 'renewing';
}

export interface ClerkTokenBrokerOptions {
  /** Performs one refresh; resolves the new token or rejects. */
  refresh: () => Promise<string>;
  /** Expiry (epoch ms) of a token, or null when it can't be read. */
  expiresAt: (token: string) => number | null;
  now?: () => number;
  /** Refresh this long before expiry. */
  refreshSkewMs?: number;
  /** Assumed lifetime when a token's expiry can't be read. */
  defaultLifetimeMs?: number;
  baseBackoffMs?: number;
  maxBackoffMs?: number;
  /** Called after each failed refresh (for logging / window cleanup). */
  onFailure?: (error: unknown, retryInMs: number) => void;
  /** Called with every token stored (to keep its session id across restarts). */
  onToken?: (token: string) => void;
  /** Called whenever the snapshot may have changed. */
  onChange?: () => void;
  /** When set, a failed refresh retries on a timer after its backoff while this returns true. */
  retryInBackground?: () => boolean;
}

const DEFAULT_SKEW_MS = 10_000;
const DEFAULT_LIFETIME_MS = 50_000;
// 30s, 1m, 2m, 4m, then every 5m.
const DEFAULT_BASE_BACKOFF_MS = 30_000;
const DEFAULT_MAX_BACKOFF_MS = 5 * 60_000;

export class ClerkTokenBroker {
  private cache: { token: string; expiresAt: number } | null = null;
  private inFlight: Promise<string | null> | null = null;
  private failureUntil = 0;
  private failures = 0;
  private revision = 0;
  private retryTimer: ReturnType<typeof setTimeout> | null = null;
  private readonly now: () => number;

  constructor(private readonly options: ClerkTokenBrokerOptions) {
    this.now = options.now ?? Date.now;
  }

  /** Store a token obtained elsewhere (pairing, email recovery). */
  remember(token: string): void {
    if (!token) return;
    this.revision++;
    this.failures = 0;
    this.failureUntil = 0;
    this.clearRetryTimer();
    this.cache = {
      token,
      expiresAt: this.options.expiresAt(token) ?? this.now() + (this.options.defaultLifetimeMs ?? DEFAULT_LIFETIME_MS),
    };
    this.options.onToken?.(token);
    this.options.onChange?.();
  }

  /** Forget the token, failures and any scheduled retry (sign-out / revoke). */
  reset(): void {
    this.revision++;
    this.inFlight = null;
    this.cache = null;
    this.failures = 0;
    this.failureUntil = 0;
    this.clearRetryTimer();
    this.options.onChange?.();
  }

  /**
   * Drop the token and go straight to `reconnect` (a token for the wrong
   * account was refused). Background retries keep their backoff, so a later
   * refresh that returns the right account still recovers on its own.
   */
  requireReconnect(): void {
    this.cache = null;
    this.failures = Math.max(this.failures, RECONNECT_AFTER_FAILURES);
    this.options.onChange?.();
  }

  snapshot(): ClerkTokenSnapshot {
    const now = this.now();
    return {
      usable: Boolean(this.cache && this.cache.expiresAt > now),
      refreshing: this.inFlight !== null,
      failures: this.failures,
      retryAt: this.failureUntil > now ? this.failureUntil : null,
    };
  }

  /** Reject work started before reset or a replacement credential. */
  currentRevision(): number {
    return this.revision;
  }

  cachedToken(): string | null {
    return this.cache?.token ?? null;
  }

  /**
   * The current token without waiting on a slow refresh. `maxWaitMs` bounds
   * the wait only when there is no usable token at all.
   */
  async get(maxWaitMs: number): Promise<string | null> {
    const now = this.now();
    const skew = this.options.refreshSkewMs ?? DEFAULT_SKEW_MS;
    if (this.cache && this.cache.expiresAt - skew > now) return this.cache.token;

    const pending = this.startRefresh();
    // Stale but still valid: use it now, the refresh lands in the background.
    if (this.cache && this.cache.expiresAt > now) return this.cache.token;
    if (!pending || maxWaitMs <= 0) return null;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const bounded = new Promise<null>((resolve) => {
      timer = setTimeout(() => resolve(null), maxWaitMs);
    });
    try {
      return await Promise.race([pending, bounded]);
    } finally {
      if (timer) clearTimeout(timer);
    }
  }

  private startRefresh(): Promise<string | null> | null {
    if (this.inFlight) return this.inFlight;
    if (this.now() < this.failureUntil) return null;
    this.clearRetryTimer();
    const revision = this.revision;
    const pending: Promise<string | null> = this.options
      .refresh()
      .then((token) => {
        if (revision !== this.revision) return null;
        this.remember(token);
        return token;
      })
      .catch((error) => {
        if (revision !== this.revision) return null;
        this.failures += 1;
        const base = this.options.baseBackoffMs ?? DEFAULT_BASE_BACKOFF_MS;
        const max = this.options.maxBackoffMs ?? DEFAULT_MAX_BACKOFF_MS;
        const retryInMs = Math.min(base * 2 ** (this.failures - 1), max);
        this.failureUntil = this.now() + retryInMs;
        this.options.onFailure?.(error, retryInMs);
        this.scheduleRetry(retryInMs);
        return null;
      })
      .finally(() => {
        if (this.inFlight !== pending) return;
        this.inFlight = null;
        this.options.onChange?.();
      });
    this.inFlight = pending;
    this.options.onChange?.();
    return pending;
  }

  private scheduleRetry(retryInMs: number): void {
    if (!this.options.retryInBackground) return;
    this.clearRetryTimer();
    this.retryTimer = setTimeout(() => {
      this.retryTimer = null;
      if (this.options.retryInBackground?.()) void this.startRefresh();
    }, retryInMs);
    (this.retryTimer as { unref?: () => void }).unref?.();
  }

  private clearRetryTimer(): void {
    if (this.retryTimer) clearTimeout(this.retryTimer);
    this.retryTimer = null;
  }
}
