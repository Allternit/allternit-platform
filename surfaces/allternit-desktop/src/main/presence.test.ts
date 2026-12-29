import { createHmac } from 'node:crypto';
import { EventEmitter } from 'node:events';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

// Mocked at the OS edge only: Touch ID (electron systemPreferences) and the
// Windows Hello PowerShell call (child_process.execFile).
const os = vi.hoisted(() => ({
  canPromptTouchID: vi.fn(() => true),
  promptTouchID: vi.fn(async (_reason: string) => {}),
  execFile: vi.fn(),
}));
vi.mock('electron', () => ({ systemPreferences: { canPromptTouchID: os.canPromptTouchID, promptTouchID: os.promptTouchID } }));
vi.mock('child_process', () => ({ execFile: os.execFile }));

import {
  autonomyPresenceProof,
  autonomyPresenceRefusal,
  createPresenceBridge,
  forwardPresenceSystemEvents,
  kernelApproveRequestId,
  KERNEL_AUTONOMY_PATH,
  KERNEL_RESOLVE_PATH,
  kernelAutonomyPutLevel,
  mintAutonomyPresenceProof,
  osInstallPresenceProof,
  osInstallTarget,
  osPackDigest,
  osPackPresenceProof,
  osUpdatePresenceProof,
  osUpdateVersion,
  mintPresenceProof,
  PRESENCE_CONFIRM_LIMIT,
  PRESENCE_CONFIRM_WINDOW_MS,
  PRESENCE_DEFAULT_REASON,
  PRESENCE_IPC,
  PRESENCE_REASON_MAX,
  presenceReasonText,
  presenceSecretFromHumanProof,
  registerPresenceIpc,
} from './presence.js';

const SECRET = '0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef';
const body = (v: unknown) => new TextEncoder().encode(JSON.stringify(v)).buffer as ArrayBuffer;

describe('kernel approval presence proof (CONTRACT.md 12.3)', () => {
  it('matches allternit-api (same vector as authority/presence.rs)', () => {
    expect(mintPresenceProof(SECRET, 'apr_1', 1_800_000_060)).toBe(
      'v1.1800000060.f92933da31497666592fd04d78854e07ae0cc0951d689671ae0ee62650baabcb',
    );
  });

  it('gates only an approve sent to the resolve route', () => {
    expect(kernelApproveRequestId('POST', KERNEL_RESOLVE_PATH, body({ request_id: 'apr_1', decision: 'approve' }))).toBe('apr_1');
    expect(kernelApproveRequestId('POST', KERNEL_RESOLVE_PATH, body({ request_id: 'apr_1', decision: 'deny' }))).toBeNull();
    expect(kernelApproveRequestId('POST', '/api/v1/kernel/approvals/request', body({ request_id: 'apr_1', decision: 'approve' }))).toBeNull();
    expect(kernelApproveRequestId('GET', KERNEL_RESOLVE_PATH, undefined)).toBeNull();
    expect(kernelApproveRequestId('POST', KERNEL_RESOLVE_PATH, new TextEncoder().encode('not json').buffer as ArrayBuffer)).toBeNull();
  });
});

describe('renderer presence bridge (D2-13a)', () => {
  const realPlatform = process.platform;
  const setPlatform = (value: NodeJS.Platform) => Object.defineProperty(process, 'platform', { value, configurable: true });
  let clock = 1_000_000;
  const now = () => clock;

  beforeEach(() => {
    clock = 1_000_000;
    os.canPromptTouchID.mockReset().mockReturnValue(true);
    os.promptTouchID.mockReset().mockResolvedValue(undefined);
    os.execFile.mockReset();
  });
  afterEach(() => { setPlatform(realPlatform); });

  it('macOS: reports Touch ID and confirms through the real OS prompt with the reason text', async () => {
    setPlatform('darwin');
    const bridge = createPresenceBridge({ now });
    expect(await bridge.available()).toEqual({ method: 'touch-id' });
    const result = await bridge.confirm('unlock Allternit');
    expect(result).toEqual({ ok: true, method: 'touch-id' });
    expect(os.promptTouchID).toHaveBeenCalledWith('unlock Allternit');
    // The renderer never receives a proof token.
    expect(Object.keys(result).sort()).toEqual(['method', 'ok']);
  });

  it('macOS without Touch ID: none, and confirm refuses without prompting (never a silent pass)', async () => {
    setPlatform('darwin');
    os.canPromptTouchID.mockReturnValue(false);
    const bridge = createPresenceBridge({ now });
    expect(await bridge.available()).toEqual({ method: 'none' });
    expect(await bridge.confirm('unlock Allternit')).toMatchObject({ ok: false, reason: 'unavailable' });
    expect(os.promptTouchID).not.toHaveBeenCalled();
  });

  it('macOS: a cancelled Touch ID prompt is not ok', async () => {
    setPlatform('darwin');
    os.promptTouchID.mockRejectedValue(new Error('cancelled'));
    expect(await createPresenceBridge({ now }).confirm('unlock Allternit')).toMatchObject({ ok: false, reason: 'cancelled' });
  });

  it('Windows: Hello availability and confirm go through PowerShell with the reason in the env', async () => {
    setPlatform('win32');
    os.execFile.mockImplementation((_cmd: string, args: string[], opts: { env?: Record<string, string> }, cb: (e: null, out: string) => void) => {
      const script = args[args.length - 1];
      if (script.includes('RequestVerificationAsync')) {
        expect(opts.env?.ALLTERNIT_PRESENCE_REASON).toBe('unlock Allternit');
        cb(null, 'result:Verified\n');
      } else {
        cb(null, 'available:Available\n');
      }
    });
    const bridge = createPresenceBridge({ now });
    expect(await bridge.available()).toEqual({ method: 'windows-hello' });
    expect(await bridge.confirm('unlock Allternit')).toEqual({ ok: true, method: 'windows-hello' });
    const checkScript = os.execFile.mock.calls[0][1].at(-1) as string;
    expect(checkScript).not.toContain('RequestVerificationAsync');
  });

  it('Linux: none, and confirm refuses', async () => {
    setPlatform('linux');
    const bridge = createPresenceBridge({ now });
    expect(await bridge.available()).toEqual({ method: 'none' });
    expect(await bridge.confirm('unlock Allternit')).toMatchObject({ ok: false, reason: 'unavailable' });
  });

  it('rate-limits OS prompts per window', async () => {
    setPlatform('darwin');
    const bridge = createPresenceBridge({ now });
    for (let i = 0; i < PRESENCE_CONFIRM_LIMIT; i += 1) {
      expect(await bridge.confirm('unlock Allternit')).toMatchObject({ ok: true });
    }
    expect(await bridge.confirm('unlock Allternit')).toMatchObject({ ok: false, reason: 'rate-limited' });
    expect(os.promptTouchID).toHaveBeenCalledTimes(PRESENCE_CONFIRM_LIMIT);
    clock += PRESENCE_CONFIRM_WINDOW_MS;
    expect(await bridge.confirm('unlock Allternit')).toMatchObject({ ok: true });
  });

  it('gives the OS prompt one plain capped line of reason text', () => {
    expect(presenceReasonText('unlock\n\u0007 Allternit\u2028now')).toBe('unlock Allternit now');
    expect(presenceReasonText('   ')).toBe(PRESENCE_DEFAULT_REASON);
    expect(presenceReasonText(42)).toBe(PRESENCE_DEFAULT_REASON);
    expect(presenceReasonText('x'.repeat(500)).length).toBe(PRESENCE_REASON_MAX);
  });

  it('IPC: only the trusted app window can ask; others never reach the OS prompt', async () => {
    setPlatform('darwin');
    const handlers = new Map<string, (event: { sender: unknown }, ...args: unknown[]) => unknown>();
    const trusted = { id: 'app-window' };
    registerPresenceIpc({ handle: (ch, fn) => handlers.set(ch, fn) }, (event) => event.sender === trusted, createPresenceBridge({ now }));
    const confirm = handlers.get(PRESENCE_IPC.confirm)!;
    const available = handlers.get(PRESENCE_IPC.available)!;
    expect(await confirm({ sender: { id: 'other' } }, 'unlock')).toMatchObject({ ok: false, reason: 'refused' });
    expect(await available({ sender: { id: 'other' } })).toEqual({ method: 'none' });
    expect(os.promptTouchID).not.toHaveBeenCalled();
    expect(await available({ sender: trusted })).toEqual({ method: 'touch-id' });
    expect(await confirm({ sender: trusted }, 'unlock Allternit')).toEqual({ ok: true, method: 'touch-id' });
  });

  it('forwards lock / unlock / suspend / resume from powerMonitor', () => {
    const monitor = new EventEmitter();
    const sent: unknown[] = [];
    forwardPresenceSystemEvents(monitor, (event) => sent.push(event), now);
    for (const type of ['lock-screen', 'unlock-screen', 'suspend', 'resume', 'shutdown']) monitor.emit(type);
    expect(sent).toEqual([
      { type: 'lock-screen', at: clock },
      { type: 'unlock-screen', at: clock },
      { type: 'suspend', at: clock },
      { type: 'resume', at: clock },
    ]);
  });
});

describe('autonomy level change presence proof (D2-15e)', () => {
  const realPlatform = process.platform;
  const setPlatform = (value: NodeJS.Platform) => Object.defineProperty(process, 'platform', { value, configurable: true });
  const NOW = 1_800_000_000;
  const nowUnix = () => NOW;

  // What allternit-api must check (GAP: authority/presence.rs has no autonomy verifier yet):
  // HMAC(secret, "allternit.presence.autonomy.v1\n<METHOD>\n<path>\n<level>\n<expires>").
  const verifies = (proof: string, method: string, path: string, level: string, now = NOW) => {
    const [v, exp, mac] = proof.split('.');
    const expires = Number(exp);
    if (v !== 'v1' || !Number.isInteger(expires) || expires < now || expires > now + 120) return false;
    return mac === createHmac('sha256', SECRET).update(`allternit.presence.autonomy.v1\n${method}\n${path}\n${level}\n${expires}`).digest('hex');
  };

  beforeEach(() => {
    os.canPromptTouchID.mockReset().mockReturnValue(true);
    os.promptTouchID.mockReset().mockResolvedValue(undefined);
    os.execFile.mockReset();
  });
  afterEach(() => { setPlatform(realPlatform); });

  it('fixed vector for allternit-api to match', () => {
    expect(mintAutonomyPresenceProof(SECRET, 'PUT', KERNEL_AUTONOMY_PATH, 'full', 1_800_000_060)).toBe(
      'v1.1800000060.a233a2b1113c0f4dabd818eeba2e30bde2cb627d8e7775b33838aadef50365d6',
    );
  });

  it('a proof for one level is not valid for another level, method, path, or as an approval proof', () => {
    const proof = mintAutonomyPresenceProof(SECRET, 'put', KERNEL_AUTONOMY_PATH, 'ask_risky', NOW + 60);
    expect(verifies(proof, 'PUT', KERNEL_AUTONOMY_PATH, 'ask_risky')).toBe(true);
    expect(verifies(proof, 'PUT', KERNEL_AUTONOMY_PATH, 'full')).toBe(false);
    expect(verifies(proof, 'PUT', KERNEL_AUTONOMY_PATH, 'ask_first')).toBe(false);
    expect(verifies(proof, 'POST', KERNEL_AUTONOMY_PATH, 'ask_risky')).toBe(false);
    expect(verifies(proof, 'PUT', '/api/v1/kernel/approvals/resolve', 'ask_risky')).toBe(false);
    expect(verifies(proof, 'PUT', KERNEL_AUTONOMY_PATH, 'ask_risky', NOW + 61)).toBe(false);
    // Separate domain: never the same MAC as an approval proof for a look-alike request id.
    expect(proof).not.toBe(mintPresenceProof(SECRET, `PUT\n${KERNEL_AUTONOMY_PATH}\nask_risky`, NOW + 60));
  });

  it('gates only a PUT of a known level to the autonomy route', () => {
    expect(kernelAutonomyPutLevel('PUT', KERNEL_AUTONOMY_PATH, body({ level: 'full' }))).toBe('full');
    expect(kernelAutonomyPutLevel('put', KERNEL_AUTONOMY_PATH, body({ level: 'ask_first' }))).toBe('ask_first');
    expect(kernelAutonomyPutLevel('GET', KERNEL_AUTONOMY_PATH, undefined)).toBeNull();
    expect(kernelAutonomyPutLevel('POST', KERNEL_AUTONOMY_PATH, body({ level: 'full' }))).toBeNull();
    expect(kernelAutonomyPutLevel('PUT', '/api/v1/autonomy', body({ level: 'full' }))).toBeNull();
    expect(kernelAutonomyPutLevel('PUT', KERNEL_AUTONOMY_PATH, body({ level: 'everything' }))).toBeNull();
    expect(kernelAutonomyPutLevel('PUT', KERNEL_AUTONOMY_PATH, new TextEncoder().encode('{').buffer as ArrayBuffer)).toBeNull();
  });

  it('macOS: main runs its own Touch ID prompt naming the new level and mints a proof for that level only', async () => {
    setPlatform('darwin');
    const outcome = await autonomyPresenceProof({ secret: SECRET, method: 'PUT', pathname: KERNEL_AUTONOMY_PATH, level: 'full', nowUnix });
    expect(os.promptTouchID).toHaveBeenCalledWith('set how much agents may do on their own to "Hands-off"');
    expect(outcome.kind).toBe('proof');
    const proof = outcome.kind === 'proof' ? outcome.proof : '';
    expect(verifies(proof, 'PUT', KERNEL_AUTONOMY_PATH, 'full')).toBe(true);
    expect(verifies(proof, 'PUT', KERNEL_AUTONOMY_PATH, 'ask_risky')).toBe(false);
  });

  it('no Touch ID / Hello (Mac without it, Linux): no prompt and no proof, the PUT goes on', async () => {
    setPlatform('darwin');
    os.canPromptTouchID.mockReturnValue(false);
    expect(await autonomyPresenceProof({ secret: SECRET, method: 'PUT', pathname: KERNEL_AUTONOMY_PATH, level: 'full', nowUnix }))
      .toEqual({ kind: 'no-proof', detail: 'Touch ID is not available on this Mac.' });
    setPlatform('linux');
    expect(await autonomyPresenceProof({ secret: SECRET, method: 'PUT', pathname: KERNEL_AUTONOMY_PATH, level: 'ask_risky', nowUnix }))
      .toMatchObject({ kind: 'no-proof' });
    expect(os.promptTouchID).not.toHaveBeenCalled();
  });

  it('a cancelled prompt refuses the change with a 403 that says nothing changed', async () => {
    setPlatform('darwin');
    os.promptTouchID.mockRejectedValue(new Error('cancelled'));
    const outcome = await autonomyPresenceProof({ secret: SECRET, method: 'PUT', pathname: KERNEL_AUTONOMY_PATH, level: 'full', nowUnix });
    expect(outcome.kind).toBe('refused');
    if (outcome.kind !== 'refused') return;
    const res = autonomyPresenceRefusal(outcome.result);
    expect(res.status).toBe(403);
    expect(await res.json()).toEqual({
      ok: false,
      error: 'presence_not_confirmed',
      message: 'Touch ID did not confirm it was you. The autonomy level was not changed.',
      presence: 'cancelled',
    });
  });

  it('takes the secret only from main\'s own desktop human proof', () => {
    expect(presenceSecretFromHumanProof(`desktop:${SECRET}`)).toBe(SECRET);
    expect(presenceSecretFromHumanProof('desktop:')).toBeNull();
    expect(presenceSecretFromHumanProof(SECRET)).toBeNull();
    expect(presenceSecretFromHumanProof(null)).toBeNull();
  });
});

describe('AllternitOS install presence proof (D10)', () => {
  const body = (o: unknown) => new TextEncoder().encode(JSON.stringify(o)).buffer as ArrayBuffer;
  const OSP1 = `osp1.acct_0123456789abcdef.1800000000.1800000060.00112233445566778899aabbccddeeff.${'ab'.repeat(64)}`;

  it('reads the bare disk name from the person POST only', () => {
    expect(osInstallTarget('POST', '/api/v1/os/install', body({ target: 'nvme0n1', passphrase: 'x' }))).toBe('nvme0n1');
    expect(osInstallTarget('POST', '/api/v1/os/install', body({ target: '/dev/sdb' }))).toBe('sdb');
    expect(osInstallTarget('POST', '/api/v1/os/install', body({ target: '../sda' }))).toBeNull();
    expect(osInstallTarget('GET', '/api/v1/os/install', body({ target: 'nvme0n1' }))).toBeNull();
    expect(osInstallTarget('POST', '/api/v1/os/install/disks', body({ target: 'nvme0n1' }))).toBeNull();
    expect(osInstallTarget('POST', '/api/v1/os/install', undefined)).toBeNull();
  });

  it('asks for a proof bound to os.install:<disk> and binds the HMAC half to the same value', async () => {
    const seen: (string | undefined)[] = [];
    const out = await osInstallPresenceProof({
      secret: SECRET,
      target: 'nvme0n1',
      check: async (_reason, bound) => { seen.push(bound); return { ok: true, method: 'os-passcode', osProof: OSP1 }; },
      nowUnix: () => 1_800_000_000,
    });
    expect(seen).toEqual(['os.install:nvme0n1']);
    expect(out).toEqual({
      kind: 'proof',
      method: 'os-passcode',
      proof: `${mintAutonomyPresenceProof(SECRET, 'POST', '/api/v1/os/install', 'os.install:nvme0n1', 1_800_000_060)}~${OSP1}`,
    });
  });

  it('refuses on cancel, and sends no proof without the device passcode', async () => {
    const cancelled = await osInstallPresenceProof({ secret: SECRET, target: 'sda', check: async () => ({ ok: false, reason: 'cancelled', detail: 'no' }) });
    expect(cancelled.kind).toBe('refused');
    const touch = await osInstallPresenceProof({ secret: SECRET, target: 'sda', check: async () => ({ ok: true, method: 'touch-id' }) });
    expect(touch.kind).toBe('no-proof');
  });
});

describe('AllternitOS update presence proof (step 151a)', () => {
  const body = (o: unknown) => new TextEncoder().encode(JSON.stringify(o)).buffer as ArrayBuffer;
  const OSP1 = `osp1.acct_0123456789abcdef.1800000000.1800000060.00112233445566778899aabbccddeeff.${'ab'.repeat(64)}`;

  it('reads the integer version from the person POST to apply only', () => {
    expect(osUpdateVersion('POST', '/api/v1/os/update/apply', body({ version: 7 }))).toBe('7');
    expect(osUpdateVersion('POST', '/api/v1/os/update/apply', body({ version: '8', channel: 'beta' }))).toBe('8');
    for (const bad of [{ version: 0 }, { version: -1 }, { version: 1.5 }, { version: 'v7' }, { version: '7\n1' }, { version: null }, {}]) {
      expect(osUpdateVersion('POST', '/api/v1/os/update/apply', body(bad))).toBeNull();
    }
    expect(osUpdateVersion('GET', '/api/v1/os/update/apply', body({ version: 7 }))).toBeNull();
    expect(osUpdateVersion('POST', '/api/v1/os/update/check', body({ version: 7 }))).toBeNull();
    expect(osUpdateVersion('POST', '/api/v1/os/update/apply', undefined)).toBeNull();
  });

  it('asks for a proof bound to os.update:<version> and binds the HMAC half to the same value', async () => {
    const seen: (string | undefined)[] = [];
    const out = await osUpdatePresenceProof({
      secret: SECRET,
      version: '7',
      check: async (_reason, bound) => { seen.push(bound); return { ok: true, method: 'os-passcode', osProof: OSP1 }; },
      nowUnix: () => 1_800_000_000,
    });
    expect(seen).toEqual(['os.update:7']);
    expect(out).toEqual({
      kind: 'proof',
      method: 'os-passcode',
      proof: `${mintAutonomyPresenceProof(SECRET, 'POST', '/api/v1/os/update/apply', 'os.update:7', 1_800_000_060)}~${OSP1}`,
    });
  });

  it('refuses on cancel, and sends no proof without the device passcode', async () => {
    const cancelled = await osUpdatePresenceProof({ secret: SECRET, version: '7', check: async () => ({ ok: false, reason: 'cancelled', detail: 'no' }) });
    expect(cancelled.kind).toBe('refused');
    const touch = await osUpdatePresenceProof({ secret: SECRET, version: '7', check: async () => ({ ok: true, method: 'touch-id' }) });
    expect(touch.kind).toBe('no-proof');
  });
});

describe('AllternitOS model pack presence proof (step 156a)', () => {
  const OSP1 = `osp1.acct_0123456789abcdef.1800000000.1800000060.00112233445566778899aabbccddeeff.${'ab'.repeat(64)}`;
  const DIGEST = 'ab'.repeat(32);

  it('reads the digest from the person POST to start only', () => {
    expect(osPackDigest('POST', '/api/v1/os/pack/start', body({ digest: DIGEST, optional: true }))).toBe(DIGEST);
    for (const bad of [{ digest: DIGEST.toUpperCase() }, { digest: 'ab'.repeat(31) }, { digest: `${DIGEST}\n` }, { digest: 7 }, { digest: null }, {}]) {
      expect(osPackDigest('POST', '/api/v1/os/pack/start', body(bad))).toBeNull();
    }
    expect(osPackDigest('GET', '/api/v1/os/pack/start', body({ digest: DIGEST }))).toBeNull();
    expect(osPackDigest('POST', '/api/v1/os/pack/pause', body({ digest: DIGEST }))).toBeNull();
    expect(osPackDigest('POST', '/api/v1/os/pack/start', undefined)).toBeNull();
  });

  it('asks for a proof bound to os.pack.install:<digest> and binds the HMAC half to the same value', async () => {
    const seen: (string | undefined)[] = [];
    const out = await osPackPresenceProof({
      secret: SECRET,
      digest: DIGEST,
      check: async (_reason, bound) => { seen.push(bound); return { ok: true, method: 'os-passcode', osProof: OSP1 }; },
      nowUnix: () => 1_800_000_000,
    });
    expect(seen).toEqual([`os.pack.install:${DIGEST}`]);
    expect(out).toEqual({
      kind: 'proof',
      method: 'os-passcode',
      proof: `${mintAutonomyPresenceProof(SECRET, 'POST', '/api/v1/os/pack/start', `os.pack.install:${DIGEST}`, 1_800_000_060)}~${OSP1}`,
    });
  });

  it('refuses on cancel, and sends no proof without the device passcode', async () => {
    const cancelled = await osPackPresenceProof({ secret: SECRET, digest: DIGEST, check: async () => ({ ok: false, reason: 'cancelled', detail: 'no' }) });
    expect(cancelled.kind).toBe('refused');
    const touch = await osPackPresenceProof({ secret: SECRET, digest: DIGEST, check: async () => ({ ok: true, method: 'touch-id' }) });
    expect(touch.kind).toBe('no-proof');
  });
});
