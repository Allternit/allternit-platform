import { mkdtemp, mkdir, readdir, writeFile } from 'node:fs/promises';
import { existsSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { promisify } from 'node:util';
import { beforeEach, describe, expect, it, vi } from 'vitest';

// Fake ditto/codesign/PlistBuddy: ditto "extracts" a bundle, the rest pass.
const exec = vi.hoisted(() => ({ calls: [] as string[][] }));
vi.mock('node:child_process', () => {
  const execFile: any = (file: string, args: string[], _o: unknown, cb: (...a: unknown[]) => void) => cb(null, '', '');
  execFile[Symbol.for('nodejs.util.promisify.custom')] = async (file: string, args: string[]) => {
    exec.calls.push([file, ...args]);
    if (file.endsWith('ditto')) {
      const { mkdirSync, writeFileSync } = await import('node:fs');
      const app = join(args[args.length - 1], 'Allternit Desktop.app', 'Contents', 'Resources');
      mkdirSync(app, { recursive: true });
      writeFileSync(join(app, 'new.txt'), 'new');
    }
    if (file.endsWith('PlistBuddy')) {
      return { stdout: args[1].includes('CFBundleIdentifier') ? 'com.allternit.desktop\n' : '1.1.35\n', stderr: '' };
    }
    return { stdout: '', stderr: '' };
  };
  return { execFile };
});

import { stageMacUpdate } from './mac-app-swap.js';

const log = { info: vi.fn(), warn: vi.fn(), error: vi.fn() };
void promisify;

describe('stageMacUpdate', () => {
  beforeEach(() => {
    exec.calls.length = 0;
  });

  it('stages when a leftover non-empty Contents/Resources exists in the stage folder', async () => {
    const base = await mkdtemp(join(tmpdir(), 'mac-swap-'));
    const stageRoot = join(base, 'staged');
    const leftover = join(stageRoot, 'Allternit Desktop.app', 'Contents', 'Resources');
    await mkdir(leftover, { recursive: true });
    await writeFile(join(leftover, 'old.bin'), 'old');
    await mkdir(join(base, 'staged.stale-1'), { recursive: true });

    const staged = await stageMacUpdate({
      zipPath: join(base, 'update.zip'),
      stageRoot,
      expectedVersion: '1.1.35',
      currentBundle: '/Applications/Allternit Desktop.app',
      log,
    });

    expect(staged).toBe(join(stageRoot, 'Allternit Desktop.app'));
    expect(existsSync(join(leftover, 'old.bin'))).toBe(false);
    expect(existsSync(join(leftover, 'new.txt'))).toBe(true);
    // Stale folders from an earlier run are deleted.
    expect((await readdir(base)).filter((n) => n.startsWith('staged.stale-'))).toEqual([]);
  });
});
