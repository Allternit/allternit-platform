// Live window input (contract 4c "Window input rules"): the person's clicks and
// typing reach the lane's browser through CDP Input.dispatchMouseEvent /
// dispatchKeyEvent / insertText, from frame-relative coordinates (0..1 of the
// frame the person was looking at).
//
// Refused, with the contract's code `sign_in_elsewhere`:
//   - the focused element is a password field (checked before every key/text
//     event, so a click that lands in one does not let typing through);
//   - the page shows a verification challenge.
// Passwords and cookies never pass through Allternit: the person finishes in the
// lane's own window on their computer.
import type { CdpLike } from "./screencast.js";

export const MAX_EVENTS = 64;
export const MAX_TEXT = 2000;
export const MAX_EVENTS_PER_SECOND = 120;

export type WindowEvent =
  | { type: "mouse"; action: "move" | "down" | "up" | "click" | "dblclick" | "wheel"; x: number; y: number; button?: "left" | "right" | "middle"; deltaX?: number; deltaY?: number; modifiers?: string[] }
  | { type: "key"; action: "down" | "up"; key: string; code?: string; modifiers?: string[] }
  | { type: "text"; text: string };

export type WindowInputError = "bad_request" | "rate_limited" | "sign_in_elsewhere";

export interface WindowInputResult {
  accepted: number;
  rejected: number;
  /** Set when the call stopped early. */
  error?: WindowInputError;
}

const MOD_BITS: Record<string, number> = { alt: 1, ctrl: 2, control: 2, meta: 4, cmd: 4, shift: 8 };
const modMask = (m?: string[]) => (m ?? []).reduce((a, k) => a | (MOD_BITS[k.toLowerCase()] ?? 0), 0);
const VK: Record<string, number> = {
  Backspace: 8, Tab: 9, Enter: 13, Escape: 27, " ": 32, PageUp: 33, PageDown: 34, End: 35, Home: 36,
  ArrowLeft: 37, ArrowUp: 38, ArrowRight: 39, ArrowDown: 40, Delete: 46,
};
const MOUSE_BUTTONS = new Set(["left", "right", "middle"]);
const MOUSE_ACTIONS = new Set(["move", "down", "up", "click", "dblclick", "wheel"]);

/** Strict shape check: unknown keys are rejected (contract rule 3). Returns the typed events or null. */
export function parseEvents(raw: unknown): WindowEvent[] | null {
  if (!Array.isArray(raw) || raw.length > MAX_EVENTS) return null;
  const out: WindowEvent[] = [];
  const only = (o: Record<string, unknown>, keys: string[]) => Object.keys(o).every((k) => keys.includes(k));
  const unit = (v: unknown) => typeof v === "number" && Number.isFinite(v) && v >= 0 && v <= 1;
  const mods = (v: unknown) => v === undefined || (Array.isArray(v) && v.every((m) => typeof m === "string" && m.toLowerCase() in MOD_BITS));
  for (const e of raw) {
    if (!e || typeof e !== "object") return null;
    const o = e as Record<string, unknown>;
    if (o.type === "mouse") {
      if (!only(o, ["type", "action", "x", "y", "button", "deltaX", "deltaY", "modifiers"])) return null;
      if (typeof o.action !== "string" || !MOUSE_ACTIONS.has(o.action) || !unit(o.x) || !unit(o.y)) return null;
      if (o.button !== undefined && !(typeof o.button === "string" && MOUSE_BUTTONS.has(o.button))) return null;
      for (const d of ["deltaX", "deltaY"]) if (o[d] !== undefined && !(typeof o[d] === "number" && Number.isFinite(o[d] as number))) return null;
      if (!mods(o.modifiers)) return null;
      out.push(o as unknown as WindowEvent);
    } else if (o.type === "key") {
      if (!only(o, ["type", "action", "key", "code", "modifiers"])) return null;
      if ((o.action !== "down" && o.action !== "up") || typeof o.key !== "string" || !o.key || o.key.length > 32) return null;
      if (o.code !== undefined && typeof o.code !== "string") return null;
      if (!mods(o.modifiers)) return null;
      out.push(o as unknown as WindowEvent);
    } else if (o.type === "text") {
      if (!only(o, ["type", "text"]) || typeof o.text !== "string" || o.text.length > MAX_TEXT) return null;
      out.push(o as unknown as WindowEvent);
    } else return null;
  }
  return out;
}

// Page-side checks, evaluated through Runtime.evaluate. Shadow roots and same-origin frames are followed.
const FOCUSED_WALK = `let d = document, e = d.activeElement;
  for (let i = 0; i < 8 && e; i++) {
    if (e.shadowRoot && e.shadowRoot.activeElement) { e = e.shadowRoot.activeElement; continue; }
    if (e.tagName === 'IFRAME') { try { const n = e.contentDocument && e.contentDocument.activeElement; if (n && n !== e) { e = n; continue; } } catch (_) {} }
    break;
  }`;
const IS_PASSWORD_EL = `((e.tagName === 'INPUT' && String(e.type).toLowerCase() === 'password') || /(current|new)-password/.test((e.getAttribute && e.getAttribute('autocomplete') || '').toLowerCase()))`;
const FOCUSED_IS_PASSWORD = `(() => {
  ${FOCUSED_WALK}
  if (!e) return false;
  return ${IS_PASSWORD_EL};
})()`;
// The same walk and password test, plus "text" for any other editable element.
const FOCUS_KIND = `(() => {
  ${FOCUSED_WALK}
  if (!e) return null;
  if (${IS_PASSWORD_EL}) return 'focus:password';
  if (e.isContentEditable || e.tagName === 'TEXTAREA' || (e.tagName === 'INPUT' && !/^(button|submit|reset|checkbox|radio|file|image|range|color)$/i.test(String(e.type)))) return 'focus:text';
  return null;
})()`;

const CHALLENGE_PRESENT = `(() => {
  if (/^just a moment/i.test(document.title)) return true;
  if (document.querySelector("input[name='cf-turnstile-response'], [id^='cf-chl-widget-'], iframe[src*='challenges.cloudflare.com'], #challenge-form")) return true;
  const t = (document.body && document.body.innerText || '').slice(0, 4000);
  return /performing security verification|verifying you are human|checking your browser|checking if the site connection is secure|verify you are human/i.test(t);
})()`;

const VIEWPORT = `[window.innerWidth, window.innerHeight]`;

async function evalBool(cdp: CdpLike, expression: string): Promise<boolean> {
  const r = await cdp.send("Runtime.evaluate", { expression, returnByValue: true });
  return r?.result?.value === true;
}

/** Whether the page currently shows a verification challenge. */
export const challengeVisible = (cdp: CdpLike) => evalBool(cdp, CHALLENGE_PRESENT).catch(() => false);
/** Whether the focused element is a password field. */
export const passwordFocused = (cdp: CdpLike) => evalBool(cdp, FOCUSED_IS_PASSWORD).catch(() => false);

export interface WindowHint {
  focus: "password" | "text" | null;
  challenge: boolean;
}

/** Focus and challenge hint for a frame response, using the same checks that refuse input. */
export async function windowHint(cdp: CdpLike): Promise<WindowHint> {
  const kind = await cdp
    .send("Runtime.evaluate", { expression: FOCUS_KIND, returnByValue: true })
    .then((r) => r?.result?.value)
    .catch(() => null);
  const focus = kind === "focus:password" ? "password" : kind === "focus:text" ? "text" : null;
  return { focus, challenge: await challengeVisible(cdp) };
}

/** Sliding one-second window for the 120 events/s limit. */
export class RateWindow {
  private stamps: number[] = [];
  constructor(private readonly limit = MAX_EVENTS_PER_SECOND, private readonly now: () => number = Date.now) {}
  /** Reserve n events; false (and nothing reserved) when it would exceed the limit. */
  take(n: number): boolean {
    const t = this.now();
    this.stamps = this.stamps.filter((s) => t - s < 1000);
    if (this.stamps.length + n > this.limit) return false;
    for (let i = 0; i < n; i++) this.stamps.push(t);
    return true;
  }
}

export async function applyWindowInput(cdp: CdpLike, events: WindowEvent[], rate: RateWindow): Promise<WindowInputResult> {
  if (!rate.take(events.length)) return { accepted: 0, rejected: events.length, error: "rate_limited" };
  if (await challengeVisible(cdp)) return { accepted: 0, rejected: events.length, error: "sign_in_elsewhere" };
  const vp = await cdp.send("Runtime.evaluate", { expression: VIEWPORT, returnByValue: true });
  const [vw, vh] = (vp?.result?.value as [number, number] | undefined) ?? [0, 0];
  let accepted = 0;
  for (const e of events) {
    if (e.type === "mouse") {
      await mouse(cdp, e, vw * e.x, vh * e.y);
    } else {
      // Typing never reaches a password field, however the focus got there.
      if (await passwordFocused(cdp)) return { accepted, rejected: events.length - accepted, error: "sign_in_elsewhere" };
      if (e.type === "key") await key(cdp, e);
      else await cdp.send("Input.insertText", { text: e.text });
    }
    accepted += 1;
  }
  return { accepted, rejected: 0 };
}

async function mouse(cdp: CdpLike, e: Extract<WindowEvent, { type: "mouse" }>, x: number, y: number): Promise<void> {
  const button = e.button ?? "left";
  const modifiers = modMask(e.modifiers);
  const base = { x, y, modifiers };
  const press = (clickCount: number) => cdp.send("Input.dispatchMouseEvent", { ...base, type: "mousePressed", button, clickCount });
  const release = (clickCount: number) => cdp.send("Input.dispatchMouseEvent", { ...base, type: "mouseReleased", button, clickCount });
  switch (e.action) {
    case "move":
      await cdp.send("Input.dispatchMouseEvent", { ...base, type: "mouseMoved", button: "none" });
      break;
    case "down":
      await press(1);
      break;
    case "up":
      await release(1);
      break;
    case "click":
      await cdp.send("Input.dispatchMouseEvent", { ...base, type: "mouseMoved", button: "none" });
      await press(1);
      await release(1);
      break;
    case "dblclick":
      await cdp.send("Input.dispatchMouseEvent", { ...base, type: "mouseMoved", button: "none" });
      await press(1);
      await release(1);
      await press(2);
      await release(2);
      break;
    case "wheel":
      await cdp.send("Input.dispatchMouseEvent", { ...base, type: "mouseWheel", deltaX: e.deltaX ?? 0, deltaY: e.deltaY ?? 0 });
      break;
  }
}

async function key(cdp: CdpLike, e: Extract<WindowEvent, { type: "key" }>): Promise<void> {
  const modifiers = modMask(e.modifiers);
  const vk = VK[e.key] ?? (e.key.length === 1 ? e.key.toUpperCase().charCodeAt(0) : undefined);
  const printable = e.key.length === 1 && !(modifiers & (1 | 2 | 4));
  const text = e.key === "Enter" ? "\r" : printable ? e.key : undefined;
  if (e.action === "up") {
    await cdp.send("Input.dispatchKeyEvent", { type: "keyUp", key: e.key, code: e.code, modifiers, windowsVirtualKeyCode: vk });
    return;
  }
  await cdp.send("Input.dispatchKeyEvent", {
    type: text ? "keyDown" : "rawKeyDown",
    key: e.key,
    code: e.code,
    modifiers,
    windowsVirtualKeyCode: vk,
    ...(text ? { text, unmodifiedText: text } : {}),
  });
}
