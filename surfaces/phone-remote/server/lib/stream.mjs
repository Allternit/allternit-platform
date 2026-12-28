// stream.mjs — `/stream`: the Mac screen as H.264 for allternit-api, and input
// back. Contract: docs/contracts/CONTRACT-computer-stream-2026-12-27.md,
// sections 4-8. Separate from /ws: its own capture, many viewers, its own key.

import { timingSafeEqual } from 'node:crypto';
import { upgrade } from './ws.mjs';

export const STREAM_FPS = 60;
const MAX_UNSENT = 512 * 1024;
const KEYFRAME_GAP_MS = 500;
const LINGER_MS = 8000; // the contract allows 10 s
const PERMISSION_TTL_MS = 10_000;
const PERMISSION_WAIT_MS = 200; // allternit-api gives up at 300
const DOUBLE_CLICK_MS = 500;
const DOUBLE_CLICK_POINTS = 6;

/** Bearer check. With no key configured nothing is accepted, loopback included. */
export function streamAuthorized(key, header) {
  if (!key) return false;
  const match = /^Bearer (.+)$/.exec(header || '');
  if (!match) return false;
  const a = Buffer.from(match[1]);
  const b = Buffer.from(key);
  return a.length === b.length && timingSafeEqual(a, b);
}

/** True when the access unit is a keyframe: an SPS or IDR comes before any other slice. */
export function isKeyframe(unit) {
  for (let i = 0; i + 3 < unit.length; i++) {
    if (unit[i] !== 0 || unit[i + 1] !== 0 || unit[i + 2] !== 1) continue;
    const type = unit[i + 3] & 0x1f;
    if (type === 7 || type === 5) return true;
    if (type === 1) return false;
    i += 3;
  }
  return false;
}

/** The 12-byte header followed by the access unit. */
export function packFrame(unit, { keyframe, frame, ms }) {
  const out = Buffer.alloc(12 + unit.length);
  out[0] = 1;
  out[1] = keyframe ? 1 : 0;
  out.writeUInt32BE(frame >>> 0, 4);
  out.writeUInt32BE(Math.floor(ms) >>> 0, 8);
  unit.copy(out, 12);
  return out;
}

/**
 * What one viewer gets when it falls behind: everything up to the next keyframe
 * is dropped, never a lone delta. A new viewer starts the same way.
 */
export class ViewerQueue {
  constructor(limit = MAX_UNSENT) {
    this.limit = limit;
    this.dropping = true;
    this.askWhenDrained = false;
  }

  offer(buffered, length, keyframe) {
    // An empty queue always takes the unit, or a large keyframe could never go.
    const fits = buffered === 0 || buffered + length <= this.limit;
    if (this.dropping && !keyframe) {
      const ask = this.askWhenDrained && fits;
      if (ask) this.askWhenDrained = false;
      return { send: false, askKeyframe: ask };
    }
    if (!fits) {
      this.dropping = true;
      this.askWhenDrained = true;
      return { send: false, askKeyframe: true };
    }
    this.dropping = false;
    this.askWhenDrained = false;
    return { send: true, askKeyframe: false };
  }
}

export class StreamHub {
  /** makeCapture is null when this computer has no H.264 source. */
  constructor({ key, makeCapture, off = false, checkPermission = async () => true, input = null, log = console.error, lingerMs = LINGER_MS, now = () => performance.now() }) {
    this.key = key || null;
    this.makeCapture = makeCapture;
    this.checkPermission = checkPermission;
    this.off = off;
    this.permission = { granted: null, at: -Infinity, pending: null };
    this.input = input;
    this.log = log;
    this.lingerMs = lingerMs;
    this.now = now;
    this.viewers = new Set();
    this.capture = null;
    this.size = null;
    this.display = null;
    this.frame = 0;
    this.maxKbps = 0;
    this.lingerTimer = null;
    this.keyframeTimer = null;
    this.lastKeyframeAsk = -Infinity;
  }

  handleUpgrade(req, socket, head) {
    if (!streamAuthorized(this.key, req.headers.authorization)) {
      socket.write('HTTP/1.1 403 Forbidden\r\nConnection: close\r\n\r\n');
      socket.destroy();
      return;
    }
    const conn = upgrade(req, socket, head);
    // Absent means watching.
    if (conn) this.attach(conn, { control: req.headers['x-allternit-control'] === '1' });
  }

  /** Can this Mac send H.264 now? Never starts a capture; the answer is at most 10 s old. */
  async availability() {
    if (this.off) return { available: false, reason: 'turned_off' };
    if (!this.makeCapture) return { available: false, reason: 'sender_unavailable' };
    const p = this.permission;
    if (!p.pending && this.now() - p.at >= PERMISSION_TTL_MS) {
      p.pending = this.checkPermission()
        .then((granted) => { p.granted = granted; p.at = this.now(); })
        .catch(() => { p.granted = null; p.at = this.now(); })
        .finally(() => { p.pending = null; });
    }
    // The first check can compile the helper, which takes minutes. Don't hold the caller for that.
    if (p.pending) await Promise.race([p.pending, new Promise((done) => setTimeout(done, PERMISSION_WAIT_MS))]);
    if (p.pending || p.granted === null) return { available: false, reason: 'sender_unavailable' };
    return p.granted ? { available: true } : { available: false, reason: 'permission_needed' };
  }

  attach(conn, { control = false } = {}) {
    const viewer = {
      conn, control, queue: new ViewerQueue(), greeted: false, maxKbps: 0,
      lastSeq: 0, ackedSeq: 0,
      // Frames sent and not yet confirmed. The relay hops queue without a limit,
      // so this socket alone never shows that the viewer is behind.
      outstanding: [], outstandingBytes: 0,
      keys: new Set(), buttons: new Map(), click: null, scroll: { x: 0, y: 0 },
    };
    this.viewers.add(viewer);
    const gone = () => this.#drop(viewer);
    conn.on('text', (text) => this.#onText(viewer, text));
    conn.on('close', gone);
    conn.on('error', () => {});
    // A server-initiated close emits no 'close', and a half-closed socket none either.
    conn.socket?.on('end', gone);
    conn.socket?.on('close', gone);

    clearTimeout(this.lingerTimer);
    this.lingerTimer = null;
    if (this.off) { this.#end(viewer, 'turned_off'); return; }
    if (!this.makeCapture) { this.#end(viewer, 'sender_unavailable'); return; }
    if (!this.capture) this.#startCapture();
    else if (this.size) {
      this.#greet(viewer);
      this.#askKeyframe();
    }
  }

  get holding() {
    return [...this.viewers].some((v) => v.keys.size || v.buttons.size);
  }

  /** The person switched it off: say so before the server goes. */
  turnOff() {
    this.off = true;
    for (const v of [...this.viewers]) this.#end(v, 'turned_off');
  }

  /** Server shutdown: release what is held, then stop the capture. */
  stop() {
    const released = [...this.viewers].map((v) => {
      this.viewers.delete(v);
      const done = this.#release(v);
      v.conn.close(1001, 'shutting down');
      return done;
    });
    this.#stopCapture();
    return Promise.all(released);
  }

  #send(viewer, obj) { viewer.conn.sendText(JSON.stringify(obj)); }

  #greet(viewer) {
    viewer.greeted = true;
    this.#send(viewer, {
      type: 'hello', v: 1, codec: 'h264', width: this.size.width, height: this.size.height,
      fps: STREAM_FPS, readOnly: !viewer.control,
    });
  }

  #startCapture() {
    const capture = this.makeCapture();
    this.capture = capture;
    const mine = () => this.capture === capture;
    capture.on('info', ({ width, height }) => {
      if (!mine() || !(width > 0 && height > 0)) return;
      if (this.size?.width === width && this.size?.height === height) return;
      this.size = { width, height };
      for (const v of this.viewers) {
        if (!v.greeted) { this.#greet(v); continue; }
        this.#send(v, { type: 'screen', width, height });
        v.queue.dropping = true;
      }
      this.#askKeyframe();
    });
    capture.on('frame', (unit) => { if (mine()) this.#onUnit(unit); });
    capture.on('captureError', (e) => this.log(`[stream] capture error: ${e.error}`));
    capture.on('fatal', (reason) => {
      if (!mine()) return;
      this.log(`[stream] capture stopped: ${reason}`);
      const bye = /permission/i.test(reason) ? 'permission_needed' : 'sender_unavailable';
      this.#stopCapture();
      for (const v of [...this.viewers]) this.#end(v, bye);
    });
    if (this.maxKbps) capture.setMaxKbps(this.maxKbps);
    // The display can have changed since the input helper started.
    this.input?.command({ type: 'displaysize' }).then((r) => {
      if (r.ok && r.width > 0) this.display = { width: r.width, height: r.height };
    });
    Promise.resolve(capture.start()).catch((err) => capture.emit('fatal', err.message));
  }

  #stopCapture() {
    clearTimeout(this.lingerTimer);
    clearTimeout(this.keyframeTimer);
    this.lingerTimer = null;
    this.keyframeTimer = null;
    const capture = this.capture;
    this.capture = null;
    this.size = null;
    capture?.stop();
  }

  #onUnit(unit) {
    this.frame = (this.frame + 1) >>> 0;
    if (!this.size) return; // no hello yet, so no video yet
    const keyframe = isKeyframe(unit);
    // The sender's pipe carries no timestamp: this is the time of arrival here.
    const packet = packFrame(unit, { keyframe, frame: this.frame, ms: this.now() });
    for (const v of this.viewers) {
      if (!v.greeted) continue;
      const behind = Math.max(v.conn.buffered, v.outstandingBytes);
      const { send, askKeyframe } = v.queue.offer(behind, packet.length, keyframe);
      if (send) {
        v.conn.sendBinary(packet);
        v.outstanding.push({ frame: this.frame, bytes: packet.length });
        v.outstandingBytes += packet.length;
      }
      if (askKeyframe) this.#askKeyframe();
    }
  }

  /** At most one per 500 ms; a request inside that window is sent when it ends. */
  #askKeyframe() {
    if (!this.capture || this.keyframeTimer) return;
    const wait = this.lastKeyframeAsk + KEYFRAME_GAP_MS - this.now();
    const ask = () => {
      this.keyframeTimer = null;
      this.lastKeyframeAsk = this.now();
      this.capture?.requestKeyframe();
    };
    if (wait <= 0) ask();
    else this.keyframeTimer = setTimeout(ask, wait);
  }

  #applyQuality() {
    const asked = [...this.viewers].map((v) => v.maxKbps).filter(Boolean);
    const lowest = asked.length ? Math.min(...asked) : 0; // 0: the sender's own ceiling
    if (lowest === this.maxKbps) return;
    this.maxKbps = lowest;
    this.capture?.setMaxKbps(lowest);
  }

  #end(viewer, reason) {
    this.#send(viewer, { type: 'bye', reason });
    viewer.conn.close(1000, reason);
    this.#drop(viewer);
  }

  #drop(viewer) {
    if (!this.viewers.delete(viewer)) return;
    this.#release(viewer);
    this.#applyQuality();
    if (this.viewers.size === 0 && this.capture) {
      clearTimeout(this.lingerTimer);
      this.lingerTimer = setTimeout(() => this.#stopCapture(), this.lingerMs);
      this.lingerTimer.unref?.();
    }
  }

  #release(viewer) {
    const sent = [];
    if (this.input) {
      for (const keysym of [...viewer.keys].reverse()) sent.push(this.input.command({ type: 'keysym', keysym, down: false }));
      for (const [button, at] of viewer.buttons) sent.push(this.input.command({ type: 'mouseup', button, ...at }));
    }
    viewer.keys.clear();
    viewer.buttons.clear();
    return Promise.all(sent);
  }

  #onText(viewer, text) {
    if (!this.viewers.has(viewer)) return;
    let msg;
    try { msg = JSON.parse(text); } catch { return; }
    if (!msg || typeof msg !== 'object') return;
    if (msg.type === 'got') {
      const last = viewer.outstanding.findIndex((f) => f.frame === msg.frame);
      for (const f of viewer.outstanding.splice(0, last + 1)) viewer.outstandingBytes -= f.bytes;
      return;
    }
    if (msg.type === 'keyframe') { this.#askKeyframe(); return; }
    if (msg.type === 'quality') {
      const kbps = Math.floor(Number(msg.maxKbps));
      if (!(kbps > 0)) return;
      viewer.maxKbps = Math.max(250, Math.min(20000, kbps));
      this.#applyQuality();
      return;
    }
    if (!['move', 'button', 'scroll', 'key'].includes(msg.type)) return;
    // allternit-api drops a watcher's input first; this is the second lock.
    if (!viewer.control) return;
    if (!Number.isSafeInteger(msg.seq) || msg.seq <= viewer.lastSeq) return;
    viewer.lastSeq = msg.seq;
    Promise.all(this.#input(viewer, msg)).then(() => {
      if (msg.seq <= viewer.ackedSeq) return;
      viewer.ackedSeq = msg.seq;
      this.#send(viewer, { type: 'ack', seq: msg.seq });
    });
  }

  /** Encoded pixels of this stream to display points; null until both are known. */
  #point(x, y) {
    const display = this.display ?? this.input?.display;
    if (!display || !this.size || !Number.isFinite(x) || !Number.isFinite(y)) return null;
    const map = (v, from, to) => (Math.max(0, Math.min(from - 1, v)) / from) * to;
    return { x: map(x, this.size.width, display.width), y: map(y, this.size.height, display.height) };
  }

  #move(viewer, at) {
    // With a button down macOS needs a drag event, not a plain move.
    const drag = viewer.buttons.keys().next().value;
    for (const button of viewer.buttons.keys()) viewer.buttons.set(button, at);
    return this.input.command({ type: 'move', ...at, ...(drag ? { drag } : {}) });
  }

  #input(viewer, msg) {
    if (!this.input) return [];
    if (msg.type === 'key') {
      const { keysym, down } = msg;
      if (!Number.isSafeInteger(keysym) || keysym <= 0 || typeof down !== 'boolean') return [];
      if (down) viewer.keys.add(keysym);
      else viewer.keys.delete(keysym);
      return [this.input.command({ type: 'keysym', keysym, down })];
    }
    const at = this.#point(msg.x, msg.y);
    if (msg.type === 'move') return at ? [this.#move(viewer, at)] : [];
    if (msg.type === 'button') {
      const { button, down } = msg;
      if ((button !== 'left' && button !== 'right') || typeof down !== 'boolean') return [];
      // A release is never lost to a missing position.
      const where = at ?? viewer.buttons.get(button);
      if (!where) return [];
      if (down) {
        // Synthetic clicks are only a double click if the event says so.
        const last = viewer.click;
        const again = last && last.button === button && this.now() - last.at < DOUBLE_CLICK_MS
          && Math.hypot(where.x - last.x, where.y - last.y) <= DOUBLE_CLICK_POINTS;
        viewer.click = { button, ...where, at: this.now(), count: again ? Math.min(3, last.count + 1) : 1 };
        viewer.buttons.set(button, where);
      } else {
        viewer.buttons.delete(button);
      }
      const count = viewer.click?.button === button ? viewer.click.count : 1;
      return [this.input.command({
        type: down ? 'mousedown' : 'mouseup', button, ...where, ...(count > 1 ? { clickState: count } : {}),
      })];
    }
    // scroll: wheel lines, as in /input. Fractions add up across messages.
    const sent = at ? [this.#move(viewer, at)] : [];
    const step = {};
    for (const [axis, value] of [['x', msg.dx], ['y', msg.dy]]) {
      const total = viewer.scroll[axis] + (Number.isFinite(value) ? Math.max(-100, Math.min(100, value)) : 0);
      step[axis] = Math.trunc(total);
      viewer.scroll[axis] = total - step[axis];
    }
    if (step.x || step.y) sent.push(this.input.command({ type: 'scroll', dx: step.x, dy: step.y }));
    return sent;
  }
}
