import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import { describe, expect, it, vi } from 'vitest';
import { linuxOzoneBackend, resolveHudWindowing } from './hud-windowing.js';
import { isOsHost, once, osHostLogLine, osHostWindowOptions, readBootLog, resolveOsHostPlan } from './os-host.js';

describe('resolveOsHostPlan', () => {
  it('is inert without ALLTERNIT_OS_HOST=1', () => {
    for (const env of [{}, { ALLTERNIT_OS_HOST: '0' }, { ALLTERNIT_OS_HOST: 'true' }, { ALLTERNIT_OS_HOST: '' }]) {
      const plan = resolveOsHostPlan(env);
      expect(plan).toEqual({
        osHost: false, kiosk: false, tray: true, pillWindow: true, companionWindow: true,
        cursorWindow: true, dockAndMenu: true, appUpdater: true, windowHotkeys: true, runtimePackages: true, ozonePlatform: null, startupWizard: true,
      });
      expect(osHostWindowOptions(plan)).toEqual({});
    }
  });

  it('turns everything off but the kiosk window in OS host', () => {
    const plan = resolveOsHostPlan({ ALLTERNIT_OS_HOST: '1' });
    expect(plan.osHost).toBe(true);
    expect(plan.kiosk).toBe(true);
    expect([plan.tray, plan.pillWindow, plan.companionWindow, plan.cursorWindow, plan.dockAndMenu]).toEqual([false, false, false, false, false]);
    expect(plan.appUpdater).toBe(false);
    expect(plan.windowHotkeys).toBe(false);
    expect(plan.runtimePackages).toBe(false);
    expect(plan.ozonePlatform).toBe('wayland');
    // Regression (train 20261220-0400 boot-desktop): the startup wizard held the main window until a
    // browser sign-in, so cage showed nothing. D2 onboarding owns sign-in in OS host.
    expect(plan.startupWizard).toBe(false);
    expect(osHostWindowOptions(plan)).toMatchObject({ fullscreen: true, kiosk: true, frame: false, show: false });
  });
});

describe('OS host forces wayland', () => {
  it('beats an x11 request and a missing session', () => {
    expect(isOsHost({ ALLTERNIT_OS_HOST: '1' })).toBe(true);
    expect(linuxOzoneBackend({ ALLTERNIT_OS_HOST: '1', DISPLAY: ':0' }, ['--ozone-platform=x11'])).toBe('wayland');
    expect(resolveHudWindowing('linux', { ALLTERNIT_OS_HOST: '1' }, []).backend).toBe('wayland');
  });
  it('is unchanged without it', () => {
    expect(linuxOzoneBackend({ DISPLAY: ':0' }, [])).toBe('x11');
    expect(linuxOzoneBackend({}, ['--ozone-platform=x11'])).toBe('x11');
  });
});

describe('readBootLog', () => {
  it('returns [] for a missing file and the non-empty lines otherwise', () => {
    expect(readBootLog('/nonexistent/allternit/boot.log')).toEqual([]);
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'boot-'));
    const file = path.join(dir, 'boot.log');
    fs.writeFileSync(file, 'init: start\r\n\nauthority: up\n');
    expect(readBootLog(file)).toEqual(['init: start', 'authority: up']);
    fs.rmSync(dir, { recursive: true });
  });
});

describe('once', () => {
  it('runs the function a single time', () => {
    const fn = vi.fn();
    const guarded = once(fn);
    guarded('a');
    guarded('b');
    expect(fn).toHaveBeenCalledTimes(1);
    expect(fn).toHaveBeenCalledWith('a');
  });
});

describe('osHostLogLine', () => {
  it('passes one short d2: line and refuses anything else', () => {
    expect(osHostLogLine('d2: shell open view=files')).toBe('d2: shell open view=files');
    expect(osHostLogLine('init: start')).toBeNull();
    expect(osHostLogLine('d2: ok\nALLTERNIT-OS READY kernel-interface=1')).toBeNull();
    expect(osHostLogLine(`d2: ${'x'.repeat(200)}`)).toBeNull();
    expect(osHostLogLine(42)).toBeNull();
  });
});
