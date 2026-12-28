/**
 * The two app-wide shortcuts a person can change: "Call Gizzi" and the Island
 * bar (program "Island bar + Team map", PLAN D14; point-and-ask decision 7).
 *
 * Electron-free so it can be unit tested: the caller passes `register` /
 * `unregister` (globalShortcut) and the saved value. Shortcuts cross the
 * bridge in the Settings recorder's spelling ("alt+space", "mod+shift+k";
 * ai `shortcut-recorder.tsx`); this file turns them into Electron
 * accelerators ("Alt+Space": Option+Space on a Mac).
 *
 * Rules:
 * - Call Gizzi: Option-Space (Alt+Space), then Option-Shift-G.
 *   Island bar: Option-Shift-Space, then Ctrl-Option-Shift-Space.
 * - At startup the saved key is tried, then the default, then the fallback.
 *   A key held by another app is never taken.
 * - The two features share a claims table, so they never hold the same key.
 *   A saved pick beats the other feature's unsaved default, whatever the
 *   start order. A key one of them frees goes back to the one that prefers it.
 * - If the picked key is not the live one, one notice asks the user to pick
 *   a shortcut (once per picked key, remembered across launches).
 * - A key picked in Settings that cannot be registered is not saved: the old
 *   key stays live and the reply carries `rejected` so Settings says why.
 * - Linux Wayland: Electron has no GlobalShortcuts portal here, so the reason
 *   is `wayland`.
 * - Until `start()` (and after `stop()`) nothing is held and the reason is
 *   `off`.
 */

export type HotkeyOwner = 'gizzi' | 'islandBar';

export const HOTKEY_DEFAULTS: Record<HotkeyOwner, { default: string; fallbacks: string[] }> = {
  gizzi: { default: 'alt+space', fallbacks: ['alt+shift+g'] },
  islandBar: { default: 'alt+shift+space', fallbacks: ['ctrl+alt+shift+space'] },
};

/** The Island bar's default before Option-Space went to Gizzi. */
const ISLAND_HOTKEY_OLD_DEFAULT = 'alt+space';

/**
 * One-time move to the new defaults. Picking the old default was never stored,
 * so anyone with the Island bar on and nothing saved keeps Option-Space.
 * Returns the key to save for the Island bar, or undefined to save nothing.
 * The caller records that it ran, and runs it before `start()`.
 */
export function migrateIslandDefault(state: {
  migrated: boolean;
  barIslandOn: boolean;
  saved: string | undefined;
}): string | undefined {
  if (state.migrated || !state.barIslandOn || state.saved) return undefined;
  return ISLAND_HOTKEY_OLD_DEFAULT;
}

/** Why the shortcut is (or is not) live. Mirrored in ai `shell-shortcuts.ts`. */
export type IslandHotkeyReason = 'ok' | 'fallback' | 'taken' | 'wayland' | 'off';

export interface HotkeyStatus {
  /** What the user picked (or the default), recorder spelling. */
  shortcut: string;
  /** What the OS actually gave us, or null when nothing is registered. */
  active: string | null;
  reason: IslandHotkeyReason;
  /** Only on a `set` reply: the key that could not be used. The old key stays live. */
  rejected?: { shortcut: string; why: 'taken' | 'invalid'; heldBy?: HotkeyOwner };
  default: string;
  fallback: string;
  /** The picked key is not live because the other feature holds it. */
  heldBy?: HotkeyOwner;
}

export type IslandHotkeyStatus = HotkeyStatus;

const MODIFIERS: Record<string, string> = {
  mod: 'CommandOrControl',
  ctrl: 'Control',
  alt: 'Alt',
  shift: 'Shift',
  meta: 'Super',
};
const NAMED_KEYS: Record<string, string> = {
  space: 'Space', enter: 'Enter', escape: 'Escape', backspace: 'Backspace', delete: 'Delete', tab: 'Tab',
  up: 'Up', down: 'Down', left: 'Left', right: 'Right', home: 'Home', end: 'End', pageup: 'PageUp', pagedown: 'PageDown',
  '+': 'Plus',
};
const PUNCTUATION = new Set([',', '.', '/', ';', "'", '[', ']', '\\', '-', '=', '`']);

/**
 * Recorder spelling → Electron accelerator, or null when it cannot be a
 * global shortcut (no key, unknown key, or no modifier other than Shift).
 */
export function toAccelerator(shortcut: string): string | null {
  const parts = shortcut.trim().toLowerCase().split('+').filter(Boolean);
  // "mod++" spells the plus key.
  if (shortcut.trim().endsWith('++')) parts.push('+');
  const key = parts.pop();
  if (!key) return null;
  const mods: string[] = [];
  for (const part of parts) {
    const mod = MODIFIERS[part];
    if (!mod) return null;
    if (!mods.includes(mod)) mods.push(mod);
  }
  if (!mods.some((m) => m !== 'Shift')) return null;
  let electronKey: string | null = null;
  if (NAMED_KEYS[key]) electronKey = NAMED_KEYS[key];
  else if (/^[a-z0-9]$/.test(key)) electronKey = key.toUpperCase();
  else if (/^f([1-9]|1[0-9]|2[0-4])$/.test(key)) electronKey = key.toUpperCase();
  else if (PUNCTUATION.has(key)) electronKey = key;
  if (!electronKey) return null;
  return [...mods, electronKey].join('+');
}

/** The keys tried at startup, in order, without repeats. */
export function hotkeyCandidates(picked: string, owner: HotkeyOwner): string[] {
  return [...new Set([picked, HOTKEY_DEFAULTS[owner].default, ...HOTKEY_DEFAULTS[owner].fallbacks])];
}

const OWNER_WORDS: Record<HotkeyOwner, { name: string; holder: string; does: string; noKey: string }> = {
  gizzi: { name: 'Gizzi', holder: 'Gizzi', does: 'calls Gizzi', noKey: 'Gizzi has no shortcut. Pick one in Settings > About > Keyboard shortcuts, or click Gizzi.' },
  islandBar: { name: 'Island bar', holder: 'the Island bar', does: 'opens the Island bar', noKey: 'the Island bar has no shortcut. Pick one in Settings > About > Keyboard shortcuts, or open it from the tray.' },
};

/** Text for the one-time "pick your shortcut" notice. */
export function hotkeyNoticeBody(owner: HotkeyOwner, status: HotkeyStatus, label: (shortcut: string) => string): string {
  const used = `${label(status.shortcut)} is used by ${status.heldBy ? OWNER_WORDS[status.heldBy].holder : 'another app'}`;
  const words = OWNER_WORDS[owner];
  if (status.active) {
    return `${used}, so ${label(status.active)} ${words.does}. Pick your shortcut in Settings > About > Keyboard shortcuts.`;
  }
  return `${used}, so ${words.noKey}`;
}

/** "alt+shift+space" → "⌥⇧Space" (Mac) or "Alt+Shift+Space". For notices and logs. */
export function islandHotkeyLabel(shortcut: string, platform: string): string {
  const mac = platform === 'darwin';
  const parts = shortcut.toLowerCase().split('+').filter(Boolean);
  const key = parts.pop() ?? '';
  const keyLabel = NAMED_KEYS[key] ?? key.toUpperCase();
  const macSym: Record<string, string> = { ctrl: '⌃', alt: '⌥', shift: '⇧', mod: '⌘', meta: '⌘' };
  const otherName: Record<string, string> = { mod: 'Ctrl', ctrl: 'Ctrl', alt: 'Alt', shift: 'Shift', meta: 'Win' };
  if (mac) {
    const order = ['ctrl', 'alt', 'shift', 'mod', 'meta'];
    return order.filter((m) => parts.includes(m)).map((m) => macSym[m]).join('') + keyLabel;
  }
  const order = ['mod', 'ctrl', 'alt', 'shift', 'meta'];
  return [...new Set(order.filter((m) => parts.includes(m)).map((m) => otherName[m]))].concat(keyLabel).join('+');
}

export interface HotkeyDeps {
  platform: string;
  /** `XDG_SESSION_TYPE`. */
  sessionType: string | undefined;
  /** globalShortcut.register; may throw on a bad accelerator. */
  register: (accelerator: string, onPress: () => void) => boolean;
  unregister: (accelerator: string) => void;
  /** Saved pick (recorder spelling), or undefined for the default. */
  readSaved: () => string | undefined;
  /** Save a pick; undefined clears it (back to the default). */
  save: (shortcut: string | undefined) => void;
  /** Picked key the "pick your shortcut" notice was last shown for. */
  readNoticeShownFor: () => string | undefined;
  saveNoticeShownFor: (shortcut: string | undefined) => void;
  notify: (title: string, body: string) => void;
  /** The hotkey was pressed. */
  onPress: () => void;
  /** Status changed (push to every renderer). */
  onChange?: (status: HotkeyStatus) => void;
  log?: (message: string) => void;
}

export type IslandHotkeyDeps = HotkeyDeps;

export interface GlobalHotkeyOptions extends HotkeyDeps {
  owner: HotkeyOwner;
  /** One table shared by every hotkey, from `createHotkeyClaims()`. */
  claims: HotkeyClaims;
}

export interface GlobalHotkey {
  /** Register (saved → default → fallback). Call when the feature turns on. */
  start: () => HotkeyStatus;
  status: () => HotkeyStatus;
  /** Settings picked a key; null/'' restores the default. */
  set: (shortcut: string | null) => HotkeyStatus;
  /** Release the key while Settings records one, so pressing it does nothing. */
  suspend: (suspended: boolean) => void;
  /** Release the key; the reason becomes `off`. Call when the feature turns off. */
  stop: () => HotkeyStatus;
}

export type IslandHotkey = GlobalHotkey;

interface HotkeyClaim {
  key: string;
  /** The person saved this key, as opposed to a default or fallback. */
  saved: boolean;
  /** Let go of the key; call the result once the other feature has claimed it. */
  yieldKey: () => () => void;
}

export interface HotkeyClaims {
  holder: (key: string, asker: HotkeyOwner) => (HotkeyClaim & { owner: HotkeyOwner }) | undefined;
  set: (owner: HotkeyOwner, claim: HotkeyClaim | null) => void;
  /** `owner` let go of a key: the others look again. */
  freed: (owner: HotkeyOwner) => void;
  onFreed: (owner: HotkeyOwner, listener: () => void) => void;
}

export function createHotkeyClaims(): HotkeyClaims {
  const claims = new Map<HotkeyOwner, HotkeyClaim>();
  const listeners = new Map<HotkeyOwner, () => void>();
  return {
    holder(key, asker) {
      for (const [owner, claim] of claims) {
        if (owner !== asker && claim.key === key) return { ...claim, owner };
      }
      return undefined;
    },
    set(owner, claim) {
      if (claim) claims.set(owner, claim);
      else claims.delete(owner);
    },
    freed(owner) {
      for (const [other, listener] of listeners) if (other !== owner) listener();
    },
    onFreed(owner, listener) { listeners.set(owner, listener); },
  };
}

export function createGlobalHotkey(deps: GlobalHotkeyOptions): GlobalHotkey {
  const { owner, claims } = deps;
  const defaults = HOTKEY_DEFAULTS[owner];
  const tag = `[Hotkey ${owner}]`;
  const wayland = deps.platform === 'linux' && deps.sessionType === 'wayland';
  let picked = cleanSaved(deps.readSaved());
  let active: string | null = null;
  let suspended = false;
  let off = true;
  let lastEmitted = '';

  /** Same physical key, however it is spelled. */
  function claimKey(shortcut: string): string {
    const mod = deps.platform === 'darwin' ? 'Super' : 'Control';
    return (toAccelerator(shortcut) ?? shortcut).replace('CommandOrControl', mod).split('+').sort().join('+');
  }

  function cleanSaved(saved: string | undefined): string {
    const value = typeof saved === 'string' ? saved.trim().toLowerCase() : '';
    return value && toAccelerator(value) ? value : defaults.default;
  }

  function isSavedPick(shortcut: string): boolean {
    return deps.readSaved()?.trim().toLowerCase() === shortcut;
  }

  function tryRegister(shortcut: string): boolean {
    const accel = toAccelerator(shortcut);
    if (!accel) return false;
    try {
      return deps.register(accel, deps.onPress) === true;
    } catch (err) {
      deps.log?.(`${tag} register ${accel} threw: ${String(err)}`);
      return false;
    }
  }

  function release(shortcut: string | null): void {
    const accel = shortcut ? toAccelerator(shortcut) : null;
    if (!accel) return;
    try { deps.unregister(accel); } catch { /* already gone */ }
  }

  function claim(shortcut: string, saved: boolean): void {
    claims.set(owner, { key: claimKey(shortcut), saved, yieldKey });
  }

  /** Register and claim one candidate. While suspended it is only checked and claimed. */
  function acquire(candidate: string): boolean {
    const saved = isSavedPick(candidate);
    const holder = claims.holder(claimKey(candidate), owner);
    if (holder && (!saved || holder.saved)) return false;
    const resettle = holder?.yieldKey();
    const ok = tryRegister(candidate);
    if (ok) {
      claim(candidate, saved);
      if (suspended) release(candidate);
    }
    resettle?.();
    return ok;
  }

  /** The other feature has a saved pick on the key this one holds by default. */
  function yieldKey(): () => void {
    if (!suspended) release(active);
    active = null;
    claims.set(owner, null);
    return () => {
      registerChain();
      maybeNotify(status());
      emit();
    };
  }

  function reasonFor(): IslandHotkeyReason {
    if (off) return 'off';
    if (wayland) return 'wayland';
    if (active === picked) return 'ok';
    return active ? 'fallback' : 'taken';
  }

  function status(): HotkeyStatus {
    const reason = reasonFor();
    const heldBy = reason === 'fallback' || reason === 'taken'
      ? claims.holder(claimKey(picked), owner)?.owner
      : undefined;
    return {
      shortcut: picked,
      active,
      reason,
      default: defaults.default,
      fallback: defaults.fallbacks[0],
      ...(heldBy ? { heldBy } : {}),
    };
  }

  function registerChain(): void {
    active = null;
    claims.set(owner, null);
    for (const candidate of hotkeyCandidates(picked, owner)) {
      if (acquire(candidate)) { active = candidate; break; }
      deps.log?.(`${tag} ${candidate} is taken or invalid`);
    }
  }

  /** A key was freed: move up to a more preferred one if it is now available. */
  function reconsider(): void {
    if (off) return;
    const candidates = hotkeyCandidates(picked, owner);
    const rank = active ? candidates.indexOf(active) : -1;
    for (const candidate of rank < 0 ? candidates : candidates.slice(0, rank)) {
      const previous = active;
      if (!acquire(candidate)) continue;
      if (!suspended) release(previous);
      active = candidate;
      claims.freed(owner);
      break;
    }
    if (JSON.stringify(status()) !== lastEmitted) emit();
  }

  /** One notice per picked key that could not be used. */
  function maybeNotify(s: HotkeyStatus): void {
    if (s.reason !== 'fallback' && s.reason !== 'taken') return;
    if (deps.readNoticeShownFor() === s.shortcut) return;
    deps.saveNoticeShownFor(s.shortcut);
    deps.notify(
      `Pick your ${OWNER_WORDS[owner].name} shortcut`,
      hotkeyNoticeBody(owner, s, (k) => islandHotkeyLabel(k, deps.platform)),
    );
  }

  function emit(): HotkeyStatus {
    const s = status();
    lastEmitted = JSON.stringify(s);
    deps.onChange?.(s);
    return s;
  }

  function rejected(shortcut: string, why: 'taken' | 'invalid', heldBy?: HotkeyOwner): HotkeyStatus {
    return { ...status(), rejected: { shortcut, why, ...(heldBy ? { heldBy } : {}) } };
  }

  claims.onFreed(owner, reconsider);

  return {
    start() {
      if (!off) return status();
      off = false;
      suspended = false;
      picked = cleanSaved(deps.readSaved());
      registerChain();
      maybeNotify(status());
      return emit();
    },
    status,
    set(next) {
      if (off) return status();
      const wanted = next && next.trim() ? next.trim().toLowerCase() : defaults.default;
      if (!toAccelerator(wanted)) return rejected(wanted, 'invalid');
      const toSave = wanted === defaults.default ? undefined : wanted;
      if (wanted === active) {
        picked = wanted;
        deps.save(toSave);
        claim(wanted, toSave !== undefined);
        return emit();
      }
      const holder = claims.holder(claimKey(wanted), owner);
      if (holder) return rejected(wanted, 'taken', holder.owner);
      // Try the new key while the old one is still held; swap only on success.
      if (!tryRegister(wanted)) return rejected(wanted, 'taken');
      if (!suspended) release(active);
      else release(wanted); // still recording: hold nothing until resume
      picked = wanted;
      active = wanted;
      deps.save(toSave);
      deps.saveNoticeShownFor(undefined);
      claim(wanted, toSave !== undefined);
      const reply = emit();
      claims.freed(owner);
      return reply;
    },
    suspend(on) {
      if (off || on === suspended) return;
      suspended = on;
      if (on) {
        release(active);
        return;
      }
      if (active && !tryRegister(active)) {
        // Another app grabbed it while we were recording; run the chain again.
        registerChain();
        emit();
        claims.freed(owner);
      }
    },
    stop() {
      if (off) return status();
      if (!suspended) release(active);
      active = null;
      suspended = false;
      off = true;
      claims.set(owner, null);
      const reply = emit();
      claims.freed(owner);
      return reply;
    },
  };
}

/** The Island bar's hotkey. Pass the shared claims table when Gizzi has one too. */
export function createIslandHotkey(deps: IslandHotkeyDeps, claims: HotkeyClaims = createHotkeyClaims()): IslandHotkey {
  return createGlobalHotkey({ ...deps, owner: 'islandBar', claims });
}

// ─── Allternit Live keys (PLAN steps 7 and 10) ────────────────────────────────

/** While Live is open, ⌘D (Ctrl+D) switches between talking and typing. */
export const LIVE_TYPE_SHORTCUT = 'mod+d';
/** Esc twice within this long stops every agent. */
export const DOUBLE_ESCAPE_MS = 1000;

/**
 * Esc pressed twice within DOUBLE_ESCAPE_MS. Fed one call per Esc key-down
 * (never auto-repeat); true on the second press, and a third press starts a
 * new pair. Pure, so the timing is testable. The macOS driver keeps the same
 * rule in its listen-only tap (allternit_driver/live/macos.py DoubleEscape).
 */
export function createDoubleEscape(now: () => number = Date.now, windowMs: number = DOUBLE_ESCAPE_MS) {
  let last = Number.NEGATIVE_INFINITY;
  return {
    press(): boolean {
      const t = now();
      if (t - last <= windowMs) {
        last = Number.NEGATIVE_INFINITY;
        return true;
      }
      last = t;
      return false;
    },
    reset(): void { last = Number.NEGATIVE_INFINITY; },
  };
}

/**
 * ⌘D for Live's talk/type switch, held only while Live is open: ⌘D means
 * "Don't Save", "Bookmark" or "Duplicate" in other apps, so it is released the
 * moment Live closes. A key another app holds is never taken (`armed()` stays
 * false and the toggle lives on the Island's own button).
 */
export function createLiveTypeToggle(deps: {
  register: (accelerator: string, onPress: () => void) => boolean;
  unregister: (accelerator: string) => void;
  onToggle: () => void;
  log?: (message: string) => void;
}) {
  const accel = toAccelerator(LIVE_TYPE_SHORTCUT)!;
  let held = false;
  return {
    arm(): boolean {
      if (held) return true;
      try {
        held = deps.register(accel, deps.onToggle) === true;
      } catch (err) {
        deps.log?.(`[Live] register ${accel} threw: ${String(err)}`);
        held = false;
      }
      if (!held) deps.log?.(`[Live] ${accel} is taken; typing toggles from the Island only`);
      return held;
    },
    disarm(): void {
      if (!held) return;
      held = false;
      try { deps.unregister(accel); } catch { /* already gone */ }
    },
    armed: () => held,
  };
}
