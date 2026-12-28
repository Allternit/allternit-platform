// node test/stream.test.mjs
import assert from 'node:assert/strict';
import { EventEmitter } from 'node:events';
import { StreamHub, ViewerQueue, isKeyframe, packFrame } from '../server/lib/stream.mjs';

const unit = (type) => Buffer.from([0, 0, 0, 1, 0x60 | type, 0xaa]);

{ // Header layout; a keyframe is told from its first NAL unit.
  assert.equal(isKeyframe(unit(7)), true);
  assert.equal(isKeyframe(unit(1)), false);
  const packet = packFrame(unit(7), { keyframe: true, frame: 0x01020304, ms: 2 ** 32 + 5.9 });
  assert.deepEqual([...packet.subarray(0, 12)], [1, 1, 0, 0, 1, 2, 3, 4, 0, 0, 0, 5]);
  assert.deepEqual(packet.subarray(12), unit(7));
}

{ // Behind: drop up to the next keyframe, never a lone delta.
  const q = new ViewerQueue(100);
  assert.equal(q.offer(0, 10, false).send, false, 'a new viewer waits for a keyframe');
  assert.equal(q.offer(0, 500, true).send, true, 'an empty queue takes a large keyframe');
  assert.deepEqual(q.offer(95, 10, false), { send: false, askKeyframe: true });
  assert.deepEqual(q.offer(95, 10, false), { send: false, askKeyframe: false }, 'still full');
  assert.deepEqual(q.offer(0, 10, false), { send: false, askKeyframe: true }, 'drained: ask again, still no delta');
  assert.deepEqual(q.offer(0, 10, false), { send: false, askKeyframe: false });
  assert.equal(q.offer(0, 10, true).send, true);
  assert.equal(q.offer(0, 10, false).send, true);
}

{ // A repeated or old seq does nothing; a watcher sends nothing; closing releases.
  class Capture extends EventEmitter {
    start() { this.emit('info', { width: 200, height: 100 }); }
    stop() {}
    requestKeyframe() {}
    setMaxKbps() {}
  }
  const commands = [];
  const input = {
    display: { width: 100, height: 50 },
    command: async (c) => { if (c.type !== 'displaysize') commands.push(c); return { ok: true }; },
  };
  class Conn extends EventEmitter {
    buffered = 0;
    sent = [];
    sendText(t) { this.sent.push(JSON.parse(t)); }
    sendBinary() {}
    close() {}
  }
  const hub = new StreamHub({ key: 'k', makeCapture: () => new Capture(), input, lingerMs: 0 });
  const driver = new Conn();
  const watcher = new Conn();
  hub.attach(driver, { control: true });
  hub.attach(watcher);
  const say = (conn, msg) => conn.emit('text', JSON.stringify(msg));
  const key = { type: 'key', seq: 1, keysym: 97, down: true };
  say(watcher, key);
  say(driver, key);
  say(driver, key);
  say(driver, { type: 'button', seq: 2, button: 'left', down: true, x: 100, y: 50 });
  say(driver, { type: 'move', seq: 2, x: 0, y: 0 });
  assert.deepEqual(commands, [
    { type: 'keysym', keysym: 97, down: true },
    { type: 'mousedown', button: 'left', x: 50, y: 25 },
  ]);
  commands.length = 0;
  driver.emit('close');
  assert.deepEqual(commands, [
    { type: 'keysym', keysym: 97, down: false },
    { type: 'mouseup', button: 'left', x: 50, y: 25 },
  ]);
  await hub.stop();
}

{ // A viewer behind the relay never fills this socket; what it confirms decides.
  class Capture extends EventEmitter {
    start() { this.emit('info', { width: 200, height: 100 }); }
    stop() {}
    requestKeyframe() {}
    setMaxKbps() {}
  }
  const capture = new Capture();
  const conn = Object.assign(new EventEmitter(), {
    buffered: 0, frames: [], sendText() {}, close() {},
    sendBinary(b) { this.frames.push(b.readUInt32BE(4)); },
  });
  const hub = new StreamHub({ key: 'k', makeCapture: () => capture, lingerMs: 0 });
  hub.attach(conn);
  const big = (type) => Buffer.concat([unit(type), Buffer.alloc(300 * 1024)]);
  capture.emit('frame', big(7));
  capture.emit('frame', big(1));
  assert.deepEqual(conn.frames, [1], 'the second would pass 512 KB unconfirmed');
  conn.emit('text', JSON.stringify({ type: 'got', frame: 1 }));
  capture.emit('frame', unit(1));
  assert.deepEqual(conn.frames, [1], 'caught up, but only a keyframe restarts it');
  capture.emit('frame', unit(7));
  assert.deepEqual(conn.frames, [1, 4]);
  await hub.stop();
}

console.log('stream.test: ok');
