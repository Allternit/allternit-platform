import { describe, expect, it } from 'vitest';
import {
  clampHudBounds,
  defaultHudBounds,
  hudBoundsForDisplay,
  hudBoundsFromPet,
  hudBoundsNearRect,
  keepHudReachable,
  parseHudBoundsByDisplay,
  resizeHudFromBottom,
} from './hud-geometry.js';

// Primary 1920×1080 with a 25 px macOS menu bar; a second monitor stacked
// ABOVE it (negative y) and a third to its LEFT (negative x).
const primary = { x: 0, y: 25, width: 1920, height: 1055 };
const above = { x: 0, y: -1440, width: 2560, height: 1415 };
const left = { x: -1280, y: 0, width: 1280, height: 1024 };

describe('hud geometry', () => {
  it('opens 72 px above the bottom of the work area, honoring its origin', () => {
    expect(defaultHudBounds(primary)).toEqual({ x: 650, y: 25 + 1055 - 220 - 72, width: 620, height: 220 });
    expect(defaultHudBounds(left)).toEqual({ x: -1280 + 330, y: 1024 - 220 - 72, width: 620, height: 220 });
  });

  it('grows upward on a monitor above the primary without jumping to y=0 (regression: resize-hud clamped to 0)', () => {
    const onAbove = defaultHudBounds(above);
    const grown = resizeHudFromBottom(onAbove, 600, above);
    expect(grown.y + grown.height).toBe(onAbove.y + onAbove.height);
    expect(grown.height).toBe(600);
    expect(grown.y).toBeLessThan(0);
  });

  it('stops growing at the top of its own display', () => {
    const nearTop = { x: 100, y: -1400, width: 620, height: 220 };
    const grown = resizeHudFromBottom(nearTop, 900, above);
    expect(grown.y).toBe(above.y);
    expect(grown.y + grown.height).toBe(-1400 + 220);
  });

  it('pulls an off-screen request back inside a negative-coordinate display', () => {
    expect(clampHudBounds({ x: -2000, y: 5000, width: 620, height: 220 }, left)).toEqual({
      x: -1280,
      y: 1024 - 220,
      width: 620,
      height: 220,
    });
  });

  it('lets a drag hang off an edge but keeps a strip reachable', () => {
    const dragged = keepHudReachable({ x: -1900, y: -50, width: 620, height: 220 }, left);
    expect(dragged.x).toBe(-1280 - 620 + 80);
    expect(dragged.y).toBe(0);
  });

  it('restores a remembered spot, re-clamped if that display shrank', () => {
    const saved = parseHudBoundsByDisplay({ '7': { x: 1700, y: 900, width: 620, height: 220 }, width: 720, height: 72 });
    expect(Object.keys(saved)).toEqual(['7']);
    expect(hudBoundsForDisplay(primary, saved['7'])).toEqual({ x: 1300, y: 860, width: 620, height: 220 });
    expect(hudBoundsForDisplay(primary, saved['9'])).toEqual(defaultHudBounds(primary));
  });
});

describe('the message box opened from Gizzi or a mark', () => {
  const size = { width: 620, height: 220 };

  it('opens above the pet, and below it when there is no room above', () => {
    // On the Dock: standing on the bottom edge of the primary display.
    const onDock = hudBoundsFromPet({ x: 900, y: 984, width: 96, height: 96 }, size, primary);
    expect(onDock).toEqual({ bounds: { x: 638, y: 756, width: 620, height: 220 }, grow: 'up' });
    const nearTop = hudBoundsFromPet({ x: 20, y: 60, width: 96, height: 96 }, size, primary);
    expect(nearTop).toEqual({ bounds: { x: 0, y: 164, width: 620, height: 220 }, grow: 'down' });
  });

  it('stays on the display the pet is on', () => {
    const { bounds } = hudBoundsFromPet({ x: -1270, y: 900, width: 96, height: 96 }, size, left);
    expect(bounds.x).toBe(-1280);
    expect(bounds.y + bounds.height).toBeLessThanOrEqual(900);
  });

  it('opens below a mark, then to its right, then above', () => {
    expect(hudBoundsNearRect({ x: 300, y: 200, width: 200, height: 40 }, size, primary)).toEqual({ bounds: { x: 300, y: 248, width: 620, height: 220 }, grow: 'down' });
    expect(hudBoundsNearRect({ x: 300, y: 800, width: 200, height: 200 }, size, primary).bounds).toMatchObject({ x: 508, y: 800 });
    expect(hudBoundsNearRect({ x: 1500, y: 900, width: 300, height: 100 }, size, primary)).toMatchObject({ bounds: { x: 1300, y: 672 }, grow: 'up' });
  });

  it('leaves room for the pet on the right, and stays on screen over a mark that fills it', () => {
    expect(hudBoundsNearRect({ x: 1800, y: 100, width: 100, height: 40 }, size, primary, 96).bounds.x).toBe(1920 - 620 - 96);
    const { bounds } = hudBoundsNearRect(primary, size, primary, 96);
    expect(bounds).toEqual(clampHudBounds(bounds, primary));
  });
});
