//! Speech-to-text: Silero VAD segments the audio, then an offline recogniser
//! transcribes each segment (Moonshine tiny from the `small` pack, Parakeet
//! TDT 0.6B v3 from the `accurate` pack).
//!
//! TinyASR (one pack per language group) recognises exactly one language,
//! chosen before it starts ([`SttEngine::select`]), and brings its own VAD. By
//! default it runs as a live session, which gives text while the audio arrives.
//! Its whole-recording API can drop words at the edges of a clip, so it is only
//! ever used with silence added at both ends ([`TinyAsrDecode::Padded`]).
//!
//! Omnilingual ASR fills in for languages TinyASR has no pack for (Somali, on
//! a person's own computer only). It has no live text, is cut into short pieces
//! at pauses ([`cut_at_silence`]) and is freed when idle, for its memory.
//!
//! All audio here is 16 kHz mono f32; callers resample first
//! (`audio::resample_to_16k` / `audio::StreamResampler`).
//!
//! Recognisers are loaded once and shared. Every VAD instance is per request
//! (or per stream), so concurrent requests never share VAD state. Recogniser
//! inference is serialised through [`crate::models::inference_lock`] so the
//! service never runs more than `ALLTERNIT_VOICE_THREADS` (default 2)
//! inference threads at once.

use sherpa_onnx::{
    OfflineModelConfig, OfflineMoonshineModelConfig, OfflineOmnilingualAsrCtcModelConfig,
    OfflineRecognizer, OfflineRecognizerConfig, OfflineTransducerModelConfig, SileroVadModelConfig,
    VadModelConfig, VoiceActivityDetector,
};
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex, Weak};
use std::time::{Duration, Instant};
use tinyasr::{Event, Word};
use tracing::{info, warn};

use crate::models::{
    find_file, inference_lock, inference_threads, omnilingual_dir, omnilingual_pack_name,
    tinyasr_pack_name, PackManager, MOONSHINE_DIR, MOONSHINE_PACK, PARAKEET_DIR, TINYASR_BASE_PACK,
    TINYASR_LID_PACK, VAD_FILE,
};
use crate::speech::TinyAsrPack;

pub const SAMPLE_RATE: i32 = 16_000;

/// Language used when a request names none.
pub const DEFAULT_LANGUAGE: &str = "en";

/// Asks for the spoken language to be detected (whole recordings only).
pub fn is_auto(language: &str) -> bool {
    language.trim().eq_ignore_ascii_case("auto")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SttModel {
    /// Moonshine tiny EN.
    Moonshine,
    /// Parakeet TDT 0.6B v3 int8 (accurate pack).
    Parakeet,
    /// TinyASR, in one language.
    TinyAsr(TinyAsrLanguage),
    /// Omnilingual ASR 300M, for this language of the catalog. Chosen only by
    /// [`SttEngine::select`], never by name.
    Omnilingual(&'static str),
}

/// One language TinyASR recognises: the pack that has it and the model's own
/// code for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TinyAsrLanguage {
    pack: &'static str,
    code: &'static str,
}

impl TinyAsrLanguage {
    /// The catalog's pack for a language tag; `None` when no pack covers it.
    fn resolve(tag: &str) -> Option<Self> {
        let (pack, code) = crate::speech::catalog().local_stt.tinyasr.resolve(tag)?;
        Self::new(pack, code)
    }

    fn new(pack: &TinyAsrPack, code: &'static str) -> Option<Self> {
        let pack = tinyasr_pack_name(&pack.id)?;
        Some(Self { pack, code })
    }

    /// A detected language among `installed` packs: the catalog's pack for it
    /// when installed, else another one that lists it (English is in several).
    fn among(tag: &str, installed: &[&'static TinyAsrPack]) -> Option<Self> {
        let has = |name: &str| {
            let mut names = installed.iter().filter_map(|p| tinyasr_pack_name(&p.id));
            names.any(|n| n == name)
        };
        if let Some(language) = Self::resolve(tag).filter(|l| has(l.pack)) {
            return Some(language);
        }
        let base = |code: &str| {
            let base = code.split(['-', '_']).next();
            base.unwrap_or_default().to_lowercase()
        };
        let find = |same: &dyn Fn(&str) -> bool| {
            installed.iter().copied().find_map(|p| {
                let code = p.languages.iter().find(|l| same(l))?;
                Self::new(p, code)
            })
        };
        find(&|l| l.eq_ignore_ascii_case(tag)).or_else(|| {
            let plain = !tag.contains(['-', '_']);
            find(&|l| plain && base(l) == tag.to_lowercase())
        })
    }
}

/// Why a request cannot be transcribed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SttError {
    #[error("unknown STT model '{0}' (expected 'tinyasr', 'moonshine' or 'parakeet')")]
    UnknownModel(String),
    /// No TinyASR pack covers the language. Never answered with another one.
    #[error("Speech recognition for \"{language}\" is not available on this device.")]
    LanguageUnavailable {
        /// As the client sent it.
        language: String,
        /// The managed provider that covers it, to offer (not to fall back to).
        managed_route: Option<&'static str>,
    },
    #[error("The spoken language could not be determined. Choose a language and try again.")]
    LanguageUnknown,
    #[error("{0}")]
    Engine(String),
}

impl SttError {
    /// The stable wire code of a language error.
    pub fn language_code(&self) -> Option<&'static str> {
        let codes = &crate::speech::catalog().local_stt.errors;
        match self {
            SttError::LanguageUnavailable { .. } => Some(&codes.language_unavailable),
            SttError::LanguageUnknown => Some(&codes.language_unknown),
            SttError::UnknownModel(_) | SttError::Engine(_) => None,
        }
    }
}

fn managed_route(tag: &str) -> Option<&'static str> {
    let tag = tag.trim().to_lowercase();
    let base = tag.split(['-', '_']).next().unwrap_or_default();
    crate::speech::default_managed_provider(&tag)
        .or_else(|| crate::speech::default_managed_provider(base))
        .map(|p| p.as_str())
}

/// Requests for the default recogniser, whichever model that is.
fn is_light(model: &str) -> bool {
    matches!(model, "" | "default" | "light" | "small")
}

impl SttModel {
    /// [`for_language`](Self::for_language) in English.
    pub fn parse(s: Option<&str>) -> Result<Self, String> {
        Self::for_language(s, DEFAULT_LANGUAGE).map_err(|e| e.to_string())
    }

    /// Parse a request `model` value. Accepts model names, pack names and the
    /// ids listed by `GET /v1/stt/models`. `language` picks TinyASR's
    /// recogniser; `auto` is `LanguageUnknown` (see
    /// [`SttEngine::detect_language`]). The other models ignore it.
    pub fn for_language(model: Option<&str>, language: &str) -> Result<Self, SttError> {
        let model = model.map(str::trim).unwrap_or("");
        let id = if is_light(model) {
            crate::speech::local_stt_model("light").unwrap_or(model)
        } else {
            model
        };
        match id {
            "moonshine" | "moonshine-tiny-en" => Ok(SttModel::Moonshine),
            "accurate" | "parakeet" | "parakeet-tdt-0.6b-v3-int8" => Ok(SttModel::Parakeet),
            "tinyasr" if is_auto(language) => Err(SttError::LanguageUnknown),
            "tinyasr" => TinyAsrLanguage::resolve(language)
                .map(SttModel::TinyAsr)
                .ok_or_else(|| SttError::LanguageUnavailable {
                    language: language.to_string(),
                    managed_route: managed_route(language),
                }),
            other => Err(SttError::UnknownModel(other.to_string())),
        }
    }

    /// Omnilingual for a language tag, if the catalog lists it there.
    pub fn omnilingual(language: &str) -> Option<Self> {
        let omni = &crate::speech::catalog().local_stt.omnilingual;
        omni.resolve(language).map(SttModel::Omnilingual)
    }

    pub fn id(&self) -> &'static str {
        match self {
            SttModel::Moonshine => "moonshine-tiny-en",
            SttModel::Parakeet => "parakeet-tdt-0.6b-v3-int8",
            SttModel::TinyAsr(_) => "tinyasr",
            SttModel::Omnilingual(_) => omnilingual_pack_name(),
        }
    }

    /// The language this model was chosen for (TinyASR and Omnilingual).
    pub fn language(&self) -> Option<&'static str> {
        match self {
            SttModel::TinyAsr(l) => Some(l.code),
            SttModel::Omnilingual(code) => Some(code),
            SttModel::Moonshine | SttModel::Parakeet => None,
        }
    }
}

/// How TinyASR turns audio into text.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TinyAsrDecode {
    /// A live session: text as the audio arrives.
    #[default]
    Live,
    /// The whole-recording pass over each utterance, with silence at both ends.
    Padded,
}

/// A transcribed speech segment. Times are seconds from the start of the
/// audio (or of the stream).
#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    pub start: f32,
    pub end: f32,
    pub text: String,
}

/// Event from a streaming session.
#[derive(Debug, Clone, PartialEq)]
pub enum SttEvent {
    /// Interim transcript of the speech in progress (replaces the previous
    /// partial).
    Partial(String),
    /// A finished speech segment.
    Final(Segment),
    /// The recogniser stopped; nothing more will come.
    Failed(String),
}

/// VAD tuning. 0.3 s of silence ends a segment: short enough to keep
/// finalisation inside the latency budget, long enough not to split words.
const VAD_THRESHOLD: f32 = 0.5;
const VAD_MIN_SILENCE: f32 = 0.3;
const VAD_MIN_SPEECH: f32 = 0.25;
const VAD_MAX_SPEECH: f32 = 20.0;
const VAD_WINDOW: i32 = 512;
/// Largest chunk to pass to `VoiceActivityDetector::accept_waveform`.
pub const VAD_WINDOW_SAMPLES: usize = VAD_WINDOW as usize;
/// Audio added before the VAD's reported onset so soft word starts are not
/// clipped. Never reaches back past the previous segment's end.
const PRE_ROLL: usize = 16_000 * 3 / 10;

/// Silero VAD tuning. `Default` is what the HTTP routes use.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VadConfig {
    /// Speech probability threshold (0..1).
    pub threshold: f32,
    /// Seconds of silence that end a segment.
    pub min_silence: f32,
    /// Shortest speech (seconds) that counts as a segment.
    pub min_speech: f32,
    /// Longest segment (seconds) before the VAD forces a split.
    pub max_speech: f32,
}

impl Default for VadConfig {
    fn default() -> Self {
        Self {
            threshold: VAD_THRESHOLD,
            min_silence: VAD_MIN_SILENCE,
            min_speech: VAD_MIN_SPEECH,
            max_speech: VAD_MAX_SPEECH,
        }
    }
}

pub struct SttEngine {
    packs: Arc<PackManager>,
    threads: i32,
    decode: TinyAsrDecode,
    moonshine: Mutex<Option<Arc<OfflineRecognizer>>>,
    parakeet: Mutex<Option<Arc<OfflineRecognizer>>>,
    /// The last pack used (~100 MB loaded). Sessions keep their own reference.
    tinyasr: Mutex<Option<Arc<TinyAsr>>>,
    /// 735 MB loaded, so it goes once idle and never stays next to TinyASR.
    omnilingual: IdleSlot<OfflineRecognizer>,
}

impl SttEngine {
    pub fn new(packs: Arc<PackManager>) -> Self {
        Self {
            packs,
            threads: inference_threads(),
            decode: TinyAsrDecode::default(),
            moonshine: Mutex::new(None),
            parakeet: Mutex::new(None),
            tinyasr: Mutex::new(None),
            omnilingual: IdleSlot::default(),
        }
    }

    /// Choose how TinyASR decodes (the bench measures both).
    pub fn with_tinyasr_decode(mut self, decode: TinyAsrDecode) -> Self {
        self.decode = decode;
        self
    }

    pub fn num_threads(&self) -> i32 {
        self.threads
    }

    /// The model for a request on this machine. Like
    /// [`SttModel::for_language`], except that English stays on an installed
    /// Moonshine until its TinyASR pack is here; that download is started.
    /// A language only Omnilingual has is unavailable until someone asks this
    /// service for that pack (`POST /v1/models/<pack>`).
    pub fn select(&self, model: Option<&str>, language: &str) -> Result<SttModel, SttError> {
        let chosen = self.choose(model, language)?;
        if chosen == SttModel::Moonshine {
            self.start_upgrade();
        }
        Ok(chosen)
    }

    fn choose(&self, model: Option<&str>, language: &str) -> Result<SttModel, SttError> {
        let light = is_light(model.map(str::trim).unwrap_or(""));
        if !light {
            return SttModel::for_language(model, language);
        }
        if !self.packs.light_is_tinyasr() {
            return Ok(SttModel::Moonshine);
        }
        let chosen = match SttModel::for_language(Some("tinyasr"), language) {
            Err(e @ SttError::LanguageUnavailable { .. }) => {
                let omnilingual = SttModel::omnilingual(language);
                return omnilingual
                    .filter(|_| self.packs.omnilingual_chosen())
                    .ok_or(e);
            }
            chosen => chosen?,
        };
        let waiting =
            |l: TinyAsrLanguage| self.moonshine_covers(l) && !self.packs.is_installed(l.pack);
        match chosen {
            SttModel::TinyAsr(l) if waiting(l) => Ok(SttModel::Moonshine),
            _ => Ok(chosen),
        }
    }

    /// An installed Moonshine can stand in: TinyASR is replacing it, and the
    /// language is the only one Moonshine knows.
    fn moonshine_covers(&self, language: TinyAsrLanguage) -> bool {
        language.code == "en" && self.packs.light_is_tinyasr() && self.packs.moonshine_installed()
    }

    /// Fetch the English TinyASR pack for a machine still on Moonshine.
    pub fn start_upgrade(&self) {
        if self.packs.light_is_tinyasr() && self.packs.moonshine_installed() {
            if let Some(pack) = PackManager::tinyasr_english_pack() {
                self.packs.download_in_background(pack);
            }
        }
    }

    /// The pack a request with `model` downloads first.
    pub fn pack(&self, model: SttModel) -> &'static str {
        match model {
            SttModel::Moonshine if self.packs.light_is_tinyasr() => MOONSHINE_PACK,
            SttModel::Moonshine => "small",
            SttModel::Parakeet => "accurate",
            SttModel::TinyAsr(l) => l.pack,
            SttModel::Omnilingual(_) => omnilingual_pack_name(),
        }
    }

    /// True when the recogniser for `model` is loaded.
    pub fn is_ready(&self, model: SttModel) -> bool {
        let loaded = |slot: &Mutex<Option<Arc<OfflineRecognizer>>>| {
            slot.lock().map(|g| g.is_some()).unwrap_or(false)
        };
        match model {
            SttModel::Moonshine => loaded(&self.moonshine),
            SttModel::Parakeet => loaded(&self.parakeet),
            SttModel::TinyAsr(l) => {
                let slot = self.tinyasr.lock();
                slot.is_ok_and(|g| g.as_ref().is_some_and(|m| m.pack == l.pack))
            }
            SttModel::Omnilingual(_) => self.omnilingual.is_loaded(),
        }
    }

    /// True when the default recogniser is loaded (in English).
    pub fn light_ready(&self) -> bool {
        self.choose(None, DEFAULT_LANGUAGE)
            .is_ok_and(|m| self.is_ready(m))
    }

    /// Download (first use) and load what `model` needs.
    /// Blocking: call from `spawn_blocking` or a plain thread inside a tokio
    /// runtime.
    pub fn prepare(&self, model: SttModel) -> Result<(), String> {
        // A live TinyASR session has its own VAD.
        if !matches!(self.recognizer(model)?, Recognizer::Live(..)) {
            self.vad_model_path()?;
        }
        Ok(())
    }

    /// Let go of a pack that is about to be deleted. Sessions in progress keep
    /// their own reference.
    pub fn unload(&self, pack: &str) {
        if pack == omnilingual_pack_name() {
            self.omnilingual.clear();
        } else if let Ok(mut slot) = self.tinyasr.try_lock() {
            if slot.as_ref().is_some_and(|m| m.pack == pack) {
                *slot = None;
            }
        }
    }

    fn vad_model_path(&self) -> Result<PathBuf, String> {
        let dir = self.packs.ensure_blocking("small")?;
        let path = dir.join(VAD_FILE);
        if path.is_file() {
            Ok(path)
        } else {
            Err(format!("{VAD_FILE} missing in {}", dir.display()))
        }
    }

    fn recognizer(&self, model: SttModel) -> Result<Recognizer, String> {
        let language = match model {
            SttModel::Moonshine | SttModel::Parakeet => return self.sherpa(model),
            SttModel::Omnilingual(_) => return self.omnilingual().map(Recognizer::Omnilingual),
            SttModel::TinyAsr(language) => language,
        };
        match self.tinyasr(language) {
            Ok(m) => Ok(match self.decode {
                TinyAsrDecode::Live => Recognizer::Live(m, language.code),
                TinyAsrDecode::Padded => Recognizer::Padded(m, language.code),
            }),
            // Never leave an upgrading machine without a recogniser.
            Err(e) if self.moonshine_covers(language) => {
                warn!("TinyASR not usable ({e}); staying on Moonshine");
                self.sherpa(SttModel::Moonshine)
            }
            Err(e) => Err(e),
        }
    }

    fn sherpa(&self, model: SttModel) -> Result<Recognizer, String> {
        let slot = match model {
            SttModel::Parakeet => &self.parakeet,
            _ => &self.moonshine,
        };
        let mut slot = slot
            .lock()
            .map_err(|e| format!("STT engine lock poisoned: {e}"))?;
        if let Some(rec) = slot.as_ref() {
            return Ok(Recognizer::Sherpa(rec.clone(), model));
        }
        let dir = self.packs.ensure_blocking(self.pack(model))?;
        let rec = match model {
            SttModel::Parakeet => build_parakeet(&dir.join(PARAKEET_DIR), self.threads)?,
            _ => build_moonshine(&dir.join(MOONSHINE_DIR), self.threads)?,
        };
        info!("STT ready: {} ({} threads)", model.id(), self.threads);
        let rec = Arc::new(rec);
        *slot = Some(rec.clone());
        Ok(Recognizer::Sherpa(rec, model))
    }

    /// Omnilingual, in place of TinyASR. Never waits for the download, which
    /// is large, and never answers with another recogniser.
    fn omnilingual(&self) -> Result<Arc<Idle<OfflineRecognizer>>, String> {
        let dir = self.packs.installed_or_start(omnilingual_pack_name())?;
        // Sessions in progress keep their own reference. `try_lock`: if TinyASR
        // is being loaded right now, someone else needs it.
        if let Ok(mut slot) = self.tinyasr.try_lock() {
            *slot = None;
        }
        self.omnilingual.get(OMNILINGUAL_IDLE, || {
            let rec = build_omnilingual(&dir.join(omnilingual_dir()), self.threads)?;
            info!("STT ready: omnilingual ({} threads)", self.threads);
            Ok(rec)
        })
    }

    fn tinyasr(&self, language: TinyAsrLanguage) -> Result<Arc<TinyAsr>, String> {
        let dir = self.packs.ensure_blocking(language.pack)?;
        self.omnilingual.clear();
        let loaded = {
            let mut slot = self
                .tinyasr
                .lock()
                .map_err(|e| format!("STT engine lock poisoned: {e}"))?;
            match slot.as_ref().filter(|m| m.pack == language.pack) {
                Some(m) => m.clone(),
                None => {
                    *slot = None; // free the last pack before loading this one
                    let vad = self.packs.pack_dir(TINYASR_BASE_PACK).join(VAD_FILE);
                    let m = Arc::new(TinyAsr::load(language.pack, &dir, &vad, self.threads)?);
                    info!("STT ready: {} ({} threads)", language.pack, self.threads);
                    slot.insert(m).clone()
                }
            }
        };
        if !loaded.models.langs().contains(&language.code) {
            return Err(format!("{} has no '{}'", language.pack, language.code));
        }
        // It loads, so English no longer needs Moonshine.
        if language.code == "en" && self.packs.remove_replaced_moonshine() {
            if let Ok(mut slot) = self.moonshine.lock() {
                *slot = None;
            }
        }
        Ok(loaded)
    }

    /// Which installed TinyASR language a recording is in. `LanguageUnknown`
    /// when none of them clearly is. Downloads the detector on first use.
    /// Blocking.
    pub fn detect_language(&self, samples: &[f32]) -> Result<SttModel, SttError> {
        let installed = self.packs.installed_tinyasr();
        if installed.is_empty() {
            return Err(SttError::LanguageUnknown);
        }
        let detector = &crate::speech::catalog().local_stt.tinyasr.tinylid;
        let dir = self
            .packs
            .ensure_blocking(TINYASR_LID_PACK)
            .map_err(SttError::Engine)?;
        let load = || -> Result<tinyasr::lid::Model, String> {
            let vad = self.packs.pack_dir(TINYASR_BASE_PACK).join(VAD_FILE);
            let vad = std::fs::read(&vad).map_err(|e| format!("read {}: {e}", vad.display()))?;
            let mut lid = tinyasr::lid::Model::from_file(dir.join(&detector.model.file))?;
            lid.set_vad(&vad)?;
            lid.set_threads(self.threads as usize);
            Ok(lid)
        };
        let lid = load().map_err(SttError::Engine)?;

        let _guard = inference_lock();
        // It hears 30 s of speech; a minute of recording has that.
        let heard = clean(&samples[..samples.len().min(60 * SAMPLE_RATE as usize)]);
        let speech = lid.speech(&heard).unwrap_or_default();
        if speech.is_empty() {
            return Err(SttError::LanguageUnknown);
        }
        let probs = lid.predict_parallel(&speech, tinyasr::lid::Mode::Fast);
        let codes: Vec<&str> = installed
            .iter()
            .flat_map(|p| p.languages.iter().map(String::as_str))
            .collect();
        let among = lid.restrict(&probs, &codes);
        let (overall, among) = (lid.top(&probs, 1), lid.top(&among, 1));
        overall
            .first()
            .zip(among.first())
            .and_then(|(&(overall, _), &best)| {
                detected(overall, best, detector.min_probability, &installed)
            })
            .map(SttModel::TinyAsr)
            .ok_or(SttError::LanguageUnknown)
    }

    /// A fresh Silero VAD with the default tuning.
    pub fn new_vad(&self) -> Result<VoiceActivityDetector, String> {
        self.new_vad_with(VadConfig::default())
    }

    /// A fresh Silero VAD (1 thread; the model is ~2 MB and loads in ms).
    /// Downloads the small pack on first use. Feed it at most
    /// [`VAD_WINDOW_SAMPLES`] samples per `accept_waveform` call: sherpa-onnx
    /// dates a segment's start from the end of the chunk in which speech was
    /// confirmed.
    pub fn new_vad_with(&self, cfg: VadConfig) -> Result<VoiceActivityDetector, String> {
        let model = self.vad_model_path()?;
        let config = VadModelConfig {
            silero_vad: SileroVadModelConfig {
                model: Some(model.display().to_string()),
                threshold: cfg.threshold,
                min_silence_duration: cfg.min_silence,
                min_speech_duration: cfg.min_speech,
                max_speech_duration: cfg.max_speech,
                window_size: VAD_WINDOW,
            },
            sample_rate: SAMPLE_RATE,
            num_threads: 1,
            provider: Some("cpu".to_string()),
            debug: false,
            ..Default::default()
        };
        VoiceActivityDetector::create(&config, 60.0)
            .ok_or_else(|| "failed to create Silero VAD".to_string())
    }

    /// Transcribe one speech segment (no VAD). Blocking.
    pub fn decode(&self, model: SttModel, samples: &[f32]) -> Result<String, String> {
        Ok(self.recognizer(model)?.decode(samples))
    }

    /// Same as [`decode`](Self::decode), argument order of the old API.
    pub fn transcribe_segment(&self, samples: &[f32], model: SttModel) -> Result<String, String> {
        self.decode(model, samples)
    }

    /// A VAD-less streaming entry for callers that run their own VAD/turn
    /// detection: feed the samples of one utterance, ask for partials, then
    /// `finish()` for the final text. Blocking (loads the model on first use).
    pub fn segment_stream(&self, model: SttModel) -> Result<SegmentStream, String> {
        Ok(SegmentStream {
            rec: self.recognizer(model)?,
            samples: Vec::new(),
        })
    }

    /// Like [`segment_stream`](Self::segment_stream), for a recogniser that
    /// gives text as it listens instead of re-decoding: `None` if `model` is
    /// not one. Blocking (loads the model on first use).
    pub fn live_stream(&self, model: SttModel) -> Result<Option<LiveStream>, String> {
        Ok(match self.recognizer(model)? {
            Recognizer::Live(m, lang) => Some(LiveStream::new(m, lang)),
            Recognizer::Sherpa(..) | Recognizer::Padded(..) | Recognizer::Omnilingual(_) => None,
        })
    }

    /// Transcribe a recording as timed segments: TinyASR cuts it itself,
    /// Omnilingual gets all of it in short pieces, the others decode each VAD
    /// segment. Blocking.
    pub fn transcribe(&self, samples: &[f32], model: SttModel) -> Result<Vec<Segment>, String> {
        let rec = self.recognizer(model)?;
        match &rec {
            Recognizer::Live(m, lang) => return Ok(segments(m.live(lang, samples)?)),
            Recognizer::Padded(m, lang) => return Ok(segments(m.padded(lang, samples)?)),
            Recognizer::Omnilingual(m) => return Ok(m.segments(samples)),
            Recognizer::Sherpa(..) => {}
        }
        let vad = self.new_vad()?;
        let mut out = Vec::new();
        let mut prev_end = 0usize;
        // Feed one VAD window at a time: sherpa-onnx dates a segment's start
        // from the end of the chunk in which speech was confirmed, so big
        // chunks make onsets late by up to a chunk (1 s chunks cost the
        // first word of most utterances).
        for chunk in samples.chunks(VAD_WINDOW as usize) {
            vad.accept_waveform(chunk);
            drain_finals(&vad, &rec, samples, &mut prev_end, &mut out);
        }
        vad.flush();
        drain_finals(&vad, &rec, samples, &mut prev_end, &mut out);
        Ok(out)
    }

    /// Start a streaming session. Several sessions can run at once; each has
    /// its own VAD. Blocking (may download/load models on first use).
    pub fn stream(self: &Arc<Self>, model: SttModel) -> Result<SttStream, String> {
        let rec = match self.recognizer(model)? {
            Recognizer::Live(m, lang) => {
                let stream = LiveStream::new(m, lang);
                return Ok(SttStream(StreamKind::Live { stream, fed: 0 }));
            }
            rec => rec,
        };
        let vad = self.new_vad()?;
        Ok(SttStream(StreamKind::Vad(VadStream {
            rec,
            vad,
            history: Vec::new(),
            history_start: 0,
            fed: 0,
            in_speech: false,
            speech_start: 0,
            prev_end: 0,
            last_partial_at: 0,
            last_partial: String::new(),
            partial_cost_samples: 0,
        })))
    }
}

/// A loaded recogniser, with everything a decode needs to know.
#[derive(Clone)]
enum Recognizer {
    Sherpa(Arc<OfflineRecognizer>, SttModel),
    /// TinyASR as a live session, in this language.
    Live(Arc<TinyAsr>, &'static str),
    /// TinyASR's whole-recording pass with silence around the audio.
    Padded(Arc<TinyAsr>, &'static str),
    Omnilingual(Arc<Idle<OfflineRecognizer>>),
}

impl Recognizer {
    /// Whether decoding speech in progress again and again is affordable.
    fn has_partials(&self) -> bool {
        !matches!(self, Recognizer::Omnilingual(_))
    }

    /// One speech segment to text. Blocking.
    fn decode(&self, samples: &[f32]) -> String {
        let words = match self {
            Recognizer::Sherpa(rec, model) => return decode_with(rec, *model, samples),
            Recognizer::Omnilingual(m) => {
                let texts = m.segments(samples).into_iter().map(|s| s.text);
                return texts.collect::<Vec<_>>().join(" ");
            }
            Recognizer::Live(m, lang) => m.live(lang, samples),
            Recognizer::Padded(m, lang) => m.padded(lang, samples),
        };
        let words = words.unwrap_or_else(|e| {
            warn!("{e}");
            Vec::new()
        });
        join_words(words.iter().flatten())
    }
}

/// One loaded TinyASR language pack.
struct TinyAsr {
    pack: &'static str,
    models: tinyasr::Models,
}

/// Silence added at each end of a whole-recording decode (0.5 s). Without it
/// the pass dropped an 11-word phrase of one bench clip, with no error.
const TINYASR_PAD: usize = SAMPLE_RATE as usize / 2;
/// Audio given to a live session at a time when it is all there already.
const TINYASR_CHUNK: usize = SAMPLE_RATE as usize / 10;

/// Shorter recordings (0.1 s) hold no word; they are not decoded at all.
const TINYASR_MIN: usize = SAMPLE_RATE as usize / 10;

/// Audio the recogniser can be trusted with: finite samples in -1..1. Release
/// builds abort on panic, so nothing unchecked goes in.
fn clean(samples: &[f32]) -> Cow<'_, [f32]> {
    if samples.iter().all(|x| (-1.0..=1.0).contains(x)) {
        return Cow::Borrowed(samples);
    }
    let fix = |x: &f32| {
        if x.is_finite() {
            x.clamp(-1.0, 1.0)
        } else {
            0.0
        }
    };
    Cow::Owned(samples.iter().map(fix).collect())
}

impl TinyAsr {
    fn load(pack: &'static str, dir: &Path, vad: &Path, threads: i32) -> Result<Self, String> {
        let asr = find_file(dir, &[".tzf"])
            .ok_or_else(|| format!("TinyASR model missing in {}", dir.display()))?;
        let mut models =
            tinyasr::Models::load_file(&asr, vad).map_err(|e| format!("load {pack}: {e}"))?;
        models.set_threads(threads.max(1) as usize);
        Ok(Self { pack, models })
    }

    /// Words of `samples` through a live session, one entry per sentence.
    fn live(&self, lang: &str, samples: &[f32]) -> Result<Vec<Vec<Word>>, String> {
        if samples.len() < TINYASR_MIN {
            return Ok(Vec::new());
        }
        let samples = clean(samples);
        let mut session = tinyasr::Session::new(&self.models, lang, Default::default())
            .map_err(|e| format!("TinyASR session: {e}"))?;
        let mut events = Vec::new();
        for chunk in samples.chunks(TINYASR_CHUNK) {
            let _guard = inference_lock(); // per chunk, so TTS can interleave
            events.extend(session.push(chunk));
        }
        let _guard = inference_lock();
        events.extend(session.finish());
        let mut text = LiveText::default();
        text.apply(events);
        Ok(text.committed)
    }

    /// Words of `samples` through the padded whole-recording pass.
    fn padded(&self, lang: &str, samples: &[f32]) -> Result<Vec<Vec<Word>>, String> {
        if samples.len() < TINYASR_MIN {
            return Ok(Vec::new());
        }
        let samples = clean(samples);
        let _guard = inference_lock();
        let beam = tinyasr::DEFAULT_BEAM;
        let mut pass = tinyasr::Transcription::new(&self.models, lang, beam)
            .map_err(|e| format!("TinyASR transcription: {e}"))?;
        let silence = [0.0; TINYASR_PAD];
        for part in [&silence[..], &samples[..], &silence[..]] {
            pass.push(part);
        }
        pass.finish();
        let pad = TINYASR_PAD as f32 / SAMPLE_RATE as f32;
        let end = samples.len() as f32 / SAMPLE_RATE as f32;
        let shifted = pass.map(|mut words| {
            for w in &mut words {
                w.start = (w.start - pad).clamp(0.0, end);
                w.end = (w.end - pad).clamp(0.0, end);
            }
            words
        });
        Ok(shifted.collect())
    }
}

/// Words as written: a space between them unless the script has none.
fn join_words<'a>(words: impl Iterator<Item = &'a Word>) -> String {
    let mut text = String::new();
    for w in words {
        if !text.is_empty() && !w.join {
            text.push(' ');
        }
        text.push_str(&w.text);
    }
    text.trim().to_string()
}

fn segment(words: &[Word]) -> Option<Segment> {
    let (first, last) = (words.first()?, words.last()?);
    let text = join_words(words.iter());
    (!text.is_empty()).then_some(Segment {
        start: first.start,
        end: last.end,
        text,
    })
}

fn segments(sentences: Vec<Vec<Word>>) -> Vec<Segment> {
    sentences.iter().filter_map(|w| segment(w)).collect()
}

/// The language to recognise, from the detector's likeliest language of all
/// (`overall`) and the likeliest installed one with its probability (`best`).
/// The second counts speech in a close language that is not installed, so the
/// first must be installed too: nothing is transcribed as another language.
fn detected(
    overall: &str,
    best: (&str, f32),
    min_probability: f32,
    installed: &[&'static TinyAsrPack],
) -> Option<TinyAsrLanguage> {
    let (language, p) = best;
    if p.is_nan() || p < min_probability {
        return None;
    }
    TinyAsrLanguage::among(overall, installed)?;
    TinyAsrLanguage::among(language, installed)
}

/// What a live session has said so far.
#[derive(Default)]
struct LiveText {
    /// Final sentences.
    committed: Vec<Vec<Word>>,
    /// The words after them, still changing.
    partial: Vec<Word>,
}

impl LiveText {
    fn apply(&mut self, events: Vec<Event>) {
        for event in events {
            match event {
                Event::Commit(words) => {
                    self.committed.push(words);
                    self.partial.clear();
                }
                Event::Replace(words) => self.committed = vec![words],
                Event::Partial { open, tail } => {
                    self.partial = open;
                    self.partial.extend(tail);
                }
                Event::Eou { .. } => {}
            }
        }
    }

    fn text(&self) -> String {
        join_words(self.committed.iter().flatten().chain(&self.partial))
    }
}

enum LiveCommand {
    Push(Vec<f32>),
    Finish,
}

/// A TinyASR live session on its own thread. `tinyasr::Session` borrows the
/// loaded models and is not `Send`, and our streams are moved between threads,
/// so the session stays on a thread that owns a reference to the models. The
/// thread ends with the utterance or when this handle is dropped.
struct LiveSession {
    commands: mpsc::Sender<LiveCommand>,
    events: mpsc::Receiver<Vec<Event>>,
}

impl LiveSession {
    fn spawn(model: Arc<TinyAsr>, lang: &'static str) -> Result<Self, String> {
        let (commands, command_rx) = mpsc::channel();
        let (event_tx, events) = mpsc::channel();
        std::thread::Builder::new()
            .name("voice-tinyasr".into())
            .spawn(move || live_thread(&model, lang, command_rx, event_tx))
            .map_err(|e| format!("spawn TinyASR thread: {e}"))?;
        Ok(Self { commands, events })
    }

    /// Run one command and wait for what it changed.
    fn run(&self, command: LiveCommand) -> Result<Vec<Event>, String> {
        let stopped = || "TinyASR session stopped".to_string();
        self.commands.send(command).map_err(|_| stopped())?;
        self.events.recv().map_err(|_| stopped())
    }
}

fn live_thread(
    model: &TinyAsr,
    lang: &str,
    commands: mpsc::Receiver<LiveCommand>,
    events: mpsc::Sender<Vec<Event>>,
) {
    let mut session = match tinyasr::Session::new(&model.models, lang, Default::default()) {
        Ok(s) => s,
        Err(e) => return warn!("TinyASR session: {e}"),
    };
    while let Ok(command) = commands.recv() {
        let finished = matches!(command, LiveCommand::Finish);
        let changed = {
            let _guard = inference_lock();
            match command {
                LiveCommand::Push(samples) => session.push(&samples),
                LiveCommand::Finish => session.finish(),
            }
        };
        if events.send(changed).is_err() || finished {
            return;
        }
    }
}

/// Live recognition of one utterance at a time (see
/// [`SttEngine::live_stream`]). Blocking calls; can move between threads.
pub struct LiveStream {
    model: Arc<TinyAsr>,
    lang: &'static str,
    /// The utterance in progress; started by its first audio.
    session: Option<LiveSession>,
    /// The session stopped: ignore audio until the next utterance.
    failed: bool,
    text: LiveText,
    last: String,
}

impl LiveStream {
    fn new(model: Arc<TinyAsr>, lang: &'static str) -> Self {
        Self {
            model,
            lang,
            session: None,
            failed: false,
            text: LiveText::default(),
            last: String::new(),
        }
    }

    /// Feed 16 kHz mono audio. The whole text so far, when it changed.
    pub fn feed(&mut self, samples: &[f32]) -> Result<Option<String>, String> {
        let events = self.push(samples)?;
        if events.is_empty() {
            return Ok(None);
        }
        self.text.apply(events);
        let text = self.text.text();
        if text == self.last {
            return Ok(None);
        }
        self.last.clone_from(&text);
        Ok(Some(text))
    }

    /// The utterance is over: its final text.
    pub fn finish(&mut self) -> Result<String, String> {
        let events = self.end()?;
        self.text.apply(events);
        let text = self.text.text();
        self.reset();
        Ok(text)
    }

    /// Drop the utterance and get ready for the next.
    pub fn reset(&mut self) {
        self.session = None;
        self.failed = false;
        self.text = LiveText::default();
        self.last.clear();
    }

    fn push(&mut self, samples: &[f32]) -> Result<Vec<Event>, String> {
        if self.failed || samples.is_empty() {
            return Ok(Vec::new());
        }
        let command = LiveCommand::Push(clean(samples).into_owned());
        let result = match &self.session {
            Some(s) => s.run(command),
            None => LiveSession::spawn(self.model.clone(), self.lang).and_then(|s| {
                let events = s.run(command);
                self.session = Some(s);
                events
            }),
        };
        self.failed = result.is_err();
        result
    }

    fn end(&mut self) -> Result<Vec<Event>, String> {
        match self.session.take() {
            Some(s) if !self.failed => s.run(LiveCommand::Finish),
            _ => Ok(Vec::new()),
        }
    }
}

/// A model that is dropped once nothing has used it for a while.
struct Idle<T> {
    value: T,
    used: Mutex<Instant>,
}

impl<T> Idle<T> {
    fn touch(&self) {
        *self.used.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
    }

    fn idle_for(&self) -> Duration {
        let used = self.used.lock().unwrap_or_else(|e| e.into_inner());
        used.elapsed()
    }
}

/// Holds one [`Idle`] model and frees it.
struct IdleSlot<T>(Arc<Mutex<Option<Arc<Idle<T>>>>>);

impl<T> Default for IdleSlot<T> {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(None)))
    }
}

impl<T: Send + Sync + 'static> IdleSlot<T> {
    /// The model, loaded if needed. It is freed `after` its last use, and not
    /// while a caller still holds it.
    fn get(
        &self,
        after: Duration,
        load: impl FnOnce() -> Result<T, String>,
    ) -> Result<Arc<Idle<T>>, String> {
        let mut slot = self
            .0
            .lock()
            .map_err(|e| format!("STT engine lock poisoned: {e}"))?;
        if let Some(model) = slot.as_ref() {
            model.touch();
            return Ok(model.clone());
        }
        let model = Arc::new(Idle {
            value: load()?,
            used: Mutex::new(Instant::now()),
        });
        *slot = Some(model.clone());
        let (slot, item) = (Arc::downgrade(&self.0), Arc::downgrade(&model));
        let watch = move || {
            while Self::keep(&slot, &item, after) {
                std::thread::sleep(after / 4);
            }
        };
        let thread = std::thread::Builder::new().name("voice-idle".into());
        if let Err(e) = thread.spawn(watch) {
            warn!("idle model will stay loaded: {e}");
        }
        Ok(model)
    }

    /// One look at `item`: frees it when due. False once it has left the slot.
    fn keep(
        slot: &Weak<Mutex<Option<Arc<Idle<T>>>>>,
        item: &Weak<Idle<T>>,
        after: Duration,
    ) -> bool {
        let Some(slot) = slot.upgrade() else {
            return false;
        };
        let Ok(mut slot) = slot.lock() else {
            return false;
        };
        let held = slot.as_ref().filter(|m| Arc::as_ptr(m) == item.as_ptr());
        let Some(model) = held else {
            return false;
        };
        // New references come only from the slot, which is locked here.
        if Arc::strong_count(model) > 1 || model.idle_for() < after {
            return true;
        }
        *slot = None;
        info!("freed an idle speech model");
        false
    }

    fn is_loaded(&self) -> bool {
        self.0.lock().is_ok_and(|slot| slot.is_some())
    }

    /// Drop the model now, unless it is being loaded. Callers that hold it
    /// keep it until they are done.
    fn clear(&self) {
        if let Ok(mut slot) = self.0.try_lock() {
            *slot = None;
        }
    }
}

/// Loading takes under a second, so it need not stay long.
const OMNILINGUAL_IDLE: Duration = Duration::from_secs(120);
/// Longest piece given to Omnilingual. Memory grows with it (979 MB at 10 s,
/// 1057 MB at 20 s), and a long test clip lost its second half in one piece.
const OMNILINGUAL_MAX: usize = SAMPLE_RATE as usize * 10;
const OMNILINGUAL_MIN_SPLIT: usize = SAMPLE_RATE as usize * 5;
/// A cut leaves at least this much, so no word ends up in a sliver.
const OMNILINGUAL_MIN_TAIL: usize = SAMPLE_RATE as usize;
/// Shortest input the recogniser gets. sherpa-onnx before 2.0 ends the whole
/// process on fewer than 400 samples.
const OMNILINGUAL_MIN: usize = SAMPLE_RATE as usize / 10;
/// Below this peak (-60 dBFS) a piece holds no speech.
const OMNILINGUAL_SILENCE: f32 = 0.001;

impl Idle<OfflineRecognizer> {
    /// Text of each piece of `samples` that has any. Blocking.
    fn segments(&self, samples: &[f32]) -> Vec<Segment> {
        let seconds = |n: usize| n as f32 / SAMPLE_RATE as f32;
        let mut out = Vec::new();
        let mut at = 0;
        for piece in cut_at_silence(samples) {
            let start = at;
            at += piece.len();
            let Some(input) = omnilingual_input(piece) else {
                continue;
            };
            let text = decode_one(&self.value, &input);
            self.touch();
            if !text.is_empty() {
                out.push(Segment {
                    start: seconds(start),
                    end: seconds(at),
                    text,
                });
            }
        }
        out
    }
}

/// `samples` as pieces of at most `OMNILINGUAL_MAX`, in order and with nothing
/// left out or repeated. Each cut is in the middle of the quietest 100 ms from
/// 5 s on, so it falls in a pause when there is one.
fn cut_at_silence(samples: &[f32]) -> Vec<&[f32]> {
    const WIN: usize = SAMPLE_RATE as usize / 10;
    let energy = |w: &[f32]| w.iter().map(|x| x * x).sum::<f32>();
    let mut parts = Vec::new();
    let mut rest = samples;
    while rest.len() > OMNILINGUAL_MAX {
        let to = OMNILINGUAL_MAX.min(rest.len() - OMNILINGUAL_MIN_TAIL);
        let windows = (OMNILINGUAL_MIN_SPLIT..=to - WIN).step_by(WIN / 2);
        let quietest = windows
            .min_by(|&a, &b| energy(&rest[a..a + WIN]).total_cmp(&energy(&rest[b..b + WIN])));
        let (head, tail) = rest.split_at(quietest.map_or(to, |at| at + WIN / 2));
        parts.push(head);
        rest = tail;
    }
    if !rest.is_empty() {
        parts.push(rest);
    }
    parts
}

/// What Omnilingual is given for a piece: nothing for silence, and never fewer
/// samples than it survives.
fn omnilingual_input(piece: &[f32]) -> Option<Cow<'_, [f32]>> {
    let mut input = clean(piece);
    if input.iter().all(|x| x.abs() < OMNILINGUAL_SILENCE) {
        return None;
    }
    if input.len() < OMNILINGUAL_MIN {
        input.to_mut().resize(OMNILINGUAL_MIN, 0.0);
    }
    Some(input)
}

/// Longest input Moonshine v2 tiny decodes reliably. Above ~9.3 s its
/// merged decoder fails inside onnxruntime (encoder_attn broadcast error)
/// and sherpa-onnx returns an empty result, so longer segments are split.
const MOONSHINE_MAX: usize = SAMPLE_RATE as usize * 8;
const MOONSHINE_MIN_SPLIT: usize = SAMPLE_RATE as usize * 5;

fn decode_with(rec: &OfflineRecognizer, model: SttModel, samples: &[f32]) -> String {
    if model == SttModel::Moonshine && samples.len() > MOONSHINE_MAX {
        return split_for_moonshine(samples)
            .into_iter()
            .map(|part| decode_one(rec, part))
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
    }
    decode_one(rec, samples)
}

/// Cut `samples` into pieces of at most `MOONSHINE_MAX`, each cut at the
/// quietest 100 ms window between 5 s and 8 s into the remaining audio
/// (the pause between words or phrases), so words are rarely split.
fn split_for_moonshine(samples: &[f32]) -> Vec<&[f32]> {
    const WIN: usize = SAMPLE_RATE as usize / 10;
    let mut parts = Vec::new();
    let mut rest = samples;
    while rest.len() > MOONSHINE_MAX {
        let mut best = MOONSHINE_MAX;
        let mut best_energy = f32::MAX;
        let mut at = MOONSHINE_MIN_SPLIT;
        while at + WIN <= MOONSHINE_MAX {
            let e: f32 = rest[at..at + WIN].iter().map(|x| x * x).sum();
            if e < best_energy {
                best_energy = e;
                best = at + WIN / 2;
            }
            at += WIN / 2;
        }
        let (head, tail) = rest.split_at(best);
        parts.push(head);
        rest = tail;
    }
    parts.push(rest);
    parts
}

fn decode_one(rec: &OfflineRecognizer, samples: &[f32]) -> String {
    if samples.is_empty() {
        return String::new();
    }
    let _guard = inference_lock();
    let stream = rec.create_stream();
    stream.accept_waveform(SAMPLE_RATE, samples);
    rec.decode(&stream);
    stream
        .get_result()
        .map(|r| r.text.trim().to_string())
        .unwrap_or_default()
}

/// Pop every finished VAD segment and transcribe it. `source` is the whole
/// utterance, used to add the pre-roll the VAD cut off.
fn drain_finals(
    vad: &VoiceActivityDetector,
    rec: &Recognizer,
    source: &[f32],
    prev_end: &mut usize,
    out: &mut Vec<Segment>,
) {
    while let Some(seg) = vad.front() {
        let start = seg.start().max(0) as usize;
        let end = start + seg.n().max(0) as usize;
        vad.pop();
        let from = start.saturating_sub(PRE_ROLL).max(*prev_end);
        *prev_end = end;
        let to = end.min(source.len());
        if from >= to {
            continue;
        }
        let text = rec.decode(&source[from..to]);
        if !text.is_empty() {
            out.push(Segment {
                start: start as f32 / SAMPLE_RATE as f32,
                end: end as f32 / SAMPLE_RATE as f32,
                text,
            });
        }
    }
}

/// Audio of one utterance, collected without a VAD (see
/// [`SttEngine::segment_stream`]).
pub struct SegmentStream {
    rec: Recognizer,
    samples: Vec<f32>,
}

impl SegmentStream {
    /// Append 16 kHz mono samples.
    pub fn feed(&mut self, samples: &[f32]) {
        self.samples.extend_from_slice(samples);
    }

    /// Interim transcript of everything fed so far (the last 15 s at most).
    /// Blocking; `None` before 0.3 s of audio, and always for a recogniser that
    /// gives no text before the end. Each call re-decodes, so pace
    /// calls by their cost (see `SttStream::feed` for the rule it uses).
    pub fn partial(&self) -> Option<String> {
        if !self.rec.has_partials() || self.samples.len() < SAMPLE_RATE as usize * 3 / 10 {
            return None;
        }
        let from = self.samples.len().saturating_sub(PARTIAL_MAX);
        Some(self.rec.decode(&self.samples[from..]))
    }

    /// Final transcript of the whole utterance. Blocking.
    pub fn finish(self) -> String {
        self.rec.decode(&self.samples)
    }

    /// Transcribe other audio with the same recogniser. Blocking.
    pub fn decode(&self, samples: &[f32]) -> String {
        self.rec.decode(samples)
    }

    /// Seconds of audio fed so far.
    pub fn duration_secs(&self) -> f32 {
        self.samples.len() as f32 / SAMPLE_RATE as f32
    }

    /// The audio fed so far.
    pub fn samples(&self) -> &[f32] {
        &self.samples
    }

    /// Drop the audio and start a new utterance.
    pub fn reset(&mut self) {
        self.samples.clear();
    }
}

/// Seconds of in-progress speech between partial transcripts.
const PARTIAL_EVERY: usize = SAMPLE_RATE as usize * 6 / 10;
/// Partials re-decode at most the last 15 s of speech.
const PARTIAL_MAX: usize = SAMPLE_RATE as usize * 15;

/// A streaming STT session: feed 16 kHz mono chunks, get partial and final
/// events back. Drop it to cancel.
pub struct SttStream(StreamKind);

enum StreamKind {
    Live { stream: LiveStream, fed: usize },
    Vad(VadStream),
}

impl SttStream {
    /// Feed one chunk of 16 kHz mono audio. Blocking.
    pub fn feed(&mut self, samples: &[f32]) -> Vec<SttEvent> {
        match &mut self.0 {
            StreamKind::Live { stream, fed } => {
                *fed += samples.len();
                live_events(stream.push(samples))
            }
            StreamKind::Vad(stream) => stream.feed(samples),
        }
    }

    /// End of input: flush trailing speech. Blocking.
    pub fn finish(self) -> Vec<SttEvent> {
        match self.0 {
            StreamKind::Live { mut stream, .. } => live_events(stream.end()),
            StreamKind::Vad(stream) => stream.finish(),
        }
    }

    /// Seconds of audio fed so far.
    pub fn duration_secs(&self) -> f32 {
        let fed = match &self.0 {
            StreamKind::Live { fed, .. } => *fed,
            StreamKind::Vad(stream) => stream.fed,
        };
        fed as f32 / SAMPLE_RATE as f32
    }
}

/// Finished sentences, then the newest text after them.
fn live_events(result: Result<Vec<Event>, String>) -> Vec<SttEvent> {
    let mut text = LiveText::default();
    match result {
        Ok(events) => text.apply(events),
        Err(e) => {
            warn!("{e}");
            return vec![SttEvent::Failed(e)];
        }
    }
    let partial = join_words(text.partial.iter());
    let mut out: Vec<SttEvent> = segments(text.committed)
        .into_iter()
        .map(SttEvent::Final)
        .collect();
    if !partial.is_empty() {
        out.push(SttEvent::Partial(partial));
    }
    out
}

/// VAD segments, each decoded when it ends (and re-decoded for partials).
struct VadStream {
    rec: Recognizer,
    vad: VoiceActivityDetector,
    /// Recent audio (pre-roll + speech in progress), starting at absolute
    /// sample `history_start`.
    history: Vec<f32>,
    history_start: usize,
    /// Total samples fed.
    fed: usize,
    in_speech: bool,
    speech_start: usize,
    /// End of the last finished segment (pre-roll never reaches before it).
    prev_end: usize,
    last_partial_at: usize,
    last_partial: String,
    /// Wall time of the last partial decode, in samples of audio.
    partial_cost_samples: usize,
}

impl VadStream {
    /// Feed one chunk of 16 kHz mono audio. Blocking (runs inference when a
    /// segment finishes or a partial is due).
    pub fn feed(&mut self, samples: &[f32]) -> Vec<SttEvent> {
        self.history.extend_from_slice(samples);
        let mut events = Vec::new();
        // One VAD window per call (see `transcribe`), so onsets are exact.
        for chunk in samples.chunks(VAD_WINDOW as usize) {
            self.fed += chunk.len();
            self.vad.accept_waveform(chunk);
            events.extend(self.drain());
        }

        if !self.in_speech && self.vad.detected() {
            self.in_speech = true;
            self.speech_start = self.fed.saturating_sub(samples.len());
            self.last_partial_at = self.fed;
            self.last_partial.clear();
        }
        // Partials re-decode the whole utterance so far, so space them out
        // by their own cost: at most ~50% of real time goes to partials
        // (matters for Parakeet; Moonshine stays at the 0.6 s floor).
        let due = PARTIAL_EVERY.max(self.partial_cost_samples * 2);
        if self.in_speech && self.rec.has_partials() && self.fed - self.last_partial_at >= due {
            self.last_partial_at = self.fed;
            let started = std::time::Instant::now();
            let from = self
                .speech_start
                .saturating_sub(PRE_ROLL)
                .max(self.prev_end)
                .max(self.fed.saturating_sub(PARTIAL_MAX));
            let text = self.rec.decode(self.slice(from, self.fed));
            self.partial_cost_samples =
                (started.elapsed().as_secs_f32() * SAMPLE_RATE as f32) as usize;
            if !text.is_empty() && text != self.last_partial {
                self.last_partial = text.clone();
                events.push(SttEvent::Partial(text));
            }
        }
        if !self.in_speech {
            self.trim_history(self.fed.saturating_sub(PRE_ROLL));
        }
        events
    }

    /// End of input: flush trailing speech. Blocking.
    fn finish(mut self) -> Vec<SttEvent> {
        self.vad.flush();
        self.drain()
    }

    fn drain(&mut self) -> Vec<SttEvent> {
        let mut events = Vec::new();
        while let Some(seg) = self.vad.front() {
            let start = seg.start().max(0) as usize;
            let end = start + seg.n().max(0) as usize;
            // Prefer our own history (adds pre-roll); fall back to the VAD's
            // copy if the history was already trimmed past the onset.
            let from = start
                .saturating_sub(PRE_ROLL)
                .max(self.prev_end)
                .max(self.history_start);
            let text = if from < end && end <= self.history_start + self.history.len() {
                self.rec.decode(self.slice(from, end))
            } else {
                self.rec.decode(seg.samples())
            };
            self.vad.pop();
            self.prev_end = end;
            self.in_speech = false;
            self.last_partial.clear();
            self.trim_history(end.saturating_sub(PRE_ROLL).max(self.history_start));
            if !text.is_empty() {
                events.push(SttEvent::Final(Segment {
                    start: start as f32 / SAMPLE_RATE as f32,
                    end: end as f32 / SAMPLE_RATE as f32,
                    text,
                }));
            }
        }
        events
    }

    fn slice(&self, from: usize, to: usize) -> &[f32] {
        let a = from
            .saturating_sub(self.history_start)
            .min(self.history.len());
        let b = to
            .saturating_sub(self.history_start)
            .min(self.history.len());
        &self.history[a..b]
    }

    /// Drop history before absolute sample `keep_from`.
    fn trim_history(&mut self, keep_from: usize) {
        if keep_from > self.history_start {
            let n = (keep_from - self.history_start).min(self.history.len());
            self.history.drain(..n);
            self.history_start += n;
        }
    }
}

fn base_model_config(threads: i32) -> OfflineModelConfig {
    OfflineModelConfig {
        num_threads: threads,
        provider: Some("cpu".to_string()),
        debug: false,
        ..Default::default()
    }
}

fn path_of(dir: &Path, names: &[&str], what: &str) -> Result<String, String> {
    find_file(dir, names)
        .map(|p| p.display().to_string())
        .ok_or_else(|| format!("{what} missing in {}", dir.display()))
}

fn build_moonshine(dir: &Path, threads: i32) -> Result<OfflineRecognizer, String> {
    // Moonshine v2 export (2026-02-27): encoder + merged decoder, .ort format.
    let mut model_config = base_model_config(threads);
    model_config.moonshine = OfflineMoonshineModelConfig {
        encoder: Some(path_of(dir, &["encoder_model.ort"], "moonshine encoder")?),
        merged_decoder: Some(path_of(
            dir,
            &["decoder_model_merged.ort"],
            "moonshine decoder",
        )?),
        ..Default::default()
    };
    model_config.tokens = Some(path_of(dir, &["tokens.txt"], "moonshine tokens.txt")?);
    let config = OfflineRecognizerConfig {
        model_config,
        ..Default::default()
    };
    OfflineRecognizer::create(&config).ok_or_else(|| "failed to create Moonshine recogniser".into())
}

fn build_parakeet(dir: &Path, threads: i32) -> Result<OfflineRecognizer, String> {
    let mut model_config = base_model_config(threads);
    model_config.transducer = OfflineTransducerModelConfig {
        encoder: Some(path_of(dir, &["encoder.int8.onnx"], "parakeet encoder")?),
        decoder: Some(path_of(dir, &["decoder.int8.onnx"], "parakeet decoder")?),
        joiner: Some(path_of(dir, &["joiner.int8.onnx"], "parakeet joiner")?),
    };
    model_config.tokens = Some(path_of(dir, &["tokens.txt"], "parakeet tokens.txt")?);
    model_config.model_type = Some("nemo_transducer".to_string());
    let config = OfflineRecognizerConfig {
        model_config,
        ..Default::default()
    };
    OfflineRecognizer::create(&config).ok_or_else(|| "failed to create Parakeet recogniser".into())
}

fn build_omnilingual(dir: &Path, threads: i32) -> Result<OfflineRecognizer, String> {
    let mut model_config = base_model_config(threads);
    model_config.omnilingual = OfflineOmnilingualAsrCtcModelConfig {
        model: Some(path_of(dir, &["model.int8.onnx"], "omnilingual model")?),
    };
    model_config.tokens = Some(path_of(dir, &["tokens.txt"], "omnilingual tokens.txt")?);
    let config = OfflineRecognizerConfig {
        model_config,
        ..Default::default()
    };
    OfflineRecognizer::create(&config)
        .ok_or_else(|| "failed to create Omnilingual recogniser".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: usize = SAMPLE_RATE as usize;

    /// Loud and never repeating, so a lost, doubled or moved sample shows.
    fn speech(len: usize) -> Vec<f32> {
        (0..len).map(|i| 0.5 + i as f32 / 1e7).collect()
    }

    /// Cuts `samples` and checks what must hold for every input.
    fn cut(samples: &[f32]) -> Vec<usize> {
        let parts = cut_at_silence(samples);
        assert_eq!(parts.concat(), samples, "samples lost, repeated or moved");
        assert!(parts.iter().all(|p| p.len() <= OMNILINGUAL_MAX));
        if parts.len() > 1 {
            assert!(parts.iter().all(|p| p.len() >= OMNILINGUAL_MIN_TAIL));
        }
        for input in parts.iter().filter_map(|p| omnilingual_input(p)) {
            assert!(input.len() >= OMNILINGUAL_MIN);
        }
        parts.iter().map(|p| p.len()).collect()
    }

    #[test]
    fn cuts_keep_every_sample_in_order() {
        // No silence at all for 30 s.
        assert!(cut(&speech(30 * SECOND)).len() >= 3);
        // Nothing, one sample, just under sherpa's limit, and short enough.
        assert!(cut(&[]).is_empty());
        for len in [1, 399, 400, 3 * SECOND, 10 * SECOND] {
            assert_eq!(cut(&speech(len)), [len]);
        }
        // A tail of one sample, or a few ms, is never a piece of its own.
        for extra in [1, 399, SECOND / 2, SECOND, 5 * SECOND] {
            cut(&speech(10 * SECOND + extra));
            cut(&speech(20 * SECOND + extra));
        }
    }

    #[test]
    fn cuts_fall_in_the_pause() {
        let mut audio = speech(14 * SECOND);
        audio[8 * SECOND..8 * SECOND + SECOND / 2].fill(0.0);
        let parts = cut(&audio);
        assert_eq!(parts.len(), 2);
        assert!((8 * SECOND..8 * SECOND + SECOND / 2).contains(&parts[0]));
    }

    #[test]
    fn silence_and_bad_samples_never_reach_omnilingual() {
        let silence = vec![0.0; 25 * SECOND];
        cut(&silence);
        let parts = cut_at_silence(&silence);
        assert!(parts.iter().all(|p| omnilingual_input(p).is_none()));
        assert!(omnilingual_input(&[]).is_none());
        assert!(omnilingual_input(&[f32::NAN; 50]).is_none());
        let short = omnilingual_input(&[0.5, f32::INFINITY, 2.0]).unwrap();
        assert_eq!(short.len(), OMNILINGUAL_MIN);
        assert_eq!(short[..4], [0.5, 0.0, 1.0, 0.0]);
    }

    #[test]
    fn an_idle_model_is_freed_but_not_while_in_use() {
        let slot = IdleSlot::<u8>::default();
        let hour = Duration::from_secs(3600);
        let model = slot.get(hour, || Ok(7)).unwrap();
        let again = slot.get(hour, || Err("loaded twice".into())).unwrap();
        assert!(Arc::ptr_eq(&model, &again));
        drop(again);
        let (weak_slot, item) = (Arc::downgrade(&slot.0), Arc::downgrade(&model));
        let keep = |after| IdleSlot::keep(&weak_slot, &item, after);
        assert!(keep(Duration::ZERO), "a caller still has it");
        drop(model);
        assert!(keep(hour), "used just now");
        assert!(!keep(Duration::ZERO));
        assert!(!slot.is_loaded());
        assert!(slot.get(hour, || Err("gone".into())).is_err());
    }

    #[tokio::test]
    async fn somali_is_omnilingual_only_after_someone_chose_it() {
        let tmp = tempfile::tempdir().unwrap();
        let name = omnilingual_pack_name();
        let unavailable = |r: Result<SttModel, SttError>| {
            r.unwrap_err().language_code() == Some("language_unavailable")
        };
        let e = engine(tmp.path(), true);
        assert!(unavailable(e.select(None, "so")));
        std::fs::create_dir_all(tmp.path().join(name)).unwrap();
        for model in [None, Some("light")] {
            assert_eq!(e.select(model, "so-SO"), Ok(SttModel::Omnilingual("so")));
        }
        assert_eq!(e.pack(SttModel::Omnilingual("so")), name);
        // Languages not listed, a named model, and the old `light` stay as they were.
        assert!(e.select(None, "om").is_err());
        assert!(unavailable(e.select(Some("tinyasr"), "so")));
        assert!(e.select(Some("omnilingual"), "so").is_err());
        let old = engine(tmp.path(), false);
        assert_eq!(old.select(None, "so"), Ok(SttModel::Moonshine));

        // Not installed: an answer at once, and no other recogniser.
        let error = e.transcribe(&speech(SECOND), SttModel::Omnilingual("so"));
        assert!(error.unwrap_err().contains("292 MB"));
        assert!(!e.is_ready(SttModel::Moonshine));
    }

    #[test]
    fn stt_model_parse() {
        assert_eq!(SttModel::parse(None).unwrap(), SttModel::Moonshine);
        assert_eq!(SttModel::parse(Some("")).unwrap(), SttModel::Moonshine);
        assert_eq!(SttModel::parse(Some("small")).unwrap(), SttModel::Moonshine);
        assert_eq!(
            SttModel::parse(Some("moonshine-tiny-en")).unwrap(),
            SttModel::Moonshine
        );
        assert_eq!(
            SttModel::parse(Some("parakeet")).unwrap(),
            SttModel::Parakeet
        );
        assert_eq!(
            SttModel::parse(Some("parakeet-tdt-0.6b-v3-int8")).unwrap(),
            SttModel::Parakeet
        );
        assert!(SttModel::parse(Some("whisper")).is_err());
    }

    #[test]
    fn moonshine_split_caps_length_and_cuts_at_pauses() {
        // 20 s of tone with a silent gap at 6.5 s and another at 13 s.
        let sr = SAMPLE_RATE as usize;
        let mut x: Vec<f32> = (0..20 * sr).map(|i| (i as f32 * 0.05).sin()).collect();
        for gap in [6 * sr + sr / 2, 13 * sr] {
            x[gap..gap + sr / 5].iter_mut().for_each(|s| *s = 0.0);
        }
        let parts = split_for_moonshine(&x);
        assert!(parts.iter().all(|p| p.len() <= MOONSHINE_MAX));
        assert_eq!(parts.iter().map(|p| p.len()).sum::<usize>(), x.len());
        // First cut lands inside the first gap.
        let first = parts[0].len();
        assert!(
            first > 6 * sr + sr / 2 && first < 6 * sr + sr / 2 + sr / 5,
            "{first}"
        );
        assert!(split_for_moonshine(&x[..4 * sr]).len() == 1);
    }

    #[test]
    fn engine_starts_unloaded_without_touching_disk() {
        let tmp = tempfile::tempdir().unwrap();
        let engine = SttEngine::new(Arc::new(PackManager::with_root(tmp.path().into())));
        assert!(!engine.is_ready(SttModel::Moonshine));
        assert!(!engine.is_ready(SttModel::Parakeet));
        assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 0);
    }

    fn engine(root: &Path, light_is_tinyasr: bool) -> SttEngine {
        let base = Some("http://127.0.0.1:9".to_string()); // nothing answers
        let packs = PackManager::with_options(root.to_path_buf(), base, light_is_tinyasr);
        SttEngine::new(Arc::new(packs))
    }

    fn packs(ids: &[&str]) -> Vec<&'static TinyAsrPack> {
        let all = &crate::speech::catalog().local_stt.tinyasr.packs;
        let find = |id: &&str| all.iter().find(|p| p.id == *id).unwrap();
        ids.iter().map(find).collect()
    }

    #[test]
    fn tinyasr_takes_one_covered_language_or_says_why_not() {
        let model = |language| SttModel::for_language(Some("tinyasr"), language);
        let got = model("zh-TW").unwrap();
        assert_eq!((got.id(), got.language()), ("tinyasr", Some("zh-Hant")));
        for (language, route) in [
            ("so", Some("azure")),
            ("so-SO", Some("azure")),
            ("om", Some("addis")),
            ("xx", None),
        ] {
            let err = model(language).unwrap_err();
            assert_eq!(err.language_code(), Some("language_unavailable"));
            let want = SttError::LanguageUnavailable {
                language: language.into(),
                managed_route: route,
            };
            assert_eq!(err, want);
        }
        assert_eq!(model("auto"), Err(SttError::LanguageUnknown));
    }

    #[test]
    fn moonshine_stands_in_for_english_only_and_only_until_tinyasr_is_here() {
        use crate::models::{fake_install, fake_moonshine};
        let tmp = tempfile::tempdir().unwrap();
        let e = engine(tmp.path(), true);
        let id = |language| e.select(None, language).unwrap().id();
        assert_eq!(id("en"), "tinyasr", "a new install has no Moonshine");

        fake_moonshine(tmp.path());
        assert_eq!(id("en-US"), "moonshine-tiny-en");
        assert_eq!(id("es"), "tinyasr", "Moonshine only knows English");
        assert!(e.select(None, "so").is_err());
        assert_eq!(e.select(Some("tinyasr"), "en").unwrap().id(), "tinyasr");

        fake_install(&e.packs, TINYASR_BASE_PACK);
        fake_install(&e.packs, PackManager::tinyasr_english_pack().unwrap());
        assert_eq!(id("en"), "tinyasr");
        // Before the switch, `light` is Moonshine whatever is installed.
        let before = engine(tmp.path(), false);
        assert_eq!(before.select(None, "es").unwrap(), SttModel::Moonshine);
    }

    #[test]
    fn a_tinyasr_pack_that_does_not_load_leaves_moonshine_alone() {
        use crate::models::{fake_install, fake_moonshine};
        let tmp = tempfile::tempdir().unwrap();
        let e = engine(tmp.path(), true);
        fake_moonshine(tmp.path());
        fake_install(&e.packs, TINYASR_BASE_PACK);
        fake_install(&e.packs, PackManager::tinyasr_english_pack().unwrap());
        let english = e.select(None, "en").unwrap();
        // Both are stand-ins, so neither loads. Moonshine must still be there.
        assert!(e.decode(english, &[0.0; 16_000]).is_err());
        assert!(e.packs.moonshine_installed());
    }

    #[test]
    fn detection_never_settles_for_another_language() {
        let installed = packs(&["en-ru-uk", "ku"]);
        let pick =
            |overall, best| detected(overall, best, 0.6, &installed).map(|l| (l.pack, l.code));
        // English is found in the pack that is installed.
        assert_eq!(pick("en", ("en", 0.9)), Some(("tinyasr-en-ru-uk", "en")));
        assert_eq!(
            pick("ku-Sorani", ("ku-Sorani", 0.7)),
            Some(("tinyasr-ku", "ku-Sorani"))
        );
        assert_eq!(pick("en", ("en", 0.59)), None);
        assert_eq!(pick("other", ("other", 0.9)), None);
        // Belarusian counted as its installed neighbour is not Russian.
        assert_eq!(pick("be", ("ru", 0.95)), None);
        assert_eq!(pick("en", ("en", f32::NAN)), None);
    }

    #[test]
    fn live_text_replaces_partials_and_keeps_commits() {
        let word = |text: &str, start: f32, join| Word {
            text: text.into(),
            start,
            end: start + 0.5,
            join,
        };
        let mut text = LiveText::default();
        text.apply(vec![Event::Partial {
            open: vec![word("Hello", 0.0, false)],
            tail: vec![word("word", 1.0, false)],
        }]);
        assert_eq!(text.text(), "Hello word");
        let events = vec![
            Event::Commit(vec![word("Hello", 0.0, false), word("world.", 1.0, false)]),
            Event::Partial {
                open: vec![],
                tail: vec![word("Next", 2.0, false)],
            },
        ];
        text.apply(events.clone());
        assert_eq!(text.text(), "Hello world. Next");
        assert_eq!(
            live_events(Ok(events)),
            vec![
                SttEvent::Final(Segment {
                    start: 0.0,
                    end: 1.5,
                    text: "Hello world.".into()
                }),
                SttEvent::Partial("Next".into()),
            ]
        );
        // Scripts without spaces.
        let zh = [word("你", 0.0, false), word("好", 0.5, true)];
        assert_eq!(join_words(zh.iter()), "你好");
    }

    #[test]
    fn audio_for_tinyasr_is_finite_and_in_range() {
        let bad = [0.5, f32::NAN, f32::INFINITY, -3.0, f32::MAX];
        assert_eq!(clean(&bad)[..], [0.5, 0.0, 0.0, -1.0, 1.0]);
        assert!(matches!(clean(&[0.5, -1.0]), Cow::Borrowed(_)));
    }

    /// The session moves streams between threads.
    #[test]
    fn live_streams_can_change_threads() {
        fn send<T: Send>() {}
        send::<LiveStream>();
    }
}
