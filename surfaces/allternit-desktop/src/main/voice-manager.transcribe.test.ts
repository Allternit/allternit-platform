import { afterEach, describe, expect, it, vi } from 'vitest';

let locale = 'en-US';

vi.mock('electron', () => ({
  app: {
    isPackaged: false,
    getPath: () => '/tmp/allternit-voice-test',
    getAppPath: () => '/tmp',
    getLocale: () => locale,
  },
  BrowserWindow: { getAllWindows: () => [] },
  ipcMain: { handle: vi.fn() },
}));
vi.mock('electron-log', () => ({ default: { info: vi.fn(), warn: vi.fn(), error: vi.fn() } }));
vi.mock('./process-lifeline.js', () => ({ spawnSidecar: vi.fn() }));

import { voiceManager } from './voice-manager.js';

const wav = new Uint8Array([0x52, 0x49, 0x46, 0x46]);

const catalog = {
  languagePack: { en: 'en-es-it-pt', ar: 'ar', 'zh-Hant': 'zh' },
  languageAliases: { 'zh-TW': 'zh-Hant' },
};
let packs: { name: string; state: string; download_bytes?: number }[] = [];

function sidecar(status: number, body: unknown) {
  const fetchMock = vi.fn(async (url: string) => {
    if (String(url).endsWith('/health')) return new Response('{}', { status: 200 });
    if (String(url).endsWith('/v1/speech/catalog')) return Response.json({ localStt: { tinyasr: catalog } });
    if (String(url).endsWith('/v1/models')) return Response.json({ packs });
    return new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } });
  });
  vi.stubGlobal('fetch', fetchMock);
  return fetchMock;
}

describe('voice-manager transcribe (Desktop dictation -> POST /v1/stt)', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    locale = 'en-US';
    packs = [];
  });

  const sent = (fetchMock: ReturnType<typeof sidecar>) => {
    const call = fetchMock.mock.calls.find(([u]) => String(u).endsWith('/v1/stt')) as unknown as [
      string,
      { body: FormData },
    ];
    return call[1].body.get('language');
  };

  it.each([
    [undefined, 'ar-EG', 'ar'],
    [undefined, 'zh-TW', 'zh-TW'],
    ['ar-EG', 'en-US', 'ar-EG'],
  ])('sends language %s / locale %s as %s', async (language, appLocale, expected) => {
    locale = appLocale;
    const fetchMock = sidecar(200, { text: '' });
    (voiceManager as unknown as { isHealthy: () => Promise<boolean> }).isHealthy = async () => true;
    await voiceManager.transcribe(wav, language ? { language } : undefined);
    expect(sent(fetchMock)).toBe(expected);
  });

  it('passes language errors through with their code', async () => {
    sidecar(422, { error: 'no Somali', code: 'language_unavailable', language: 'so', managed_route: 'azure' });
    (voiceManager as unknown as { isHealthy: () => Promise<boolean> }).isHealthy = async () => true;
    await expect(voiceManager.transcribe(wav, { language: 'so' })).resolves.toEqual({
      error: 'no Somali',
      code: 'language_unavailable',
      language: 'so',
      managedRoute: 'azure',
    });
  });

  it('keeps the Apple helper only until the language has a TinyASR pack', async () => {
    sidecar(200, {});
    (voiceManager as unknown as { isHealthy: () => Promise<boolean> }).isHealthy = async () => true;
    packs = [{ name: 'tinyasr-zh', state: 'ready' }];
    await expect(voiceManager.startNativeDictation({ language: 'zh-TW' })).resolves.toEqual({
      success: false,
      error: 'tinyasr-pack-installed',
    });
    const has = (voiceManager as unknown as { hasTinyAsrPack: (l: string) => Promise<boolean> }).hasTinyAsrPack.bind(
      voiceManager,
    );
    await expect(has('en')).resolves.toBe(false);
    await expect(has('so')).resolves.toBe(false);
  });

  it('posts the wav to the sidecar /v1/stt and returns the text', async () => {
    const fetchMock = sidecar(200, { text: ' hello world ' });
    const vm = voiceManager as unknown as { isHealthy: () => Promise<boolean> };
    vm.isHealthy = async () => true;
    await expect(voiceManager.transcribe(wav)).resolves.toEqual({ text: 'hello world' });
    const call = fetchMock.mock.calls.find(([u]) => String(u).endsWith('/v1/stt'));
    expect(call).toBeTruthy();
  });

  it('first use: passes the "voice pack downloading" message to the UI, not a generic failure', async () => {
    sidecar(503, {
      error: 'Downloading the voice pack (39 MB)… try again in a moment.',
      code: 'voice_pack_downloading',
      pack: 'small',
    });
    const vm = voiceManager as unknown as { isHealthy: () => Promise<boolean> };
    vm.isHealthy = async () => true;
    const result = await voiceManager.transcribe(wav);
    expect(result.status).toBe('downloading');
    expect(result.error).toBe('Downloading the voice pack (39 MB)… try again in a moment.');
    expect(result.error).not.toMatch(/HTTP 503/);
  });

  it('other sidecar failures still report the HTTP status and detail', async () => {
    sidecar(503, { error: 'model failed to load' });
    const vm = voiceManager as unknown as { isHealthy: () => Promise<boolean> };
    vm.isHealthy = async () => true;
    const result = await voiceManager.transcribe(wav);
    expect(result.error).toBe('Voice sidecar HTTP 503: model failed to load');
    expect(result.status).toBeUndefined();
  });
});
