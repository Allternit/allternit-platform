//! Model pack management: manifests with pinned sha256, atomic resumable
//! downloads, tar.bz2 extraction and gzip unpacking.
//!
//! Packs live under `~/.allternit/models/voice/<pack>/` and download on
//! first use. The base URL is configurable via `ALLTERNIT_VOICE_MODEL_BASE`
//! (default: our mirror at runtime.allternit.com, falling back to the
//! upstream URLs); hashes are pinned here
//! in code (TinyASR's and Omnilingual's in `contracts/speech/catalog.json`) and verified before
//! a file is considered usable.
//!
//! Moonshine is being replaced by TinyASR as the `light` recogniser. Until the
//! catalog says so, `small` holds Moonshine. After that it does not, and an
//! installed copy stays in use until the English TinyASR pack is verified and
//! loads (`remove_replaced_moonshine`), so an offline machine keeps listening.

use allternit_model_source::VerificationState;
use serde::Serialize;
use sha2::Digest;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use tokio::sync::{Mutex, RwLock};
use tracing::{info, warn};

/// Upstream sherpa-onnx releases, used as the fallback source.
const DEFAULT_BASE_URL: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download";

/// Our own mirror (R2 bucket `allternit-runtime`), tried first. Files sit
/// flat under it by file name, except the gzip (TinyASR) files, which sit at
/// their full asset path; see `scripts/mirror-voice-packs.sh`.
const MIRROR_BASE_URL: &str = "https://runtime.allternit.com/voice-packs/v1";

/// One downloadable file of a pack. `asset` is the release-asset path
/// (`<tag>/<file name>`) appended to the base URL. Archives (`.tar.bz2`)
/// are extracted into the pack directory after verification; a `.gz` file is
/// unpacked to its name without `.gz`.
#[derive(Clone, Copy)]
pub struct PackFile {
    pub asset: &'static str,
    pub sha256: &'static str,
    /// Pinned size in bytes (progress reporting; the sha256 is the check).
    pub size: u64,
    /// Full upstream URL, for files not hosted on the sherpa-onnx releases.
    /// Used only while `ALLTERNIT_VOICE_MODEL_BASE` is unset; a custom base
    /// (a mirror) serves every file at `<base>/<asset>`.
    pub upstream: Option<&'static str>,
}

/// A named model pack.
#[derive(Clone, Copy)]
pub struct Pack {
    pub name: &'static str,
    /// Directory under the model root.
    pub dir: &'static str,
    pub description: &'static str,
    pub files: &'static [PackFile],
    /// A pack this one cannot run without. It is installed along with it.
    pub requires: Option<&'static str>,
}

const SILERO: PackFile = PackFile {
    asset: "asr-models/silero_vad.onnx",
    sha256: "9e2449e1087496d8d4caba907f23e0bd3f78d91fa552479bb9c23ac09cbb1fd6",
    size: 643_854,
    upstream: None,
};
const MOONSHINE: PackFile = PackFile {
    asset: "asr-models/sherpa-onnx-moonshine-tiny-en-quantized-2026-02-27.tar.bz2",
    sha256: "9ec31b342d8fa3240c3b81b8f82e1cf7e3ac467c93ca5a999b741d5887164f8d",
    size: 29_858_559,
    upstream: None,
};
/// Smart Turn v3.2 end-of-turn model (BSD-2-Clause), used by the voice session
/// layer, not by the HTTP STT/TTS routes.
const SMART_TURN: PackFile = PackFile {
    asset: "smart-turn/smart-turn-v3.2-cpu.onnx",
    sha256: "2bb026316b14a660486a75b1733cd3fbab8c2fd0314dc9af7be49f8cca967e4f",
    size: 8_679_182,
    upstream: Some(
        "https://huggingface.co/pipecat-ai/smart-turn-v3/resolve/f766f81d3cfdf7737ac64aad813d91bbfd56bf93/smart-turn-v3.2-cpu.onnx",
    ),
};

const SMALL_DIR: &str = "small";
/// Holds Moonshine alone once `light` is TinyASR. Same directory as `small`,
/// so an installed copy is found and never downloaded twice.
pub const MOONSHINE_PACK: &str = "moonshine";
/// What every TinyASR language pack needs (TinyASR's own Silero VAD, which is
/// not the file of the same name in `small`).
pub const TINYASR_BASE_PACK: &str = "tinyasr-base";
/// The spoken-language detector behind `language=auto`.
pub const TINYASR_LID_PACK: &str = "tinyasr-lid";
const TINYASR_PREFIX: &str = "tinyasr-";

/// sha256 hashes are pinned after downloading from the upstream k2-fsa
/// sherpa-onnx releases and verifying size + decodability.
const PACKS: &[Pack] = &[
    Pack {
        name: "small",
        dir: SMALL_DIR,
        description: "Silero VAD + Moonshine tiny EN (quantized) + Smart Turn v3.2",
        files: &[SILERO, MOONSHINE, SMART_TURN],
        requires: None,
    },
    Pack {
        name: "tts",
        dir: "tts",
        requires: None,
        description: "Kokoro-82M v1.0 fp32 (Apache-2.0), run by the allternit-tts program",
        files: &[PackFile {
            asset: "tts-models/kokoro-multi-lang-v1_0.tar.bz2",
            sha256: "c5f7e2d2caf082bc1d20fb70334a61d99d20b484500aad32e7cf84c128ea3298",
            size: 349_906_910,
            upstream: None,
        }],
    },
    Pack {
        name: "voices",
        dir: "voices",
        requires: None,
        description: "Pocket TTS (Kyutai, CC-BY-4.0) ONNX int8 for custom voices with consent on file",
        files: &[
            PackFile {
                asset: "pocket-tts/bundle.json",
                sha256: "bab643150f437f37df080a710520ff39ed9ebd9a339f8ebdc739f7eddfc28b3f",
                size: 24_381,
                upstream: Some("https://huggingface.co/KevinAHM/pocket-tts-onnx/resolve/58a6d00cf13d239b6748cb0769f35c580a8f606c/onnx/english_2026-04/bundle.json"),
            },
            PackFile {
                asset: "pocket-tts/tokenizer.model",
                sha256: "d461765ae179566678c93091c5fa6f2984c31bbe990bf1aa62d92c64d91bc3f6",
                size: 59_339,
                upstream: Some("https://huggingface.co/KevinAHM/pocket-tts-onnx/resolve/58a6d00cf13d239b6748cb0769f35c580a8f606c/onnx/english_2026-04/tokenizer.model"),
            },
            PackFile {
                asset: "pocket-tts/bos_before_voice.npy",
                sha256: "f46edf4f7007b7ba4ea58831f49d003e59e167b4641c44bb3addfe9231a780b1",
                size: 4_224,
                upstream: Some("https://huggingface.co/KevinAHM/pocket-tts-onnx/resolve/58a6d00cf13d239b6748cb0769f35c580a8f606c/onnx/english_2026-04/bos_before_voice.npy"),
            },
            PackFile {
                asset: "pocket-tts/mimi_encoder.onnx",
                sha256: "853e2ca623b8782d94c3745ec6133bfdff7ce33d9b11128bd29ea03f28d76e3d",
                size: 39_768_446,
                upstream: Some("https://huggingface.co/KevinAHM/pocket-tts-onnx/resolve/58a6d00cf13d239b6748cb0769f35c580a8f606c/onnx/english_2026-04/mimi_encoder.onnx"),
            },
            PackFile {
                asset: "pocket-tts/text_conditioner.onnx",
                sha256: "4ecee995fb69f85c7a7493d11f7b5ee15d9950facc7ab3f5c9c49ef1e03847bb",
                size: 16_388_344,
                upstream: Some("https://huggingface.co/KevinAHM/pocket-tts-onnx/resolve/58a6d00cf13d239b6748cb0769f35c580a8f606c/onnx/english_2026-04/text_conditioner.onnx"),
            },
            PackFile {
                asset: "pocket-tts/flow_lm_main_int8.onnx",
                sha256: "f9bd8106b79a0192c1c43399ab938fb24900a95c1c599870d75a884e99000116",
                size: 76_341_079,
                upstream: Some("https://huggingface.co/KevinAHM/pocket-tts-onnx/resolve/58a6d00cf13d239b6748cb0769f35c580a8f606c/onnx/english_2026-04/flow_lm_main_int8.onnx"),
            },
            PackFile {
                asset: "pocket-tts/flow_lm_flow_int8.onnx",
                sha256: "3dd781ee5abee9e195320bf0106bebd6372a852b3b36352524ee78b40554635d",
                size: 9_962_530,
                upstream: Some("https://huggingface.co/KevinAHM/pocket-tts-onnx/resolve/58a6d00cf13d239b6748cb0769f35c580a8f606c/onnx/english_2026-04/flow_lm_flow_int8.onnx"),
            },
            PackFile {
                asset: "pocket-tts/mimi_decoder_int8.onnx",
                sha256: "3630450a3297a101792a6ac66619ebc70ab916b265e6220c2afaef8b1673f925",
                size: 22_684_077,
                upstream: Some("https://huggingface.co/KevinAHM/pocket-tts-onnx/resolve/58a6d00cf13d239b6748cb0769f35c580a8f606c/onnx/english_2026-04/mimi_decoder_int8.onnx"),
            },
        ],
    },
    Pack {
        name: "accurate",
        dir: "accurate",
        requires: None,
        description: "Parakeet TDT 0.6B v3 int8 (NVIDIA NeMo transducer, CC-BY-4.0)",
        files: &[PackFile {
            asset: "asr-models/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8.tar.bz2",
            sha256: "5793d0fd397c5778d2cf2126994d58e9d56b1be7c04d13c7a15bb1b4eafb16bf",
            size: 487_170_055,
            upstream: None,
        }],
    },
];

/// Replaces `small` in [`PACKS`] once `light` is TinyASR.
const SMALL_WITHOUT_MOONSHINE: &[Pack] = &[
    Pack {
        name: "small",
        dir: SMALL_DIR,
        description: "Silero VAD + Smart Turn v3.2",
        files: &[SILERO, SMART_TURN],
        requires: None,
    },
    Pack {
        name: MOONSHINE_PACK,
        dir: SMALL_DIR,
        description: "Moonshine tiny EN (quantized), the recogniser TinyASR replaces",
        files: &[MOONSHINE],
        requires: None,
    },
];

/// The TinyASR packs, from the speech catalog. Built once per process, so the
/// leaked names and URLs are bounded.
fn tinyasr_packs() -> &'static [Pack] {
    static TINYASR: OnceLock<Vec<Pack>> = OnceLock::new();
    TINYASR.get_or_init(|| {
        let asr = &crate::speech::catalog().local_stt.tinyasr;
        let leak = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
        let file = |f: &'static crate::speech::ModelFile| PackFile {
            asset: leak(asr.asset(f)),
            sha256: f.sha256.as_str(),
            size: f.bytes,
            upstream: Some(leak(asr.upstream(f))),
        };
        let pack = |name, description, files: Vec<PackFile>, requires| Pack {
            name,
            dir: name,
            description,
            files: Box::leak(files.into_boxed_slice()),
            requires,
        };
        let mut packs = vec![
            pack(
                TINYASR_BASE_PACK,
                "TinyASR voice detection (Silero, MIT)",
                asr.base.iter().map(file).collect(),
                None,
            ),
            pack(
                TINYASR_LID_PACK,
                "TinyASR spoken-language detection (Apache-2.0)",
                vec![file(&asr.tinylid.model)],
                Some(TINYASR_BASE_PACK),
            ),
        ];
        packs.extend(asr.packs.iter().map(|p| {
            pack(
                leak(format!("{TINYASR_PREFIX}{}", p.id)),
                leak(format!("TinyASR (Apache-2.0): {}", p.languages.join(", "))),
                vec![file(&p.model)],
                Some(TINYASR_BASE_PACK),
            )
        }));
        packs
    })
}

/// Omnilingual ASR, from the speech catalog. Built once per process.
fn omnilingual_pack() -> Pack {
    static OMNILINGUAL: OnceLock<Pack> = OnceLock::new();
    *OMNILINGUAL.get_or_init(|| {
        let omni = &crate::speech::catalog().local_stt.omnilingual;
        let leak = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
        let file = PackFile {
            asset: leak(format!("asr-models/{}", omni.model.file)),
            sha256: omni.model.sha256.as_str(),
            size: omni.model.bytes,
            upstream: Some(omni.upstream.as_str()),
        };
        Pack {
            name: omni.pack.as_str(),
            dir: omni.pack.as_str(),
            description: "Omnilingual ASR CTC 300M v2 int8 (Meta, Apache-2.0): Somali",
            files: Box::leak(Box::new([file])),
            requires: None,
        }
    })
}

/// Name of the Omnilingual pack.
pub fn omnilingual_pack_name() -> &'static str {
    omnilingual_pack().name
}

/// Directory the Omnilingual archive extracts to (inside the pack dir).
pub fn omnilingual_dir() -> &'static str {
    let file = crate::speech::catalog()
        .local_stt
        .omnilingual
        .model
        .file
        .as_str();
    file.strip_suffix(".tar.bz2").unwrap_or(file)
}

/// The pack name for a TinyASR language pack id of the catalog.
pub fn tinyasr_pack_name(id: &str) -> Option<&'static str> {
    tinyasr_packs()
        .iter()
        .map(|p| p.name)
        .find(|name| name.strip_prefix(TINYASR_PREFIX) == Some(id))
}

/// Every pack, by what the `light` recogniser is.
fn pack_table(light_is_tinyasr: bool) -> &'static [Pack] {
    static TABLES: [OnceLock<Vec<Pack>>; 2] = [OnceLock::new(), OnceLock::new()];
    TABLES[usize::from(light_is_tinyasr)].get_or_init(|| {
        let (small, rest) = PACKS.split_at(1);
        let small = if light_is_tinyasr {
            SMALL_WITHOUT_MOONSHINE
        } else {
            small
        };
        [small, rest, &[omnilingual_pack()], tinyasr_packs()].concat()
    })
}

/// Top-level directories the archives extract to (inside the pack dir).
/// Engines look for model files only inside their own component dir, so
/// e.g. Moonshine's and Kokoro's `tokens.txt` never get mixed up.
pub const VAD_FILE: &str = "silero_vad.onnx";
/// Smart Turn v3.2 end-of-turn model (plain file in the small pack dir).
pub const SMART_TURN_FILE: &str = "smart-turn-v3.2-cpu.onnx";
pub const MOONSHINE_DIR: &str = "sherpa-onnx-moonshine-tiny-en-quantized-2026-02-27";
pub const KOKORO_DIR: &str = "kokoro-multi-lang-v1_0";
pub const PARAKEET_DIR: &str = "sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8";

/// Inference threads per model (`ALLTERNIT_VOICE_THREADS`, default 2: the
/// target machine is a 4-core laptop that must stay usable while talking).
pub fn inference_threads() -> i32 {
    std::env::var("ALLTERNIT_VOICE_THREADS")
        .ok()
        .and_then(|s| s.trim().parse::<i32>().ok())
        .filter(|n| *n > 0)
        .unwrap_or(2)
}

static INFERENCE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Held around every recogniser decode and TTS generation so the whole
/// service runs one model at a time, i.e. at most `inference_threads()`
/// inference threads. Calls are short (one VAD segment, one sentence), so
/// STT and TTS interleave instead of piling up cores.
pub fn inference_lock() -> std::sync::MutexGuard<'static, ()> {
    INFERENCE.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PackStateKind {
    Missing,
    Downloading,
    Ready,
    Error,
}

#[derive(Debug, Clone, Serialize)]
pub struct PackStatus {
    pub name: String,
    pub state: PackStateKind,
    /// 0..1 across all files of the pack; `None` when not downloading.
    pub pct: Option<f32>,
    pub error: Option<String>,
    /// On-disk size once ready.
    pub size_bytes: Option<u64>,
    /// What installing the pack downloads, including a pack it requires.
    pub download_bytes: u64,
    /// How the pack's files were checked (contract `VerificationState`):
    /// `pinned` once ready, since every file matched the sha256 pinned in
    /// this file before it was moved into place. `None` until then.
    pub verification_state: Option<VerificationState>,
}

impl Default for PackManager {
    fn default() -> Self {
        Self::new()
    }
}

/// Download+extract manager with per-pack locking and live progress.
/// Cloning is cheap and clones share status and locks.
#[derive(Clone)]
pub struct PackManager {
    root: PathBuf,
    base: String,
    custom_base: bool,
    /// Whether the `light` recogniser is TinyASR (else Moonshine).
    light_is_tinyasr: bool,
    /// Runs on a person's own computer, not on a voice host that serves calls
    /// and phones (`ALLTERNIT_VOICE_ENGINE_KIND=cloud`).
    on_computer: bool,
    packs: &'static [Pack],
    client: reqwest::Client,
    statuses: Arc<RwLock<BTreeMap<String, PackStatus>>>,
    locks: Arc<Mutex<BTreeMap<String, Arc<Mutex<()>>>>>,
}

impl PackManager {
    pub fn new() -> Self {
        Self::with_root(model_root())
    }

    /// Manager rooted at an explicit directory (tests, bench).
    pub fn with_root(root: PathBuf) -> Self {
        let light = crate::speech::local_stt_model("light");
        let mut packs = Self::with_options(
            root,
            std::env::var("ALLTERNIT_VOICE_MODEL_BASE").ok(),
            light == Some("tinyasr"),
        );
        let kind = std::env::var("ALLTERNIT_VOICE_ENGINE_KIND");
        packs.on_computer = kind.as_deref() != Ok("cloud");
        packs
    }

    /// Manager with an explicit download base (`None`: our mirror, then
    /// upstream) and `light` recogniser, instead of the environment's and the
    /// catalog's.
    pub fn with_options(root: PathBuf, base: Option<String>, light_is_tinyasr: bool) -> Self {
        let custom = base
            .map(|b| b.trim().trim_end_matches('/').to_string())
            .filter(|b| !b.is_empty());
        Self {
            light_is_tinyasr,
            on_computer: true,
            packs: pack_table(light_is_tinyasr),
            root,
            custom_base: custom.is_some(),
            base: custom.unwrap_or_else(|| DEFAULT_BASE_URL.to_string()),
            client: reqwest::Client::builder()
                .user_agent("allternit-voice-service/0.1")
                .build()
                .expect("build reqwest client"),
            statuses: Arc::new(RwLock::new(BTreeMap::new())),
            locks: Arc::new(Mutex::new(BTreeMap::new())),
        }
    }

    pub fn root_dir(&self) -> PathBuf {
        self.root.clone()
    }

    pub fn pack(&self, name: &str) -> Option<&'static Pack> {
        self.packs.iter().find(|p| p.name == name)
    }

    pub fn pack_dir(&self, name: &str) -> PathBuf {
        self.root.join(self.pack(name).map_or(name, |p| p.dir))
    }

    pub fn light_is_tinyasr(&self) -> bool {
        self.light_is_tinyasr
    }

    /// Whether this service offers Omnilingual's languages. Clients read it from
    /// the pack being listed by `GET /v1/models`.
    pub fn offers_omnilingual(&self) -> bool {
        self.light_is_tinyasr && self.on_computer
    }

    /// Someone asked for the Omnilingual pack here (its directory is made when
    /// the download starts). Before that nothing downloads it.
    pub fn omnilingual_chosen(&self) -> bool {
        self.offers_omnilingual() && self.pack_dir(omnilingual_pack_name()).is_dir()
    }

    /// Bytes installing `name` downloads, including a pack it requires.
    pub fn download_bytes(&self, name: &str) -> Option<u64> {
        let own = |p: &Pack| p.files.iter().map(|f| f.size).sum::<u64>();
        let p = self.pack(name)?;
        let required = p.requires.and_then(|r| self.pack(r)).map_or(0, own);
        Some(own(p) + required)
    }

    fn new_status(&self, p: &Pack, state: PackStateKind) -> PackStatus {
        let ready = state == PackStateKind::Ready;
        PackStatus {
            name: p.name.to_string(),
            state,
            pct: None,
            error: None,
            size_bytes: ready.then(|| dir_size(&self.pack_dir(p.name))),
            download_bytes: self.download_bytes(p.name).unwrap_or(0),
            verification_state: ready.then_some(VerificationState::Pinned),
        }
    }

    /// Live status of the packs (never triggers downloads). The optional ones
    /// (TinyASR's languages, a replaced Moonshine) are listed once they are
    /// installed, downloading or failed; `GET /v1/speech/catalog` has them all.
    /// Omnilingual is listed exactly when this service offers it.
    pub async fn statuses(&self) -> Vec<PackStatus> {
        let mut out = Vec::new();
        for p in self.packs {
            if p.name == omnilingual_pack_name() && !self.offers_omnilingual() {
                continue;
            }
            let optional = p.name.starts_with(TINYASR_PREFIX) || p.name == MOONSHINE_PACK;
            let status = self.status_of(p).await;
            if !optional || status.state != PackStateKind::Missing {
                out.push(status);
            }
        }
        out
    }

    /// Live status of one pack, listed by `statuses` or not.
    pub async fn status(&self, name: &str) -> Option<PackStatus> {
        Some(self.status_of(self.pack(name)?).await)
    }

    async fn status_of(&self, p: &Pack) -> PackStatus {
        let recorded = self.statuses.read().await.get(p.name).cloned();
        // A recorded "ready" still has to be true on disk: Moonshine's files
        // can be removed after it was set.
        let stale = |s: &PackStatus| s.state == PackStateKind::Ready && !self.is_installed(p.name);
        match recorded {
            Some(s) if !stale(&s) => s,
            _ if self.is_installed(p.name) => self.new_status(p, PackStateKind::Ready),
            _ => self.new_status(p, PackStateKind::Missing),
        }
    }

    /// Cheap on-disk check (no hashing): every plain file is present, every
    /// archive and gzip file has its marker, and so does the pack this one
    /// requires. Hashes were verified before the files were moved into place.
    pub fn is_installed(&self, name: &str) -> bool {
        let Some(p) = self.pack(name) else {
            return false;
        };
        let dir = self.pack_dir(name);
        p.requires.is_none_or(|r| self.is_installed(r))
            && p.files.iter().all(|f| {
                if is_archive(f) {
                    extraction_marker(&dir, f).is_file()
                } else if is_gzip(f) {
                    gzip_installed(&dir, f)
                } else {
                    dir.join(file_name(f)).is_file()
                }
            })
    }

    /// The TinyASR language packs on disk, in catalog order.
    pub fn installed_tinyasr(&self) -> Vec<&'static crate::speech::TinyAsrPack> {
        let packs = &crate::speech::catalog().local_stt.tinyasr.packs;
        packs
            .iter()
            .filter(|p| self.is_installed(&format!("{TINYASR_PREFIX}{}", p.id)))
            .collect()
    }

    /// A usable Moonshine from this or an earlier version is on disk.
    pub fn moonshine_installed(&self) -> bool {
        let dir = self.root.join(SMALL_DIR);
        extraction_marker(&dir, &MOONSHINE).is_file() && dir.join(MOONSHINE_DIR).is_dir()
    }

    /// The TinyASR pack that recognises English.
    pub fn tinyasr_english_pack() -> Option<&'static str> {
        let (pack, _) = crate::speech::catalog().local_stt.tinyasr.resolve("en")?;
        tinyasr_pack_name(&pack.id)
    }

    /// Delete the Moonshine files this service installed, now that TinyASR does
    /// their job. Does nothing unless `light` is TinyASR and its English pack is
    /// verified on disk, so there is always a recogniser left. Returns whether
    /// Moonshine was removed.
    pub fn remove_replaced_moonshine(&self) -> bool {
        let replaced = self.light_is_tinyasr
            && Self::tinyasr_english_pack().is_some_and(|name| self.is_installed(name));
        if !replaced {
            return false;
        }
        let dir = self.root.join(SMALL_DIR);
        let marker = extraction_marker(&dir, &MOONSHINE);
        // Renamed first, so a half-deleted model is never taken for a usable one.
        let doomed = dir.join(".moonshine-replaced");
        let _ = std::fs::remove_dir_all(&doomed);
        let _ = std::fs::remove_file(dir.join(format!("{}.part", file_name(&MOONSHINE))));
        // Without our marker the directory is not something we installed.
        if !marker.is_file() {
            return false;
        }
        let model = dir.join(MOONSHINE_DIR);
        if model.exists() {
            if let Err(e) = std::fs::rename(&model, &doomed) {
                warn!("replaced Moonshine files left in place: {e}");
                return false;
            }
        }
        if let Err(e) = std::fs::remove_file(&marker) {
            warn!("Moonshine marker not removed: {e}");
        }
        if let Err(e) = std::fs::remove_dir_all(&doomed) {
            warn!("replaced Moonshine files not fully removed: {e}");
        }
        info!("removed Moonshine: TinyASR has replaced it");
        true
    }

    /// Start installing a pack unless it is installed or already downloading.
    /// Needs a tokio runtime context; without one it does nothing.
    pub fn download_in_background(&self, name: &str) {
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        if self.is_installed(name) {
            return;
        }
        let (packs, name) = (self.clone(), name.to_string());
        runtime.spawn(async move {
            let status = packs.status(&name).await;
            if status.is_some_and(|s| s.state == PackStateKind::Downloading) {
                return;
            }
            if let Err(e) = packs.ensure(&name).await {
                warn!("pack {name} download failed: {e}");
            }
        });
    }

    /// Start (or retry) installing a pack for someone who asked for it. Its
    /// status is `Downloading` from here on, so a client that reads it right
    /// away sees the download. `None`: unknown pack.
    pub async fn begin(&self, name: &str) -> Option<PackStatus> {
        let p = self.pack(name)?;
        let status = self.status_of(p).await;
        if matches!(
            status.state,
            PackStateKind::Ready | PackStateKind::Downloading
        ) {
            return Some(status);
        }
        let started = PackStatus {
            pct: Some(0.0),
            ..self.new_status(p, PackStateKind::Downloading)
        };
        self.set_status(started.clone()).await;
        let packs = self.clone();
        tokio::spawn(async move {
            let result = packs.ensure(p.name).await.map(|_| ());
            if let Err(e) = &result {
                warn!("pack {} download failed: {e}", p.name);
                packs.set_error(p, &result).await;
            }
        });
        Some(started)
    }

    /// Whether people can delete this pack: a speech language, not something
    /// other features share.
    pub fn is_removable(&self, name: &str) -> bool {
        let language = name.starts_with(TINYASR_PREFIX)
            && name != TINYASR_BASE_PACK
            && name != TINYASR_LID_PACK;
        self.pack(name).is_some() && (language || name == omnilingual_pack_name())
    }

    /// Delete a downloaded language pack, or what is left of a failed download.
    pub async fn remove(&self, name: &str) -> Result<(), String> {
        if !self.is_removable(name) {
            return Err(format!("pack {name} cannot be removed"));
        }
        let lock = self.lock_for(name).await;
        let Ok(_guard) = lock.try_lock() else {
            return Err("This language is still downloading.".into());
        };
        let dir = self.pack_dir(name);
        // Renamed first, so a half-deleted pack is never taken for a usable one.
        let doomed = self.root.join(format!(".removed-{name}"));
        let _ = tokio::fs::remove_dir_all(&doomed).await;
        if dir.exists() {
            tokio::fs::rename(&dir, &doomed)
                .await
                .map_err(|e| format!("This language could not be removed: {e}"))?;
        }
        self.statuses.write().await.remove(name);
        if let Err(e) = tokio::fs::remove_dir_all(&doomed).await {
            if doomed.exists() {
                warn!("removed pack {name} not fully deleted: {e}");
            }
        }
        info!("removed voice pack {name}");
        Ok(())
    }

    /// The directory of an installed pack. Unlike `ensure_blocking` this never
    /// waits for a large download: it starts (or retries) it and says so.
    pub fn installed_or_start(&self, name: &str) -> Result<PathBuf, String> {
        if self.is_installed(name) {
            return Ok(self.pack_dir(name));
        }
        let failed = self.statuses.try_read().is_ok_and(|all| {
            all.get(name)
                .is_some_and(|s| s.state == PackStateKind::Error)
        });
        self.download_in_background(name);
        let mb = self.download_bytes(name).unwrap_or(0) / 1_000_000;
        Err(if failed {
            format!("The speech download ({mb} MB) failed. Check the connection and try again.")
        } else {
            format!("Speech is still downloading ({mb} MB). Try again when it finishes.")
        })
    }

    async fn set_status(&self, status: PackStatus) {
        self.statuses
            .write()
            .await
            .insert(status.name.clone(), status);
    }

    /// Blocking variant for `spawn_blocking` / plain threads. Skips the
    /// async path entirely when the pack is already installed; otherwise it
    /// needs a tokio runtime context (any `spawn_blocking` thread has one).
    pub fn ensure_blocking(&self, name: &str) -> Result<PathBuf, String> {
        if self.is_installed(name) {
            return Ok(self.pack_dir(name));
        }
        tokio::runtime::Handle::try_current()
            .map_err(|e| format!("voice pack '{name}' not installed and no tokio runtime: {e}"))?
            .block_on(self.ensure(name))
    }

    /// Ensure a pack, and the one it requires, is fully downloaded, verified,
    /// and extracted.
    pub async fn ensure(&self, name: &str) -> Result<PathBuf, String> {
        let p = self
            .pack(name)
            .ok_or_else(|| format!("unknown pack: {name}"))?;
        let lock = self.lock_for(name).await;
        let _guard = lock.lock().await;

        let mut result = Ok(());
        if let Some(required) = p.requires.and_then(|r| self.pack(r)) {
            if !self.is_installed(required.name) {
                self.set_status(PackStatus {
                    pct: Some(0.0),
                    ..self.new_status(p, PackStateKind::Downloading)
                })
                .await;
            }
            let lock = self.lock_for(required.name).await;
            let _guard = lock.lock().await;
            result = self.ensure_files(required).await;
        }
        if result.is_ok() {
            result = self.ensure_files(p).await;
        } else {
            self.set_error(p, &result).await;
        }
        result.map(|()| self.pack_dir(name))
    }

    async fn lock_for(&self, name: &str) -> Arc<Mutex<()>> {
        let mut locks = self.locks.lock().await;
        locks.entry(name.to_string()).or_default().clone()
    }

    async fn set_error(&self, p: &Pack, result: &Result<(), String>) {
        self.set_status(PackStatus {
            error: result.as_ref().err().cloned(),
            ..self.new_status(p, PackStateKind::Error)
        })
        .await;
    }

    /// The pack's own files. The caller holds the pack's lock.
    async fn ensure_files(&self, p: &Pack) -> Result<(), String> {
        let dir = self.pack_dir(p.name);
        tokio::fs::create_dir_all(&dir)
            .await
            .map_err(|e| format!("create pack dir: {e}"))?;
        for file in p.files {
            if let Err(e) = self.ensure_file(p, &dir, file).await {
                warn!("voice pack {}: {e}", p.name);
                let result = Err(e);
                self.set_error(p, &result).await;
                return result;
            }
        }
        self.set_status(self.new_status(p, PackStateKind::Ready))
            .await;
        Ok(())
    }

    async fn ensure_file(&self, p: &Pack, dir: &Path, file: &PackFile) -> Result<(), String> {
        let final_path = dir.join(file_name(file));
        // Archives and gzip files are checked by marker: what was verified (the
        // compressed file) is gone.
        if is_gzip(file) {
            if gzip_installed(dir, file) {
                return Ok(());
            }
        } else if final_path.is_file() && sha256_file(&final_path).await? == file.sha256 {
            return Ok(()); // already downloaded (single file, e.g. VAD)
        }
        if is_archive(file) && extraction_marker(dir, file).is_file() {
            return Ok(());
        }

        let urls = candidate_urls(file, self.custom_base.then_some(self.base.as_str()));
        let part_path = dir.join(format!("{}.part", file_name(file)));
        // Fully downloaded before, but not unpacked: finish without the network.
        let waiting = tokio::fs::metadata(&part_path).await.map(|m| m.len());
        if waiting.is_ok_and(|len| len == file.size) {
            match self.finish_file(&part_path, &final_path, dir, file).await {
                Ok(()) => return Ok(()),
                Err(e) => warn!("voice pack {}: {e}; downloading again", p.name),
            }
        }
        let mut last_err = String::new();
        for (i, url) in urls.iter().enumerate() {
            match self
                .download(url, &part_path, &final_path, dir, p, file)
                .await
            {
                Ok(()) => return Ok(()),
                Err(e) => {
                    // A hash-mismatching mirror copy was already deleted.
                    if i + 1 < urls.len() && !MIRROR_FALLBACK_LOGGED.swap(true, Ordering::Relaxed) {
                        warn!("voice pack mirror failed ({e}); falling back to upstream");
                    }
                    last_err = e;
                }
            }
        }
        Err(last_err)
    }

    async fn download(
        &self,
        url: &str,
        part_path: &Path,
        final_path: &Path,
        dir: &Path,
        p: &Pack,
        file: &PackFile,
    ) -> Result<(), String> {
        // Resume: keep any existing `.part` and continue from its size when
        // the server honours Range; restart from scratch when it does not.
        let existing = tokio::fs::metadata(part_path)
            .await
            .map(|m| m.len())
            .unwrap_or(0);
        let mut request = self.client.get(url);
        if existing > 0 {
            request = request.header("Range", format!("bytes={existing}-"));
        }
        let response = request
            .send()
            .await
            .map_err(|e| format!("GET {url}: {e}"))?;
        let status = response.status();
        if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE && existing > 0 {
            // The `.part` already holds the whole file (crash after the last
            // byte, before verification). Verify it as-is below.
            drop(response);
            return self.finish_file(part_path, final_path, dir, file).await;
        }
        if !status.is_success() {
            return Err(format!("GET {url}: HTTP {status}"));
        }
        let mut file_handle;
        let mut downloaded = existing;
        if status == reqwest::StatusCode::PARTIAL_CONTENT {
            file_handle = tokio::fs::OpenOptions::new()
                .append(true)
                .open(part_path)
                .await
                .map_err(|e| format!("open partial: {e}"))?;
        } else {
            if existing > 0 {
                warn!("server ignored Range; restarting download of {url}");
            }
            downloaded = 0;
            file_handle = tokio::fs::File::create(part_path)
                .await
                .map_err(|e| format!("create partial: {e}"))?;
        }

        self.set_status_downloading(p, downloaded, file).await;

        use futures_util::StreamExt;
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| format!("download body: {e}"))?;
            tokio::io::AsyncWriteExt::write_all(&mut file_handle, &chunk)
                .await
                .map_err(|e| format!("write partial: {e}"))?;
            downloaded += chunk.len() as u64;
            self.set_status_downloading(p, downloaded, file).await;
        }
        tokio::io::AsyncWriteExt::flush(&mut file_handle)
            .await
            .map_err(|e| format!("flush partial: {e}"))?;
        drop(file_handle);
        self.finish_file(part_path, final_path, dir, file).await
    }

    /// Verify a fully-downloaded `.part`, then extract it (archives), unpack it
    /// (gzip) or rename it into place (plain files).
    async fn finish_file(
        &self,
        part_path: &Path,
        final_path: &Path,
        dir: &Path,
        file: &PackFile,
    ) -> Result<(), String> {
        let actual = sha256_file(part_path).await?;
        if actual != file.sha256 {
            let _ = tokio::fs::remove_file(part_path).await;
            return Err(format!(
                "sha256 mismatch for {}: expected {}, got {actual}",
                file.asset, file.sha256
            ));
        }

        if is_archive(file) {
            // Extract to a temp dir, then merge into the pack dir atomically
            // enough (verified files, marker only after full success).
            let tmp_extract = dir.join(format!(".extract-{}", file_name(file)));
            let _ = tokio::fs::remove_dir_all(&tmp_extract).await;
            tokio::fs::create_dir_all(&tmp_extract)
                .await
                .map_err(|e| format!("create extract dir: {e}"))?;
            let (archive, dest, to) = (
                part_path.to_path_buf(),
                tmp_extract.clone(),
                dir.to_path_buf(),
            );
            tokio::task::spawn_blocking(move || {
                extract_tar_bz2(&archive, &dest)?;
                merge_extracted(&dest, &to)
            })
            .await
            .map_err(|e| format!("extract task: {e}"))??;
            tokio::fs::remove_dir_all(&tmp_extract)
                .await
                .map_err(|e| format!("clean extract dir: {e}"))?;
            tokio::fs::remove_file(part_path)
                .await
                .map_err(|e| format!("remove archive: {e}"))?;
            tokio::fs::write(extraction_marker(dir, file), b"ok\n")
                .await
                .map_err(|e| format!("write marker: {e}"))?;
            info!("extracted {} into {}", file.asset, dir.display());
        } else if is_gzip(file) {
            let (gz, to) = (part_path.to_path_buf(), dir.join(unpacked_name(file)));
            tokio::task::spawn_blocking(move || gunzip(&gz, &to))
                .await
                .map_err(|e| format!("unpack task: {e}"))??;
            // The marker names what was unpacked, so a new revision of the same
            // file name is downloaded again.
            tokio::fs::write(extraction_marker(dir, file), file.sha256)
                .await
                .map_err(|e| format!("write marker: {e}"))?;
            // Installed from here on; a leftover only costs space.
            if let Err(e) = tokio::fs::remove_file(part_path).await {
                warn!("remove {}: {e}", part_path.display());
            }
            info!("unpacked {} into {}", file.asset, dir.display());
        } else {
            tokio::fs::rename(part_path, final_path)
                .await
                .map_err(|e| format!("rename into place: {e}"))?;
        }
        Ok(())
    }

    /// Progress across the whole pack: finished files + bytes of this one,
    /// over the pinned pack size.
    async fn set_status_downloading(&self, p: &Pack, done: u64, file: &PackFile) {
        let total: u64 = p.files.iter().map(|f| f.size).sum();
        let before: u64 = p
            .files
            .iter()
            .take_while(|f| f.asset != file.asset)
            .map(|f| f.size)
            .sum();
        let pct = (total > 0).then(|| ((before + done) as f32 / total as f32).clamp(0.0, 1.0));
        self.set_status(PackStatus {
            pct,
            ..self.new_status(p, PackStateKind::Downloading)
        })
        .await;
    }
}

static MIRROR_FALLBACK_LOGGED: AtomicBool = AtomicBool::new(false);

/// Source URLs for a file, in the order to try them. A custom base
/// (`ALLTERNIT_VOICE_MODEL_BASE`) is used alone at `<base>/<asset>`;
/// otherwise our mirror first (flat file name; the full asset path for gzip
/// files, whose names repeat ours), then the upstream URL.
fn candidate_urls(file: &PackFile, custom_base: Option<&str>) -> Vec<String> {
    if let Some(base) = custom_base {
        return vec![format!("{base}/{}", file.asset)];
    }
    let upstream = match file.upstream {
        Some(full) => full.to_string(),
        None => format!("{DEFAULT_BASE_URL}/{}", file.asset),
    };
    let mirrored = if is_gzip(file) {
        file.asset
    } else {
        file_name(file)
    };
    vec![format!("{MIRROR_BASE_URL}/{mirrored}"), upstream]
}

fn model_root() -> PathBuf {
    if let Ok(explicit) = std::env::var("ALLTERNIT_VOICE_MODEL_DIR") {
        return PathBuf::from(explicit);
    }
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join(".allternit").join("models").join("voice")
}

fn file_name(file: &PackFile) -> &str {
    file.asset.rsplit('/').next().unwrap_or(file.asset)
}

fn is_archive(file: &PackFile) -> bool {
    file.asset.ends_with(".tar.bz2")
}

fn is_gzip(file: &PackFile) -> bool {
    file.asset.ends_with(".gz")
}

/// The name a file has once unpacked.
fn unpacked_name(file: &PackFile) -> &str {
    let name = file_name(file);
    name.strip_suffix(".gz").unwrap_or(name)
}

/// The unpacked file is there and its marker names this exact download.
fn gzip_installed(dir: &Path, file: &PackFile) -> bool {
    dir.join(unpacked_name(file)).is_file()
        && std::fs::read_to_string(extraction_marker(dir, file))
            .is_ok_and(|sha| sha.trim() == file.sha256)
}

fn extraction_marker(dir: &Path, file: &PackFile) -> PathBuf {
    dir.join(format!(".{}.extracted", file_name(file)))
}

/// sha256 of a file, hex-encoded.
pub async fn sha256_file(path: &Path) -> Result<String, String> {
    use tokio::io::AsyncReadExt;
    let mut f = tokio::fs::File::open(path)
        .await
        .map_err(|e| format!("open {}: {e}", path.display()))?;
    let mut hasher = sha2::Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).await.map_err(|e| format!("read: {e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex(&hasher.finalize()))
}

/// sha256 of an in-memory blob (used by tests and the bench harness).
pub fn sha256_bytes(bytes: &[u8]) -> String {
    let mut hasher = sha2::Sha256::new();
    hasher.update(bytes);
    hex(&hasher.finalize())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Stream-decompress a `.tar.bz2` (never buffers the whole archive: the
/// accurate pack is ~490 MB and the RAM budget is ~1 GB). Blocking.
fn extract_tar_bz2(archive: &Path, dest: &Path) -> Result<(), String> {
    let f = std::fs::File::open(archive).map_err(|e| format!("open archive: {e}"))?;
    let bz = bzip2::read::BzDecoder::new(std::io::BufReader::new(f));
    tar::Archive::new(bz)
        .unpack(dest)
        .map_err(|e| format!("unpack {}: {e}", dest.display()))
}

/// Stream-decompress `gz` to `<to>.part`, then rename it to `to`. Blocking.
fn gunzip(gz: &Path, to: &Path) -> Result<(), String> {
    let mut part = to.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let unpack = || -> std::io::Result<()> {
        let input = std::io::BufReader::new(std::fs::File::open(gz)?);
        let mut output = std::fs::File::create(&part)?;
        std::io::copy(&mut flate2::bufread::GzDecoder::new(input), &mut output)?;
        output.sync_all()?;
        drop(output);
        std::fs::rename(&part, to)
    };
    unpack().map_err(|e| {
        let _ = std::fs::remove_file(&part);
        format!("unpack {}: {e}", to.display())
    })
}

/// Move the extracted top-level entries (e.g. `kokoro-int8-en-v0_19/`) into
/// the pack dir, merging into any directory a previous attempt left behind.
fn merge_extracted(from: &Path, to: &Path) -> Result<(), String> {
    let entries: Vec<_> = std::fs::read_dir(from)
        .map_err(|e| format!("read extract dir: {e}"))?
        .filter_map(|e| e.ok())
        .collect();
    for entry in entries {
        let path = entry.path();
        let target = to.join(entry.file_name());
        if path.is_dir() {
            if target.exists() {
                // merge recursively (e.g. espeak-ng-data over itself)
                merge_dir(&path, &target)?;
                std::fs::remove_dir_all(&path).map_err(|e| format!("remove tmp dir: {e}"))?;
            } else {
                std::fs::rename(&path, &target).map_err(|e| format!("move dir: {e}"))?;
            }
        } else if !target.exists() {
            std::fs::rename(&path, &target).map_err(|e| format!("move file: {e}"))?;
        }
    }
    Ok(())
}

fn merge_dir(from: &Path, to: &Path) -> Result<(), String> {
    for entry in std::fs::read_dir(from).map_err(|e| format!("read dir: {e}"))? {
        let entry = entry.map_err(|e| format!("read entry: {e}"))?;
        let path = entry.path();
        let target = to.join(entry.file_name());
        if path.is_dir() {
            std::fs::create_dir_all(&target).map_err(|e| format!("mkdir: {e}"))?;
            merge_dir(&path, &target)?;
        } else if !target.exists() {
            std::fs::rename(&path, &target).map_err(|e| format!("move: {e}"))?;
        }
    }
    Ok(())
}

fn dir_size(path: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(path) else {
        return 0;
    };
    entries
        .filter_map(|e| e.ok())
        .map(|e| {
            let p = e.path();
            if p.is_dir() {
                dir_size(&p)
            } else {
                e.metadata().map(|m| m.len()).unwrap_or(0)
            }
        })
        .sum()
}

/// Find a file in `dir` (recursive) whose name ends with any of `suffixes`.
pub fn find_file(dir: &Path, suffixes: &[&str]) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = find_file(&path, suffixes) {
                return Some(found);
            }
        } else if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            if suffixes.iter().any(|s| name.ends_with(s)) {
                return Some(path);
            }
        }
    }
    None
}

/// On-disk stand-ins for installed packs (no real models).
#[cfg(test)]
pub(crate) fn fake_install(m: &PackManager, name: &str) {
    let dir = m.pack_dir(name);
    std::fs::create_dir_all(&dir).unwrap();
    for f in m.pack(name).unwrap().files {
        std::fs::write(dir.join(unpacked_name(f)), b"model").unwrap();
        std::fs::write(extraction_marker(&dir, f), f.sha256).unwrap();
    }
}

#[cfg(test)]
pub(crate) fn fake_moonshine(root: &Path) {
    let dir = root.join(SMALL_DIR);
    std::fs::create_dir_all(dir.join(MOONSHINE_DIR)).unwrap();
    std::fs::write(dir.join(MOONSHINE_DIR).join("tokens.txt"), b"t").unwrap();
    std::fs::write(extraction_marker(&dir, &MOONSHINE), b"ok\n").unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack(name: &str) -> Option<&'static Pack> {
        pack_table(false).iter().find(|p| p.name == name)
    }

    /// Nothing answers here: downloads fail at once and never leave the machine.
    fn offline(root: &Path, light_is_tinyasr: bool) -> PackManager {
        let base = Some("http://127.0.0.1:9".to_string());
        PackManager::with_options(root.to_path_buf(), base, light_is_tinyasr)
    }

    #[test]
    fn urls_default_to_mirror_then_upstream() {
        let small = pack("small").unwrap();
        let vad = candidate_urls(&small.files[0], None);
        assert_eq!(
            vad,
            vec![
                "https://runtime.allternit.com/voice-packs/v1/silero_vad.onnx".to_string(),
                format!("{DEFAULT_BASE_URL}/asr-models/silero_vad.onnx"),
            ]
        );
        let turn = candidate_urls(&small.files[2], None);
        assert!(turn[0].ends_with("/voice-packs/v1/smart-turn-v3.2-cpu.onnx"));
        assert!(turn[1].starts_with("https://huggingface.co/"));
    }

    #[test]
    fn custom_base_is_used_alone() {
        let small = pack("small").unwrap();
        let urls = candidate_urls(&small.files[0], Some("http://m.test/x"));
        assert_eq!(
            urls,
            vec!["http://m.test/x/asr-models/silero_vad.onnx".to_string()]
        );
    }

    #[test]
    fn manifest_hashes_are_hex_and_files_unique() {
        for p in pack_table(false).iter().chain(pack_table(true)) {
            let mut seen = std::collections::HashSet::new();
            for f in p.files {
                assert_eq!(f.sha256.len(), 64, "sha256 must be 64 hex chars");
                assert!(f.sha256.chars().all(|c| c.is_ascii_hexdigit()));
                assert!(seen.insert(f.asset), "duplicate asset {}", f.asset);
            }
        }
    }

    fn pack_bytes(name: &str) -> u64 {
        pack(name).unwrap().files.iter().map(|f| f.size).sum()
    }

    #[test]
    fn pack_downloads_fit_their_budgets() {
        // Dictation (small) stays light; TTS is Kokoro fp32 (Eoj 2026-10-03:
        // full-size Kokoro, budget = its actual size, ~350 MB).
        assert!(
            pack_bytes("small") <= 40_000_000,
            "small: {}",
            pack_bytes("small")
        );
        assert!(
            pack_bytes("tts") <= 350_000_000,
            "tts: {}",
            pack_bytes("tts")
        );
        assert!(
            pack_bytes("accurate") <= 490_000_000,
            "accurate: {}",
            pack_bytes("accurate")
        );
    }

    #[tokio::test]
    async fn progress_spans_the_whole_pack() {
        let m = PackManager::with_root(tempfile::tempdir().unwrap().keep());
        let small = pack("small").unwrap();
        // Halfway through Moonshine (2nd file): VAD done + half of it.
        let f = &small.files[1];
        m.set_status_downloading(small, f.size / 2, f).await;
        let st = m.statuses().await;
        let pct = st.iter().find(|p| p.name == "small").unwrap().pct.unwrap();
        let total = pack_bytes("small") as f32;
        let want = (small.files[0].size + f.size / 2) as f32 / total;
        assert!((pct - want).abs() < 1e-4, "{pct} vs {want}");
    }

    #[test]
    fn sha256_bytes_matches_known_vector() {
        // SHA-256("") — sanity check for the hasher plumbing.
        assert_eq!(
            sha256_bytes(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_bytes(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[tokio::test]
    async fn sha256_file_matches_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.bin");
        tokio::fs::write(&path, b"abc").await.unwrap();
        assert_eq!(sha256_file(&path).await.unwrap(), sha256_bytes(b"abc"));
    }

    const ABC: PackFile = PackFile {
        asset: "test/abc.bin",
        sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        size: 3,
        upstream: None,
    };
    const ABC_WRONG: PackFile = PackFile {
        asset: "test/abc.bin",
        sha256: "0000000000000000000000000000000000000000000000000000000000000000",
        size: 3,
        upstream: None,
    };

    #[tokio::test]
    async fn verified_part_is_renamed_into_place() {
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("abc.bin.part");
        let fin = dir.path().join("abc.bin");
        tokio::fs::write(&part, b"abc").await.unwrap();
        let m = PackManager::new();
        m.finish_file(&part, &fin, dir.path(), &ABC).await.unwrap();
        assert!(fin.is_file());
        assert!(!part.exists());
    }

    #[tokio::test]
    async fn sha_mismatch_rejects_and_deletes_part() {
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("abc.bin.part");
        let fin = dir.path().join("abc.bin");
        tokio::fs::write(&part, b"abc").await.unwrap();
        let m = PackManager::new();
        let err = m
            .finish_file(&part, &fin, dir.path(), &ABC_WRONG)
            .await
            .unwrap_err();
        assert!(err.contains("sha256 mismatch"), "{err}");
        assert!(
            !fin.exists(),
            "unverified file must never be moved into place"
        );
        assert!(!part.exists(), "corrupt partial must be discarded");
    }

    #[test]
    fn install_check_uses_markers() {
        assert!(pack("small").is_some() && pack("accurate").is_some());
        let tmp = tempfile::tempdir().unwrap();
        let m = PackManager::with_root(tmp.path().to_path_buf());
        assert!(!m.is_installed("accurate"));
        let dir = m.pack_dir("accurate");
        std::fs::create_dir_all(&dir).unwrap();
        let marker = extraction_marker(&dir, &pack("accurate").unwrap().files[0]);
        std::fs::write(marker, b"ok").unwrap();
        assert!(m.is_installed("accurate"));
    }

    #[test]
    fn find_file_locates_by_suffix() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("nested");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("tokens.txt"), b"").unwrap();
        let found = find_file(dir.path(), &["tokens.txt"]).unwrap();
        assert!(found.ends_with("tokens.txt"));
        assert!(find_file(dir.path(), &["missing.onnx"]).is_none());
    }

    #[test]
    fn tinyasr_files_keep_their_path_on_the_mirror() {
        // Flat, TinyASR's silero_vad.onnx could be mistaken for ours.
        let base = pack(TINYASR_BASE_PACK).unwrap();
        assert_eq!(
            candidate_urls(&base.files[0], None),
            vec![
                "https://runtime.allternit.com/voice-packs/v1/tinyasr/0b8ad96c/silero_vad.onnx.gz",
                "https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/models/silero_vad.onnx.gz",
            ]
        );
        assert_ne!(
            pack(TINYASR_BASE_PACK).unwrap().dir,
            pack("small").unwrap().dir
        );
    }

    fn gzip(bytes: &[u8]) -> Vec<u8> {
        use std::io::Write;
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(bytes).unwrap();
        gz.finish().unwrap()
    }

    fn gzip_file(gz: &[u8]) -> PackFile {
        PackFile {
            asset: "tinyasr/test/model.tzf.gz",
            sha256: Box::leak(sha256_bytes(gz).into_boxed_str()),
            size: gz.len() as u64,
            upstream: None,
        }
    }

    #[tokio::test]
    async fn downloaded_gzip_is_unpacked_offline_and_marked() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let model: Vec<u8> = (0..200_000u32).flat_map(|i| i.to_le_bytes()).collect();
        let gz = gzip(&model);
        let file = gzip_file(&gz);
        let p = Pack {
            files: &[],
            ..*pack(TINYASR_BASE_PACK).unwrap()
        };
        std::fs::write(dir.join("model.tzf.gz.part"), &gz).unwrap();
        // An older revision under the same name does not count as installed.
        std::fs::write(dir.join("model.tzf"), b"old").unwrap();
        std::fs::write(extraction_marker(dir, &file), "old sha").unwrap();
        assert!(!gzip_installed(dir, &file));

        offline(dir, false)
            .ensure_file(&p, dir, &file)
            .await
            .unwrap();

        assert_eq!(std::fs::read(dir.join("model.tzf")).unwrap(), model);
        assert!(gzip_installed(dir, &file));
        assert!(!dir.join("model.tzf.part").exists());
        assert!(!dir.join("model.tzf.gz.part").exists());
    }

    #[tokio::test]
    async fn gzip_with_wrong_hash_or_cut_short_is_never_installed() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let (part, fin) = (dir.join("model.tzf.gz.part"), dir.join("model.tzf.gz"));
        let gz = gzip(&[7; 50_000]);
        let m = offline(dir, false);

        let wrong = PackFile {
            sha256: ABC_WRONG.sha256,
            ..gzip_file(&gz)
        };
        std::fs::write(&part, &gz).unwrap();
        let err = m.finish_file(&part, &fin, dir, &wrong).await.unwrap_err();
        assert!(err.contains("sha256 mismatch"), "{err}");
        assert!(!part.exists());

        // The hash matches but the stream ends early: nothing is left behind.
        let cut = &gz[..gz.len() / 2];
        let file = gzip_file(cut);
        std::fs::write(&part, cut).unwrap();
        let err = m.finish_file(&part, &fin, dir, &file).await.unwrap_err();
        assert!(err.contains("unpack"), "{err}");
        assert!(!dir.join("model.tzf").exists() && !dir.join("model.tzf.part").exists());
        assert!(!gzip_installed(dir, &file));
    }

    #[tokio::test]
    async fn a_language_pack_needs_its_base_and_is_listed_once_installed() {
        let tmp = tempfile::tempdir().unwrap();
        let m = offline(tmp.path(), false);
        let english = PackManager::tinyasr_english_pack().unwrap();
        assert_eq!(english, "tinyasr-en-es-it-pt");
        assert_eq!(m.download_bytes(english), Some(32_201_841 + 1_936_861));
        assert_eq!(m.statuses().await.len(), 4);

        fake_install(&m, english);
        assert!(!m.is_installed(english), "the base pack is missing");
        fake_install(&m, TINYASR_BASE_PACK);
        assert!(m.is_installed(english));
        let listed: Vec<String> = m.statuses().await.into_iter().map(|s| s.name).collect();
        assert!(listed.iter().any(|n| n == english), "{listed:?}");
        assert!(!listed.iter().any(|n| n == "tinyasr-zh"), "{listed:?}");
    }

    #[tokio::test]
    async fn offline_user_keeps_moonshine_until_english_tinyasr_is_verified() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let m = offline(root, true);
        fake_moonshine(root);
        let small = root.join("small");
        std::fs::write(small.join(VAD_FILE), b"vad").unwrap();
        std::fs::write(small.join("notes.txt"), b"not ours").unwrap();
        let english = PackManager::tinyasr_english_pack().unwrap();

        // The download fails: Moonshine stays.
        assert!(m.ensure(english).await.is_err());
        assert!(!m.remove_replaced_moonshine());
        // Another language is no replacement for English.
        fake_install(&m, TINYASR_BASE_PACK);
        fake_install(&m, "tinyasr-zh");
        assert!(!m.remove_replaced_moonshine());
        assert!(m.moonshine_installed());

        fake_install(&m, english);
        // Not while `light` is still Moonshine.
        assert!(!offline(root, false).remove_replaced_moonshine());
        assert!(m.moonshine_installed());

        assert!(m.remove_replaced_moonshine());
        assert!(!m.moonshine_installed());
        let mut left: Vec<String> = std::fs::read_dir(&small)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(left, ["notes.txt", VAD_FILE]);
    }

    #[tokio::test]
    async fn omnilingual_is_offered_only_on_a_computer_with_tinyasr() {
        let tmp = tempfile::tempdir().unwrap();
        let name = omnilingual_pack_name();
        assert_eq!(name, "omnilingual-300m-v2");
        let listed = |m: PackManager| async move {
            let mut all = m.statuses().await.into_iter();
            all.find(|s| s.name == omnilingual_pack_name())
        };
        assert!(listed(offline(tmp.path(), false)).await.is_none());
        let mut cloud = offline(tmp.path(), true);
        cloud.on_computer = false;
        assert!(listed(cloud).await.is_none());

        let m = offline(tmp.path(), true);
        let status = listed(m.clone()).await.unwrap();
        assert_eq!(status.state, PackStateKind::Missing);
        assert_eq!(status.download_bytes, 292_313_120);
        let urls = candidate_urls(&m.pack(name).unwrap().files[0], None);
        let file = format!("{}.tar.bz2", omnilingual_dir());
        assert_eq!(urls[0], format!("{MIRROR_BASE_URL}/{file}"));
        assert_eq!(urls[1], format!("{DEFAULT_BASE_URL}/asr-models/{file}"));
    }

    #[tokio::test]
    async fn a_started_download_shows_at_once_and_ends_in_an_error_offline() {
        let tmp = tempfile::tempdir().unwrap();
        let m = offline(tmp.path(), true);
        assert!(m.begin("nope").await.is_none());
        for name in [omnilingual_pack_name(), "tinyasr-zh"] {
            let started = m.begin(name).await.unwrap();
            assert_eq!(started.state, PackStateKind::Downloading);
            let state = loop {
                let status = m.status(name).await.unwrap();
                if status.state != PackStateKind::Downloading {
                    break status.state;
                }
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            };
            assert_eq!(state, PackStateKind::Error);
        }
    }

    #[tokio::test]
    async fn languages_can_be_removed_and_shared_packs_cannot() {
        let tmp = tempfile::tempdir().unwrap();
        let m = offline(tmp.path(), true);
        fake_install(&m, TINYASR_BASE_PACK);
        for name in [omnilingual_pack_name(), "tinyasr-zh"] {
            fake_install(&m, name);
            assert!(m.is_installed(name));
            m.remove(name).await.unwrap();
            assert!(!m.pack_dir(name).exists());
            let status = m.status(name).await.unwrap();
            assert_eq!(status.state, PackStateKind::Missing);
        }
        assert!(!m.omnilingual_chosen());
        for name in [
            "small",
            "tts",
            "accurate",
            TINYASR_BASE_PACK,
            TINYASR_LID_PACK,
        ] {
            assert!(m.remove(name).await.is_err(), "{name}");
        }
        assert!(m.is_installed(TINYASR_BASE_PACK));
    }

    #[tokio::test]
    async fn a_failed_large_download_says_so_without_waiting() {
        let tmp = tempfile::tempdir().unwrap();
        let m = offline(tmp.path(), true);
        let name = omnilingual_pack_name();
        assert!(!m.omnilingual_chosen());
        assert!(m.ensure(name).await.is_err());
        assert!(m.omnilingual_chosen());
        let message = m.installed_or_start(name).unwrap_err();
        assert!(message.contains("292 MB) failed"), "{message}");

        fake_install(&m, name);
        assert_eq!(m.installed_or_start(name), Ok(m.pack_dir(name)));
    }

    #[test]
    fn a_moonshine_directory_without_our_marker_is_not_deleted() {
        let tmp = tempfile::tempdir().unwrap();
        let m = offline(tmp.path(), true);
        fake_install(&m, TINYASR_BASE_PACK);
        fake_install(&m, PackManager::tinyasr_english_pack().unwrap());
        let theirs = tmp.path().join("small").join(MOONSHINE_DIR);
        std::fs::create_dir_all(&theirs).unwrap();
        assert!(!m.remove_replaced_moonshine());
        assert!(theirs.is_dir());
    }

    #[test]
    fn new_installs_skip_moonshine_once_light_is_tinyasr() {
        let tmp = tempfile::tempdir().unwrap();
        let has_moonshine = |light| {
            let m = offline(tmp.path(), light);
            let small = m.pack("small").unwrap();
            small.files.iter().any(|f| f.asset == MOONSHINE.asset)
        };
        assert!(has_moonshine(false));
        assert!(!has_moonshine(true));
    }
}
