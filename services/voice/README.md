# Voice Service

Local speech-to-text **and** text-to-speech sidecar for Gizzi Code and
Allternit Desktop. One Rust binary (`services/voice`, crate `voice-service`),
engines: [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx) (Apache-2.0) and
the vendored [TinyASR](./vendor/tinyasr/PROVENANCE.md) (Apache-2.0).
No Python, no whisper.cpp, no cloud APIs.

- **STT:** TinyASR is the default, one language per request (see
  [TinyASR](#tinyasr)). Moonshine tiny (English) stays only on machines that
  already have it, until the English TinyASR pack loads; Parakeet TDT 0.6B v3
  int8 (CC-BY-4.0, attribution in THIRD_PARTY_NOTICES.md) is the accurate
  option. Any sample rate is accepted (resampled to 16 kHz); 8 kHz phone
  audio incl. G.711 μ-law WAV works.
- **TTS:** Kokoro-82M v1.0 fp32 (Apache-2.0), 28 English voices (US and UK; default `af_heart`), 24 kHz, run by the
  separate GPL-3.0 program `allternit-tts` (`services/voice-tts`), which this
  service starts as a child process. This binary contains no GPL code.
- **Models download on first use** into `~/.allternit/models/voice/<pack>/`
  (sha256-verified, resumable). Nothing model-related ships in the installer.
  Files come from `runtime.allternit.com/voice-packs/v1`, then the pinned
  upstream URL; `ALLTERNIT_VOICE_MODEL_BASE` replaces both.
- **Resource limits:** inference runs on `ALLTERNIT_VOICE_THREADS` threads
  (default **2**), CPU provider, designed for a ~5-year-old 8 GB laptop.

## Model packs

| Pack | Contents | Download |
|------|----------|----------|
| `small` (default) | Silero VAD + Smart Turn v3.2 (end-of-turn model for the voice session layer) | ~9 MB |
| `tinyasr-<id>`, `tinyasr-base` | The default recognizer; see [TinyASR](#tinyasr) | ~30-40 MB |
| `moonshine` | Moonshine tiny EN (quantized), for `model=moonshine` | ~30 MB |
| `tts` | Kokoro-82M v1.0 fp32 (`kokoro-multi-lang-v1_0`; downloads on first TTS use) | ~350 MB |
| `accurate` | Parakeet TDT 0.6B v3 int8 (25 European languages) | ~487 MB |

`GET /v1/models` reports per-pack state:
`missing | downloading{pct} | ready | error`; `POST /v1/models/<pack>`
starts a download in the background. Unpacked on disk: tts ≈ 396 MB, accurate ≈ 671 MB.

| Env var | Default | Meaning |
|---------|---------|---------|
| `PORT` | `8001` | Listen port (always `127.0.0.1`) |
| `ALLTERNIT_VOICE_THREADS` | `2` | Inference threads per model |
| `ALLTERNIT_VOICE_MODEL_DIR` | `~/.allternit/models/voice` | Pack directory |
| `ALLTERNIT_VOICE_MODEL_BASE` | our mirror, then upstream | Download base URL |

## TinyASR

`light`, the default, is TinyASR. It recognizes one language per request
(`language`, default `en`). Packs, language resolution, errors and the upgrade
from Moonshine are in the
[TinyASR contract](./spec/API.md#tinyasr-contract).

| Pack | Contents | Download |
|------|----------|----------|
| `tinyasr-base` | TinyASR's Silero VAD (not the file in `small`) | ~2 MB |
| `tinyasr-<id>` | One of 38 language packs | ~30-40 MB |
| `tinyasr-lid` | Spoken-language detector for `language=auto` | ~4 MB |

Models are pinned to commit `0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239` of
`huggingface.co/TelegramMessenger/TinyASR`, mirrored under
`runtime.allternit.com/voice-packs/v1/tinyasr/0b8ad96c/`.

`tinyasr-ffi/` wraps the same library for iOS (xcframework), Android (AAR) and
the browser (wasm); `scripts/build-tinyasr-artifacts.sh` builds them. How
each app gets them, and which file a pinned sha256 belongs to, is in
`surfaces/docs/operations/owned-downloads.mdx`, "TinyASR libraries".

## Running

```bash
# From the repo root
cargo run -p voice-service

# Or
./services/voice/start.sh
```

Binds `127.0.0.1:${PORT:-8001}`.

```bash
cargo test -p voice-service                 # no network, no models required
ALLTERNIT_VOICE_MODEL_TESTS=1 cargo test -p voice-service   # + real model tests
cargo run --release -p voice-service --example voice_bench -- --data ~/.allternit/voice-bench
```

## Native dependencies and packaging

The `sherpa-onnx` crate (k2-fsa, 1.13.x) links sherpa-onnx **and**
onnxruntime **statically** (crate default `static` feature; the sys crate
downloads the upstream per-platform static archive at build time:
`osx-arm64`/`osx-x64`, `linux-x64`/`linux-aarch64`, `win-x64` MT). bzip2
(model archive extraction) is built in statically as well. The release
binary depends only on OS libraries (macOS: libc++, system frameworks;
Linux: libstdc++/libm/libpthread/libdl; Windows: none beyond the OS, built
with `+crt-static` because the sherpa-onnx Windows libs use the static CRT).
There is no dylib/DLL to stage: Desktop packaging copies
`allternit-voice-service` and `allternit-tts` into `resources/bin`
(`scripts/build-desktop.sh`, `.github/workflows/release-desktop.yml` for
macOS universal, Windows and Linux).

## API

```
GET  /health                 engine + pack states
GET  /v1/voices              real Kokoro voices
GET  /v1/stt/models          tinyasr + moonshine (small) + parakeet (accurate)
GET  /v1/models              pack download states
POST /v1/stt                 multipart audio (wav/pcm16 any rate) -> transcript
POST /v1/models/:pack        start a pack download in the background
POST /v1/stt/stream          chunked pcm16 (?sample_rate=&model=&language=) -> NDJSON partial/final
POST /v1/tts                 JSON text -> audio bytes (wav | pcm16)
POST /v1/tts/stream          JSON text -> NDJSON per-sentence audio
```

## TTS child process and GPL

sherpa-onnx's Kokoro frontend links espeak-ng (GPL-3.0-or-later), so Kokoro runs
in `allternit-tts` (`services/voice-tts`, GPL-3.0-or-later; protocol in its
README). `TtsEngine` starts it from this binary's directory (override:
`ALLTERNIT_TTS_BIN`), kills it on drop, restarts it if it crashes, and the child
exits on its own when its stdin closes (so it dies with this process). Text is
split so the first chunk is short (first clause, or about half of a long first
sentence), and audio streams per chunk.

This binary must contain no espeak-ng. sherpa-onnx's prebuilt C API keeps the TTS
and recogniser entry points in one `.text` section on Linux, so dead-stripping
alone cannot remove the TTS path; `src/main.rs` (`no_espeak`) defines the only
three espeak functions it references, so the linker never pulls an espeak-ng
archive member (if a new one were needed, the link fails on the duplicate).
`scripts/check-voice-no-gpl.sh` checks the release binary in every build.
macOS arm64, unstripped: `nm voice-service | grep -ci espeak` = 0
(`allternit-tts`: 29).

## Using the engine from Rust

`SttEngine` (`transcribe`, `decode`/`transcribe_segment`, `stream` →
`SttStream::feed/finish` with its own VAD, `segment_stream` →
`SegmentStream::feed/partial/finish` for callers running their own VAD,
`new_vad_with(VadConfig)` for a tuned Silero VAD),
`TtsEngine` (`synthesize`, `synthesize_stream` with a per-sentence
callback that can stop early, plus `tts::split_sentences`) and `PackManager`
are public, take 16 kHz mono `f32` (STT) and return `f32` + sample rate
(TTS). All engine calls block; run them on `spawn_blocking` threads.

## Bench

`examples/voice_bench.rs` measures WER, finalisation latency, RTF and peak
RSS per STT model and condition, and TTS time-to-first-audio; results for
each host land in `bench/results-<host>.jsonl`. See the doc comment at the
top of the file for the exact definitions.

See [spec/API.md](./spec/API.md) for the full contract and
[THIRD_PARTY_NOTICES.md](./THIRD_PARTY_NOTICES.md) for model/library licences.
