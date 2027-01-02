# Third-Party Notices: Voice Service

Inference runs on [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx), except
TinyASR models, which run on the vendored TinyASR library.
Model packs download on first use from the k2-fsa sherpa-onnx release assets
(configurable via `ALLTERNIT_VOICE_MODEL_BASE`); their sha256 hashes are
pinned and verified in `src/models.rs`. No model file ships in the installer.

## Native libraries in `allternit-voice-service`

`sherpa-onnx-sys` (1.13.8) links these static libraries; the linker keeps only
what speech-to-text uses:

| Component | Licence | Role |
|---|---|---|
| sherpa-onnx (`sherpa-onnx-c-api`, `sherpa-onnx-core`, `sherpa-onnx-fst*`, `sherpa-onnx-kaldifst-core`) and the `sherpa-onnx` / `sherpa-onnx-sys` crates | Apache-2.0 | Speech engine: VAD, offline ASR, resampler |
| onnxruntime | MIT | Neural network inference runtime |
| kaldi-native-fbank | Apache-2.0 | Audio features |
| kaldi-decoder | Apache-2.0 | Decoding |
| OpenFst (vendored in sherpa-onnx as `sherpa-onnx-fst`) | Apache-2.0 | FSTs |
| kissfft | BSD-3-Clause | FFT |
| sentencepiece (`ssentencepiece_core`) | Apache-2.0 | Tokenisation |
| piper-phonemize (phoneme map tables only) | MIT | Pulled in by sherpa-onnx's lexicon code |
| bzip2 (via `bzip2-sys`, static) | bzip2 licence (BSD-style) | Unpacking model archives |

**No GPL code.** espeak-ng (GPL-3.0-or-later) is kept out of this binary: TTS
runs in the separate program `allternit-tts` (`services/voice-tts`,
GPL-3.0-or-later, its own `LICENSE` and notices), which this service starts as
a child process and talks to over a pipe. `src/main.rs` (`no_espeak`) stops
the linker from pulling espeak-ng in, and `scripts/check-voice-no-gpl.sh`
verifies every release binary.

Rust crate dependencies (axum, tokio, reqwest, serde, sha2, tar, …) are
MIT/Apache-2.0; see `Cargo.lock` for the full list.

## TinyASR

The [TinyASR](https://github.com/dkaraush/tinyasr) Rust library (commit
`c2e03f26442ab2e4b9e14c3919a85eede2f86d84`) is vendored in `vendor/tinyasr`,
licensed under Apache-2.0 (`vendor/tinyasr/LICENSE`). Source only, no model
weights; `vendor/tinyasr/PROVENANCE.md` lists the local changes. The service
links it, and so do the `tinyasr-ffi` builds for iOS, Android and the browser.

## Android library (`tinyasr-ffi-<version>.aar`)

Besides TinyASR, the AAR's native library links the `jni` crate and its
dependencies (`cargo tree -p tinyasr-ffi --features jni --target
aarch64-linux-android -e normal`; proc macros run at build time only and are not
listed). Where a crate offers a choice, the licence used is named first.

| Crate | Licence | Copyright or authors |
|---|---|---|
| jni 0.21.1 | Apache-2.0 (or MIT) | Prevoty, Inc. and jni-rs contributors |
| jni-sys 0.3.1 and 0.4.1 | Apache-2.0 (or MIT) | The rust-jni-sys Developers |
| cesu8 1.1.0 | Apache-2.0 (or MIT) | Eric Kidd; parts adapted from Rust, The Rust Project Developers |
| cfg-if 1.0.4 | Apache-2.0 (or MIT) | Alex Crichton |
| log 0.4.33 | Apache-2.0 (or MIT) | The Rust Project Developers |
| thiserror 1.0.69 | Apache-2.0 (or MIT) | David Tolnay |
| combine 4.6.7 | MIT | Copyright (c) 2015 Markus Westerlind |
| bytes 1.12.0 | MIT | Copyright (c) 2018 Carl Lerche |
| memchr 2.8.2 | MIT (or Unlicense) | Copyright (c) 2015 Andrew Gallant |

The Apache-2.0 text is in `vendor/tinyasr/LICENSE`. MIT licence text, for the
crates listed as MIT:

> Permission is hereby granted, free of charge, to any person obtaining a copy
> of this software and associated documentation files (the "Software"), to deal
> in the Software without restriction, including without limitation the rights
> to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
> copies of the Software, and to permit persons to whom the Software is
> furnished to do so, subject to the following conditions:
>
> The above copyright notice and this permission notice shall be included in all
> copies or substantial portions of the Software.
>
> THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
> IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
> FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
> AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
> LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
> OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
> SOFTWARE.

## Models

| Model | Pack | Upstream | Licence | Attribution required |
|---|---|---|---|---|
| Silero VAD (`silero_vad.onnx`) | small | https://github.com/snakers4/silero-vad | MIT | No |
| TinyASR language packs | tinyasr-<id> | https://huggingface.co/TelegramMessenger/TinyASR (pinned commit) | Apache-2.0; trained mainly on YODAS v3 (CC BY 3.0) | Keep this line |
| TinyASR language detector (`tinylid.bin`) | tinyasr-lid | same | Apache-2.0 | No |
| Silero VAD (TinyASR's `silero_vad.onnx`) | tinyasr-base | same, from https://github.com/snakers4/silero-vad | MIT | No |
| Moonshine tiny EN, quantized (sherpa-onnx export `sherpa-onnx-moonshine-tiny-en-quantized-2026-02-27`) | small | https://github.com/moonshine-ai/moonshine | MIT (English models) | No |
| Kokoro-82M v1.0, fp32 (sherpa-onnx export `kokoro-multi-lang-v1_0`: `model.onnx`, `voices.bin`, lexicons), run by `allternit-tts` | tts | https://huggingface.co/hexgrad/Kokoro-82M | Apache-2.0 (its bundled `espeak-ng-data` is GPL-3.0-or-later) | No |
| Smart Turn v3.2 (`smart-turn-v3.2-cpu.onnx`, rev f766f81) | small | https://huggingface.co/pipecat-ai/smart-turn-v3 | BSD-2-Clause | Notice only (keep this line) |
| Omnilingual ASR CTC 300M v2, int8 (sherpa-onnx export by k2-fsa, `sherpa-onnx-omnilingual-asr-1600-languages-300M-ctc-v2-int8-2026-02-05`) | omnilingual-300m-v2 | https://github.com/facebookresearch/omnilingual-asr (Meta) | Apache-2.0 | No |
| Parakeet TDT 0.6B v3, int8 (sherpa-onnx export `sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8`) | accurate | https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3 | **CC-BY-4.0** | **Yes** |

### Parakeet attribution (CC-BY-4.0)

> Speech recognition by **Parakeet TDT 0.6B v3** by NVIDIA,
> https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3, licensed under
> [CC-BY-4.0](https://creativecommons.org/licenses/by/4.0/). Converted to
> ONNX and int8-quantised by the k2-fsa sherpa-onnx project.

Keep this notice in any documentation, settings screen, About screen or
marketing page that offers the "accurate" STT option, and with any
redistribution of the `accurate` pack.

### Kokoro voices

`GET /v1/voices` serves the 28 English voices of Kokoro v1.0, speaker ids
0–27 in the order of the model's `speaker_names` metadata: `af_alloy`,
`af_aoede`, `af_bella`, `af_heart`, `af_jessica`, `af_kore`, `af_nicole`,
`af_nova`, `af_river`, `af_sarah`, `af_sky`, `am_adam`, `am_echo`, `am_eric`,
`am_fenrir`, `am_liam`, `am_michael`, `am_onyx`, `am_puck`, `am_santa`,
`bf_alice`, `bf_emma`, `bf_isabella`, `bf_lily`, `bm_daniel`, `bm_fable`,
`bm_george`, `bm_lewis`. These are the model's stock voices, not clones of
any person.
