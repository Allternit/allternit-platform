// Checks a built wasm file. Without models: the exports, the imports and the error paths. With them: a recognition.
//   node smoke.mjs tinyasr.wasm [pack.tzf silero_vad.onnx clip.wav]      (clip: 16 kHz mono 16-bit, English)
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { STATUS, TinyAsr, VAD_SAMPLES } from './tinyasr.mjs';

const [wasm, pack, vadFile, clip] = process.argv.slice(2);
const bytes = readFileSync(wasm);
const module = new WebAssembly.Module(bytes);

const wanted = `abi_version alloc dealloc models_free models_languages models_load session_finish session_free
  session_new session_push status_message string_free transcribe vad_free vad_new vad_reset vad_step`.split(/\s+/);
const names = WebAssembly.Module.exports(module).map((e) => e.name);
for (const n of wanted) assert(names.includes(`tasr_${n}`), `tasr_${n} is not exported`);
// one import: a page without threads or shared memory can load it
assert.deepEqual(WebAssembly.Module.imports(module), [{ module: 'env', name: 'now', kind: 'function' }]);

const asr = await TinyAsr.create(bytes);
const fails = (status, f) => assert.throws(f, (e) => e.status === status || assert.fail(`${e.status}: ${e.message}`));
fails(STATUS.LOAD, () => asr.loadModels(new Uint8Array(64), new Uint8Array(64)));
fails(STATUS.LOAD, () => asr.newVad(new Uint8Array(64)));
fails(STATUS.NULL, () => asr.loadModels(new Uint8Array(0), new Uint8Array(0)));
const { exports: x } = asr;
assert.equal(x.tasr_session_push(0, 0, 0, 0), STATUS.NULL);
assert.equal(x.tasr_vad_step(0, 0, VAD_SAMPLES, 0), STATUS.NULL);
for (const f of ['models_free', 'session_free', 'vad_free', 'string_free']) x[`tasr_${f}`](0);

if (pack) {
  const wav = readFileSync(clip);
  const data = wav.indexOf('data') + 8;
  const pcm = new Float32Array((wav.length - data) >> 1).map((_, i) => wav.readInt16LE(data + 2 * i) / 32768);
  const models = asr.loadModels(readFileSync(pack), readFileSync(vadFile));
  fails(STATUS.LANGUAGE, () => models.newSession('xx'));
  const whole = models.transcribe('en', pcm).map((w) => w.text);
  const session = models.newSession('en');
  models.free(); // the session keeps them
  fails(STATUS.ARGUMENT, () => session.push(new Float32Array([NaN])));
  const events = [];
  for (let i = 0; i < pcm.length; i += 1600) events.push(...session.push(pcm.subarray(i, i + 1600)));
  events.push(...session.finish());
  fails(STATUS.FINISHED, () => session.push(pcm.subarray(0, 1600)));
  session.free();
  const live = events.filter((e) => e.type === 'commit').flatMap((e) => e.words.map((w) => w.text));
  assert(live.length > 0 && whole.length > 0, 'no words');
  const vad = asr.newVad(readFileSync(vadFile));
  fails(STATUS.LENGTH, () => vad.step(new Float32Array(100)));
  let top = 0;
  for (let i = 0; i + VAD_SAMPLES <= pcm.length; i += VAD_SAMPLES) top = Math.max(top, vad.step(pcm.subarray(i, i + VAD_SAMPLES)));
  assert(top > 0.5, `the VAD hears no speech (${top})`);
  vad.free();
  console.log(`live:  ${live.join(' ')}\nwhole: ${whole.join(' ')}`);
}
console.log(`ok: ${wasm} (${bytes.length} bytes)`);
