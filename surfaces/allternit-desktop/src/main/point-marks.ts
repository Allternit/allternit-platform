// point-marks.ts — the rules behind "point and ask": what may be read from a
// window, what can be outlined and marked in it, and how marks are numbered and
// found again when Gizzi points back. Pure and electron-free.
//
// Rects are screen coordinates in points, origin top-left, unless said otherwise.
// They stay in main: a PointMark (what the HUD gets) never carries one.

import { lookGate, nameGate, type GateSkip, type LookDeps, type LookWindow } from './pet-look.js';

export interface Rect { x: number; y: number; width: number; height: number }

// ── Contract (marks and the overlay) ────────────────────────────────────────

export type PointFrom = 'keys' | 'box';
export type PointLimit = 'accessibility' | 'screen_recording' | 'no_window_list' | 'no_elements_on_platform';
export interface PointCaps { overlay: boolean; elements: boolean; pictures: boolean; picker: boolean; limits: PointLimit[] }
export interface PointThing { ref: string; role: string; name: string }
export interface PointMark {
  id: string;
  n: number;
  kind: 'element' | 'box' | 'window';
  app: string;
  title: string;
  label: string;
  /** At most MAX_TEXT characters, secure fields dropped. */
  text?: string;
  /** At most MAX_INSIDE. */
  inside?: PointThing[];
  /** PNG data URL, crop of that one window. */
  image?: string;
  note?: 'no_picture' | 'no_text';
}
export interface PointState { seq: number; pointing: boolean; from: PointFrom | null; marks: PointMark[] }
export interface PointBackRequest { ref: string; label?: string }
export interface PointBackResult { shown: boolean; why?: 'unknown_ref' | 'moved' | 'closed' | 'blocked' }

export interface OverlayWindow { key: string; app: string; rect: Rect; blocked?: 'app' | 'private' | 'bank' }
export interface OverlayInit { from: PointFrom; display: Rect; windows: OverlayWindow[]; marks: { n: number; rect: Rect }[]; caps: PointCaps }
export interface OverlayElement { id: string; role: string; name: string; rect: Rect }
export type OverlayElements = { els: OverlayElement[] } | { blocked: true } | { none: PointLimit };
export interface OverlayPick { windowKey: string; kind: 'element' | 'box' | 'window'; elementId?: string; rect?: Rect; more: boolean }
export interface OverlayUpdate { marks: { n: number; rect: Rect }[]; back?: { rect: Rect; label: string } | null; done?: boolean }

export const MAX_TEXT = 4000;
export const MAX_INSIDE = 40;
const MAX_LABEL = 40;
/** Smaller than this on either side cannot be aimed at, and a box that small is a click. */
const MIN_SIDE = 8;

// ── May this window be read? ────────────────────────────────────────────────

/**
 * What pointing may take from one window.
 *
 * `outline` and `picture_only` are deliberately different. `outline` is "the
 * gate tried and could not decide" (the driver failed on macOS or Windows): we
 * fail closed, so the mark has the outline and app name only, with no text,
 * title or picture. `picture_only` is "no driver read is possible here at all"
 * (Accessibility is off, or Linux): the person is explicitly marking a window
 * that passed the name-based block list and title checks, so its picture and
 * title may go, but no text, because secure fields cannot be told apart.
 */
export type PointAccess =
  | { access: 'full'; app: string; appId: string; title: string }
  | { access: 'picture_only'; app: string; title: string; limit: 'accessibility' | 'no_elements_on_platform' }
  | { access: 'outline'; app: string }
  | { access: 'blocked'; why: 'app' | 'private' | 'bank' };

const blockedWhy = (skip: GateSkip): 'app' | 'private' | 'bank' =>
  skip === 'private_window' || skip === 'browser_no_title' ? 'private' : skip === 'blocked_host' ? 'bank' : 'app';

/** `accessibility` is the macOS grant; it is ignored elsewhere. Never throws. */
export async function pointAccess(
  target: LookWindow,
  blockList: readonly string[],
  deps: Pick<LookDeps, 'driver' | 'platform'> & { accessibility: boolean },
): Promise<PointAccess> {
  const platform = deps.platform ?? process.platform;
  if (platform === 'darwin' && !deps.accessibility) {
    const skip = nameGate(target, blockList, platform);
    return skip
      ? { access: 'blocked', why: blockedWhy(skip) }
      : { access: 'picture_only', app: target.app, title: target.title, limit: 'accessibility' };
  }
  const gate = await lookGate(target, blockList, deps);
  if ('skip' in gate) {
    return gate.skip === 'no_driver' ? { access: 'outline', app: target.app } : { access: 'blocked', why: blockedWhy(gate.skip) };
  }
  if (platform !== 'darwin' && platform !== 'win32') {
    return { access: 'picture_only', app: gate.app, title: gate.title, limit: 'no_elements_on_platform' };
  }
  return { access: 'full', ...gate };
}

// ── Geometry ────────────────────────────────────────────────────────────────

const area = (r: Rect) => r.width * r.height;
const contains = (r: Rect, p: { x: number; y: number }) =>
  p.x >= r.x && p.x < r.x + r.width && p.y >= r.y && p.y < r.y + r.height;
const centre = (r: Rect) => ({ x: r.x + r.width / 2, y: r.y + r.height / 2 });

function intersect(a: Rect, b: Rect): Rect | null {
  const x = Math.max(a.x, b.x);
  const y = Math.max(a.y, b.y);
  const width = Math.min(a.x + a.width, b.x + b.width) - x;
  const height = Math.min(a.y + a.height, b.y + b.height) - y;
  return width > 0 && height > 0 ? { x, y, width, height } : null;
}

const bigEnough = (r: Rect) => r.width >= MIN_SIDE && r.height >= MIN_SIDE;

/** The thing under the mouse: the smallest rectangle containing the point. */
export function smallestAt<T extends { rect: Rect }>(things: readonly T[], point: { x: number; y: number }): T | null {
  let best: T | null = null;
  for (const t of things) {
    if (contains(t.rect, point) && (!best || area(t.rect) < area(best.rect))) best = t;
  }
  return best;
}

/**
 * A drawn box, cut to the window under its centre (`windows` front-to-back).
 * Null when the centre is over no window or what is left is too small. A blocked
 * window is returned like any other: the caller refuses it.
 */
export function clipBox<T extends { rect: Rect }>(box: Rect, windows: readonly T[]): { window: T; rect: Rect } | null {
  const window = windows.find(w => contains(w.rect, centre(box)));
  if (!window) return null;
  const rect = intersect(box, window.rect);
  return rect && bigEnough(rect) ? { window, rect } : null;
}

/**
 * `rect` (relative to the window's top-left, in the window's unit) as picture
 * pixels, clamped to the picture. Null when nothing of it is in the picture.
 */
export function cropRect(rect: Rect, window: { width: number; height: number }, image: { width: number; height: number }): Rect | null {
  if (!window.width || !window.height) return null;
  const sx = image.width / window.width;
  const sy = image.height / window.height;
  const x = Math.max(0, Math.floor(rect.x * sx));
  const y = Math.max(0, Math.floor(rect.y * sy));
  const width = Math.min(image.width, Math.ceil((rect.x + rect.width) * sx)) - x;
  const height = Math.min(image.height, Math.ceil((rect.y + rect.height) * sy)) - y;
  return width > 0 && height > 0 ? { x, y, width, height } : null;
}

// ── Elements ────────────────────────────────────────────────────────────────

/** An overlay element plus its readable value, which stays in main. */
export interface PointElement extends OverlayElement { value: string }

/** One element of a driver `read_ui` answer. */
export interface ReadUiElement { id?: unknown; role?: unknown; name?: unknown; value?: unknown; bbox?: unknown; secure?: unknown }

const MASKED = /^[•●◦∙*]+$/;
const INPUT_ROLE = /textfield|textarea|edit|combobox/;
const oneLine = (s: string) => s.replace(/\s+/g, ' ').trim();

function isSecret(el: ReadUiElement, role: string, name: string, value: string): boolean {
  if (el.secure === true || role.includes('secure') || role.includes('password')) return true;
  if (value && MASKED.test(value.trim())) return true;
  // macOS can report a password box as a plain text field with only its name to go on.
  return INPUT_ROLE.test(role) && /password|passcode/i.test(name);
}

function rectOf(bbox: unknown): Rect | null {
  if (!Array.isArray(bbox) || bbox.length !== 4 || !bbox.every(v => Number.isFinite(v))) return null;
  const [x, y, width, height] = bbox as number[];
  return { x, y, width, height };
}

/**
 * The elements of one window that can be outlined: secure and password fields,
 * tiny, zero-size and off-window ones dropped; the rest cut to the window. Ids
 * are the driver's (stable across re-reads of the same window). `toPoints`
 * converts Windows' physical pixels.
 */
export function pointElements(
  elements: readonly ReadUiElement[],
  window: Rect,
  toPoints: (rect: Rect) => Rect = r => r,
): PointElement[] {
  const out: PointElement[] = [];
  const seen = new Set<string>();
  for (const el of elements) {
    const id = typeof el.id === 'string' ? el.id : '';
    const role = typeof el.role === 'string' ? el.role.replace(/^AX/, '') : '';
    const name = typeof el.name === 'string' ? el.name.trim() : '';
    const value = typeof el.value === 'string' ? el.value : typeof el.value === 'number' ? String(el.value) : '';
    if (!id || seen.has(id) || isSecret(el, role.toLowerCase(), name, value)) continue;
    const box = rectOf(el.bbox);
    if (!box || !bigEnough(box)) continue;
    const rect = intersect(toPoints(box), window);
    if (!rect || !bigEnough(rect)) continue;
    seen.add(id);
    out.push({ id, role, name, rect, value });
  }
  return out;
}

/** What the overlay page gets: no values. */
export const overlayElements = (elements: readonly PointElement[]): OverlayElement[] =>
  elements.map(({ id, role, name, rect }) => ({ id, role, name, rect }));

/**
 * The readable things inside a marked rect (a drawn box, or a whole window):
 * those at least half inside it, in reading order, at most MAX_INSIDE, with
 * their text.
 */
export function readInside(elements: readonly PointElement[], rect: Rect): { inside: { role: string; name: string; rect: Rect }[]; text: string } {
  const found = elements
    .filter(e => {
      const part = intersect(e.rect, rect);
      return part !== null && area(part) * 2 >= area(e.rect) && (e.name || e.value.trim());
    })
    .sort((a, b) => a.rect.y - b.rect.y || a.rect.x - b.rect.x);
  const lines = found.map(e => {
    const value = e.value.trim();
    return value && value !== e.name ? (e.name ? `${e.name}\n${value}` : value) : e.name;
  });
  return {
    inside: found.slice(0, MAX_INSIDE).map(e => ({ role: e.role, name: oneLine(e.name || e.value).slice(0, 120), rect: e.rect })),
    text: capText(lines.join('\n')),
  };
}

export const capText = (text: string): string => text.slice(0, MAX_TEXT);

/** A short plain name for a mark's chip and its pointer. */
export function markLabel(kind: PointMark['kind'], app: string, element?: { role: string; name: string }): string {
  const text = kind === 'window' ? `${app || 'App'} window`
    : kind === 'box' ? `Area in ${app || 'App'}`
      : oneLine(element?.name ?? '') || oneLine((element?.role ?? '').replace(/([a-z])([A-Z])/g, '$1 $2')).toLowerCase() || app || 'App';
  return text.length > MAX_LABEL ? `${text.slice(0, MAX_LABEL - 1).trimEnd()}…` : text;
}

// ── The list of marks ───────────────────────────────────────────────────────

export interface MarkDraft extends Omit<PointMark, 'id' | 'n' | 'inside'> {
  windowKey: string;
  rect: Rect;
  inside?: { role: string; name: string; rect: Rect }[];
}

export interface MarkTarget { windowKey: string; rect: Rect; label: string }

interface Entry { mark: PointMark; windowKey: string; rect: Rect; things: Rect[] }

/**
 * Main's marks. A mark keeps its number when another is removed. Marks leave by
 * `clear` (on send, restarts at 1) or one by one by `remove` (on send too, when
 * newer marks exist). Both stay findable, so an answer about them can still be
 * pointed at; a current mark with the same number wins, then the last to leave.
 */
export class PointMarkList {
  private current: Entry[] = [];
  private sent: Entry[] = [];
  private nextN = 1;
  private nextId = 1;
  /** Id of the first mark since the numbers last restarted. */
  private countFrom = 1;

  add(draft: MarkDraft): PointMark {
    const n = this.nextN++;
    const inside = (draft.inside ?? []).slice(0, MAX_INSIDE);
    const mark: PointMark = {
      id: String(this.nextId++),
      n,
      kind: draft.kind,
      app: draft.app,
      title: draft.title,
      label: draft.label,
      ...(draft.text ? { text: capText(draft.text) } : {}),
      ...(inside.length ? { inside: inside.map((t, i) => ({ ref: `${n}.${i + 1}`, role: t.role, name: t.name })) } : {}),
      ...(draft.image ? { image: draft.image } : {}),
      ...(draft.note ? { note: draft.note } : {}),
    };
    this.current.push({ mark, windowKey: draft.windowKey, rect: draft.rect, things: inside.map(t => t.rect) });
    return mark;
  }

  remove(id: string): void {
    const entry = this.current.find(e => e.mark.id === id);
    if (!entry) return;
    this.current = this.current.filter(e => e !== entry);
    this.sent = [...this.sent.filter(e => e.mark.n !== entry.mark.n), entry];
  }

  clear(): void {
    // Marks of this same count that were removed before stay findable; an older count goes.
    if (this.current.length) this.sent = [...this.sent.filter(e => Number(e.mark.id) >= this.countFrom), ...this.current];
    this.discard();
  }

  /** Drop marks that were never sent. What was sent before stays findable. */
  discard(): void {
    this.current = [];
    this.nextN = 1;
    this.countFrom = this.nextId;
  }

  /** Where the list stands now, for `rewind`. */
  position(): { id: number; n: number } {
    return { id: this.nextId, n: this.nextN };
  }

  /** Drop the marks made since `from`; the ones before it keep their place and number. */
  rewind(from: { id: number; n: number }): void {
    this.current = this.current.filter(e => Number(e.mark.id) < from.id);
    // The numbers restarted since then (a send went through): they start at 1 again.
    this.nextN = this.countFrom >= from.id ? 1 : from.n;
  }

  marks(): PointMark[] {
    return this.current.map(e => e.mark);
  }

  rects(): { n: number; rect: Rect }[] {
    return this.current.map(e => ({ n: e.mark.n, rect: e.rect }));
  }

  /** "2" is mark 2; "2.3" the third thing inside it. */
  resolve(ref: string): MarkTarget | null {
    const match = /^(\d{1,2})(?:\.(\d{1,2}))?$/.exec(ref.trim());
    if (!match) return null;
    const n = Number(match[1]);
    const entry = this.current.find(e => e.mark.n === n) ?? this.sent.find(e => e.mark.n === n);
    if (!entry) return null;
    if (match[2] === undefined) return { windowKey: entry.windowKey, rect: entry.rect, label: entry.mark.label };
    const i = Number(match[2]) - 1;
    const rect = entry.things[i];
    return rect ? { windowKey: entry.windowKey, rect, label: entry.mark.inside?.[i]?.name ?? entry.mark.label } : null;
  }
}
