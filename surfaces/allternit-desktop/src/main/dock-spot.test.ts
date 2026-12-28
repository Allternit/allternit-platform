import { EventEmitter } from 'node:events';
import { describe, expect, it } from 'vitest';
import { dockSeat, inDockZone, parseDockLine, startDockWatcher, type DockReading } from './dock-spot.js';

const screen = { x: 0, y: 0, width: 1920, height: 1080 };
const bottom: DockReading = {
  v: 1, trusted: true, found: true, edge: 'bottom', hidden: false, screen,
  icon: { x: 900, y: 1010, width: 60, height: 60 },
  dock: { x: 500, y: 1005, width: 900, height: 70 },
};
const hidden: DockReading = {
  ...bottom, hidden: true,
  icon: { x: 900, y: 1085, width: 60, height: 60 },
  dock: { x: 500, y: 1080, width: 900, height: 70 },
};

describe('dockSeat', () => {
  it('stands on the icon, and on the screen edge while the Dock is hidden', () => {
    expect(dockSeat(bottom, 96)).toEqual({ x: 882, y: 914 });
    expect(dockSeat(hidden, 96)).toEqual({ x: 882, y: 984 });
  });

  it('stands beside the icon of a side Dock', () => {
    const icon = { x: 8, y: 500, width: 60, height: 60 };
    expect(dockSeat({ ...bottom, edge: 'left', icon }, 96)).toEqual({ x: 68, y: 482 });
    expect(dockSeat({ ...bottom, edge: 'right', icon: { ...icon, x: 1852 } }, 96)).toEqual({ x: 1756, y: 482 });
    expect(dockSeat({ ...bottom, edge: 'right', hidden: true, icon: { ...icon, x: 1925 } }, 96))
      .toEqual({ x: 1824, y: 482 });
  });

  it('stays on a second display with a negative origin', () => {
    const second = { x: -1440, y: 180, width: 1440, height: 900 };
    const reading = { ...bottom, screen: second, icon: { x: -1438, y: 1010, width: 60, height: 60 } };
    expect(dockSeat(reading, 96)).toEqual({ x: -1440, y: 914 });
    expect(inDockZone({ x: 900, y: 1040 }, reading, screen)).toBe(false);
  });

  it('has no spot without an icon', () => {
    expect(dockSeat({ v: 1, trusted: false, found: false }, 96)).toBeNull();
  });
});

describe('inDockZone', () => {
  it('takes drops on the Dock, shown or hidden, and not above it', () => {
    expect(inDockZone({ x: 700, y: 1040 }, bottom, screen)).toBe(true);
    expect(inDockZone({ x: 700, y: 1040 }, hidden, screen)).toBe(true);
    expect(inDockZone({ x: 700, y: 900 }, hidden, screen)).toBe(false);
    expect(inDockZone({ x: 100, y: 1070 }, bottom, screen)).toBe(false);
  });
});

describe('parseDockLine', () => {
  it('reads a full line and rejects malformed ones', () => {
    expect(parseDockLine(JSON.stringify(hidden))).toEqual(hidden);
    for (const line of ['', 'not json', 'null', '{"v":2,"trusted":true,"found":false}',
      JSON.stringify({ ...bottom, icon: { x: 1 } }), JSON.stringify({ ...bottom, edge: 'top' })]) {
      expect(parseDockLine(line)).toBeNull();
    }
  });
});

describe('startDockWatcher', () => {
  it('joins split lines and ignores magnification jitter under 2 px', () => {
    const stdout = new EventEmitter();
    const proc = Object.assign(new EventEmitter(), { stdout, kill: () => true });
    const seen: number[] = [];
    const watcher = startDockWatcher({
      spawn: () => proc as never,
      binary: '/x/DockSpot',
      bundlePath: '/Applications/Allternit Desktop.app',
      onReading: (r) => seen.push(r.icon!.x),
    });
    const line = (x: number) => `${JSON.stringify({ ...bottom, icon: { ...bottom.icon, x } })}\n`;
    stdout.emit('data', line(900).slice(0, 20));
    stdout.emit('data', line(900).slice(20) + line(901.5) + line(899) + line(902));
    watcher.stop();
    expect(seen).toEqual([900, 902]);
  });
});
