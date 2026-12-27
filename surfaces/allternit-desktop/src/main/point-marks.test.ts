import { describe, expect, it } from 'vitest';

import type { LookWindow } from './pet-look.js';
import { PointMarkList, clipBox, cropRect, pointAccess, pointElements, smallestAt, type MarkDraft } from './point-marks.js';

const rect = (x: number, y: number, width: number, height: number) => ({ x, y, width, height });
const draft = (patch: Partial<MarkDraft> = {}): MarkDraft => ({
  kind: 'window', app: 'Terminal', title: 'zsh', label: 'Terminal window', windowKey: 'w1', rect: rect(0, 0, 500, 500), ...patch,
});

describe('pointing geometry', () => {
  it('the smallest element under the mouse wins', () => {
    const things = [{ id: 'pane', rect: rect(0, 0, 500, 500) }, { id: 'button', rect: rect(10, 10, 60, 20) }, { id: 'group', rect: rect(0, 0, 200, 100) }];
    expect(smallestAt(things, { x: 20, y: 20 })?.id).toBe('button');
    expect(smallestAt(things, { x: 300, y: 300 })?.id).toBe('pane');
    expect(smallestAt(things, { x: 900, y: 900 })).toBeNull();
  });

  it('a box over two windows is cut to the one under its centre', () => {
    const windows = [{ key: 'front', rect: rect(0, 0, 300, 300) }, { key: 'back', rect: rect(200, 0, 400, 400) }];
    expect(clipBox(rect(250, 50, 300, 100), windows)).toEqual({ window: windows[1], rect: rect(250, 50, 300, 100) });
    expect(clipBox(rect(100, 50, 220, 100), windows)).toEqual({ window: windows[0], rect: rect(100, 50, 200, 100) });
    expect(clipBox(rect(900, 900, 50, 50), windows)).toBeNull();
  });

  it('crops in picture pixels and clamps to the picture', () => {
    expect(cropRect(rect(350, -10, 100, 60), { width: 400, height: 300 }, { width: 800, height: 600 })).toEqual(rect(700, 0, 100, 100));
    expect(cropRect(rect(500, 0, 10, 10), { width: 400, height: 300 }, { width: 800, height: 600 })).toBeNull();
  });

  it('drops secure and password fields, and tiny or off-window elements', () => {
    const window = rect(0, 0, 500, 500);
    const out = pointElements([
      { id: 'a', role: 'AXSecureTextField', value: 'hunter2', bbox: [10, 10, 100, 20] },
      { id: 'b', role: 'TextField', secure: true, value: 'hunter2', bbox: [10, 40, 100, 20] },
      { id: 'c', role: 'TextField', value: '••••', bbox: [10, 70, 100, 20] },
      { id: 'd', role: 'Edit', name: 'Password', value: 'hunter2', bbox: [10, 100, 100, 20] },
      { id: 'e', role: 'Button', name: 'dot', bbox: [10, 130, 4, 4] },
      { id: 'f', role: 'Button', name: 'away', bbox: [900, 10, 100, 20] },
      { id: 'g', role: 'Button', name: 'Forgot password?', bbox: [450, 160, 100, 20] },
    ], window);
    expect(out).toEqual([{ id: 'g', role: 'Button', name: 'Forgot password?', value: '', rect: rect(450, 160, 50, 20) }]);
  });
});

describe('PointMarkList', () => {
  it('keeps numbers after a removal and does not reuse one', () => {
    const list = new PointMarkList();
    list.add(draft());
    const two = list.add(draft());
    list.add(draft());
    list.remove(two.id);
    expect(list.marks().map(m => m.n)).toEqual([1, 3]);
    expect(list.add(draft()).n).toBe(4);
  });

  it('keeps marks that were sent one by one findable, and a newer mark with the same number wins', () => {
    const list = new PointMarkList();
    const one = list.add(draft({ windowKey: 'old1' }));
    const two = list.add(draft({ windowKey: 'old2' }));
    list.add(draft({ windowKey: 'newer3' }));
    list.remove(one.id);
    list.remove(two.id);
    expect(list.resolve('1')?.windowKey).toBe('old1');
    list.clear();
    expect(['1', '2', '3'].map(ref => list.resolve(ref)?.windowKey)).toEqual(['old1', 'old2', 'newer3']);
    const again = list.add(draft({ windowKey: 'new1' }));
    expect(list.resolve('1')?.windowKey).toBe('new1');
    list.remove(again.id);
    expect(list.resolve('1')?.windowKey).toBe('new1');
  });

  it('forgets marks that were dropped unsent, not the ones sent before', () => {
    const list = new PointMarkList();
    list.add(draft({ windowKey: 'sent' }));
    list.clear();
    list.add(draft({ windowKey: 'dropped' }));
    list.discard();
    expect(list.marks()).toEqual([]);
    expect(list.resolve('1')?.windowKey).toBe('sent');
  });

  it('resolves a mark and a thing inside it, also after the marks were sent', () => {
    const list = new PointMarkList();
    const mark = list.add(draft({ inside: [{ role: 'Button', name: 'Run', rect: rect(10, 10, 40, 20) }] }));
    expect(mark.inside).toEqual([{ ref: '1.1', role: 'Button', name: 'Run' }]);
    expect(JSON.stringify(mark)).not.toContain('"width"');
    list.clear();
    expect(list.resolve('1.1')).toEqual({ windowKey: 'w1', rect: rect(10, 10, 40, 20), label: 'Run' });
    expect(list.resolve('1.2')).toBeNull();
    expect(list.resolve('3')).toBeNull();
    expect(list.add(draft()).n).toBe(1);
  });

  it('a cancelled run gives back only its own marks and numbers', () => {
    const list = new PointMarkList();
    list.add(draft());
    const from = list.position();
    list.add(draft());
    list.rewind(from);
    expect(list.marks().map(m => m.n)).toEqual([1]);
    expect(list.add(draft()).n).toBe(2);

    // A send went through while pointing: the numbers had restarted.
    const later = list.position();
    list.clear();
    list.add(draft());
    list.rewind(later);
    expect(list.marks()).toEqual([]);
    expect(list.add(draft()).n).toBe(1);
  });
});

describe('pointAccess: gate order', () => {
  const win = (patch: Partial<LookWindow> = {}): LookWindow => ({
    app: 'Terminal', appId: '', pid: 501, id: 9, title: 'zsh', bounds: rect(0, 0, 800, 600), ...patch,
  });
  const fakeDriver = (down = false) => {
    const calls: string[] = [];
    const driver = async (method: string) => {
      calls.push(method);
      if (down) throw new Error('not running');
      return { pid: 501 };
    };
    return { calls, driver };
  };

  it('a blocked app never reaches the driver, and an allowed one is asked for context only', async () => {
    const { calls, driver } = fakeDriver();
    const deps = { driver, platform: 'darwin' as const, accessibility: true };
    expect(await pointAccess(win({ app: '1Password' }), [], deps)).toEqual({ access: 'blocked', why: 'app' });
    expect(calls).toEqual([]);
    expect(await pointAccess(win(), [], deps)).toMatchObject({ access: 'full', title: 'zsh' });
    expect(calls).toEqual(['context']);
  });

  it('a driver error leaves the outline and app name only', async () => {
    const { driver } = fakeDriver(true);
    expect(await pointAccess(win(), [], { driver, platform: 'win32', accessibility: true })).toEqual({ access: 'outline', app: 'Terminal' });
  });

  it('with Accessibility off the name rules decide, without the driver', async () => {
    const { calls, driver } = fakeDriver(true);
    const deps = { driver, platform: 'darwin' as const, accessibility: false };
    expect(await pointAccess(win(), [], deps)).toMatchObject({ access: 'picture_only', limit: 'accessibility' });
    expect(await pointAccess(win({ app: 'Safari', title: '' }), [], deps)).toEqual({ access: 'blocked', why: 'private' });
    expect(calls).toEqual([]);
  });
});
