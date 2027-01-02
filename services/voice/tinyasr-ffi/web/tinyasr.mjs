// Contains TinyASR (https://github.com/dkaraush/tinyasr) and the Rust standard library, both Apache-2.0.
// Full licence text: NOTICES.txt beside this file. Keep the two together when you copy them.
//
// TinyASR in the browser: a small layer over the wasm exports (include/tinyasr_ffi.h). Run it in a worker: calls block.
//
//   const bytes = await fetch(supportsRelaxedSimd() ? relaxedUrl : url).then((r) => r.arrayBuffer());
//   const asr = await TinyAsr.create(bytes);
//   const models = asr.loadModels(tzfBytes, vadBytes);   // unpacked files, as Uint8Array
//   const session = models.newSession('en');
//   for (const event of session.push(float32Samples)) ...   // 16 kHz mono
//   session.finish(); session.free(); models.free();
//
// A model may be freed before its sessions: they keep it alive. A panic in wasm cannot be caught: it traps, that
// instance is lost, and every later call throws. Create a new TinyAsr then.

export const STATUS = Object.freeze({
  OK: 0,
  NULL: 1,
  LENGTH: 2,
  ARGUMENT: 3,
  LOAD: 4,
  LANGUAGE: 5,
  FINISHED: 6,
  INTERNAL: 7,
});

/** Samples in one VAD step: 32 ms at 16 kHz. */
export const VAD_SAMPLES = 512;

const ERR_LEN = 512;

export class TinyAsrError extends Error {
  constructor(status, message) {
    super(message);
    this.name = 'TinyAsrError';
    this.status = status;
  }
}

// A module with one relaxed SIMD instruction (i8x16.relaxed_swizzle): valid only where the browser has them.
const RELAXED_PROBE = new Uint8Array([
  0, 97, 115, 109, 1, 0, 0, 0, 1, 5, 1, 96, 0, 1, 123, 3, 2, 1, 0, 10, 15, 1, 13, 0, 65, 1, 253, 15, 65, 2, 253, 15,
  253, 128, 2, 11,
]);

/** Whether this browser can run tinyasr-relaxed.wasm (faster, same results). */
export function supportsRelaxedSimd() {
  return WebAssembly.validate(RELAXED_PROBE);
}

export class TinyAsr {
  #x;
  #dead = null;

  constructor(instance) {
    this.#x = instance.exports;
    if (this.#x.tasr_abi_version() !== 1) throw new Error('tinyasr.wasm and tinyasr.mjs are of different versions');
  }

  /** @param {BufferSource | WebAssembly.Module} wasm */
  static async create(wasm) {
    const imports = { env: { now: () => performance.now() / 1000 } };
    const made = await WebAssembly.instantiate(wasm, imports);
    return new TinyAsr(made.instance ?? made);
  }

  /** @param {Uint8Array} asr an unpacked .tzf pack @param {Uint8Array} vad TinyASR's silero_vad.onnx */
  loadModels(asr, vad) {
    return new Models(
      this,
      this.make((a, out, err) => {
        const [pa, pv] = [a.bytes(asr), a.bytes(vad)];
        return this.exports.tasr_models_load(pa, asr.length, pv, vad.length, 1, out, err, ERR_LEN);
      }),
    );
  }

  /** @param {Uint8Array} vad TinyASR's silero_vad.onnx */
  newVad(vad) {
    return new Vad(
      this,
      this.make((a, out, err) => this.exports.tasr_vad_new(a.bytes(vad), vad.length, out, err, ERR_LEN)),
    );
  }

  // ---- for the classes below

  get exports() {
    if (this.#dead) throw new TinyAsrError(STATUS.INTERNAL, `this TinyAsr instance has crashed: ${this.#dead.message}`);
    return this.#x;
  }

  /** Runs `call(arena, out, err)` with a 4-byte output and an error buffer; returns the output's 32 bits. */
  make(call, read = 'getUint32') {
    const a = new Arena(this.exports);
    try {
      const [out, err] = [a.alloc(4), a.alloc(ERR_LEN)];
      const view = () => new DataView(this.#x.memory.buffer); // memory may have grown
      view().setUint8(err, 0);
      const status = call(a, out, err);
      if (status !== STATUS.OK) {
        throw new TinyAsrError(status, a.string(err) || a.string(this.#x.tasr_status_message(status)));
      }
      return view()[read](out, true);
    } catch (e) {
      if (e instanceof WebAssembly.RuntimeError) this.#dead = e;
      throw e;
    } finally {
      if (!this.#dead) a.free();
    }
  }

  /** The same for a function whose output is JSON text. */
  json(call) {
    const p = this.make(call);
    try {
      return JSON.parse(new Arena(this.#x).string(p));
    } finally {
      this.#x.tasr_string_free(p);
    }
  }

  /** Frees a handle; a crashed instance has nothing left to free. */
  release(name, handle) {
    if (handle && !this.#dead) this.#x[name](handle);
  }
}

/** The wasm memory one call borrows. */
class Arena {
  #x;
  #held = [];

  constructor(x) {
    this.#x = x;
  }

  alloc(n) {
    const p = this.#x.tasr_alloc(n) >>> 0; // addresses over 2 GiB come out negative
    if (!p && n) throw new TinyAsrError(STATUS.INTERNAL, 'out of memory');
    if (p) this.#held.push([p, n]);
    return p;
  }

  bytes(b) {
    const p = this.alloc(b.length);
    if (p) new Uint8Array(this.#x.memory.buffer, p, b.length).set(b);
    return p;
  }

  samples(f) {
    const p = this.alloc(f.length * 4);
    if (p) new Float32Array(this.#x.memory.buffer, p, f.length).set(f);
    return p;
  }

  text(s) {
    return this.bytes(new TextEncoder().encode(`${s}\0`));
  }

  string(p) {
    const m = new Uint8Array(this.#x.memory.buffer);
    return new TextDecoder().decode(m.subarray(p, m.indexOf(0, p)));
  }

  free() {
    for (const [p, n] of this.#held) this.#x.tasr_dealloc(p, n);
  }
}

class Handle {
  constructor(asr, handle, freeName) {
    this.asr = asr;
    this.handle = handle;
    this.freeName = freeName;
  }

  /** The live handle; throws after free(). */
  get ptr() {
    if (!this.handle) throw new Error('already freed');
    return this.handle;
  }

  free() {
    const h = this.handle;
    this.handle = 0;
    this.asr.release(this.freeName, h);
  }
}

class Models extends Handle {
  constructor(asr, handle) {
    super(asr, handle, 'tasr_models_free');
  }

  /** The pack's language codes. */
  languages() {
    return this.asr.json((a, out) => this.asr.exports.tasr_models_languages(this.ptr, out));
  }

  /** Live audio. `lang`: one code of the pack; `beam`: 0 for the default (4). */
  newSession(lang, { beam = 0, lowCpu = false } = {}) {
    return new Session(
      this.asr,
      this.asr.make((a, out, err) =>
        this.asr.exports.tasr_session_new(this.ptr, a.text(lang), beam, lowCpu ? 1 : 0, out, err, ERR_LEN),
      ),
    );
  }

  /** A finished recording: its words. */
  transcribe(lang, pcm, { beam = 0 } = {}) {
    return this.asr.json((a, out, err) => {
      const [pl, pp] = [a.text(lang), a.samples(pcm)];
      return this.asr.exports.tasr_transcribe(this.ptr, pl, beam, pp, pcm.length, out, err, ERR_LEN);
    });
  }
}

class Session extends Handle {
  constructor(asr, handle) {
    super(asr, handle, 'tasr_session_free');
  }

  /** Feeds 16 kHz mono Float32Array audio; returns the events. */
  push(pcm) {
    return this.asr.json((a, out) =>
      this.asr.exports.tasr_session_push(this.ptr, a.samples(pcm), pcm.length, out),
    );
  }

  /** End of audio: the last events. Only free() may follow. */
  finish() {
    return this.asr.json((a, out) => this.asr.exports.tasr_session_finish(this.ptr, out));
  }
}

class Vad extends Handle {
  constructor(asr, handle) {
    super(asr, handle, 'tasr_vad_free');
  }

  /** The probability of speech in the next VAD_SAMPLES samples. */
  step(pcm) {
    return this.asr.make(
      (a, out) => this.asr.exports.tasr_vad_step(this.ptr, a.samples(pcm), pcm.length, out),
      'getFloat32',
    );
  }

  reset() {
    this.asr.exports.tasr_vad_reset(this.ptr);
  }
}
