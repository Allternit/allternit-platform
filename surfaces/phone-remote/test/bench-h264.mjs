#!/usr/bin/env node
// Check the live H.264 stream from sc_capture: it decodes from the start and
// for a viewer who joins late, and a keyframe arrives when asked for.
// Needs Screen Recording permission and ffmpeg. Records this Mac's screen for
// 7 s into a temp folder and deletes it.
// Usage: node test/bench-h264.mjs server/capture/sc_capture
import { spawn, execFileSync } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const child = spawn(process.argv[2], ['--codec', 'h264', '--fps', '60', '--scale', '2']);
const started = performance.now();
const units = [];
let buf = Buffer.alloc(0);
let info = '';
let asked = 0;

child.stderr.on('data', (d) => { info += d; });
child.stdout.on('data', (d) => {
  buf = Buffer.concat([buf, d]);
  while (buf.length >= 4) {
    const n = buf.readUInt32BE(0);
    if (buf.length < 4 + n) break;
    const data = Buffer.from(buf.subarray(4, 4 + n));
    // Each keyframe starts with its SPS (NAL type 7).
    units.push({ at: performance.now(), key: (data[4] & 31) === 7, data });
    buf = buf.subarray(4 + n);
  }
});

setTimeout(() => { asked = performance.now(); child.stdin.write('k'); }, 3300);
setTimeout(() => {
  child.kill();
  const failures = [];
  console.log(info.trim());
  if (units.length < 2) { console.error('FAIL: no stream'); process.exit(1); }
  const seconds = (units.at(-1).at - units[0].at) / 1000;
  const gaps = units.slice(1).map((u, i) => u.at - units[i].at);
  const answer = units.find((u) => u.key && u.at > asked);
  console.log(`units/s ${((units.length - 1) / seconds).toFixed(1)} · first ${Math.round(units[0].at - started)} ms`
    + ` · longest gap ${Math.round(Math.max(...gaps))} ms · Mbit/s ${(units.reduce((a, u) => a + u.data.length, 0) * 8 / seconds / 1e6).toFixed(2)}`);
  if (!units[0].key) failures.push('the stream does not start with a keyframe');
  if (!answer || answer.at - asked > 500) failures.push('no keyframe within 500 ms of asking');
  else console.log(`keyframe ${Math.round(answer.at - asked)} ms after asking`);

  const dir = mkdtempSync(join(tmpdir(), 'bench-h264-'));
  try {
    for (const [name, from] of [['from the start', 0], ['joining late', units.findIndex((u, i) => i > 0 && u.key)]]) {
      if (from < 0) { failures.push('only one keyframe in 7 s'); continue; }
      const file = join(dir, `${from}.h264`);
      writeFileSync(file, Buffer.concat(units.slice(from).map((u) => u.data)));
      const frames = Number(execFileSync('ffprobe', ['-v', 'error', '-count_frames', '-show_entries', 'stream=nb_read_frames', '-of', 'csv=p=0', file], { encoding: 'utf8' }).trim());
      console.log(`${name}: ${frames} of ${units.length - from} pictures decoded`);
      if (frames !== units.length - from) failures.push(`${name}: pictures lost`);
    }
  } finally { rmSync(dir, { recursive: true, force: true }); }
  for (const f of failures) console.error(`FAIL: ${f}`);
  process.exit(failures.length ? 1 : 0);
}, 7000);
