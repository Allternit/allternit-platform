import * as fs from 'node:fs';
import * as os from 'node:os';
import * as path from 'node:path';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

// Edge only: electron (secure-store imports `app`; never reached on the OS host paths below).
vi.mock('electron', () => ({ app: { isPackaged: true, getPath: () => '/nonexistent' }, safeStorage: {}, systemPreferences: {} }));

import {
  checkUserPresence,
  KERNEL_AUTONOMY_PATH,
  kernelAutonomyPutLevel,
  kernelMachineConsentPut,
  machineConsentPresenceProof,
  mintAutonomyPresenceProof,
  presenceAvailability,
  setOsPasscodePresence,
  withOsPersonProof,
} from './presence.js';
import { deleteOsSecret, isSafeStorageFile, OS_FILE_HEADER, readOsSecret, writeOsSecret } from './secure-store.js';

const SECRET = '0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef';
const OSP1 = `osp1.acct_0123456789abcdef.1800000000.1800000060.${'0'.repeat(32)}.${'ab'.repeat(64)}`;
const body = (v: unknown) => new TextEncoder().encode(JSON.stringify(v)).buffer as ArrayBuffer;

describe('machine-control consent proof (D9, carry-forward 126/134)', () => {
  it('parses the PUT the way allternit-api put_machine does', () => {
    expect(kernelMachineConsentPut('PUT', KERNEL_AUTONOMY_PATH, body({ subject: 'machine_control', machine_id: ' rt_1 ', run_mode: 'bare_metal' })))
      .toEqual({ event: 'consent', machineId: 'rt_1', bound: 'machine_control:consent:rt_1' });
    expect(kernelMachineConsentPut('PUT', KERNEL_AUTONOMY_PATH, body({ subject: 'machine_control', machine_id: 'rt_1', event: 'revoke' }))?.bound)
      .toBe('machine_control:revoke:rt_1');
    expect(kernelMachineConsentPut('PUT', KERNEL_AUTONOMY_PATH, body({ subject: 'machine_control', machine_id: 'rt_1', event: 'other' }))).toBeNull();
    expect(kernelMachineConsentPut('PUT', KERNEL_AUTONOMY_PATH, body({ subject: 'machine_control', machine_id: '' }))).toBeNull();
    expect(kernelMachineConsentPut('POST', KERNEL_AUTONOMY_PATH, body({ subject: 'machine_control', machine_id: 'rt_1' }))).toBeNull();
    // A machine-control body never also gets a level proof.
    expect(kernelAutonomyPutLevel('PUT', KERNEL_AUTONOMY_PATH, body({ subject: 'machine_control', machine_id: 'rt_1', level: 'full' }))).toBeNull();
    expect(kernelAutonomyPutLevel('PUT', KERNEL_AUTONOMY_PATH, body({ subject: 'autonomy_level', level: 'full' }))).toBe('full');
  });

  it('binds the HMAC to the machine value and appends the osp1 proof after an os_passcode check', async () => {
    const change = kernelMachineConsentPut('PUT', KERNEL_AUTONOMY_PATH, body({ subject: 'machine_control', machine_id: 'rt_1', run_mode: 'bare_metal' }))!;
    const out = await machineConsentPresenceProof({
      secret: SECRET, method: 'PUT', pathname: KERNEL_AUTONOMY_PATH, change,
      check: async () => ({ ok: true, method: 'os-passcode', osProof: OSP1 }),
      nowUnix: () => 1_800_000_000,
    });
    const hmac = mintAutonomyPresenceProof(SECRET, 'PUT', KERNEL_AUTONOMY_PATH, 'machine_control:consent:rt_1', 1_800_000_060);
    expect(out).toEqual({ kind: 'proof', method: 'os-passcode', proof: `${hmac}~${OSP1}` });
    // Touch ID keeps today's header (no osp1 half).
    expect(withOsPersonProof(hmac, { ok: true, method: 'touch-id' })).toBe(hmac);
  });
});

describe('presence in OS host', () => {
  beforeEach(() => { process.env.ALLTERNIT_OS_HOST = '1'; });
  afterEach(() => { delete process.env.ALLTERNIT_OS_HOST; setOsPasscodePresence(null); });

  it('is os_passcode through the registered device-account check', async () => {
    expect(await presenceAvailability()).toBe('none');
    expect(await checkUserPresence('approve')).toMatchObject({ ok: false, reason: 'unavailable' });
    const asked: string[] = [];
    setOsPasscodePresence(async (reason) => { asked.push(reason); return { ok: true, proof: OSP1 }; });
    expect(await presenceAvailability()).toBe('os-passcode');
    expect(await checkUserPresence('approve an action')).toEqual({ ok: true, method: 'os-passcode', osProof: OSP1 });
    setOsPasscodePresence(async () => ({ ok: false, reason: 'cancelled', detail: 'no' }));
    expect(await checkUserPresence('approve')).toEqual({ ok: false, reason: 'cancelled', detail: 'no' });
    expect(asked).toEqual(['approve an action']);
  });
});

describe('secure-store OS host file backend', () => {
  let dir = '';
  afterEach(() => { if (dir) fs.rmSync(dir, { recursive: true, force: true }); });

  it('writes 0600 files in a 0700 dir and reads them back', () => {
    dir = fs.mkdtempSync(path.join(os.tmpdir(), 'ss-'));
    const secure = path.join(dir, 'secure');
    writeOsSecret('fabric-worker-token', 'tok/1', secure);
    writeOsSecret('fabric-worker-token', 'tok/2', secure);
    const file = path.join(secure, 'fabric-worker-token.bin');
    expect(fs.statSync(secure).mode & 0o777).toBe(0o700);
    expect(fs.statSync(file).mode & 0o777).toBe(0o600);
    expect(fs.readFileSync(file, 'utf8')).toBe(`${OS_FILE_HEADER}tok/2`);
    expect(isSafeStorageFile(file)).toBe(false);
    expect(readOsSecret('fabric-worker-token', secure)).toBe('tok/2');
    expect(fs.readdirSync(secure)).toEqual(['fabric-worker-token.bin']);
    deleteOsSecret('fabric-worker-token', secure);
    expect(readOsSecret('fabric-worker-token', secure)).toBeNull();
  });
});
