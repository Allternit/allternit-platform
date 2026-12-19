import { describe, expect, it, vi } from 'vitest';

vi.mock('electron', () => ({ BrowserWindow: vi.fn(), ipcMain: { on: vi.fn() }, screen: {} }));
vi.mock('./security.js', () => ({ isTrustedAppUrl: () => false }));
import { parseVoiceFloat } from './voice-float.js';

const valid = { token: '0'.repeat(36), phase: 'listening', side: 'left', muted: false, active: true };

describe('Desktop voice mirror', () => {
  it('retains only display flags and the return token', () => {
    expect(parseVoiceFloat({ ...valid, transcript: 'private', tool: 'private', botName: 'private' })).toEqual(valid);
  });

  it.each([{ phase: 'constructor' }, { phase: 'ended' }, { phase: '<b>' }, { token: 'not-a-token' },
    { active: 1 }, { muted: 'yes' }, { side: 'bottom' }])('rejects unsupported state %o', (bad) => {
    expect(parseVoiceFloat({ ...valid, ...bad })).toBeNull();
  });
});
