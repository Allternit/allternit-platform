import * as fs from 'node:fs';
import * as os from 'node:os';
import * as path from 'node:path';
import { afterEach, describe, expect, it } from 'vitest';
import { createOsAccounts, machineIdFromSession, readKeyboardLayout, toRendererCreate, toRendererVerify } from './os-accounts.js';
import type { AuthorityClient, DeviceAccountCall } from './os-authority-client.js';

// The edge faked here is the in-image authority (another process, uid 900):
// a tiny in-memory stand-in with its account rules.
const NOW = 1_800_000_000;
const SIG = 'ab'.repeat(64);
const NONCE = '00112233445566778899aabbccddeeff';

function authority() {
  const accounts: { account_id: string; name: string; created_at: number; passcode: string }[] = [];
  const calls: { call: DeviceAccountCall; body: Record<string, unknown> }[] = [];
  let issued = 0;
  const proofFor = (account_id: string) => {
    issued += 1;
    return { proof: `osp1.${account_id}.${NOW}.${NOW + 60}.${NONCE}.${SIG}`, account_id, issued_at: NOW, expires_at: NOW + 60, nonce: NONCE, key_id: 'ed25519:0011223344556677', n: issued };
  };
  const client: AuthorityClient = {
    async call(call, body) {
      calls.push({ call, body });
      if (call === 'account.list') return { decision: 'ALLOW', accounts: accounts.map(({ passcode: _p, ...a }) => a) };
      if (call === 'account.create') {
        if (accounts.length > 0 && typeof body.person_proof !== 'string') return { decision: 'DENY', reason: 'person_proof_required' };
        const a = { account_id: `acct_${String(accounts.length).padStart(16, '0')}`, name: String(body.name), created_at: NOW, passcode: String(body.passcode) };
        accounts.push(a);
        return { decision: 'ALLOW', account_id: a.account_id, name: a.name, created_at: a.created_at };
      }
      const a = accounts.find((x) => x.account_id === body.account_id);
      if (!a) return { decision: 'DENY', reason: 'unknown_account' };
      if (a.passcode !== body.passcode) return { decision: 'DENY', reason: 'wrong_passcode', retry_after_secs: 2 };
      const proof = proofFor(a.account_id);
      return { decision: 'ALLOW', account_id: a.account_id, person_proof: typeof body.bound === 'string' ? { ...proof, bound: body.bound } : proof };
    },
  };
  return { client, calls, accounts };
}

function setup(opts: { now?: () => number; window?: boolean; waitMs?: number } = {}) {
  const auth = authority();
  const prompts: { id: string; reason: string }[] = [];
  const accounts = createOsAccounts({
    client: auth.client,
    requestPasscode: (req) => {
      if (opts.window === false) return false;
      prompts.push(req);
      return true;
    },
    nowSecs: opts.now ?? (() => NOW + 1),
    waitMs: opts.waitMs ?? 1_000,
  });
  return { auth, prompts, accounts };
}

describe('device accounts over the authority socket', () => {
  it('creates the first account and signs it straight in with a person proof', async () => {
    const { accounts, auth } = setup();
    const created = await accounts.create('1234');
    expect(created).toMatchObject({ ok: true, account_id: 'acct_0000000000000000', name: 'Owner' });
    expect(created.ok && created.person_proof?.proof).toMatch(/^osp1\.acct_0000000000000000\./);
    expect(auth.calls.map((c) => c.call)).toEqual(['account.create', 'account.verify']);
  });

  it('a second account carries a live proof from the first', async () => {
    const { accounts, auth } = setup();
    await accounts.create('1234');
    const second = await accounts.create('5678', 'Kid');
    expect(second).toMatchObject({ ok: true, name: 'Kid' });
    expect(typeof auth.calls.filter((c) => c.call === 'account.create')[1].body.person_proof).toBe('string');
  });

  it('verify without an account id uses the only account and passes denials through', async () => {
    const { accounts } = setup();
    expect(await accounts.verify('1234')).toEqual({ ok: false, reason: 'unknown_account' });
    await accounts.create('1234');
    expect(await accounts.verify('0000')).toEqual({ ok: false, reason: 'wrong_passcode', retry_after_secs: 2 });
    const ok = await accounts.verify('1234');
    expect(ok.ok && ok.person_proof.account_id).toBe('acct_0000000000000000');
    expect(await accounts.verify('12')).toEqual({ ok: false, reason: 'bad_request' });
    expect(await accounts.verify('1234', 'not-an-id')).toEqual({ ok: false, reason: 'bad_request' });
  });
});

describe('what the renderer gets (lock screen)', () => {
  it('maps the authority reply and never carries the proof or passcode', async () => {
    const { accounts } = setup();
    const created = toRendererCreate(await accounts.create('1234'));
    expect(created).toEqual({ ok: true, account_id: 'acct_0000000000000000', name: 'Owner', created_at: NOW, signedIn: true });
    expect(toRendererVerify(await accounts.verify('1234'))).toEqual({ ok: true });
    expect(toRendererVerify(await accounts.verify('0000'))).toEqual({ ok: false, retryAfterSecs: 2 });
    expect(toRendererVerify({ ok: false, reason: 'backoff', retry_after_secs: 30 })).toEqual({ ok: false, locked: true, retryAfterSecs: 30 });
    expect(toRendererVerify({ ok: false, reason: 'unknown_account' })).toEqual({ ok: false });
    expect(JSON.stringify(created)).not.toMatch(/osp1|1234"/);
  });
});

describe('os_passcode presence', () => {
  it('uses a fresh verify proof once, then asks the lock UI and resolves on the next verify', async () => {
    const { accounts, prompts } = setup();
    await accounts.create('1234');
    const first = await accounts.presence('approve');
    expect(first.ok && first.proof).toMatch(/^osp1\./);
    const pending = accounts.presence('give Allternit control of this computer');
    await Promise.resolve();
    expect(prompts).toEqual([{ id: expect.any(String), reason: 'give Allternit control of this computer' }]);
    expect(await accounts.presence('other')).toMatchObject({ ok: false, reason: 'busy' });
    await accounts.verify('1234');
    expect(await pending).toMatchObject({ ok: true, proof: expect.stringMatching(/^osp1\./) });
  });

  it('does not reuse a proof about to expire, and cancel / timeout / no window refuse', async () => {
    const late = setup({ now: () => NOW + 58, waitMs: 20 });
    await late.accounts.create('1234');
    expect(await late.accounts.presence('approve')).toMatchObject({ ok: false, reason: 'cancelled' });

    const { accounts, prompts } = setup();
    const pending = accounts.presence('approve');
    await Promise.resolve();
    accounts.cancelPasscode('wrong-id');
    accounts.cancelPasscode(prompts[0].id);
    expect(await pending).toMatchObject({ ok: false, reason: 'cancelled' });

    expect(await setup({ window: false }).accounts.presence('approve')).toMatchObject({ ok: false, reason: 'unavailable' });
  });
});

describe('os_passcode presence bound to one action (D10 install)', () => {
  it('always asks, sends bound to account.verify, and never caches the bound proof', async () => {
    const { accounts, prompts, auth } = setup();
    const calls = auth.calls;
    await accounts.create('1234');
    // A cached plain proof is not used for a bound request: the person is asked.
    const pending = accounts.presence('erase the disk nvme0n1 and install AllternitOS on it', 'os.install:nvme0n1');
    await Promise.resolve();
    expect(prompts).toHaveLength(1);
    await accounts.verify('1234');
    expect(await pending).toMatchObject({ ok: true, proof: expect.stringMatching(/^osp1\./) });
    const verifies = calls.filter((c) => c.call === 'account.verify');
    expect(verifies[verifies.length - 1].body).toMatchObject({ bound: 'os.install:nvme0n1' });
    expect(verifies[verifies.length - 1].body.passcode).toBe('1234');
    // A later plain verify is not bound, and the bound proof was not kept for it.
    await accounts.verify('1234');
    const after = calls.filter((c) => c.call === 'account.verify');
    expect(after[after.length - 1].body.bound).toBeUndefined();
  });
});

describe('keyboard layout and machine id', () => {
  let dir = '';
  afterEach(() => { if (dir) fs.rmSync(dir, { recursive: true, force: true }); });

  it('persists a valid xkb layout and refuses anything else', () => {
    dir = fs.mkdtempSync(path.join(os.tmpdir(), 'kb-'));
    const file = path.join(dir, 'desktop', 'keyboard');
    const accounts = createOsAccounts({ client: authority().client, requestPasscode: () => true, keyboardFile: file });
    expect(accounts.setKeyboardLayout('us(dvorak)')).toEqual({ ok: true });
    expect(readKeyboardLayout(file)).toBe('us(dvorak)');
    expect(accounts.setKeyboardLayout('us; rm -rf /')).toEqual({ ok: false, reason: 'bad_request' });
    expect(accounts.setKeyboardLayout('')).toEqual({ ok: false, reason: 'bad_request' });
    expect(readKeyboardLayout(file)).toBe('us(dvorak)');
  });

  it('machine id is the paired runtime id, null before pairing', () => {
    expect(machineIdFromSession({ runtimeId: ' rt_abc ' })).toBe('rt_abc');
    expect(machineIdFromSession({ runtimeId: '' })).toBeNull();
    expect(machineIdFromSession(null)).toBeNull();
  });
});
