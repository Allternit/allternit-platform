/**
 * iPhones connected with the Allternit App Store app (route `iphone-app-store`,
 * serials `app:<phoneId>`). The app has no XCTest runner and no Bluetooth
 * board, so a bot gets two things on these phones:
 *
 * - **The screen.** The app's broadcast extension streams iCTRL packets
 *   (phone-ios-video.ts framing, types 0–5) out to the account's node
 *   (allternit-api), which opens the sealed envelopes and fans the plaintext
 *   packets out to viewers of `app:<id>` on the usual
 *   `/api/v1/phones/:serial/ws-token` + `/ws/phones/:serial/stream`. Desktop
 *   watches as one more viewer (AppPhoneViewerSession), parsed with the same
 *   IosVideoPacketParser the linked-iPhone lane uses, so the in-app live view
 *   and phone.screenshot share one stream. A still for the bot is the last
 *   keyframe and the frames after it, decoded by Chromium's own H.264 decoder
 *   (decodeStill, injected; phone-service.ts runs it in a hidden window).
 * - **The app's own browser** (ACI browser): phone.web.* go to the node's
 *   `POST /api/v1/phones/app/:id/rpc`, which forwards them to the app's control
 *   socket while the app is open. 409 `app_not_open` when it isn't.
 *
 * Taps and swipes on other apps go through a Phone Use tap route
 * (phone-route.ts: iPhone Mirroring, or a Bluetooth keyboard from the Mac, an
 * Android phone, a second iPhone/iPad or the USB Agent board). This lane has
 * none of its own, so those tools answer `not_supported` here (APP_TAPS_MESSAGE).
 *
 * Everything that talks to the node is injected (AppPhoneNode), so the lane is
 * unit-tested with no phone and no node.
 */

import WebSocket from 'ws';
import { IosVideoPacketParser, type IosVideoConfig } from './phone-ios-video.js';
import type { PhoneAudioMeta, PhoneInputEvent, PhoneStreamMeta, PhoneStreamStatus, ScrcpyDeviceMessage } from './phone-scrcpy.js';
import type { StreamConsumer, StreamSessionHandle } from './phone-stream.js';
import { canonicalHash, type ApprovalGate, type ToolErrorCode, type ToolResult, type UsbPhoneBackend } from './phone-tools.js';

export const APP_SERIAL_PREFIX = 'app:';
export const APP_PHONE_ROUTE = 'iphone-app-store';
/** Listing route of an Android phone on the app-phone lane (the Allternit Android app). */
export const ANDROID_APP_ROUTE = 'android-app';
export type AppPlatform = 'ios' | 'android';

/** What to tell the person while an app phone is not sharing its screen. */
export const appWaitMessage = (platform: AppPlatform | undefined, name: string): string =>
  platform === 'android' ? `Tap Start on ${name || 'your phone'} to share its screen.` : APP_SHARE_SCREEN_MESSAGE;
/** The Desktop live view of an iPhone is watch-only (no viewer input on that lane). */
export const IPHONE_LIVE_VIEW_MESSAGE = 'The live view of an iPhone is watch-only. Your assistant taps it through iPhone Mirroring or a Bluetooth keyboard (Settings > Computers > Phones).';
/** Phone Use tap routes (contract §1), for the answer when none is set up. */
export const APP_TAPS_MESSAGE =
  'Taps in other apps need iPhone Mirroring on a Mac, or a Bluetooth keyboard from the Mac, an Android phone, a second iPhone or iPad, or the USB Agent board (Settings > Computers > Phones)';
export const APP_SHARE_SCREEN_MESSAGE = 'Open the Allternit app on your iPhone and tap Share screen.';
export const APP_NOT_OPEN_MESSAGE = 'Open the Allternit app on the iPhone. The bot can use its browser only while the app is open.';

/** The app's web.* / screen.prompt error codes (spec "Decisions fixed after the iOS build" 10) → tool errors. */
const APP_ERRORS: Record<string, { error: ToolErrorCode; message: string }> = {
  stopped_by_user: { error: 'approval_denied', message: 'The person stopped the bot in the Allternit app\'s browser. Don\'t retry unless they ask you to.' },
  browser_not_open: { error: 'app_not_open', message: 'The browser isn\'t open in the Allternit app. Ask the person to open it, or use phone.web.open.' },
  stale_ref: { error: 'not_found', message: 'That element ref is from an older page. Take a new phone.web.snapshot and use a ref from it.' },
  not_editable: { error: 'invalid_args', message: 'That element can\'t be typed into. Pick a text field from the latest phone.web.snapshot.' },
  bad_params: { error: 'invalid_args', message: 'The Allternit app refused the arguments.' },
  unknown_method: { error: 'not_supported', message: 'The Allternit app on this iPhone is too old for this. Update it from the App Store.' },
  script_error: { error: 'phone_failed', message: 'The page didn\'t let the Allternit app read or act on it.' },
  internal: { error: 'phone_failed', message: 'The Allternit app hit an error. Try again.' },
  app_not_open: { error: 'app_not_open', message: APP_NOT_OPEN_MESSAGE },
  // Device Access (calendar, reminders, contacts): switched off in the app, or iOS access denied.
  device_access_off: { error: 'device_access_off', message: 'The person has not turned this on. Ask them to open the Allternit app on the iPhone, go to Settings > Device Access and switch it on. Do not retry until they say so.' },
  permission_denied: { error: 'device_access_off', message: 'iOS access is denied for the Allternit app. Ask the person to allow it in the iPhone Settings app (Allternit), then switch it on in Settings > Device Access.' },
  device_failed: { error: 'phone_failed', message: 'The iPhone could not complete that.' },
  // Device contract (CONTRACT-device-mac-2026-12-11 §4): the same codes on every device.
  needs_setup: { error: 'device_access_off', message: 'The person has not been asked for this access yet. Ask them to open the Allternit app on the iPhone, go to Settings > Device Access, switch it on and allow it. Do not retry until they say so.' },
  device_offline: { error: 'app_not_open', message: APP_NOT_OPEN_MESSAGE },
  unknown_outcome: { error: 'uncertain', message: 'The change was sent but no answer came, so it may or may not have happened. Do not retry: ask the person to check.' },
  not_found: { error: 'not_found', message: 'No event or reminder has that id. List them again and use an id from the list.' },
};

/** The same codes from this Mac's device host (mac-host-client.ts), worded for the Mac. */
const MAC_ERRORS: Record<string, { error: ToolErrorCode; message: string }> = {
  device_access_off: { error: 'device_access_off', message: 'The person has not turned this on for this Mac. Ask them to open Allternit Desktop, go to Settings > Device Access and switch it on. Do not retry until they say so.' },
  permission_denied: { error: 'device_access_off', message: 'macOS access is denied for Allternit. Ask the person to allow it in System Settings > Privacy & Security, then switch it on in Allternit Desktop Settings > Device Access.' },
  needs_setup: { error: 'device_access_off', message: 'This Mac has not been asked for this access yet. Ask the person to turn it on and allow it in Allternit Desktop Settings > Device Access. Do not retry until they say so.' },
  device_offline: { error: 'device_offline', message: 'The Allternit device host on this Mac is not running. Ask the person to open Allternit Desktop and check Settings > Device Access.' },
  bad_params: { error: 'invalid_args', message: 'This Mac refused the arguments.' },
  unknown_method: { error: 'not_supported', message: 'This Mac cannot do this (not available on a Mac, or the Allternit device host is older). Update Allternit Desktop.' },
  device_failed: { error: 'phone_failed', message: 'This Mac could not complete that.' },
  bad_request: { error: 'phone_failed', message: 'The Allternit device host on this Mac did not understand the request. Update Allternit Desktop.' },
  internal: { error: 'phone_failed', message: 'The Allternit device host on this Mac hit an error. Try again.' },
  ETIMEDOUT: { error: 'timeout', message: 'This Mac did not answer in time. Try again.' },
};

/** The same codes from this PC's device host (win-host-client.ts, native-mac step 17), worded for Windows. */
const WIN_ERRORS: Record<string, { error: ToolErrorCode; message: string }> = {
  device_access_off: { error: 'device_access_off', message: 'The person has not turned this on for this PC. Ask them to open Allternit Desktop, go to Settings > Device Access and switch it on. Do not retry until they say so.' },
  permission_denied: { error: 'device_access_off', message: 'Windows access is denied for Allternit. Ask the person to allow it in Windows Settings > Privacy & security, then switch it on in Allternit Desktop Settings > Device Access.' },
  needs_setup: { error: 'device_access_off', message: 'This PC has not been set up for this access yet. Ask the person to turn it on in Allternit Desktop Settings > Device Access. Do not retry until they say so.' },
  device_offline: { error: 'device_offline', message: 'The Allternit device host on this PC is not running. Ask the person to open Allternit Desktop and check Settings > Device Access.' },
  bad_params: { error: 'invalid_args', message: 'This PC refused the arguments.' },
  unknown_method: { error: 'not_supported', message: 'This PC cannot do this (Windows has no Reminders, or the Allternit device host is older). Update Allternit Desktop.' },
  device_failed: { error: 'phone_failed', message: 'This PC could not complete that.' },
  not_found: { error: 'not_found', message: 'No such item on this PC. On Windows, Allternit can delete only events it added.' },
  bad_request: { error: 'phone_failed', message: 'The Allternit device host on this PC did not understand the request. Update Allternit Desktop.' },
  internal: { error: 'phone_failed', message: 'The Allternit device host on this PC hit an error. Try again.' },
  ETIMEDOUT: { error: 'timeout', message: 'This PC did not answer in time. Try again.' },
};

/** A device error code (contract §4) as the tool error a bot gets, worded for the iPhone, this Mac or this PC. */
export function deviceError(code: string, detail: string, on: 'iphone' | 'mac' | 'windows'): ToolResult {
  const known = (on === 'mac' ? MAC_ERRORS[code] : on === 'windows' ? WIN_ERRORS[code] : undefined) ?? APP_ERRORS[code];
  if (!known) return fail('phone_failed', detail || `The device answered ${code || 'an error'}.`);
  return fail(known.error, code === 'bad_params' && detail ? `${known.message} ${detail}` : known.message);
}

/** How long a viewer waits for the first CONFIG packet before giving up. */
export const APP_START_TIMEOUT_MS = 20_000;
/** How long phone.screenshot waits for a keyframe after joining. */
export const APP_FRAME_TIMEOUT_MS = 8_000;
/** A screenshot viewer that started the stream stops it after this long without another screenshot. */
export const APP_VIEWER_IDLE_MS = 45_000;
const LIST_TTL_MS = 5_000;
const RPC_TIMEOUT_MS = 20_000;
/** Frames kept after a keyframe for a still (a GOP longer than this decodes to an older picture). */
const MAX_GOP_UNITS = 240;
const MAX_GOP_BYTES = 24 * 1024 * 1024;

/** Reads a row's platform: only `android` is Android; everything else is an iPhone (older nodes send none). */
export const appPlatformOf = (row: { platform?: unknown } | undefined): AppPlatform => (row?.platform === 'android' ? 'android' : 'ios');
export const isAppSerial = (serial: unknown): boolean => typeof serial === 'string' && serial.startsWith(APP_SERIAL_PREFIX);
export const appPhoneId = (serial: string): string => serial.slice(APP_SERIAL_PREFIX.length);

// ── The node (allternit-api) ────────────────────────────────────────────────

/** One app phone as the node's `GET /api/v1/phones` lists it. */
export interface AppPhoneRow {
  serial: string;
  name: string;
  model: string;
  /** The broadcast extension's ingest socket is open (the screen is shared). */
  online: boolean;
  /** `ios` (default for older nodes) or `android`. */
  platform?: AppPlatform;
  /** Android with Accessibility on and the app connected: viewer taps are accepted. */
  canTap?: boolean;
  /** Android screen-share consent as the app last reported it. */
  consent?: string;
  /** The app holds its control socket (it is open on the phone). */
  appOpen?: boolean;
  /** Device Access switches from the app's last state frame; absent on older nodes or while the app is closed. */
  deviceAccess?: Record<string, boolean>;
  /** Phone Use: a second iPhone or iPad in keyboard mode, and the iPhone it types for ('' = not certain). */
  keyboardFor?: string;
  /** Phone Use routes the node can see for this iPhone (contract §3.1 rows). */
  routes?: unknown[];
}

/** What the node last heard from an iPhone's app, for the Phone Use official route's health (phone-route.ts). */
export interface AppOfficialState {
  appOpen: boolean;
  /** The broadcast extension is sending (device.screen.read can run). */
  screen: boolean;
  deviceAccess: Record<string, boolean> | null;
}

export type AppRpcResult =
  | { ok: true; result: Record<string, unknown> }
  | { ok: false; status: number; code: string; message: string };

/** What a viewer socket needs (ws-style; tests fake it). */
export interface AppViewerSocket {
  send(data: string): void;
  close(): void;
  onMessage(cb: (data: Buffer | string, isBinary: boolean) => void): void;
  onClose(cb: (code: number, reason: string) => void): void;
  onError(cb: (error: Error) => void): void;
}

export interface AppPhoneNode {
  /** `GET /api/v1/phones`, only the `app:` rows. */
  listPhones(): Promise<AppPhoneRow[]>;
  /** `POST /api/v1/phones/app/:id/rpc` with `{method, params}`. */
  rpc(phoneId: string, method: string, params: Record<string, unknown>, timeoutMs: number): Promise<AppRpcResult>;
  /**
   * Mints a ws-token and opens `/ws/phones/:serial/stream`. Read-only by
   * default. `readOnly:false` is gated by the ACI confirmation grant: pass
   * `approve` (the owner's "Allow taps" click) to approve and present it.
   */
  openViewer(serial: string, opts?: { readOnly?: boolean; approve?: boolean }): Promise<AppViewerSocket>;
  /** `POST /api/v1/phones/app/pair/:phoneId/decision` with `{approve}`. */
  decidePair(phoneId: string, approve: boolean): Promise<{ ok: boolean; message?: string }>;
}

// ── The viewer session (live view + screenshots) ────────────────────────────

interface ViewerEvents {
  meta(meta: PhoneStreamMeta): void;
  videoChunk(chunk: Buffer): void;
  audioMeta(meta: PhoneAudioMeta): void;
  audioChunk(chunk: Buffer): void;
  deviceMessage(message: ScrcpyDeviceMessage): void;
  ended(info: { reason: string }): void;
}

export interface AppViewerDeps {
  /** Opens the read-only viewer socket. */
  open: () => Promise<AppViewerSocket>;
  /** Android: opens a full-control socket after the owner's "Allow taps" click (the approval). */
  openControl?: () => Promise<AppViewerSocket>;
  deviceName: string;
  /** `android` phones take the owner's taps while `canTap()` is true; iPhones never do. */
  platform?: AppPlatform;
  canTap?: () => boolean;
  log?: (message: string) => void;
  startTimeoutMs?: number;
}

/**
 * One viewer of an app phone's screen, in the PhoneStreamManager session
 * shape. Binary frames are plaintext iCTRL packets; CONFIG becomes the
 * stream meta (again on every change: rotation), FRAME the video chunks,
 * AUDIO_CONFIG/AUDIO the sound. ENDED (the person stopped sharing) and a
 * relay `{"type":"end"}` end the session. Input from the iPhone live view is
 * refused (IPHONE_LIVE_VIEW_MESSAGE): taps go through a Phone Use route.
 */
export class AppPhoneViewerSession implements StreamSessionHandle {
  private listeners: { [K in keyof ViewerEvents]?: Array<ViewerEvents[K]> } = {};
  private readonly parser = new IosVideoPacketParser();
  private socket: AppViewerSocket | null = null;
  private config: IosVideoConfig | null = null;
  private startPromise: Promise<void> | null = null;
  private resolveLive: (() => void) | null = null;
  private rejectLive: ((error: Error) => void) | null = null;
  private timer: ReturnType<typeof setTimeout> | null = null;
  private ended = false;

  constructor(private readonly deps: AppViewerDeps) {}

  on<K extends keyof ViewerEvents>(event: K, cb: ViewerEvents[K]): () => void {
    const list = (this.listeners[event] ??= []) as Array<ViewerEvents[K]>;
    list.push(cb);
    return () => {
      const i = list.indexOf(cb);
      if (i >= 0) list.splice(i, 1);
    };
  }

  private emit<K extends keyof ViewerEvents>(event: K, ...args: Parameters<ViewerEvents[K]>): void {
    for (const cb of this.listeners[event] ?? []) (cb as (...a: Parameters<ViewerEvents[K]>) => void)(...args);
  }

  /** Resolves on the first CONFIG; rejects when the phone isn't sharing its screen. */
  start(): Promise<void> {
    this.startPromise ??= (async () => {
      const live = new Promise<void>((resolve, reject) => {
        this.resolveLive = resolve;
        this.rejectLive = reject;
      });
      void live.catch(() => undefined);
      this.timer = setTimeout(() => this.fail(new Error(appWaitMessage(this.deps.platform, this.deps.deviceName))), this.deps.startTimeoutMs ?? APP_START_TIMEOUT_MS);
      const socket = await this.deps.open();
      if (this.ended) {
        socket.close();
        throw new Error('closed');
      }
      this.attach(socket);
      await live;
    })().catch((error) => {
      this.finish(error instanceof Error ? error.message : String(error));
      throw error;
    });
    return this.startPromise;
  }

  private attach(socket: AppViewerSocket): void {
    this.socket = socket;
    // A replaced socket's close must not end the session.
    socket.onMessage((data, isBinary) => { if (this.socket === socket) this.onMessage(data, isBinary); });
    socket.onClose((_code, reason) => { if (this.socket === socket) this.finish(reason || 'the iPhone stopped sharing its screen'); });
    socket.onError((error) => this.deps.log?.(`[app-screen ${this.deps.deviceName}] socket error: ${error.message}`));
  }

  /** True once the socket is full-control (requestControl succeeded). */
  private controlOn = false;

  /**
   * Android: the owner clicked "Allow taps". Swap the read-only socket for a
   * full-control one (the click is the approval the runtime's confirmation
   * grant needs). The old socket closes only after the new one is open.
   */
  async requestControl(): Promise<{ ok: boolean; message?: string }> {
    if (this.deps.platform !== 'android') return { ok: false, message: IPHONE_LIVE_VIEW_MESSAGE };
    if (this.controlOn) return { ok: true };
    if (!this.socket || this.ended) return { ok: false, message: 'The stream is not live.' };
    if (!this.deps.openControl) return { ok: false, message: 'Taps are not available here.' };
    try {
      const next = await this.deps.openControl();
      if (this.ended) {
        next.close();
        return { ok: false, message: 'The stream is not live.' };
      }
      const old = this.socket;
      this.attach(next);
      try { old?.close(); } catch { /* already closed */ }
      this.controlOn = true;
      return { ok: true };
    } catch (error) {
      return { ok: false, message: error instanceof Error ? error.message : 'Couldn’t turn on taps.' };
    }
  }

  private onMessage(data: Buffer | string, isBinary: boolean): void {
    if (this.ended) return;
    if (!isBinary) {
      let frame: { type?: unknown; reason?: unknown; message?: unknown } | null = null;
      try {
        frame = JSON.parse(String(data));
      } catch {
        return;
      }
      if (frame?.type === 'end') this.finish(typeof frame.reason === 'string' && frame.reason ? endReason(frame.reason, this.deps.platform, this.deps.deviceName) : 'the stream ended');
      else if (frame?.type === 'ping') this.socket?.send(JSON.stringify({ type: 'pong' }));
      return;
    }
    let packets;
    try {
      packets = this.parser.push(Buffer.isBuffer(data) ? data : Buffer.from(data));
    } catch (error) {
      this.finish(error instanceof Error ? error.message : String(error));
      return;
    }
    for (const packet of packets) {
      switch (packet.type) {
        case 'config': {
          const { width, height, rotation } = packet;
          const changed = !this.config || this.config.width !== width || this.config.height !== height || this.config.rotation !== rotation;
          this.config = packet;
          if (changed) this.emit('meta', { deviceName: this.deps.deviceName, width, height, codec: 'h264', ...(rotation ? { rotation } : {}) });
          if (this.resolveLive) {
            if (this.timer) clearTimeout(this.timer);
            this.timer = null;
            this.resolveLive();
            this.resolveLive = null;
            this.rejectLive = null;
          }
          break;
        }
        case 'frame':
          if (this.config) this.emit('videoChunk', packet.data);
          break;
        case 'audioConfig':
          this.emit('audioMeta', packet.meta);
          break;
        case 'audio':
          if (this.config) this.emit('audioChunk', packet.data);
          break;
        case 'ended':
          this.finish(packet.reason);
          break;
        default:
          break;
      }
    }
  }

  private fail(error: Error): void {
    this.rejectLive?.(error);
    this.resolveLive = null;
    this.rejectLive = null;
  }

  private finish(reason: string): void {
    if (this.ended) return;
    this.ended = true;
    if (this.timer) clearTimeout(this.timer);
    this.timer = null;
    this.fail(new Error(reason));
    const socket = this.socket;
    this.socket = null;
    try {
      socket?.close();
    } catch {
      // already closed
    }
    this.emit('ended', { reason });
  }

  sendControl(events: PhoneInputEvent[]): { ok: boolean; message?: string } {
    if (this.deps.platform === 'android') {
      if (!this.deps.canTap?.()) return { ok: false, message: `Turn on Allternit Accessibility on ${this.deps.deviceName || 'your phone'} to allow taps.` };
      if (!this.socket || this.ended) return { ok: false, message: 'The stream is not live.' };
      if (!this.controlOn) return { ok: false, message: 'Tap Allow taps to tap and type on the phone.' };
      // The node seals this as input.events for the Android app (full-control viewers only).
      this.socket.send(JSON.stringify({ type: 'input', events }));
      return { ok: true };
    }
    return { ok: false, message: IPHONE_LIVE_VIEW_MESSAGE };
  }

  setDisplayPower(_on: boolean): { ok: boolean; message?: string } {
    return { ok: false, message: 'Not available on iPhone.' };
  }

  close(reason = 'closed'): void {
    this.finish(reason);
  }
}

/** The relay's end reasons in plain words. */
function endReason(reason: string, platform?: AppPlatform, name = ''): string {
  if (reason === 'desktop_offline' || reason === 'phone_offline') return appWaitMessage(platform, name);
  if (reason === 'token_expired') return 'The stream token expired.';
  return reason;
}

// ── Stills for phone.screenshot ─────────────────────────────────────────────

/** First bytes of the NAL units in one Annex-B access unit. */
export function nalTypes(au: Buffer): number[] {
  const out: number[] = [];
  for (let i = 0; i + 3 < au.length; i += 1) {
    if (au[i] !== 0 || au[i + 1] !== 0) continue;
    if (au[i + 2] === 1) {
      out.push(au[i + 3] & 0x1f);
      i += 3;
    } else if (au[i + 2] === 0 && au[i + 3] === 1 && i + 4 < au.length) {
      out.push(au[i + 4] & 0x1f);
      i += 4;
    }
  }
  return out;
}

/** RFC 6381 `avc1.PPCCLL` from the SPS in an access unit, or null when it has none. */
export function codecFromAccessUnit(au: Buffer): string | null {
  for (let i = 0; i + 7 < au.length; i += 1) {
    const three = au[i] === 0 && au[i + 1] === 0 && au[i + 2] === 1;
    if (!three) continue;
    const nal = i + 3;
    if ((au[nal] & 0x1f) !== 7) continue;
    const hex = (n: number) => n.toString(16).padStart(2, '0');
    return `avc1.${hex(au[nal + 1])}${hex(au[nal + 2])}${hex(au[nal + 3])}`;
  }
  return null;
}

export interface StillInput {
  codec: string;
  /** Annex-B access units: a keyframe first, then the frames after it. */
  units: Buffer[];
  rotation: 0 | 90 | 180 | 270;
}

/** Decodes a GOP and returns its last picture, upright, as a JPEG. */
export type StillDecoder = (input: StillInput) => Promise<{ jpeg: Buffer; width: number; height: number }>;

/**
 * Keeps the newest keyframe and the frames after it, so a still is always
 * the latest picture. A GOP past the cap stops growing (its still is older),
 * until the next keyframe.
 */
export class AppFrameKeeper implements StreamConsumer {
  private units: Buffer[] = [];
  private bytes = 0;
  private codec: string | null = null;
  private rotation: 0 | 90 | 180 | 270 = 0;
  private at = 0;
  private waiters: Array<() => void> = [];

  constructor(private readonly now: () => number = Date.now) {}

  onMeta(_serial: string, meta: PhoneStreamMeta): void {
    this.rotation = meta.rotation ?? 0;
  }

  onChunk(_serial: string, chunk: Buffer): void {
    if (nalTypes(chunk).includes(5)) {
      this.units = [chunk];
      this.bytes = chunk.length;
      this.codec = codecFromAccessUnit(chunk) ?? this.codec;
    } else if (this.units.length > 0 && this.units.length < MAX_GOP_UNITS && this.bytes + chunk.length <= MAX_GOP_BYTES) {
      this.units.push(chunk);
      this.bytes += chunk.length;
    } else {
      return;
    }
    this.at = this.now();
    const waiters = this.waiters;
    this.waiters = [];
    for (const w of waiters) w();
  }

  onEnd(): void {
    this.units = [];
    this.bytes = 0;
    const waiters = this.waiters;
    this.waiters = [];
    for (const w of waiters) w();
  }

  /** The GOP to decode, or null before the first keyframe. */
  snapshot(): { input: StillInput; at: number } | null {
    if (this.units.length === 0 || !this.codec) return null;
    return { input: { codec: this.codec, units: [...this.units], rotation: this.rotation }, at: this.at };
  }

  /** Resolves when a frame arrives (or the stream ends), or after timeoutMs. */
  waitForFrame(timeoutMs: number): Promise<void> {
    if (this.snapshot()) return Promise.resolve();
    return new Promise((resolve) => {
      const timer = setTimeout(resolve, timeoutMs);
      this.waiters.push(() => {
        clearTimeout(timer);
        resolve();
      });
    });
  }
}

// ── The bot tool lane ───────────────────────────────────────────────────────

/** The stream manager's slice this lane uses (PhoneStreamManager). */
export interface AppStreams {
  start(serial: string): Promise<{ ok: true } | { ok: false; message: string }>;
  stop(serial: string): Promise<void>;
  status(serial: string): PhoneStreamStatus;
  subscribe(serial: string, consumer: StreamConsumer): () => void;
  consumerCount(serial: string): number;
}

export interface AppPhoneBackendDeps {
  node: AppPhoneNode;
  streams: AppStreams;
  decodeStill: StillDecoder;
  /** Approval for Device Access writes. Without it, writes are refused. */
  gate?: ApprovalGate;
  now?: () => number;
  log?: (message: string) => void;
  viewerIdleMs?: number;
  frameTimeoutMs?: number;
}

/** One app phone as phone.devices lists it. */
export interface AppPhoneDevice {
  serial: string;
  platform: AppPlatform;
  via: 'allternit-app';
  route: typeof APP_PHONE_ROUTE | typeof ANDROID_APP_ROUTE;
  name: string;
  /** Owner taps are accepted (Android with Accessibility on). Bots still go through the guard. */
  canTap: boolean;
  /** The screen is shared right now. */
  screen: boolean;
  /** What a bot can do here, in plain words. */
  note: string;
  /** Phone Use: this is a second iPhone or iPad acting as a Bluetooth keyboard for the named iPhone ('' = not certain). Not a phone to act on. */
  keyboard_for?: string;
  /** Phone Use routes the node listed (the connect kit asks Desktop for the full list: phones.phoneRoutes). */
  routes?: unknown[];
}

const fail = (error: ToolErrorCode, message: string): ToolResult => ({ ok: false, error, message });

const WEB_METHODS: Record<string, string> = {
  'phone.web.open': 'web.open',
  'phone.web.snapshot': 'web.snapshot',
  'phone.web.click': 'web.click',
  'phone.web.type': 'web.type',
  'phone.web.scroll': 'web.scroll',
  'phone.web.back': 'web.back',
  'phone.web.wait': 'web.wait',
};

export const isWebTool = (name: string): boolean => name in WEB_METHODS;

// ── Device Access (calendar, reminders, contacts) ───────────────────────────

const DEVICE_METHODS: Record<string, string> = {
  'phone.calendar.list': 'device.calendar.list',
  'phone.calendar.create': 'device.calendar.create',
  'phone.calendar.delete': 'device.calendar.delete',
  'phone.reminders.list': 'device.reminders.list',
  'phone.reminders.create': 'device.reminders.create',
  'phone.reminders.update': 'device.reminders.update',
  'phone.location.get': 'device.location.get',
  'phone.contacts.search': 'device.contacts.search',
};
const DEVICE_WRITES = new Set(['device.calendar.create', 'device.reminders.create', 'device.calendar.delete', 'device.reminders.update']);
const MAX_RANGE_MS = 62 * 86_400_000;

export const isDeviceTool = (name: string): boolean => name in DEVICE_METHODS;

const isoMs = (v: unknown): number | null => {
  if (typeof v !== 'string' || v.length > 40) return null;
  const t = Date.parse(v);
  return Number.isFinite(t) ? t : null;
};
const optText = (v: unknown, max: number): string | undefined | null =>
  v === undefined ? undefined : typeof v === 'string' && v.length <= max ? v : null;
const optLimit = (v: unknown, max: number): number | undefined | null =>
  v === undefined ? undefined : Number.isInteger(v) && (v as number) >= 1 && (v as number) <= max ? (v as number) : null;

/** Validated `{method, params}` for a Device Access call, or the error to return. */
export function deviceRpc(name: string, a: Record<string, unknown>): { method: string; params: Record<string, unknown>; write: boolean; summary: string } | ToolResult {
  const method = DEVICE_METHODS[name];
  if (!method) return fail('unknown_tool', `No phone tool named ${name}.`);
  const bad = (m: string) => fail('invalid_args', m);
  switch (method) {
    case 'device.calendar.list': {
      const from = isoMs(a.from);
      const to = isoMs(a.to);
      if (from === null || to === null) return bad('from and to must be ISO 8601 times.');
      if (to <= from || to - from > MAX_RANGE_MS) return bad('to must be after from, within 62 days.');
      const limit = optLimit(a.limit, 200);
      if (limit === null) return bad('limit must be 1-200.');
      return { method, params: { from: new Date(from).toISOString(), to: new Date(to).toISOString(), ...(limit ? { limit } : {}) }, write: false, summary: '' };
    }
    case 'device.calendar.create': {
      const title = typeof a.title === 'string' ? a.title.trim() : '';
      const start = isoMs(a.start);
      const end = a.end === undefined ? (start === null ? null : start + 3_600_000) : isoMs(a.end);
      const location = optText(a.location, 200);
      const notes = optText(a.notes, 2000);
      if (!title || title.length > 200) return bad('title is required (up to 200 characters).');
      if (start === null || end === null || end <= start) return bad('start must be an ISO 8601 time and end after it.');
      if (location === null || notes === null || (a.allDay !== undefined && typeof a.allDay !== 'boolean')) return bad('location, notes or allDay is malformed.');
      const params = { title, start: new Date(start).toISOString(), end: new Date(end).toISOString(), allDay: a.allDay === true, ...(location ? { location } : {}), ...(notes ? { notes } : {}) };
      return { method, params, write: true, summary: `Add calendar event "${title}" starting ${params.start}${location ? ` at ${location}` : ''}` };
    }
    case 'device.calendar.delete': {
      const id = typeof a.id === 'string' ? a.id.trim() : '';
      if (!id || id.length > 200) return bad('id is required (up to 200 characters).');
      return { method, params: { id }, write: true, summary: `Delete calendar event ${id}` };
    }
    case 'device.reminders.update': {
      const id = typeof a.id === 'string' ? a.id.trim() : '';
      if (!id || id.length > 200) return bad('id is required (up to 200 characters).');
      const title = a.title === undefined ? undefined : typeof a.title === 'string' ? a.title.trim() : null;
      const due = a.due === undefined ? undefined : isoMs(a.due);
      const notes = optText(a.notes, 2000);
      if (title === null || (title !== undefined && (!title || title.length > 200))) return bad('title must be 1-200 characters.');
      if (due === null || notes === null) return bad('due must be an ISO 8601 time and notes up to 2000 characters.');
      if (a.completed !== undefined && typeof a.completed !== 'boolean') return bad('completed must be a boolean.');
      if (title === undefined && due === undefined && notes === undefined && a.completed === undefined) return bad('Give at least one of title, due, completed or notes to change.');
      const params = { id, ...(title !== undefined ? { title } : {}), ...(due !== undefined ? { due: new Date(due).toISOString() } : {}), ...(a.completed !== undefined ? { completed: a.completed } : {}), ...(notes !== undefined ? { notes } : {}) };
      return { method, params, write: true, summary: `Update reminder ${id}${title ? ` (title "${title}")` : ''}${a.completed !== undefined ? (a.completed ? ', mark done' : ', mark open') : ''}` };
    }
    case 'device.location.get': {
      if (a.precision !== undefined && a.precision !== 'approximate' && a.precision !== 'precise') return bad('precision must be "approximate" or "precise".');
      return { method, params: { precision: a.precision === 'precise' ? 'precise' : 'approximate' }, write: false, summary: '' };
    }
    case 'device.reminders.list': {
      const limit = optLimit(a.limit, 200);
      if (limit === null || (a.completed !== undefined && typeof a.completed !== 'boolean')) return bad('limit must be 1-200 and completed a boolean.');
      return { method, params: { completed: a.completed === true, ...(limit ? { limit } : {}) }, write: false, summary: '' };
    }
    case 'device.reminders.create': {
      const title = typeof a.title === 'string' ? a.title.trim() : '';
      const due = a.due === undefined ? undefined : isoMs(a.due);
      const notes = optText(a.notes, 2000);
      if (!title || title.length > 200) return bad('title is required (up to 200 characters).');
      if (due === null || notes === null) return bad('due must be an ISO 8601 time and notes up to 2000 characters.');
      const params = { title, ...(due !== undefined ? { due: new Date(due).toISOString() } : {}), ...(notes ? { notes } : {}) };
      return { method, params, write: true, summary: `Add reminder "${title}"${due !== undefined ? ` due ${params.due}` : ''}` };
    }
    default: {
      const query = typeof a.query === 'string' ? a.query.trim() : '';
      const limit = optLimit(a.limit, 50);
      if (!query || query.length > 100 || limit === null) return bad('query is required (up to 100 characters); limit is 1-50.');
      return { method, params: { query, ...(limit ? { limit } : {}) }, write: false, summary: '' };
    }
  }
}

export { DEVICE_WRITES };

/** Validated `{method, params}` for a phone.web.* call, or the error to return. */
export function webRpc(name: string, a: Record<string, unknown>): { method: string; params: Record<string, unknown> } | ToolResult {
  const method = WEB_METHODS[name];
  if (!method) return fail('unknown_tool', `No phone tool named ${name}.`);
  const ref = () => (typeof a.ref === 'string' && a.ref.trim() && a.ref.length <= 200 ? a.ref.trim() : null);
  switch (name) {
    case 'phone.web.open': {
      const url = typeof a.url === 'string' ? a.url.trim() : '';
      let parsed: URL | null = null;
      try {
        parsed = url.length <= 2048 ? new URL(url) : null;
      } catch {
        parsed = null;
      }
      if (!parsed || (parsed.protocol !== 'https:' && parsed.protocol !== 'http:')) return fail('invalid_args', 'url must be an http or https address.');
      return { method, params: { url: parsed.toString() } };
    }
    case 'phone.web.click': {
      const r = ref();
      return r ? { method, params: { ref: r } } : fail('invalid_args', 'ref is required: an element ref from the latest phone.web.snapshot.');
    }
    case 'phone.web.type': {
      const r = ref();
      if (!r) return fail('invalid_args', 'ref is required: an element ref from the latest phone.web.snapshot.');
      if (typeof a.text !== 'string' || a.text.length > 2000) return fail('invalid_args', 'text must be at most 2000 characters.');
      if (a.submit !== undefined && typeof a.submit !== 'boolean') return fail('invalid_args', 'submit must be true or false.');
      return { method, params: { ref: r, text: a.text, ...(a.submit === true ? { submit: true } : {}) } };
    }
    case 'phone.web.scroll': {
      const dy = a.dy;
      if (!Number.isInteger(dy) || Math.abs(dy as number) > 20_000) return fail('invalid_args', 'dy must be a whole number of points, -20000 to 20000 (positive scrolls down).');
      return { method, params: { dy } };
    }
    case 'phone.web.wait': {
      const ms = a.ms;
      if (!Number.isInteger(ms) || (ms as number) < 0 || (ms as number) > 10_000) return fail('invalid_args', 'ms must be 0–10000.');
      return { method, params: { ms } };
    }
    default:
      return { method, params: {} };
  }
}

function appError(res: { status: number; code: string; message: string }): ToolResult {
  const known = APP_ERRORS[res.code] ?? (res.status === 409 ? APP_ERRORS.app_not_open : undefined);
  if (known) return fail(known.error, res.code === 'bad_params' && res.message ? `${known.message} ${res.message}` : known.message);
  if (res.status === 404) return fail('device_offline', 'This iPhone is not paired with this computer any more. Pair it again in the Allternit app (Settings → Phones).');
  return fail('phone_failed', res.message || `The Allternit app answered ${res.code || res.status}.`);
}

/** Tools that need a finger on the screen, and what to say instead. */
function notOnAppPhone(name: string): string | null {
  switch (name) {
    case 'phone.tap':
    case 'phone.swipe':
    case 'phone.find_and_tap':
    case 'phone.home':
    case 'phone.back':
    case 'phone.key':
    case 'phone.type':
    case 'phone.open_app':
      return `${APP_TAPS_MESSAGE}. Until one is set up, a bot can see the screen (phone.screenshot) and use the Allternit app's browser (phone.web.*).`;
    case 'phone.read_ui':
    case 'phone.screen_text':
      return 'Reading the screen as text needs the Allternit screen broadcast running on the iPhone. Use phone.screenshot to see the screen, or phone.web.snapshot for the Allternit app\'s browser.';
    case 'phone.task':
    case 'phone.run_skill':
      return `${APP_TAPS_MESSAGE}, so plain-English tasks and skills can't run on this iPhone until one is set up. Use phone.web.* for web tasks in the Allternit app's browser.`;
    case 'phone.sms.send':
    case 'phone.sms.read':
    case 'phone.call.dial':
      return 'Texts and calls need an Android phone (adb or Phone Link). An iPhone doesn\'t let apps send or read texts.';
    default:
      return null;
  }
}

interface Viewer {
  keeper: AppFrameKeeper;
  unsubscribe: () => void;
  startedHere: boolean;
  idle: ReturnType<typeof setTimeout> | null;
}

export class AppPhoneBackend implements UsbPhoneBackend {
  private rows: AppPhoneRow[] = [];
  private listedAt = 0;
  private listing: Promise<void> | null = null;
  private readonly viewers = new Map<string, Viewer>();
  private readonly now: () => number;

  constructor(private readonly deps: AppPhoneBackendDeps) {
    this.now = deps.now ?? Date.now;
  }

  /** Re-reads the node's list when it is older than a few seconds. Never throws. */
  refresh(force = false): Promise<void> {
    if (!force && this.now() - this.listedAt < LIST_TTL_MS) return Promise.resolve();
    this.listing ??= this.deps.node
      .listPhones()
      .then((rows) => {
        this.rows = rows.filter((r) => isAppSerial(r.serial));
        this.listedAt = this.now();
      })
      .catch((error) => {
        this.deps.log?.(`[app-phones] list failed: ${error instanceof Error ? error.message : String(error)}`);
      })
      .finally(() => {
        this.listing = null;
      });
    return this.listing;
  }

  /** Every paired app phone, sharing or not: phone.web.* work while the app is open even without the screen. */
  has(serial: string): boolean {
    return this.rows.some((r) => r.serial === serial);
  }

  /** App phones sharing their screen right now (the runner's "online"). */
  serials(): string[] {
    return this.rows.filter((r) => r.online).map((r) => r.serial);
  }

  row(serial: string): AppPhoneRow | undefined {
    return this.rows.find((r) => r.serial === serial);
  }

  /** Phone Use official route: what the node last heard from this phone's app (its state frame). */
  officialState(serial: string): AppOfficialState | null {
    const r = this.row(serial);
    if (!r) return null;
    return { appOpen: r.appOpen === true, screen: r.online, deviceAccess: r.deviceAccess ?? null };
  }

  /** Phone Use official route: one call to the app (device.*), or to the broadcast for device.screen.read. */
  rpc(serial: string, method: string, params: Record<string, unknown>, timeoutMs: number): Promise<AppRpcResult> {
    return this.deps.node.rpc(appPhoneId(serial), method, params, timeoutMs);
  }

  devices(): AppPhoneDevice[] {
    return this.rows.map((r): AppPhoneDevice => {
      const platform = appPlatformOf(r);
      const name = r.name || (platform === 'android' ? 'Android phone' : 'iPhone');
      if (platform === 'android') {
        return {
          serial: r.serial,
          platform,
          via: 'allternit-app',
          route: ANDROID_APP_ROUTE,
          name,
          canTap: r.canTap === true,
          screen: r.online,
          note: r.online
            ? `Screen live: phone.screenshot and phone.web.* work; ${r.canTap ? 'taps are on for the live view' : 'taps are off until Accessibility is on'}.`
            : `${appWaitMessage(platform, name)} phone.web.* work while the Allternit app is open.`,
        };
      }
      return {
        serial: r.serial,
        platform,
        via: 'allternit-app',
        route: APP_PHONE_ROUTE,
        name,
        canTap: false,
        screen: r.online,
        note: r.keyboardFor !== undefined
          ? `Bluetooth keyboard and mouse for ${r.keyboardFor || 'another iPhone'} (route bt-apple). Not a phone to act on: use the iPhone's own serial.`
          : r.online
            ? `Screen and the Allternit app's browser here: phone.screenshot and phone.web.* work. ${APP_TAPS_MESSAGE}.`
            : `${APP_SHARE_SCREEN_MESSAGE} phone.web.* work while the Allternit app is open.`,
        ...(r.keyboardFor !== undefined ? { keyboard_for: r.keyboardFor } : {}),
        ...(r.routes ? { routes: r.routes } : {}),
      };
    });
  }

  decidePair(phoneId: string, approve: boolean): Promise<{ ok: boolean; message?: string }> {
    return this.deps.node.decidePair(phoneId, approve);
  }

  async call(name: string, serial: string, args: Record<string, unknown>): Promise<ToolResult> {
    if (name === 'phone.screenshot') return this.screenshot(serial);
    if (name === 'phone.screen.request') return this.screenRequest(serial);
    if (isWebTool(name)) return this.web(name, serial, args);
    if (isDeviceTool(name)) return this.device(name, serial, args);
    const instead = notOnAppPhone(name);
    return fail('not_supported', instead ?? `${name} is not available on an iPhone connected with the Allternit app.`);
  }

  /** Calendar, reminders, contacts: the app answers while it is open; writes need the person's approval here first. */
  private async device(name: string, serial: string, args: Record<string, unknown>): Promise<ToolResult> {
    const rpc = deviceRpc(name, args);
    if ('ok' in rpc) return rpc;
    if (rpc.write) {
      if (!this.deps.gate) return fail('approval_denied', 'Writes to the iPhone need an approval prompt, which is not available here.');
      const decision = await this.deps.gate.request({ kind: 'device_write', serial, summary: rpc.summary, actionHash: canonicalHash({ kind: 'device_write', serial, method: rpc.method, ...rpc.params }) });
      if (decision === 'denied') return fail('approval_denied', 'The user declined.');
      if (decision === 'timeout') return fail('approval_timeout', 'The user did not respond in time.');
    }
    let res: AppRpcResult;
    try {
      res = await this.deps.node.rpc(appPhoneId(serial), rpc.method, rpc.params, RPC_TIMEOUT_MS);
    } catch (error) {
      return fail('device_offline', `Allternit Desktop's local API didn't answer (${error instanceof Error ? error.message : String(error)}).`);
    }
    if (!res.ok) return appError(res);
    return { ...res.result, ok: true };
  }

  private async web(name: string, serial: string, args: Record<string, unknown>): Promise<ToolResult> {
    const rpc = webRpc(name, args);
    if ('ok' in rpc) return rpc;
    const timeout = rpc.method === 'web.wait' ? (rpc.params.ms as number) + RPC_TIMEOUT_MS : RPC_TIMEOUT_MS;
    let res: AppRpcResult;
    try {
      res = await this.deps.node.rpc(appPhoneId(serial), rpc.method, rpc.params, timeout);
    } catch (error) {
      return fail('device_offline', `Allternit Desktop's local API didn't answer (${error instanceof Error ? error.message : String(error)}).`);
    }
    if (!res.ok) return appError(res);
    const result = res.result;
    if (rpc.method === 'web.snapshot') {
      const { jpegBase64, ...rest } = result as { jpegBase64?: unknown };
      return {
        ok: true,
        ...rest,
        ...(typeof jpegBase64 === 'string' && jpegBase64 ? { mimeType: 'image/jpeg', dataBase64: jpegBase64 } : {}),
        note: 'Element refs are valid only until the next snapshot. Bounds are page points of this picture.',
      };
    }
    return { ...result, ok: true };
  }

  /** phone.screen.request: the app shows the Share screen sheet; only the person can start it. */
  private async screenRequest(serial: string): Promise<ToolResult> {
    let res: AppRpcResult;
    try {
      res = await this.deps.node.rpc(appPhoneId(serial), 'screen.prompt', {}, RPC_TIMEOUT_MS);
    } catch (error) {
      return fail('device_offline', `Allternit Desktop's local API didn't answer (${error instanceof Error ? error.message : String(error)}).`);
    }
    if (!res.ok) return appError(res);
    const shown = res.result.shown === true;
    const live = res.result.live === true;
    if (live) void this.refresh(true);
    return {
      ok: true,
      shown,
      live,
      note: live
        ? 'The screen is already shared: use phone.screenshot.'
        : shown
          ? 'The iPhone shows the Share screen sheet. Wait for the person to tap Start Broadcast, then call phone.screenshot.'
          : 'The Allternit app could not show the Share screen sheet. Ask the person to tap Share screen in the app.',
    };
  }

  /** The latest picture of the shared screen. Joins the stream when nobody watches yet (the node asks for a keyframe). */
  private async screenshot(serial: string): Promise<ToolResult> {
    if (!this.row(serial)?.online) return fail('no_screen', `${APP_SHARE_SCREEN_MESSAGE} phone.screen.request asks the person to start sharing.`);
    let viewer = this.viewers.get(serial);
    if (!viewer) {
      const keeper = new AppFrameKeeper(this.now);
      const wasLive = this.deps.streams.status(serial).state === 'live';
      const unsubscribe = this.deps.streams.subscribe(serial, keeper);
      viewer = { keeper, unsubscribe, startedHere: !wasLive, idle: null };
      this.viewers.set(serial, viewer);
      const started = await this.deps.streams.start(serial);
      if (!started.ok) {
        this.release(serial);
        return fail('no_screen', started.message || APP_SHARE_SCREEN_MESSAGE);
      }
    }
    this.armIdle(serial, viewer);
    await viewer.keeper.waitForFrame(this.deps.frameTimeoutMs ?? APP_FRAME_TIMEOUT_MS);
    const snap = viewer.keeper.snapshot();
    if (!snap) return fail('no_screen', `No picture from the iPhone yet. ${APP_SHARE_SCREEN_MESSAGE}`);
    try {
      const still = await this.deps.decodeStill(snap.input);
      return {
        ok: true,
        mimeType: 'image/jpeg',
        dataBase64: still.jpeg.toString('base64'),
        width: still.width,
        height: still.height,
        ageMs: Math.max(0, this.now() - snap.at),
        coordinate_space: 'none',
        note: `Screen only. ${APP_TAPS_MESSAGE}. Use phone.web.* for the Allternit app's browser.`,
      };
    } catch (error) {
      return fail('no_screen', `Couldn't turn the iPhone's video into a picture (${error instanceof Error ? error.message : String(error)}).`);
    }
  }

  private armIdle(serial: string, viewer: Viewer): void {
    if (viewer.idle) clearTimeout(viewer.idle);
    viewer.idle = setTimeout(() => this.release(serial), this.deps.viewerIdleMs ?? APP_VIEWER_IDLE_MS);
    (viewer.idle as { unref?: () => void }).unref?.();
  }

  /** Detach; stop the stream only if this lane started it and nobody else watches (the extension pauses then). */
  private release(serial: string): void {
    const viewer = this.viewers.get(serial);
    if (!viewer) return;
    this.viewers.delete(serial);
    if (viewer.idle) clearTimeout(viewer.idle);
    viewer.unsubscribe();
    if (viewer.startedHere && this.deps.streams.consumerCount(serial) === 0) void this.deps.streams.stop(serial);
  }

  dispose(): void {
    for (const serial of [...this.viewers.keys()]) this.release(serial);
  }
}

// ── The real node client ────────────────────────────────────────────────────

export interface HttpAppPhoneNodeDeps {
  /** This Desktop's allternit-api, http base without a trailing slash. */
  apiUrl: () => string;
  /** The desktop credential plus the signed-in user's headers (as the phone-link socket sends). */
  headers: () => Record<string, string>;
  fetchImpl?: typeof fetch;
  createSocket?: (url: string, headers: Record<string, string>) => AppViewerSocket;
}

async function errorOf(res: Response): Promise<{ code: string; message: string }> {
  const body = (await res.json().catch(() => null)) as { error?: unknown; code?: unknown; message?: unknown } | null;
  const nested = body?.error && typeof body.error === 'object' ? (body.error as { code?: unknown; message?: unknown }) : null;
  const code = String(nested?.code ?? (typeof body?.error === 'string' ? body.error : body?.code) ?? '');
  const message = String(nested?.message ?? body?.message ?? '');
  return { code, message };
}

export function httpAppPhoneNode(deps: HttpAppPhoneNodeDeps): AppPhoneNode {
  const doFetch = deps.fetchImpl ?? fetch;
  const post = (path: string, body: unknown, timeoutMs = 15_000) =>
    doFetch(`${deps.apiUrl()}${path}`, {
      method: 'POST',
      headers: { ...deps.headers(), 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
      signal: AbortSignal.timeout(timeoutMs),
    });
  return {
    async listPhones() {
      const res = await doFetch(`${deps.apiUrl()}/api/v1/phones`, { headers: deps.headers(), signal: AbortSignal.timeout(10_000) });
      if (!res.ok) throw new Error(`GET /api/v1/phones answered ${res.status}`);
      const json = (await res.json().catch(() => ({}))) as { phones?: unknown };
      const rows = Array.isArray(json.phones) ? json.phones : [];
      return rows.flatMap((row): AppPhoneRow[] => {
        const r = row as { serial?: unknown; name?: unknown; model?: unknown; online?: unknown; screen?: unknown; route?: unknown; platform?: unknown; canTap?: unknown; consent?: unknown; appOpen?: unknown; deviceAccess?: unknown; keyboard_for?: unknown; routes?: unknown };
        const access = r.deviceAccess && typeof r.deviceAccess === 'object' && !Array.isArray(r.deviceAccess)
          ? Object.fromEntries(Object.entries(r.deviceAccess as Record<string, unknown>).filter(([, v]) => typeof v === 'boolean')) as Record<string, boolean>
          : undefined;
        if (!isAppSerial(r.serial)) return [];
        if (r.route !== undefined && r.route !== APP_PHONE_ROUTE && r.route !== ANDROID_APP_ROUTE) return [];
        return [{
          serial: r.serial as string,
          name: typeof r.name === 'string' && r.name ? r.name : r.platform === 'android' ? 'Android phone' : 'iPhone',
          model: typeof r.model === 'string' ? r.model : 'iPhone',
          platform: r.platform === 'android' ? 'android' : 'ios',
          canTap: r.platform === 'android' && r.canTap === true,
          ...(typeof r.consent === 'string' ? { consent: r.consent } : {}),
          ...(typeof r.appOpen === 'boolean' ? { appOpen: r.appOpen } : {}),
          ...(access ? { deviceAccess: access } : {}),
          ...(typeof r.keyboard_for === 'string' ? { keyboardFor: r.keyboard_for } : {}),
          ...(Array.isArray(r.routes) ? { routes: r.routes } : {}),
          // `screen` is the ingest socket; older rows only carry `online`.
          online: r.screen === undefined ? r.online === true : r.screen === true && r.online !== false,
        }];
      });
    },
    async rpc(phoneId, method, params, timeoutMs) {
      const res = await post(`/api/v1/phones/app/${encodeURIComponent(phoneId)}/rpc`, { method, params }, timeoutMs);
      if (!res.ok) {
        const { code, message } = await errorOf(res);
        return { ok: false, status: res.status, code, message };
      }
      const body = (await res.json().catch(() => ({}))) as Record<string, unknown>;
      // The node returns the app's result; an `{id, error}` reply comes back as 200 with error on some builds.
      if (body.error && typeof body.error === 'object') {
        const e = body.error as { code?: unknown; message?: unknown };
        return { ok: false, status: 200, code: String(e.code ?? ''), message: String(e.message ?? '') };
      }
      const result = body.result && typeof body.result === 'object' && !Array.isArray(body.result) ? (body.result as Record<string, unknown>) : body;
      return { ok: true, result };
    },
    async openViewer(serial, opts) {
      const readOnly = opts?.readOnly !== false;
      const tokenPath = `/api/v1/phones/${encodeURIComponent(serial)}/ws-token`;
      let res = await post(tokenPath, { readOnly });
      if (res.status === 403 && !readOnly && opts?.approve) {
        // Full control is gated by the ACI confirmation grant; the owner's "Allow taps" click approves it (single use).
        const body = (await res.json().catch(() => ({}))) as { error?: unknown; approval_id?: unknown };
        if (body.error === 'confirmation_required' && typeof body.approval_id === 'string') {
          const id = encodeURIComponent(body.approval_id);
          const ok = await post(`/api/aci/handoff/${id}/approve`, {});
          if (!ok.ok) throw new Error(`Taps couldn’t be approved (${ok.status}).`);
          res = await post(`${tokenPath}?approval_id=${id}`, { readOnly });
        }
      }
      if (!res.ok) {
        const { message } = await errorOf(res);
        throw new Error(res.status === 404 || res.status === 409 ? APP_SHARE_SCREEN_MESSAGE : message || `The phone stream token was refused (${res.status}).`);
      }
      const { token } = (await res.json()) as { token?: unknown };
      if (typeof token !== 'string' || !token) throw new Error('The phone stream token response was unreadable.');
      const ws = deps.apiUrl().replace(/^http/, 'ws');
      const url = `${ws}/ws/phones/${encodeURIComponent(serial)}/stream?token=${encodeURIComponent(token)}`;
      const create = deps.createSocket ?? defaultViewerSocket;
      return create(url, deps.headers());
    },
    async decidePair(phoneId, approve) {
      const res = await post(`/api/v1/phones/app/pair/${encodeURIComponent(phoneId)}/decision`, { approve });
      if (res.ok) return { ok: true };
      const { message } = await errorOf(res);
      return { ok: false, message: res.status === 404 ? 'That pairing request has ended. Start pairing again in the Allternit app.' : message || `The pairing answer was refused (${res.status}).` };
    },
  };
}

function defaultViewerSocket(url: string, headers: Record<string, string>): AppViewerSocket {
  const ws = new WebSocket(url, { headers });
  return {
    send: (data) => {
      if (ws.readyState === WebSocket.OPEN) ws.send(data);
    },
    close: () => ws.close(),
    onMessage: (cb) => ws.on('message', (data: Buffer, isBinary: boolean) => cb(data, isBinary)),
    onClose: (cb) => ws.on('close', (code: number, reason: Buffer) => cb(code, reason.toString())),
    onError: (cb) => ws.on('error', cb),
  };
}
