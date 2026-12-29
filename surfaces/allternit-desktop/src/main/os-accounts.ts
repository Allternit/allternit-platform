/**
 * AllternitOS device accounts and the "os_passcode" presence check
 * (PLAN-2026-12-19 D8, step 126). OS host only; unified-main registers the
 * IPC (`os:account-*`, `os:set-keyboard-layout`, `os:machine-id`) only when
 * ALLTERNIT_OS_HOST=1.
 *
 * - list / create / verify go to the in-image authority over its socket
 *   (os-authority-client.ts). verify gets the osp1 person proof, which stays
 *   in main for presence; the renderer gets only toRendererVerify().
 * - Presence: the image has no Touch ID / Hello. When main needs a person
 *   (kernel approve, autonomy or machine-consent change) it uses a fresh osp1
 *   proof from the last account verify, or asks the renderer's lock UI for the
 *   passcode (`os:passcode-request`) and waits for the next successful verify.
 *   Each proof is used for one presence check at most.
 * - Keyboard layout: persisted to /state/desktop/keyboard (applied to cage at
 *   next start by a later step).
 *
 * Passcodes are never logged and never stored here.
 */
import * as fs from 'fs';
import * as path from 'path';
import { AuthorityError, type AuthorityClient } from './os-authority-client.js';
import { OS_STATE_DESKTOP_DIR } from './os-host.js';

export const OS_KEYBOARD_FILE = path.join(OS_STATE_DESKTOP_DIR, 'keyboard');
/** A proof with less life left than this is not used for presence. */
export const PROOF_MIN_LEFT_SECS = 5;
/** How long main waits for the person to type the passcode. */
export const PASSCODE_WAIT_MS = 120_000;
export const DEFAULT_ACCOUNT_NAME = 'Owner';

export const OS_ACCOUNT_IPC = {
  list: 'os:account-list',
  create: 'os:account-create',
  verify: 'os:account-verify',
  setKeyboardLayout: 'os:set-keyboard-layout',
  machineId: 'os:machine-id',
  /** main -> renderer: show the passcode prompt. Payload {id, reason}. */
  passcodeRequest: 'os:passcode-request',
  /** renderer -> main: the person dismissed the prompt. Payload id. */
  passcodeCancel: 'os:passcode-cancel',
} as const;

export interface PersonProof {
  proof: string;
  account_id: string;
  issued_at: number;
  expires_at: number;
  nonce: string;
  key_id: string;
}

export interface AccountSummary {
  account_id: string;
  name: string;
  created_at: number;
}

export type AccountResult<T> =
  | ({ ok: true } & T)
  | { ok: false; reason: string; retry_after_secs?: number };

const PASSCODE_MIN = 4;
const PASSCODE_MAX = 256;
const PROOF_RE = /^osp1\.acct_[0-9a-f]{16}\.[0-9]+\.[0-9]+\.[0-9a-f]{32}\.[0-9a-f]{128}$/;
const ACCOUNT_RE = /^acct_[0-9a-f]{16}$/;
/** xkb layout names and variants: "us", "de", "us(dvorak)", "gb+extd", "fr:oss". */
const KEYBOARD_RE = /^[A-Za-z0-9_+(),:-]{1,64}$/;

function passcodeOk(p: unknown): p is string {
  return typeof p === 'string' && Buffer.byteLength(p, 'utf8') >= PASSCODE_MIN && Buffer.byteLength(p, 'utf8') <= PASSCODE_MAX;
}

function asProof(raw: unknown): PersonProof | null {
  const p = raw as PersonProof | null;
  if (!p || typeof p !== 'object' || typeof p.proof !== 'string' || !PROOF_RE.test(p.proof)) return null;
  if (typeof p.expires_at !== 'number' || typeof p.issued_at !== 'number') return null;
  return { proof: p.proof, account_id: p.account_id, issued_at: p.issued_at, expires_at: p.expires_at, nonce: p.nonce, key_id: p.key_id };
}

function deny(body: Record<string, unknown>): { ok: false; reason: string; retry_after_secs?: number } {
  const reason = typeof body.reason === 'string' ? body.reason : 'denied';
  return typeof body.retry_after_secs === 'number' ? { ok: false, reason, retry_after_secs: body.retry_after_secs } : { ok: false, reason };
}

function failure(error: unknown): { ok: false; reason: string } {
  return { ok: false, reason: error instanceof AuthorityError ? error.code : 'kernel_unavailable' };
}

export type OsPasscodePresence =
  | { ok: true; proof: string }
  | { ok: false; reason: 'unavailable' | 'cancelled' | 'busy'; detail: string };

export interface OsAccounts {
  list(): Promise<AccountResult<{ accounts: AccountSummary[] }>>;
  create(passcode: unknown, name?: unknown): Promise<AccountResult<{ account_id: string; name: string; created_at: number; person_proof: PersonProof | null }>>;
  verify(passcode: unknown, accountId?: unknown): Promise<AccountResult<{ account_id: string; person_proof: PersonProof }>>;
  /**
   * A live osp1 proof for one presence check: cached, or asked of the person. With `bound`
   * (D10, `os.install:<disk>`) the person is always asked and the proof is bound to that value.
   */
  presence(reason: string, bound?: string): Promise<OsPasscodePresence>;
  /** The renderer dismissed passcode prompt `id`. */
  cancelPasscode(id: unknown): void;
  setKeyboardLayout(layout: unknown): { ok: true } | { ok: false; reason: string };
}

export function createOsAccounts(deps: {
  client: AuthorityClient;
  /** Ask the renderer to show the passcode prompt; false when there is no window. */
  requestPasscode: (req: { id: string; reason: string }) => boolean;
  keyboardFile?: string;
  nowSecs?: () => number;
  waitMs?: number;
}): OsAccounts {
  const nowSecs = deps.nowSecs ?? (() => Math.floor(Date.now() / 1000));
  const keyboardFile = deps.keyboardFile ?? OS_KEYBOARD_FILE;
  const waitMs = deps.waitMs ?? PASSCODE_WAIT_MS;
  let cached: PersonProof | null = null;
  let waiting: { id: string; bound?: string; resolve: (r: OsPasscodePresence) => void; timer: ReturnType<typeof setTimeout> } | null = null;
  let seq = 0;

  const live = (p: PersonProof | null): p is PersonProof => !!p && p.expires_at - nowSecs() >= PROOF_MIN_LEFT_SECS;

  /** A new proof: hand it to a waiting presence check, else keep it for the next one. */
  const offer = (p: PersonProof, bound?: string) => {
    if (waiting && waiting.bound === bound) {
      const w = waiting;
      waiting = null;
      clearTimeout(w.timer);
      w.resolve({ ok: true, proof: p.proof });
      return;
    }
    // A bound proof is good for its one action only: never kept for another check.
    if (!bound) cached = p;
  };

  const list: OsAccounts['list'] = async () => {
    try {
      const body = await deps.client.call('account.list', {});
      if (body.decision !== 'ALLOW') return deny(body);
      const accounts = Array.isArray(body.accounts) ? (body.accounts as AccountSummary[]) : [];
      return { ok: true, accounts: accounts.map((a) => ({ account_id: a.account_id, name: a.name, created_at: a.created_at })) };
    } catch (error) {
      return failure(error);
    }
  };

  const verify: OsAccounts['verify'] = async (passcode, accountId) => {
    if (!passcodeOk(passcode)) return { ok: false, reason: 'bad_request' };
    let account = typeof accountId === 'string' && ACCOUNT_RE.test(accountId) ? accountId : null;
    if (!account) {
      if (accountId !== undefined && accountId !== null) return { ok: false, reason: 'bad_request' };
      // No account named: the device's only account (onboarding, single-user lock screen).
      const all = await list();
      if (!all.ok) return all;
      if (all.accounts.length !== 1) return { ok: false, reason: all.accounts.length === 0 ? 'unknown_account' : 'account_required' };
      account = all.accounts[0].account_id;
    }
    // A passcode typed for a bound request (an install) gets a proof bound to that action.
    const bound = waiting?.bound;
    try {
      const req: Record<string, unknown> = { account_id: account, passcode };
      if (bound) req.bound = bound;
      const body = await deps.client.call('account.verify', req);
      if (body.decision !== 'ALLOW') return deny(body);
      const proof = asProof(body.person_proof);
      if (!proof) return { ok: false, reason: 'bad_response' };
      offer(proof, bound);
      return { ok: true, account_id: account, person_proof: proof };
    } catch (error) {
      return failure(error);
    }
  };

  const create: OsAccounts['create'] = async (passcode, name) => {
    if (!passcodeOk(passcode)) return { ok: false, reason: 'bad_request' };
    const label = typeof name === 'string' && name.trim() ? name.trim().slice(0, 64) : DEFAULT_ACCOUNT_NAME;
    const body: Record<string, unknown> = { name: label, passcode };
    // Every account after the first needs a live proof from an existing one.
    if (live(cached)) body.person_proof = cached.proof;
    try {
      const out = await deps.client.call('account.create', body);
      if (out.decision !== 'ALLOW') return deny(out);
      const accountId = String(out.account_id);
      // Sign the new person straight in, so onboarding can go on without a second prompt.
      const signedIn = await verify(passcode, accountId);
      return {
        ok: true,
        account_id: accountId,
        name: typeof out.name === 'string' ? out.name : label,
        created_at: typeof out.created_at === 'number' ? out.created_at : nowSecs(),
        person_proof: signedIn.ok ? signedIn.person_proof : null,
      };
    } catch (error) {
      return failure(error);
    }
  };

  const presence: OsAccounts['presence'] = async (reason, bound) => {
    if (!bound && live(cached)) {
      const p = cached;
      cached = null;
      return { ok: true, proof: p.proof };
    }
    cached = null;
    if (waiting) return { ok: false, reason: 'busy', detail: 'Another request is waiting for your passcode.' };
    const id = `pc_${++seq}`;
    return new Promise<OsPasscodePresence>((resolve) => {
      const timer = setTimeout(() => {
        if (waiting?.id !== id) return;
        waiting = null;
        resolve({ ok: false, reason: 'cancelled', detail: 'The passcode was not entered in time.' });
      }, waitMs);
      waiting = bound ? { id, bound, resolve, timer } : { id, resolve, timer };
      if (!deps.requestPasscode({ id, reason })) {
        clearTimeout(timer);
        waiting = null;
        resolve({ ok: false, reason: 'unavailable', detail: 'The lock screen is not open to ask for your passcode.' });
      }
    });
  };

  const cancelPasscode: OsAccounts['cancelPasscode'] = (id) => {
    if (!waiting || waiting.id !== id) return;
    const w = waiting;
    waiting = null;
    clearTimeout(w.timer);
    w.resolve({ ok: false, reason: 'cancelled', detail: 'The passcode was not entered.' });
  };

  const setKeyboardLayout: OsAccounts['setKeyboardLayout'] = (layout) => {
    if (typeof layout !== 'string' || !KEYBOARD_RE.test(layout)) return { ok: false, reason: 'bad_request' };
    try {
      fs.mkdirSync(path.dirname(keyboardFile), { recursive: true, mode: 0o700 });
      const tmp = `${keyboardFile}.tmp`;
      fs.writeFileSync(tmp, `${layout}\n`, { mode: 0o644 });
      fs.renameSync(tmp, keyboardFile);
      return { ok: true };
    } catch {
      return { ok: false, reason: 'storage_unavailable' };
    }
  };

  return { list, create, verify, presence, cancelPasscode, setKeyboardLayout };
}

// ─── What the renderer gets (lock screen, ai PR #1823) ───────────────────────
// The person proof stays in main (presence); the passcode is never echoed.

export type RendererVerifyResult = { ok: boolean; locked?: boolean; retryAfterSecs?: number };

/** ALLOW -> {ok:true}; DENY backoff -> locked + retryAfterSecs; any other refusal -> {ok:false} (+ retryAfterSecs when sent). */
export function toRendererVerify(r: Awaited<ReturnType<OsAccounts['verify']>>): RendererVerifyResult {
  if (r.ok) return { ok: true };
  const retry = typeof r.retry_after_secs === 'number' ? { retryAfterSecs: r.retry_after_secs } : {};
  return r.reason === 'backoff' ? { ok: false, locked: true, ...retry } : { ok: false, ...retry };
}

export type RendererCreateResult =
  | { ok: true; account_id: string; name: string; created_at: number; signedIn: boolean }
  | { ok: false; reason: string; retry_after_secs?: number };

/** The create result without the person proof (`signedIn` says whether main holds one). */
export function toRendererCreate(r: Awaited<ReturnType<OsAccounts['create']>>): RendererCreateResult {
  if (!r.ok) return r;
  return { ok: true, account_id: r.account_id, name: r.name, created_at: r.created_at, signedIn: r.person_proof !== null };
}

/** The saved keyboard layout, or null (read at start by a later step). */
export function readKeyboardLayout(file: string = OS_KEYBOARD_FILE): string | null {
  try {
    const value = fs.readFileSync(file, 'utf8').trim();
    return KEYBOARD_RE.test(value) ? value : null;
  } catch {
    return null;
  }
}

/**
 * The machine id for machine-control consent: the paired runtime id (the
 * `runtimeId` of the Desktop's pairing session, the same id allternit-api's
 * runtime_id() reads from runtime-identity.json and that its `computer:<id>`
 * control leases name). Null before pairing (first boot).
 */
export function machineIdFromSession(session: { runtimeId?: unknown } | null | undefined): string | null {
  const id = typeof session?.runtimeId === 'string' ? session.runtimeId.trim() : '';
  return id.length > 0 && id.length <= 200 ? id : null;
}
