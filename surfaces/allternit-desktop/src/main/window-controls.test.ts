import { describe, expect, it } from 'vitest';
import type { BrowserWindow } from 'electron';
import { senderMainWindow, senderWindow } from './window-controls.js';

const win = (destroyed = false) => ({ isDestroyed: () => destroyed }) as unknown as BrowserWindow;
const frame = {};
const ev = (mainFrame: unknown = frame, senderFrame: unknown = frame, destroyed = false) => ({
  sender: { mainFrame, isDestroyed: () => destroyed },
  senderFrame,
});

describe('window-control sender mapping', () => {
  it('targets the window that sent the call, not a fixed main window', () => {
    const a = win();
    const b = win();
    const byContents = new Map<unknown, BrowserWindow>();
    const ea = ev();
    const eb = ev();
    byContents.set(ea.sender, a);
    byContents.set(eb.sender, b);
    const lookup = (s: never) => byContents.get(s) ?? null;
    expect(senderWindow(ea, lookup)).toBe(a);
    expect(senderWindow(eb, lookup)).toBe(b);
  });
  it('refuses a sub-frame, a gone sender and a destroyed window', () => {
    const w = win();
    expect(senderWindow(ev(frame, {}), () => w)).toBeNull();
    expect(senderWindow(ev(frame, frame, true), () => w)).toBeNull();
    expect(senderWindow(ev(), () => win(true))).toBeNull();
    expect(senderWindow(ev(), () => null)).toBeNull();
  });
  it('limits full screen to workspace windows', () => {
    const main = win();
    const island = win();
    const isMain = (w: BrowserWindow) => w === main;
    expect(senderMainWindow(ev(), () => main, isMain)).toBe(main);
    expect(senderMainWindow(ev(), () => island, isMain)).toBeNull();
  });
});
