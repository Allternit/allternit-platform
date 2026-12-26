import { describe, expect, it } from 'vitest';
import {
  createDoubleEscape,
  createGlobalHotkey,
  createHotkeyClaims,
  createIslandHotkey,
  createLiveTypeToggle,
  islandHotkeyLabel,
  migrateIslandDefault,
  toAccelerator,
  type HotkeyOwner,
  type IslandHotkeyDeps,
} from './island-hotkey.js';

const ISLAND = { default: 'alt+shift+space', fallback: 'ctrl+alt+shift+space' };

/** A fake OS keyboard: `taken` keys belong to another app; `held` are ours. */
function fakeOs(opts: { taken?: string[]; saved?: string; platform?: string; sessionType?: string } = {}) {
  const taken = new Set(opts.taken ?? []);
  const held = new Set<string>();
  const notices: string[] = [];
  let saved = opts.saved;
  let noticeFor: string | undefined;
  const deps: IslandHotkeyDeps = {
    platform: opts.platform ?? 'darwin',
    sessionType: opts.sessionType,
    register: (accel) => {
      if (taken.has(accel) || held.has(accel)) return false;
      held.add(accel);
      return true;
    },
    unregister: (accel) => { held.delete(accel); },
    readSaved: () => saved,
    save: (v) => { saved = v; },
    readNoticeShownFor: () => noticeFor,
    saveNoticeShownFor: (v) => { noticeFor = v; },
    notify: (_title, body) => { notices.push(body); },
    onPress: () => {},
  };
  return { deps, held, taken, notices, saved: () => saved };
}

describe('island bar hotkey', () => {
  it('registers ⌥⇧Space by default', () => {
    const os = fakeOs();
    const s = createIslandHotkey(os.deps).start();
    expect(s).toEqual({ shortcut: 'alt+shift+space', active: 'alt+shift+space', reason: 'ok', ...ISLAND });
    expect([...os.held]).toEqual(['Alt+Shift+Space']);
    expect(os.notices).toEqual([]);
  });

  it('falls back to ⌃⌥⇧Space when another app holds ⌥⇧Space, and says so once', () => {
    const os = fakeOs({ taken: ['Alt+Shift+Space'] });
    const s = createIslandHotkey(os.deps).start();
    expect(s).toEqual({ shortcut: 'alt+shift+space', active: 'ctrl+alt+shift+space', reason: 'fallback', ...ISLAND });
    expect([...os.held]).toEqual(['Control+Alt+Shift+Space']);
    expect(os.notices).toEqual(['⌥⇧Space is used by another app, so ⌃⌥⇧Space opens the Island bar. Pick your shortcut in Settings > About > Keyboard shortcuts.']);

    // Next launch, same conflict: no second notice.
    os.held.clear();
    createIslandHotkey(os.deps).start();
    expect(os.notices).toHaveLength(1);
  });

  it('reports taken with nothing live when both keys are held elsewhere', () => {
    const os = fakeOs({ taken: ['Alt+Shift+Space', 'Control+Alt+Shift+Space'], platform: 'win32' });
    const s = createIslandHotkey(os.deps).start();
    expect(s).toEqual({ shortcut: 'alt+shift+space', active: null, reason: 'taken', ...ISLAND });
    expect(os.notices[0]).toContain('Alt+Shift+Space is used by another app, so the Island bar has no shortcut.');
  });

  it('treats a register() that throws as taken', () => {
    const os = fakeOs();
    os.deps.register = () => { throw new Error('bad accelerator'); };
    expect(createIslandHotkey(os.deps).start().reason).toBe('taken');
  });

  it('uses the saved pick first, then the default when the pick is taken', () => {
    expect(createIslandHotkey(fakeOs({ saved: 'mod+shift+k' }).deps).start())
      .toEqual({ shortcut: 'mod+shift+k', active: 'mod+shift+k', reason: 'ok', ...ISLAND });
    expect(createIslandHotkey(fakeOs({ saved: 'mod+shift+k', taken: ['CommandOrControl+Shift+K'] }).deps).start())
      .toEqual({ shortcut: 'mod+shift+k', active: 'alt+shift+space', reason: 'fallback', ...ISLAND });
  });

  it('keeps the old key live when the key picked in Settings is taken', () => {
    const os = fakeOs({ taken: ['CommandOrControl+K'] });
    const hk = createIslandHotkey(os.deps);
    hk.start();
    const s = hk.set('mod+k');
    expect(s).toEqual({ shortcut: 'alt+shift+space', active: 'alt+shift+space', reason: 'ok', ...ISLAND, rejected: { shortcut: 'mod+k', why: 'taken' } });
    expect([...os.held]).toEqual(['Alt+Shift+Space']);
    expect(os.saved()).toBeUndefined();
  });

  it('swaps to a free key picked in Settings and saves it; null restores the default', () => {
    const os = fakeOs({ taken: ['Alt+Shift+Space'] });
    const hk = createIslandHotkey(os.deps);
    hk.start();
    expect(hk.set('ctrl+alt+b')).toEqual({ shortcut: 'ctrl+alt+b', active: 'ctrl+alt+b', reason: 'ok', ...ISLAND });
    expect([...os.held]).toEqual(['Control+Alt+B']);
    expect(os.saved()).toBe('ctrl+alt+b');

    os.taken.delete('Alt+Shift+Space');
    expect(hk.set(null)).toEqual({ shortcut: 'alt+shift+space', active: 'alt+shift+space', reason: 'ok', ...ISLAND });
    expect(os.saved()).toBeUndefined();
  });

  it('rejects a key with no modifier', () => {
    const hk = createIslandHotkey(fakeOs().deps);
    hk.start();
    expect(hk.set('shift+k').rejected).toEqual({ shortcut: 'shift+k', why: 'invalid' });
    expect(hk.set('k').rejected).toEqual({ shortcut: 'k', why: 'invalid' });
  });

  it('releases the key while Settings records, and takes it back after', () => {
    const os = fakeOs();
    const hk = createIslandHotkey(os.deps);
    hk.start();
    hk.suspend(true);
    expect(os.held.size).toBe(0);
    // A pick made while recording is checked, then released until resume.
    expect(hk.set('mod+j').active).toBe('mod+j');
    expect(os.held.size).toBe(0);
    hk.suspend(false);
    expect([...os.held]).toEqual(['CommandOrControl+J']);
  });

  it('holds nothing while the bar is off, and lets go when it turns off', () => {
    const os = fakeOs();
    const hk = createIslandHotkey(os.deps);
    expect(hk.status()).toEqual({ shortcut: 'alt+shift+space', active: null, reason: 'off', ...ISLAND });
    expect(hk.set('mod+j').reason).toBe('off');
    expect(os.held.size).toBe(0);
    hk.start();
    expect(hk.stop()).toEqual({ shortcut: 'alt+shift+space', active: null, reason: 'off', ...ISLAND });
    expect(os.held.size).toBe(0);
  });

  it('says wayland on Linux Wayland', () => {
    expect(createIslandHotkey(fakeOs({ platform: 'linux', sessionType: 'wayland' }).deps).start().reason).toBe('wayland');
  });
});

/** Gizzi and the Island bar on one keyboard, sharing a claims table. */
function both(islandSaved?: string) {
  const os = fakeOs({ saved: islandSaved });
  const claims = createHotkeyClaims();
  const make = (owner: HotkeyOwner, deps: IslandHotkeyDeps) => createGlobalHotkey({ ...deps, owner, claims });
  const gizziOs = fakeOs();
  const gizzi = make('gizzi', { ...gizziOs.deps, register: os.deps.register, unregister: os.deps.unregister });
  const island = make('islandBar', os.deps);
  return { os, gizziOs, gizzi, island };
}

describe('Call Gizzi and the Island bar', () => {
  it('writes ⌥Space once for an Island bar user who never saved a key', () => {
    expect(migrateIslandDefault({ migrated: false, barIslandOn: true, saved: undefined })).toBe('alt+space');
    expect(migrateIslandDefault({ migrated: false, barIslandOn: false, saved: undefined })).toBeUndefined();
    expect(migrateIslandDefault({ migrated: false, barIslandOn: true, saved: 'mod+j' })).toBeUndefined();
    expect(migrateIslandDefault({ migrated: true, barIslandOn: true, saved: undefined })).toBeUndefined();
  });

  it('gives the saved Island key priority in either start order, and says why', () => {
    for (const gizziFirst of [true, false]) {
      const { gizzi, gizziOs, island } = both('alt+space');
      const order = gizziFirst ? [gizzi, island] : [island, gizzi];
      order.forEach((hk) => hk.start());
      expect(island.status().active).toBe('alt+space');
      expect(gizzi.status()).toMatchObject({ active: 'alt+shift+g', reason: 'fallback', heldBy: 'islandBar' });
      expect(gizziOs.notices).toEqual(['⌥Space is used by the Island bar, so ⌥⇧G calls Gizzi. Pick your shortcut in Settings > About > Keyboard shortcuts.']);
    }
  });

  it('refuses the other feature\'s key and names it', () => {
    const { os, gizzi, island } = both();
    gizzi.start();
    island.start();
    expect(island.set('alt+space').rejected).toEqual({ shortcut: 'alt+space', why: 'taken', heldBy: 'gizzi' });
    expect([...os.held].sort()).toEqual(['Alt+Shift+Space', 'Alt+Space']);
  });

  it('gives a freed key back when the other turns off or picks another', () => {
    const off = both('alt+space');
    off.island.start();
    off.gizzi.start();
    off.island.stop();
    expect(off.gizzi.status()).toMatchObject({ active: 'alt+space', reason: 'ok' });
    expect([...off.os.held]).toEqual(['Alt+Space']);

    const moved = both('alt+space');
    moved.gizzi.start();
    moved.island.start();
    moved.gizzi.suspend(true);
    moved.island.suspend(true);
    moved.island.set(null);
    expect(moved.os.held.size).toBe(0);
    moved.gizzi.suspend(false);
    moved.island.suspend(false);
    expect(moved.gizzi.status()).toMatchObject({ active: 'alt+space', reason: 'ok' });
    expect([...moved.os.held].sort()).toEqual(['Alt+Shift+Space', 'Alt+Space']);
  });
});

describe('recorder spelling → Electron accelerator', () => {
  it('maps modifiers and keys', () => {
    expect(toAccelerator('alt+space')).toBe('Alt+Space');
    expect(toAccelerator('mod+shift+k')).toBe('CommandOrControl+Shift+K');
    expect(toAccelerator('ctrl+alt+f12')).toBe('Control+Alt+F12');
    expect(toAccelerator('meta+,')).toBe('Super+,');
    expect(toAccelerator('alt+capslock')).toBeNull();
  });

  it('labels per platform', () => {
    expect(islandHotkeyLabel('alt+shift+space', 'darwin')).toBe('⌥⇧Space');
    expect(islandHotkeyLabel('alt+shift+space', 'linux')).toBe('Alt+Shift+Space');
  });
});

describe('Live keys', () => {
  it('Esc twice within a second stops; slower presses and a third press start over', () => {
    let t = 0;
    const esc = createDoubleEscape(() => t);
    expect(esc.press()).toBe(false);
    t = 1500;
    expect(esc.press()).toBe(false);
    t = 2300;
    expect(esc.press()).toBe(true);
    t = 2500;
    expect(esc.press()).toBe(false);
  });

  it('holds ⌘D only while Live is open, and never takes it from another app', () => {
    const held = new Set<string>();
    const toggle = createLiveTypeToggle({
      register: (a) => { held.add(a); return true; },
      unregister: (a) => { held.delete(a); },
      onToggle: () => {},
    });
    expect(toggle.arm()).toBe(true);
    expect([...held]).toEqual(['CommandOrControl+D']);
    toggle.disarm();
    expect(held.size).toBe(0);
    const taken = createLiveTypeToggle({ register: () => false, unregister: () => {}, onToggle: () => {} });
    expect(taken.arm()).toBe(false);
    expect(taken.armed()).toBe(false);
  });
});
