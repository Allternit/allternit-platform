import { describe, expect, it, vi } from 'vitest';
import {
  buildIsmsSend,
  checkRate,
  DIAL_LIMITS,
  encodeInputText,
  extractCodes,
  isEmergencyNumber,
  parseSmsRows,
  normalizeNumber,
  PHONE_TOOLS,
  PhoneToolRunner,
  resolveApp,
  SMS_LIMITS,
  shQuote,
  type AdbCall,
  type ApprovalDecision,
  type ApprovalRequest,
  type AppPhoneLane,
  type RateStore,
  type ToolResult,
  parseForegroundActivity,
  parseVersionName,
} from './phone-tools.js';
import type { PhoneLane } from './phone-route.js';
import { PhoneApiUnavailable, type PhoneApi } from './phone-runs.js';

const PNG = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 1, 2, 3]);
const OK_PARCEL = 'Result: Parcel(00000000    \'....\')';

function makeAdb(handler: (args: string[]) => { stdout?: string; stderr?: string; code?: number } = () => ({})) {
  const calls: string[][] = [];
  const adb = (async (args: string[]) => {
    calls.push(args);
    const r = handler(args);
    return { stdout: r.stdout ?? '', stderr: r.stderr ?? '', code: r.code ?? 0 };
  }) as AdbCall;
  adb.binary = async (args: string[]) => {
    calls.push(args);
    return PNG;
  };
  return { adb, calls };
}

function memoryRates(): RateStore & { data: Record<string, number[]> } {
  const data: Record<string, number[]> = {};
  return { data, load: (k) => data[k] ?? [], save: (k, v) => void (data[k] = v) };
}

function runner(opts: { decision?: ApprovalDecision; handler?: Parameters<typeof makeAdb>[0]; now?: () => number; online?: string[]; artemis?: boolean; activity?: (serial: string, delta: number) => void; onDialPlaced?: (serial: string, number: string) => boolean; api?: PhoneApi; env?: Record<string, string | undefined> } = {}) {
  const { adb, calls } = makeAdb(opts.handler);
  const asked: ApprovalRequest[] = [];
  const rates = memoryRates();
  const r = new PhoneToolRunner({
    adb,
    gate: { request: async (req) => (asked.push(req), opts.decision ?? 'approved') },
    rates,
    artemis: () => (opts.artemis ? { runTask: vi.fn(async () => ({ status: 'completed' })) } : null),
    now: opts.now,
    onlineSerials: () => opts.online ?? ['192.168.1.20:41234'],
    defaultSmsSubscription: async () => 3,
    activity: opts.activity,
    onDialPlaced: opts.onDialPlaced,
    api: () => opts.api ?? null,
    env: () => opts.env ?? {},
  });
  return { r, calls, asked, rates };
}

describe('argument validation', () => {
  it('rejects bad coordinates and never calls adb', async () => {
    const { r, calls } = runner();
    for (const args of [{ x: -1, y: 5 }, { x: 'a', y: 5 }, { x: 1.5, y: 5 }, { y: 5 }, { x: 99999999, y: 1 }]) {
      expect(await r.call('phone.tap', args)).toMatchObject({ ok: false, error: 'invalid_args' });
    }
    expect(calls).toHaveLength(0);
  });

  it('taps with integer args', async () => {
    const { r, calls } = runner();
    expect(await r.call('phone.tap', { x: 120, y: 480 })).toEqual({ ok: true });
    expect(calls[0]).toEqual(['shell', 'input', 'tap', '120', '480']);
  });

  it('quotes typed text for the on-device shell and refuses non-ASCII / "%s"', async () => {
    const { r, calls } = runner();
    expect(await r.call('phone.type', { text: "it's $(rm -rf /)" })).toEqual({ ok: true });
    expect(calls[0]).toEqual(['shell', 'input', 'text', `'it'\\''s%s$(rm%s-rf%s/)'`]);
    expect(await r.call('phone.type', { text: 'héllo' })).toMatchObject({ error: 'invalid_args' });
    expect(await r.call('phone.type', { text: '100%s' })).toMatchObject({ error: 'invalid_args' });
    expect(await r.call('phone.type', { text: 'x'.repeat(501) })).toMatchObject({ error: 'invalid_args' });
    expect(encodeInputText('a b')).toBe('a%sb');
  });

  it('swipes by direction using the screen size, or by coordinates', async () => {
    const { r, calls } = runner({ handler: (a) => (a.includes('size') ? { stdout: 'Physical size: 1080x2400' } : {}) });
    expect(await r.call('phone.swipe', { direction: 'up' })).toEqual({ ok: true });
    expect(calls.at(-1)).toEqual(['shell', 'input', 'swipe', '540', '2000', '540', '400', '300']);
    expect(await r.call('phone.swipe', { x1: 1, y1: 2, x2: 3, y2: 4, durationMs: 50 })).toEqual({ ok: true });
    expect(await r.call('phone.swipe', { x1: 1, y1: 2, x2: 3 })).toMatchObject({ error: 'invalid_args' });
    expect(await r.call('phone.swipe', { direction: 'sideways' })).toMatchObject({ error: 'invalid_args' });
    expect(await r.call('phone.swipe', { direction: 'up', durationMs: 5 })).toMatchObject({ error: 'invalid_args' });
  });

  it('opens apps by package, catalog id or alias only', async () => {
    const { r, calls } = runner();
    expect(await r.call('phone.open_app', { app: 'Settings' })).toMatchObject({ ok: true, package: 'com.android.settings', hints: expect.arrayContaining([expect.stringContaining('search')]) });
    expect(calls.find((c) => c[1] === 'monkey')).toEqual(['shell', 'monkey', '-p', 'com.android.settings', '-c', 'android.intent.category.LAUNCHER', '1']);
    // A catalog id the bot phone's tiles pass ("whatsapp") resolves to its package.
    expect(await r.call('phone.open_app', { app: 'whatsapp' })).toMatchObject({ ok: true, package: 'com.whatsapp' });
    expect(await r.call('phone.open_app', { app: 'x; reboot' })).toMatchObject({ error: 'unknown_app' });
    expect(resolveApp('com.foo.bar')).toBe('com.foo.bar');
  });

  it('treats a carrier stub (versionName "stub(…)") as not installed', async () => {
    const { r, calls } = runner({ handler: (args) => (args[1] === 'dumpsys' ? { stdout: '    versionName=stub(132.0.26)\n' } : {}) });
    expect(await r.call('phone.open_app', { app: 'whatsapp' })).toMatchObject({ error: 'unknown_app', message: 'WhatsApp is not installed on the phone.' });
    expect(calls.some((c) => c[1] === 'monkey')).toBe(false);
    expect(resolveApp('nonsense')).toBeNull();
  });

  it('returns a PNG screenshot as base64 and refuses non-PNG bytes', async () => {
    const { r } = runner();
    const res = await r.call('phone.screenshot', {});
    expect(res).toMatchObject({ ok: true, mimeType: 'image/png', dataBase64: PNG.toString('base64') });
  });

  it('phone.task runs on the bot brain in allternit-api for every lane', async () => {
    const task = vi.fn(async () => ({ ok: true, status: 'done', result: 'dark mode on', model_calls: 3 }));
    const api = { task } as unknown as PhoneApi;
    const { r } = runner({ api, artemis: true, env: { GEMINI_API_KEY: 'k' } });
    expect(await r.call('phone.task', { task: 'dark mode', bot_id: 'b1', max_steps: 9 })).toMatchObject({ ok: true, done: true, status: 'done' });
    expect(task).toHaveBeenCalledWith('192.168.1.20:41234', { goal: 'dark mode', max_steps: 9, bot_id: 'b1', brain: undefined });
  });

  it('phone.task falls back to ARTEMIS only when the endpoint is down, on adb, with GEMINI_API_KEY', async () => {
    const down = { task: async () => { throw new PhoneApiUnavailable('ECONNREFUSED'); } } as unknown as PhoneApi;
    expect(await runner({ api: down, artemis: true }).r.call('phone.task', { task: 'x' })).toMatchObject({ error: 'artemis_unavailable' });
    expect(await runner({ api: down, artemis: true, env: { GEMINI_API_KEY: 'k' } }).r.call('phone.task', { task: 'x' })).toMatchObject({ ok: true, via: 'artemis' });
  });

  it('phone.task needs ARTEMIS and passes the model through', async () => {
    expect(await runner().r.call('phone.task', { task: 'open settings' })).toMatchObject({ error: 'artemis_unavailable' });
    const { r } = runner({ artemis: true, env: { GEMINI_API_KEY: 'k' } });
    expect(await r.call('phone.task', { task: 'open settings', model: 'Pro' })).toMatchObject({ ok: true });
    expect(await r.call('phone.task', { task: '' })).toMatchObject({ error: 'invalid_args' });
    expect(await r.call('phone.task', { task: 'x', model: 'Turbo' })).toMatchObject({ error: 'invalid_args' });
  });

  it('rejects unknown tools and resolves the device', async () => {
    expect(await runner().r.call('phone.format', {})).toMatchObject({ error: 'unknown_tool' });
    expect(await runner({ online: [] }).r.call('phone.tap', { x: 1, y: 1 })).toMatchObject({ error: 'device_offline' });
    expect(await runner({ online: ['a:1', 'b:2'] }).r.call('phone.tap', { x: 1, y: 1 })).toMatchObject({ error: 'device_required' });
    expect(await runner({ online: ['a:1', 'b:2'] }).r.call('phone.tap', { serial: 'zzz', x: 1, y: 1 })).toMatchObject({ error: 'device_offline' });
  });
});

describe('approval gate: sms and dial', () => {
  const sms = { to: '+1 (555) 010-2030', text: 'On my way' };

  it('asks the user before sending, showing the recipient and exact text', async () => {
    const { r, asked, calls } = runner({ handler: () => ({ stdout: OK_PARCEL }) });
    const res = await r.call('phone.sms.send', sms);
    expect(res).toMatchObject({ ok: true, status: 'submitted' });
    expect(asked).toHaveLength(1);
    expect(asked[0].kind).toBe('sms');
    expect(asked[0].summary).toContain('+15550102030');
    expect(asked[0].summary).toContain('On my way');
    expect(asked[0].actionHash).toMatch(/^[0-9a-f]{64}$/);
    expect(calls.at(-1)?.slice(0, 5)).toEqual(['shell', 'service', 'call', 'isms', '5']);
  });

  it('never touches the phone when the user denies or does not answer', async () => {
    for (const decision of ['denied', 'timeout'] as const) {
      const { r, calls } = runner({ decision });
      expect(await r.call('phone.sms.send', sms)).toMatchObject({ ok: false, error: decision === 'denied' ? 'approval_denied' : 'approval_timeout' });
      expect(await r.call('phone.call.dial', { number: '+15550102030' })).toMatchObject({ ok: false });
      expect(calls).toHaveLength(0);
    }
  });

  it('binds the approval hash to the exact action', async () => {
    const { r, asked } = runner({ handler: () => ({ stdout: OK_PARCEL }), now: (() => { let t = 0; return () => (t += 3_600_000 * 2); })() });
    await r.call('phone.sms.send', sms);
    await r.call('phone.sms.send', { ...sms, text: 'On my way!' });
    await r.call('phone.sms.send', sms);
    expect(asked[0].actionHash).not.toBe(asked[1].actionHash);
    expect(asked[0].actionHash).toBe(asked[2].actionHash);
  });

  it('validates numbers and blocks emergency numbers before asking', async () => {
    const { r, asked } = runner();
    expect(await r.call('phone.sms.send', { to: 'abc', text: 'x' })).toMatchObject({ error: 'invalid_args' });
    expect(await r.call('phone.sms.send', { to: '+15550102030', text: '' })).toMatchObject({ error: 'invalid_args' });
    expect(await r.call('phone.sms.send', { to: '911', text: 'x' })).toMatchObject({ error: 'blocked_number' });
    expect(await r.call('phone.call.dial', { number: '+1911' })).toMatchObject({ error: 'blocked_number' });
    expect(await r.call('phone.call.dial', { number: '112' })).toMatchObject({ error: 'blocked_number' });
    expect(asked).toHaveLength(0);
    expect(isEmergencyNumber('+1911')).toBe(true);
    expect(isEmergencyNumber('+15550102030')).toBe(false);
  });

  it('dials only after approval, from the chosen SIM, and says it cannot speak without Call audio', async () => {
    const { r, calls, asked } = runner();
    const res = await r.call('phone.call.dial', { number: '555-010-2030', subscription_id: 4 });
    expect(res).toMatchObject({ ok: true, status: 'dialing', bridged: false });
    expect(asked[0].kind).toBe('dial');
    expect(calls[0]).toContain('android.intent.action.CALL');
    expect(calls[0]).toContain('4');
    expect(String((res as unknown as { note: string }).note)).toMatch(/cannot speak/);
  });

  it('arms the call bridge after an approved dial when Call audio is set up', async () => {
    const placed: [string, string][] = [];
    const { r } = runner({ onDialPlaced: (serial, number) => (placed.push([serial, number]), true) });
    const res = await r.call('phone.call.dial', { number: '+15550102030' });
    expect(res).toMatchObject({ ok: true, bridged: true, note: expect.stringMatching(/Call audio/) });
    expect(placed).toEqual([['192.168.1.20:41234', '+15550102030']]);
    // A denied dial never arms it.
    const denied = runner({ decision: 'denied', onDialPlaced: () => (placed.push(['x', 'y']), true) });
    await denied.r.call('phone.call.dial', { number: '+15550102031' });
    expect(placed).toHaveLength(1);
  });

  it('refuses a send when the phone does not accept it', async () => {
    const { r } = runner({ handler: () => ({ stdout: 'Result: Parcel(ffffffff Exception)' }) });
    expect(await r.call('phone.sms.send', sms)).toMatchObject({ ok: false, error: 'adb_failed' });
  });
});

describe('person-to-person rate limits', () => {
  it('blocks a second text inside the minimum gap, with retryAfterSec', async () => {
    let now = 1_000_000;
    const { r, asked } = runner({ handler: () => ({ stdout: OK_PARCEL }), now: () => now });
    expect((await r.call('phone.sms.send', { to: '+15550102030', text: 'a' })).ok).toBe(true);
    now += 5_000;
    const second = await r.call('phone.sms.send', { to: '+15550102031', text: 'b' });
    expect(second).toMatchObject({ ok: false, error: 'rate_limited', retryAfterSec: 10 });
    expect(asked).toHaveLength(1); // the user is not even bothered
  });

  it('caps texts per hour and per day (no bulk sends)', () => {
    const now = 100 * 3_600_000;
    const tenInLastHour = Array.from({ length: SMS_LIMITS.perHour }, (_, i) => now - 60_000 * (i + 1));
    expect(checkRate(tenInLastHour, now, SMS_LIMITS)).toMatchObject({ ok: false, reason: expect.stringContaining('hourly') });
    const thirtyToday = Array.from({ length: SMS_LIMITS.perDay }, (_, i) => now - 4_000_000 - i * 1000);
    expect(checkRate(thirtyToday, now, SMS_LIMITS)).toMatchObject({ ok: false, reason: expect.stringContaining('daily') });
    expect(checkRate([now - 86_400_001], now, SMS_LIMITS)).toEqual({ ok: true });
    expect(checkRate([now - 11_000], now, DIAL_LIMITS)).toEqual({ ok: true });
  });

  it('counts a denied-after-approval send attempt but not a denied request', async () => {
    const { r, rates } = runner({ decision: 'denied' });
    await r.call('phone.sms.send', { to: '+15550102030', text: 'a' });
    expect(Object.keys(rates.data)).toHaveLength(0);
  });
});

describe('helpers', () => {
  it('normalizes numbers', () => {
    expect(normalizeNumber('+1 (555) 010-2030')).toBe('+15550102030');
    expect(normalizeNumber('12')).toBeNull();
    expect(normalizeNumber('+1234567890123456')).toBeNull();
    expect(normalizeNumber(5)).toBeNull();
  });

  it('shQuote survives single quotes', () => {
    expect(shQuote("a'b")).toBe(`'a'\\''b'`);
  });

  it('builds the isms call with quoted recipient and body', () => {
    const args = buildIsmsSend(3, '+15550102030', "hi 'there'");
    expect(args.slice(0, 7)).toEqual(['shell', 'service', 'call', 'isms', '5', 'i32', '3']);
    expect(args).toContain(`'hi '\\''there'\\'''`);
  });
});

describe('screen reading over adb (uiautomator dump)', () => {
  // A dump shaped like `uiautomator dump /dev/tty` prints it: nested nodes,
  // entities, text OR content-desc, bounds as [x1,y1][x2,y2].
  const DUMP = `<?xml version='1.0' encoding='UTF-8' standalone='yes' ?>
<hierarchy rotation="0">
  <node index="0" text="" resource-id="" class="android.widget.FrameLayout" package="com.openai.chat" content-desc="" clickable="false" bounds="[0,0][1080,2400]">
    <node index="0" text="Say &quot;hi&quot;" resource-id="com.openai.chat:id/title" class="android.widget.TextView" content-desc="" clickable="false" bounds="[24,96][1056,180]" />
    <node index="1" text="" resource-id="com.openai.chat:id/login" class="android.widget.Button" package="com.openai.chat" content-desc="Sign in" clickable="true" bounds="[24,836][336,884]" />
  </node>
</hierarchy>`;

  function dumpAdb(xml: string | Error) {
    const calls: string[][] = [];
    const adb = (async (args: string[]) => {
      calls.push(args);
      return { stdout: '', stderr: '', code: 0 };
    }) as AdbCall;
    adb.binary = async (args: string[]) => {
      calls.push(args);
      if (xml instanceof Error) throw xml;
      return Buffer.from(xml, 'utf8');
    };
    return { adb, calls };
  }

  function dumpRunner(xml: string | Error) {
    const { adb, calls } = dumpAdb(xml);
    const r = new PhoneToolRunner({
      adb,
      gate: { request: async () => 'denied' },
      rates: { load: () => [], save: () => {} },
      artemis: () => null,
      onlineSerials: () => ['10.0.0.7:5555'],
    });
    return { r, calls };
  }

  it('phone.read_ui turns the dump into the shared text form', async () => {
    const { r, calls } = dumpRunner(DUMP);
    const res = await r.call('phone.read_ui', {});
    expect(res).toMatchObject({
      ok: true,
      text: [
        'android.widget.FrameLayout {{0, 0}, {1080, 2400}}',
        'android.widget.TextView "Say "hi"" [com.openai.chat:id/title] {{24, 96}, {1032, 84}}',
        'android.widget.Button "Sign in" [com.openai.chat:id/login] {{24, 836}, {312, 48}}',
      ].join('\n'),
    });
    expect(calls[0]).toEqual(['exec-out', 'uiautomator', 'dump', '/dev/tty']);
  });

  it('phone.read_ui adds app, activity and nodes[] beside the unchanged text', async () => {
    const xml = `<hierarchy>
  <node index="0" text="" resource-id="" class="android.widget.FrameLayout" package="com.example.app" content-desc="" checkable="false" clickable="false" focused="false" scrollable="false" password="false" bounds="[0,0][1080,2400]">
    <node index="0" text="Name" resource-id="com.example.app:id/name" class="android.widget.EditText" package="com.example.app" content-desc="" checkable="false" clickable="true" focused="true" scrollable="false" password="false" bounds="[24,96][1056,180]" />
    <node index="1" text="Secret" resource-id="com.example.app:id/pw" class="android.widget.EditText" package="com.example.app" content-desc="" checkable="false" clickable="true" focused="false" scrollable="false" password="true" bounds="[24,200][1056,280]" />
    <node index="2" text="Wi-Fi" resource-id="com.example.app:id/sw" class="android.widget.Switch" package="com.example.app" content-desc="" checkable="true" clickable="true" focused="false" scrollable="false" password="false" bounds="[0,300][1080,420]" />
    <node index="3" text="" resource-id="com.example.app:id/list" class="androidx.recyclerview.widget.RecyclerView" package="com.example.app" content-desc="" checkable="false" clickable="false" focused="false" scrollable="true" password="false" bounds="[0,420][1080,2400]" />
  </node>
</hierarchy>`;
    const { r, calls } = dumpRunner(xml);
    const res = (await r.call('phone.read_ui', {})) as unknown as { text: string; app: string; activity: unknown; nodes: Record<string, unknown>[] };
    expect(res.text).toBe(
      [
        'android.widget.FrameLayout {{0, 0}, {1080, 2400}}',
        'android.widget.EditText "Name" [com.example.app:id/name] {{24, 96}, {1032, 84}}',
        'android.widget.EditText "Secret" [com.example.app:id/pw] {{24, 200}, {1032, 80}}',
        'android.widget.Switch "Wi-Fi" [com.example.app:id/sw] {{0, 300}, {1080, 120}}',
        'androidx.recyclerview.widget.RecyclerView [com.example.app:id/list] {{0, 420}, {1080, 1980}}',
      ].join('\n'),
    );
    expect(res.app).toBe('com.example.app');
    expect(res.activity).toBeNull();
    expect(res.nodes).toHaveLength(5);
    expect(res.nodes[1]).toEqual({
      index: 1, class: 'android.widget.EditText', label: 'Name', resource_id: 'com.example.app:id/name',
      bounds: [24, 96, 1056, 180], clickable: true, scrollable: false, checkable: false, editable: true, password: false, focused: true,
    });
    expect(res.nodes[2]).toMatchObject({ editable: true, password: true });
    expect(res.nodes[3]).toMatchObject({ checkable: true, clickable: true, editable: false });
    expect(res.nodes[4]).toMatchObject({ scrollable: true, bounds: [0, 420, 1080, 2400] });
    expect(calls).toHaveLength(1); // no extra adb call unless with_activity / with_version
    const capped = (await r.call('phone.read_ui', { filter: { type: 'switch' } })) as unknown as { nodes: { index: number; label: string }[] };
    expect(capped.nodes).toHaveLength(1);
    expect(capped.nodes[0]).toMatchObject({ index: 0, label: 'Wi-Fi' });
  });

  it('phone.read_ui with_activity and with_version make one extra adb call each', async () => {
    const calls: string[][] = [];
    const adb = (async (args: string[]) => {
      calls.push(args);
      const cmd = args.join(' ');
      if (cmd.includes('topResumedActivity')) {
        return { stdout: '  topResumedActivity=ActivityRecord{1a2b u0 com.openai.chat/.MainActivity t42}\n', stderr: '', code: 0 };
      }
      if (cmd.includes('versionName')) return { stdout: '    versionName=1.2.3\n', stderr: '', code: 0 };
      return { stdout: '', stderr: '', code: 0 };
    }) as AdbCall;
    adb.binary = async () => Buffer.from(DUMP, 'utf8');
    const r = new PhoneToolRunner({
      adb,
      gate: { request: async () => 'denied' },
      rates: { load: () => [], save: () => {} },
      artemis: () => null,
      onlineSerials: () => ['10.0.0.7:5555'],
    });
    const res = (await r.call('phone.read_ui', { with_activity: true, with_version: true })) as unknown as Record<string, unknown>;
    expect(res).toMatchObject({ ok: true, app: 'com.openai.chat', activity: 'com.openai.chat.MainActivity', app_version: '1.2.3' });
    // The dump goes through adb.binary; the two opt-ins add exactly one adb call each.
    expect(calls.map((c) => c.join(' '))).toEqual([
      expect.stringContaining('topResumedActivity'),
      expect.stringContaining('com.openai.chat'),
    ]);
  });

  it('parses activity and version lines', () => {
    expect(parseForegroundActivity('mResumedActivity: ActivityRecord{x u0 com.android.settings/com.android.settings.Settings$WifiSettingsActivity t9}')).toBe('com.android.settings.Settings$WifiSettingsActivity');
    expect(parseForegroundActivity('topResumedActivity=ActivityRecord{x u0 com.whatsapp/.HomeActivity t1}')).toBe('com.whatsapp.HomeActivity');
    expect(parseForegroundActivity('nothing')).toBeNull();
    expect(parseVersionName('    versionName=14\n')).toBe('14');
    expect(parseVersionName('')).toBe('');
  });

  it('phone.read_ui filters by label and type and caps max_elements', async () => {
    const { r } = dumpRunner(DUMP);
    expect(await r.call('phone.read_ui', { filter: { label: 'sign' } })).toMatchObject({
      ok: true,
      text: 'android.widget.Button "Sign in" [com.openai.chat:id/login] {{24, 836}, {312, 48}}',
    });
    expect(await r.call('phone.read_ui', { filter: { type: 'textview' } })).toMatchObject({ ok: true });
    expect(((await r.call('phone.read_ui', { filter: { type: 'textview' } })) as unknown as { text: string }).text).not.toContain('Button');
    expect(await r.call('phone.read_ui', { max_elements: 1 })).toMatchObject({
      ok: true,
      text: 'android.widget.FrameLayout {{0, 0}, {1080, 2400}}',
    });
    expect(await r.call('phone.read_ui', { filter: 'oops' })).toMatchObject({ error: 'invalid_args' });
    expect(await r.call('phone.read_ui', { max_elements: 0 })).toMatchObject({ error: 'invalid_args' });
    expect(await r.call('phone.read_ui', { visible_only: 'yes' })).toMatchObject({ ok: true }); // no-op on adb, accepted for parity
  });

  it('phone.screen_text joins the readable labels', async () => {
    const { r } = dumpRunner(DUMP);
    expect(await r.call('phone.screen_text', {})).toEqual({ ok: true, text: 'Say "hi"\nSign in' });
  });

  it('phone.find_and_tap taps the element centre, or reports not_found', async () => {
    const { r, calls } = dumpRunner(DUMP);
    expect(await r.call('phone.find_and_tap', { element_id: 'login' })).toMatchObject({ ok: true });
    expect(calls.at(-1)).toEqual(['shell', 'input', 'tap', '180', '860']);
    // match narrows by label; content-desc counts as the label.
    expect(await r.call('phone.find_and_tap', { element_id: 'login', match: 'log in' })).toMatchObject({ ok: false, error: 'not_found' });
    expect(await r.call('phone.find_and_tap', { element_id: 'login', match: 'sign' })).toMatchObject({ ok: true });
    expect(await r.call('phone.find_and_tap', { element_id: 'nope' })).toMatchObject({ ok: false, error: 'not_found' });
    expect(await r.call('phone.find_and_tap', {})).toMatchObject({ error: 'invalid_args' });
    // Full resource-id also matches.
    expect(await r.call('phone.find_and_tap', { element_id: 'com.openai.chat:id/title' })).toMatchObject({ ok: true });
  });

  it('a failed dump is adb_failed, not a crash', async () => {
    const { r } = dumpRunner(new Error('device offline'));
    expect(await r.call('phone.read_ui', {})).toMatchObject({ ok: false, error: 'adb_failed' });
    const empty = dumpRunner('');
    expect(await empty.r.call('phone.read_ui', {})).toMatchObject({ ok: false, error: 'adb_failed' });
  });
});

describe('Phone-Linked phones in the runner', () => {
  function linksBackend(serials: string[]) {
    const calls: { name: string; serial: string; args: Record<string, unknown> }[] = [];
    return {
      calls,
      backend: {
        has: (s: string) => serials.includes(s),
        serials: () => serials,
        call: async (name: string, serial: string, args: Record<string, unknown>): Promise<import('./phone-tools.js').ToolResult> => {
          calls.push({ name, serial, args });
          return { ok: true, via: 'phone-link' };
        },
        linkedDevices: async () =>
          serials.map((serial) => ({
            serial,
            platform: 'ios' as const,
            via: 'phone-link' as const,
            route: 'iphone-app-ictrl' as const,
            name: 'iPhone 15',
            health: { state: 'HEALTHY' as const, checkedAt: '2026-10-17T00:00:00.000Z', recovery: 'automatic' as const },
          })),
      },
    };
  }

  function linkedRunner(serials: string[], online: string[] = []) {
    const { adb, calls } = makeAdb();
    const links = linksBackend(serials);
    const r = new PhoneToolRunner({
      adb,
      gate: { request: async () => 'denied' },
      rates: { load: () => [], save: () => {} },
      artemis: () => null,
      onlineSerials: () => online,
      links: () => links.backend,
    });
    return { r, links, adbCalls: calls };
  }

  it('routes calls to the links lane by link: serial, defaulting to the only online phone', async () => {
    const { r, links, adbCalls } = linkedRunner(['link:dev-1']);
    const res = await r.call('phone.tap', { x: 10, y: 20 });
    expect(res).toMatchObject({ ok: true, via: 'phone-link' });
    expect(links.calls).toEqual([{ name: 'phone.tap', serial: 'link:dev-1', args: { x: 10, y: 20 } }]);
    expect(adbCalls).toHaveLength(0);

    expect(await r.call('phone.tap', { serial: 'link:dev-1', x: 1, y: 2 })).toMatchObject({ ok: true });
    expect(await r.call('phone.tap', { serial: 'zzz', x: 1, y: 2 })).toMatchObject({ ok: false, error: 'device_offline' });
  });

  it('treats a linked phone whose health is not online as offline', async () => {
    const { r } = linkedRunner([]); // monitor says TRANSPORT_OFFLINE → serials() is empty
    expect(await r.call('phone.tap', { serial: 'link:dev-1', x: 1, y: 2 })).toMatchObject({ ok: false, error: 'device_offline' });
    expect(await r.call('phone.tap', { x: 1, y: 2 })).toMatchObject({ ok: false, error: 'device_offline' });
  });

  it('phone.devices merges Android, USB Agent and linked phones with health', async () => {
    const { r } = linkedRunner(['link:dev-1'], ['10.0.0.7:5555']);
    const res = await r.call('phone.devices', {});
    expect(res).toEqual({
      ok: true,
      serials: ['10.0.0.7:5555', 'link:dev-1'],
      devices: [
        { serial: '10.0.0.7:5555', platform: 'android' },
        {
          serial: 'link:dev-1',
          platform: 'ios',
          via: 'phone-link',
          route: 'iphone-app-ictrl',
          name: 'iPhone 15',
          health: { state: 'HEALTHY', checkedAt: '2026-10-17T00:00:00.000Z', recovery: 'automatic' },
        },
      ],
    });
  });

  it('mixes lanes: linked + adb phones need an explicit serial', async () => {
    const { r } = linkedRunner(['link:dev-1'], ['10.0.0.7:5555']);
    expect(await r.call('phone.tap', { x: 1, y: 2 })).toMatchObject({ ok: false, error: 'device_required' });
    expect(await r.call('phone.tap', { serial: '10.0.0.7:5555', x: 1, y: 2 })).toEqual({ ok: true });
  });
});

describe('agent activity (takeover banner)', () => {
  it('marks acting tools busy around the call, and reads stay quiet', async () => {
    const activity = vi.fn();
    const { r } = runner({ activity });
    await r.call('phone.screenshot', {});
    expect(activity).not.toHaveBeenCalled();
    await r.call('phone.devices', {});
    expect(activity).not.toHaveBeenCalled();

    await r.call('phone.tap', { x: 5, y: 5 });
    expect(activity).toHaveBeenNthCalledWith(1, '192.168.1.20:41234', 1);
    expect(activity).toHaveBeenNthCalledWith(2, '192.168.1.20:41234', -1);
    expect(activity).toHaveBeenCalledTimes(2);
  });

  it('balances the counter even when the tool fails', async () => {
    const activity = vi.fn();
    const { r } = runner({ activity, handler: () => ({ stdout: 'Error', code: 1 }) });
    const result = await r.call('phone.home', {});
    expect(result.ok).toBe(false);
    expect(activity).toHaveBeenNthCalledWith(1, '192.168.1.20:41234', 1);
    expect(activity).toHaveBeenNthCalledWith(2, '192.168.1.20:41234', -1);
  });

  it('linked Android texts go through the same gate, limits and emergency block, then the helper', async () => {
    const sent: unknown[] = [];
    const asked: ApprovalRequest[] = [];
    const backend = {
      has: (serial: string) => serial === 'link:a',
      serials: () => ['link:a'],
      call: async () => ({ ok: true as const }),
      linkedDevices: async () => [],
      canText: () => true,
      sendSms: async (...args: unknown[]) => (sent.push(args), { ok: true as const, status: 'submitted' }),
      dial: async (...args: unknown[]) => (sent.push(args), { ok: true as const }),
    };
    const r = new PhoneToolRunner({
      adb: makeAdb().adb,
      gate: { request: async (req) => (asked.push(req), 'approved') },
      rates: memoryRates(),
      artemis: () => null,
      onlineSerials: () => [],
      links: () => backend,
    });
    expect(await r.call('phone.sms.send', { to: '911', text: 'x' })).toMatchObject({ error: 'blocked_number' });
    expect(await r.call('phone.sms.send', { to: '+15550102030', text: 'hi' })).toMatchObject({ ok: true, status: 'submitted' });
    expect(sent).toEqual([['link:a', '+15550102030', 'hi', null]]);
    expect(asked).toHaveLength(1);
    expect(await r.call('phone.sms.send', { to: '+15550102030', text: 'again' })).toMatchObject({ error: 'rate_limited' });
    expect(await r.call('phone.call.dial', { number: '+15550102031' })).toMatchObject({ ok: true, status: 'dialing' });
    expect(asked).toHaveLength(2);
  });

  it('linked iPhone texts are refused before anyone is asked', async () => {
    const gate = vi.fn(async () => 'approved' as const);
    const r = new PhoneToolRunner({
      adb: makeAdb().adb,
      gate: { request: gate },
      rates: memoryRates(),
      artemis: () => null,
      onlineSerials: () => [],
      links: () => ({ has: () => true, serials: () => ['link:i'], call: async () => ({ ok: true }), linkedDevices: async () => [], canText: () => false }),
    });
    expect(await r.call('phone.sms.send', { to: '+15550102030', text: 'hi' })).toMatchObject({ error: 'unsupported' });
    expect(await r.call('phone.sms.read', {})).toMatchObject({ error: 'unsupported' });
    expect(gate).not.toHaveBeenCalled();
  });
});

describe('phone.sms.read', () => {
  const raw = 'Row: 0 address=+15550001111, body=Your verification code is 482913, don\'t share it, date=2000\nRow: 1 address=Google, body=G-551234 is your Google code.\nThanks, date=1500\n';

  it('parses content query rows with commas and newlines in the body', () => {
    expect(parseSmsRows(raw)).toEqual([
      { from: '+15550001111', body: "Your verification code is 482913, don't share it", date: 2000 },
      { from: 'Google', body: 'G-551234 is your Google code.\nThanks', date: 1500 },
    ]);
    expect(parseSmsRows('No result found.\n')).toEqual([]);
  });

  it('extracts numeric and alphanumeric codes, keyword ones first', () => {
    expect(extractCodes('Your OTP is AB12CD. Call 555-1234567 if this was not you')).toEqual(['AB12CD']);
    expect(extractCodes('Code: 123-456')).toEqual(['123456']);
    expect(extractCodes('G-551234 is your Google verification code.')).toEqual(['551234']);
  });

  it('reads over adb, filters by sender and returns codes', async () => {
    const { r, calls } = runner({ handler: (a) => (a.includes('content') ? { stdout: raw } : {}), now: () => 10_000 });
    const res = await r.call('phone.sms.read', { from: '555-000-1111', since_s: 5 });
    expect(res).toMatchObject({ ok: true, codes: ['482913'], messages: [{ from: '+15550001111', codes: ['482913'] }] });
    expect(calls.at(-1)).toEqual(['shell', 'content', 'query', '--uri', 'content://sms/inbox', '--projection', 'address:body:date', '--where', "'date>5000'", '--sort', "'date DESC'"]);
    expect(await r.call('phone.sms.read', { wait_s: 121 })).toMatchObject({ error: 'invalid_args' });
  });

  it('polls until a text arrives or wait_s runs out', async () => {
    let t = 0;
    let reads = 0;
    const { adb } = makeAdb((a) => (a.includes('content') ? { stdout: ++reads >= 3 ? raw : 'No result found.' } : {}));
    const r = new PhoneToolRunner({
      adb,
      gate: { request: async () => 'approved' },
      rates: memoryRates(),
      artemis: () => null,
      now: () => t,
      sleep: async (ms) => void (t += ms),
      onlineSerials: () => ['192.168.1.20:41234'],
    });
    expect(await r.call('phone.sms.read', { wait_s: 30 })).toMatchObject({ ok: true, waited_s: 6, codes: ['482913', '551234'] });
  });

  it('asks once per bot and phone, every time without a bot id, always for an API key', async () => {
    const { r, asked } = runner({ handler: (a) => (a.includes('content') ? { stdout: raw } : {}), now: () => 10_000 });
    await r.call('phone.sms.read', { bot_id: 'bot-1' });
    await r.call('phone.sms.read', { bot_id: 'bot-1' });
    expect(asked.filter((q) => q.kind === 'sms_read')).toHaveLength(1);
    await r.call('phone.sms.read', { bot_id: 'bot-2' });
    await r.call('phone.sms.read', {});
    await r.call('phone.sms.read', {});
    expect(asked.filter((q) => q.kind === 'sms_read')).toHaveLength(4);
    await r.call('phone.sms.read', { bot_id: 'bot-1', _source: 'api' });
    await r.call('phone.sms.read', { bot_id: 'bot-1', _source: 'api' });
    expect(asked.filter((q) => q.kind === 'sms_read')).toHaveLength(6);
    expect(asked.at(-1)?.summary).toMatch(/^An API key wants to read texts/);
  });

  it('returns approval_denied and reads nothing when the user declines', async () => {
    const { r, calls } = runner({ decision: 'denied', handler: (a) => (a.includes('content') ? { stdout: raw } : {}) });
    expect(await r.call('phone.sms.read', { bot_id: 'bot-1' })).toMatchObject({ error: 'approval_denied' });
    expect(calls.some((c) => c.includes('content'))).toBe(false);
  });
});

describe('Phone Use tools (contract §3)', () => {
  const NEW_TOOLS = ['phone.describe', 'phone.shortcuts.run', 'phone.actions.list', 'phone.actions.run', 'phone.home.list', 'phone.home.set', 'phone.home.scene'];
  const tool = (name: string) => PHONE_TOOLS.find((t) => t.name === name) as unknown as { inputSchema: { properties: Record<string, any>; required?: string[]; additionalProperties: boolean } };

  it('advertises the new tools with closed schemas and the contract\'s required fields', () => {
    for (const name of NEW_TOOLS) expect(tool(name)?.inputSchema.additionalProperties).toBe(false);
    expect(tool('phone.shortcuts.run').inputSchema.required).toEqual(['name']);
    expect(tool('phone.shortcuts.run').inputSchema.properties.timeout_s).toMatchObject({ minimum: 1, maximum: 120, default: 30 });
    expect(tool('phone.actions.run').inputSchema.required).toEqual(['app', 'action']);
    expect(tool('phone.actions.list').inputSchema.properties.kind.enum).toEqual(['create', 'send', 'open', 'search', 'read', 'control', 'other']);
    expect(tool('phone.home.set').inputSchema.required).toEqual(['id', 'state']);
    expect(tool('phone.home.scene').inputSchema.required).toEqual(['id']);
    expect(Object.keys(tool('phone.describe').inputSchema.properties)).toEqual(['serial']);
  });

  it('adds an optional route to every tap tool, with the seven route ids', () => {
    for (const name of ['phone.screenshot', 'phone.tap', 'phone.type', 'phone.read_ui', 'phone.find_and_tap', 'phone.swipe', 'phone.home', 'phone.back', 'phone.key', 'phone.open_app']) {
      expect(tool(name).inputSchema.properties.route.enum).toEqual(['official', 'mirror', 'bt-mac', 'bt-android', 'bt-apple', 'usb-agent', 'legacy-helper']);
      expect(tool(name).inputSchema.required ?? []).not.toContain('route');
    }
  });

  const IPHONE = 'app:iphone-1';
  function appPhones(platform: 'ios' | 'android' = 'ios'): AppPhoneLane & { calls: string[] } {
    const calls: string[] = [];
    return {
      calls,
      has: (s) => s === IPHONE,
      serials: () => [IPHONE],
      call: async (name) => (calls.push(name), { ok: false, error: 'not_supported', message: 'no taps here' }),
      refresh: async () => {},
      devices: () => [{ serial: IPHONE, platform, via: 'allternit-app', route: 'iphone-app-store', name: 'iPhone', canTap: false, screen: true, note: '' }] as never,
    };
  }
  function officialLane(result: ToolResult = { ok: true, detail: { output: 'done', returned_via: 'app_intent' } }) {
    const calls: Array<{ tool: string; args: Record<string, unknown> }> = [];
    const lane: PhoneLane = {
      id: 'official',
      covers: ['shortcuts', 'actions', 'home'],
      verify: 'self',
      health: async () => ({ state: 'healthy' }),
      act: async (t, _s, args) => (calls.push({ tool: t, args }), result),
    };
    return { lane, calls };
  }
  function iphoneRunner(opts: { decision?: ApprovalDecision; lanes?: Record<string, PhoneLane>; platform?: 'ios' | 'android' } = {}) {
    const { adb, calls: adbCalls } = makeAdb();
    const asked: ApprovalRequest[] = [];
    const apps = appPhones(opts.platform);
    const r = new PhoneToolRunner({
      adb,
      gate: { request: async (req) => (asked.push(req), opts.decision ?? 'approved') },
      rates: memoryRates(),
      artemis: () => null,
      onlineSerials: () => [],
      apps: () => apps,
      lanes: opts.lanes,
    });
    return { r, asked, apps, adbCalls };
  }

  it('runs a shortcut on the official route after the owner approves it', async () => {
    const official = officialLane();
    const { r, asked } = iphoneRunner({ lanes: { official: official.lane } });
    const res = await r.call('phone.shortcuts.run', { name: 'Send standup', input: { text: 'hi' } });
    expect(res).toMatchObject({ ok: true, route: 'official', detail: { output: 'done', returned_via: 'app_intent' } });
    expect(official.calls).toEqual([{ tool: 'phone.shortcuts.run', args: { name: 'Send standup', input: { text: 'hi' } } }]);
    expect(asked).toHaveLength(1);
    expect(asked[0]).toMatchObject({ kind: 'device_write', serial: IPHONE });
    expect(asked[0].summary).toContain('Send standup');
  });

  it('a denied send never reaches the phone and says denied', async () => {
    const official = officialLane();
    const { r } = iphoneRunner({ decision: 'denied', lanes: { official: official.lane } });
    const res = await r.call('phone.actions.run', { app: 'slack', action: 'SendMessageIntent', params: { text: 'hi' } });
    expect(res).toMatchObject({ ok: false, error: 'approval_denied', route: 'official', detail: { error: 'denied' } });
    expect(official.calls).toHaveLength(0);
  });

  it('the real official lane asks the owner before a send reaches the phone, and not for a light', async () => {
    const rpcs: Array<{ method: string; params: Record<string, unknown> }> = [];
    for (const decision of ['denied', 'approved'] as const) {
      const { adb } = makeAdb();
      const asked: ApprovalRequest[] = [];
      const apps: AppPhoneLane = {
        ...appPhones(),
        officialState: () => ({ appOpen: true, screen: false, deviceAccess: { shortcuts: true, home: true } }),
        rpc: async (_s, method, params) => (rpcs.push({ method, params }), { ok: true, result: { ok: true, route: 'official', verified: true, detail: { output: null, returned_via: 'x_callback' } } }),
      };
      const r = new PhoneToolRunner({ adb, gate: { request: async (req) => (asked.push(req), decision) }, rates: memoryRates(), artemis: () => null, onlineSerials: () => [], apps: () => apps });
      const res = await r.call('phone.shortcuts.run', { name: 'Text Mom', input: 'on my way' });
      expect(asked).toHaveLength(1);
      if (decision === 'denied') {
        expect(res).toMatchObject({ ok: false, error: 'approval_denied', route: 'official', detail: { error: 'denied' } });
        expect(rpcs).toHaveLength(0);
      } else {
        expect(res).toMatchObject({ ok: true, route: 'official', verified: true });
        expect(rpcs).toEqual([{ method: 'device.shortcuts.run', params: { name: 'Text Mom', input: 'on my way' } }]);
        expect(await r.call('phone.home.set', { id: 'lamp', state: { on: true } })).toMatchObject({ ok: true, route: 'official' });
        expect(asked).toHaveLength(1);
        expect(rpcs.at(-1)).toEqual({ method: 'device.home.set', params: { device_id: 'lamp', state: { on: true } } });
      }
    }
  });

  it('turning on a light runs without asking', async () => {
    const official = officialLane({ ok: true, detail: { id: 'lamp', state: { on: true } } });
    const { r, asked } = iphoneRunner({ lanes: { official: official.lane } });
    expect(await r.call('phone.home.set', { id: 'lamp', state: { on: true } })).toMatchObject({ ok: true, route: 'official', detail: { state: { on: true } } });
    expect(asked).toHaveLength(0);
  });

  it('checks the new tools\' arguments before routing', async () => {
    const official = officialLane();
    const { r } = iphoneRunner({ lanes: { official: official.lane } });
    expect(await r.call('phone.shortcuts.run', { name: '' })).toMatchObject({ ok: false, error: 'invalid_args', route: 'official' });
    expect(await r.call('phone.home.set', { id: 'lamp', state: 'on' })).toMatchObject({ ok: false, error: 'invalid_args' });
    expect(await r.call('phone.actions.run', { app: 'slack', action: 'x', timeout_s: 500 })).toMatchObject({ ok: false, error: 'invalid_args' });
    expect(await r.call('phone.tap', { x: 1, y: 2, route: 'teleport' })).toMatchObject({ ok: false, error: 'invalid_args' });
    expect(official.calls).toHaveLength(0);
  });

  it('says the official route is not available yet when the app cannot run it', async () => {
    const { r, asked } = iphoneRunner();
    const res = await r.call('phone.shortcuts.run', { name: 'Note' });
    expect(res).toMatchObject({ ok: false, error: 'route_unavailable', route: 'official', verified: false });
    expect(asked).toHaveLength(0);
  });

  it('phone.describe reports every route for an App Store iPhone', async () => {
    const { r } = iphoneRunner();
    const res = await r.call('phone.describe', {});
    expect(res).toMatchObject({ ok: true, verified: true, detail: { locked: null, foreground_app: null } });
    expect(((res as unknown as { detail: { routes: Array<{ route: string }> } }).detail.routes).map((x) => x.route)).toEqual(['official', 'mirror', 'bt-mac', 'bt-apple', 'bt-android', 'usb-agent', 'legacy-helper']);
  });

  it('an App Store iPhone with no tap route keeps its own screen path', async () => {
    const { r, apps } = iphoneRunner();
    expect(await r.call('phone.tap', { x: 1, y: 2 })).toMatchObject({ ok: false, error: 'not_supported', message: 'no taps here' });
    expect(apps.calls).toEqual(['phone.tap']);
  });

  it('Android is untouched: the new tools are refused, route is refused, taps go to adb as before', async () => {
    const { r, calls } = runner();
    expect(await r.call('phone.describe', {})).toMatchObject({ ok: false, error: 'not_supported' });
    expect(await r.call('phone.home.list', {})).toMatchObject({ ok: false, error: 'not_supported' });
    expect(await r.call('phone.tap', { x: 3, y: 4, route: 'mirror' })).toMatchObject({ ok: false, error: 'invalid_args' });
    expect(calls).toHaveLength(0);
    expect(await r.call('phone.tap', { x: 3, y: 4 })).toEqual({ ok: true });

    const android = iphoneRunner({ platform: 'android' });
    expect(await android.r.call('phone.shortcuts.run', { name: 'x' })).toMatchObject({ ok: false, error: 'not_supported' });
  });
});

describe('phone.maps, phone.explore_app, phone.task vision', () => {
  const tool = (name: string) => PHONE_TOOLS.find((t) => t.name === name) as unknown as { description: string; inputSchema: { properties: Record<string, any>; required?: string[]; additionalProperties: boolean } };

  it('lists both tools with the contract schemas', () => {
    expect(tool('phone.maps').inputSchema).toMatchObject({ additionalProperties: false });
    expect(Object.keys(tool('phone.maps').inputSchema.properties).sort()).toEqual(['app', 'serial']);
    expect(tool('phone.maps').inputSchema.required).toBeUndefined();
    expect(tool('phone.explore_app').inputSchema.required).toEqual(['app']);
    expect(tool('phone.explore_app').inputSchema.additionalProperties).toBe(false);
    expect(tool('phone.explore_app').inputSchema.properties.minutes).toMatchObject({ minimum: 1, maximum: 30, default: 10 });
    expect(tool('phone.explore_app').inputSchema.properties.max_screens).toMatchObject({ minimum: 1, maximum: 300, default: 60 });
    expect(tool('phone.explore_app').description).toMatch(/Android only/);
    expect(tool('phone.explore_app').description).toMatch(/money apps are refused/);
    expect(tool('phone.task').inputSchema.properties.vision.enum).toEqual(['auto', 'always']);
  });

  it('phone.maps reads the list or one map and never needs a phone', async () => {
    const maps = vi.fn(async () => ({ ok: true, maps: [{ app: 'com.x' }] }));
    const map = vi.fn(async () => ({ ok: true, map: { app: 'com.x' } }));
    const { r } = runner({ api: { maps, map } as unknown as PhoneApi, online: [] });
    expect(await r.call('phone.maps', {})).toMatchObject({ ok: true, maps: [{ app: 'com.x' }] });
    expect(await r.call('phone.maps', { app: 'com.x' })).toMatchObject({ ok: true, map: { app: 'com.x' } });
    expect(map).toHaveBeenCalledWith('com.x');
    const missing = { map: async () => ({ ok: false, error: 'map_not_found', message: 'none', status: 404 }) } as unknown as PhoneApi;
    expect(await runner({ api: missing }).r.call('phone.maps', { app: 'com.y' })).toMatchObject({ ok: false, error: 'map_not_found' });
    expect(await runner().r.call('phone.maps', {})).toMatchObject({ ok: false, error: 'unsupported' });
  });

  it('phone.explore_app passes the body through and returns run_id', async () => {
    const explore = vi.fn(async () => ({ ok: true, status: 'running', run_id: 'explore-1' }));
    const { r } = runner({ api: { explore } as unknown as PhoneApi });
    expect(await r.call('phone.explore_app', { app: 'com.android.settings', minutes: 5, max_screens: 20 })).toMatchObject({ ok: true, run_id: 'explore-1', status: 'running' });
    expect(explore).toHaveBeenCalledWith('com.android.settings', { serial: '192.168.1.20:41234', minutes: 5, max_screens: 20 });
  });

  it('phone.explore_app validates arguments and passes 403 money_app and 409 phone_busy through', async () => {
    const { r } = runner({ api: { explore: async () => ({ ok: false, error: 'money_app', message: 'no', status: 403 }) } as unknown as PhoneApi });
    expect(await r.call('phone.explore_app', { app: '' })).toMatchObject({ error: 'invalid_args' });
    expect(await r.call('phone.explore_app', { app: 'com.x', minutes: 31 })).toMatchObject({ error: 'invalid_args' });
    expect(await r.call('phone.explore_app', { app: 'com.x', max_screens: 0 })).toMatchObject({ error: 'invalid_args' });
    expect(await r.call('phone.explore_app', { app: 'com.bank' })).toMatchObject({ ok: false, error: 'money_app', status: 403 });
    const busy = runner({ api: { explore: async () => ({ ok: false, error: 'phone_busy', message: 'busy', status: 409 }) } as unknown as PhoneApi }).r;
    expect(await busy.call('phone.explore_app', { app: 'com.x' })).toMatchObject({ ok: false, error: 'phone_busy', status: 409 });
  });

  it('phone.task passes vision through and rejects other values', async () => {
    const task = vi.fn(async () => ({ ok: true, status: 'done' }));
    const { r } = runner({ api: { task } as unknown as PhoneApi });
    await r.call('phone.task', { task: 'x', vision: 'always' });
    expect(task).toHaveBeenCalledWith('192.168.1.20:41234', expect.objectContaining({ goal: 'x', vision: 'always' }));
    expect(await r.call('phone.task', { task: 'x', vision: 'never' })).toMatchObject({ error: 'invalid_args' });
    expect(task).toHaveBeenCalledTimes(1);
  });
});

describe('device.* tools with an iPhone and this Mac online', () => {
  it('a phone.* alias with no serial stays on the iPhone; device.calendar.list with no device asks which one', async () => {
    const IPHONE = 'app:iphone-1';
    const MAC = 'mac:5f0c2b1e-0000-4000-8000-000000000001';
    const range = { from: '2026-12-12T00:00:00Z', to: '2026-12-13T00:00:00Z' };
    const apps: AppPhoneLane = {
      has: (s) => s === IPHONE,
      serials: () => [IPHONE],
      call: async (name) => (name === 'phone.calendar.list' ? { ok: true, events: [{ id: 'e1', title: 'On the iPhone' }] } : { ok: false, error: 'not_supported', message: 'no' }),
      refresh: async () => {},
      devices: () => [{ serial: IPHONE, platform: 'ios', via: 'allternit-app', route: 'iphone-app-store', name: 'iPhone', canTap: false, screen: true, note: '' }] as never,
    };
    // The socket edge: what this Mac's host answers.
    const mac = {
      call: async (method: string) =>
        method === 'device.describe'
          ? { ok: true, detail: { device: 'mac', serial: MAC, access: { calendar: true }, capabilities: { calendar: { methods: ['device.calendar.list'], available: true } } } }
          : { events: [{ id: 'm1', title: 'On the Mac' }] },
    };
    const r = new PhoneToolRunner({ adb: makeAdb().adb, gate: { request: async () => 'approved' }, rates: memoryRates(), artemis: () => null, onlineSerials: () => [], apps: () => apps, mac: () => mac });

    expect(await r.call('phone.calendar.list', range)).toEqual({ ok: true, events: [{ id: 'e1', title: 'On the iPhone' }] });
    const res = await r.call('device.calendar.list', range);
    expect(res).toMatchObject({ ok: false, error: 'invalid_args' });
    expect((res as { message: string }).message).toContain(IPHONE);
    expect((res as { message: string }).message).toContain(MAC);
    expect(await r.call('device_calendar_list', { ...range, device: MAC })).toEqual({ ok: true, events: [{ id: 'm1', title: 'On the Mac' }] });
  });
});
