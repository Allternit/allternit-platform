//! The safe core: models, live sessions, whole recordings and the streaming Silero step.

use std::any::Any;
use std::fmt::Write;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, MutexGuard};

use tinyasr::{
    Event, Files, Models, Options, SAMPLE_RATE, Session, Transcription, Vad, VadState, Word,
};

/// Samples in one Silero step (32 ms at 16 kHz).
pub const VAD_SAMPLES: usize = 512;
/// Most samples one call takes (10 minutes): a longer length is a caller's bug, not audio.
pub const MAX_SAMPLES: usize = 600 * SAMPLE_RATE as usize;
/// Widest beam accepted; the time of a pass grows with it.
pub const MAX_BEAM: u32 = 16;
/// Most threads a model may use.
pub const MAX_THREADS: u32 = 8;
/// Silence put around a whole recording (0.5 s). Without it the full-context pass can drop words at the edges.
const PAD: usize = SAMPLE_RATE as usize / 2;

/// What a call answers. The numbers are the C ABI: never renumber.
#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Ok = 0,
    NullPointer = 1,
    BadLength = 2,
    BadArgument = 3,
    LoadFailed = 4,
    BadLanguage = 5,
    Finished = 6,
    Panicked = 7,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Error {
    pub status: Status,
    pub message: String,
}

impl Error {
    pub fn new(status: Status, message: impl Into<String>) -> Error {
        Error {
            status,
            message: message.into(),
        }
    }

    pub fn null(what: &str) -> Error {
        Error::new(Status::NullPointer, format!("{what} is null"))
    }

    /// From what `catch_unwind` caught.
    pub fn panicked(payload: &(dyn Any + Send)) -> Error {
        let why = payload
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
            .unwrap_or("unknown cause");
        Error::new(Status::Panicked, format!("internal error: {why}"))
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// Loaded models. Every session holds a share; they are freed with the last owner.
pub struct Engine(Arc<Models>);

impl Engine {
    /// From the bytes of an uncompressed `.tzf` pack and TinyASR's `silero_vad.onnx` (both copied).
    pub fn load(asr: &[u8], vad: &[u8], threads: u32) -> Result<Engine> {
        Engine::with(Models::load(Files { asr, vad }), threads)
    }

    /// From disk. The pack is read one tensor at a time, so its bytes are never all in memory.
    pub fn load_files(asr: &str, vad: &str, threads: u32) -> Result<Engine> {
        Engine::with(Models::load_file(asr, vad), threads)
    }

    fn with(models: std::result::Result<Models, &'static str>, threads: u32) -> Result<Engine> {
        let mut models = models.map_err(|e| Error::new(Status::LoadFailed, e))?;
        // wasm has no threads to start
        let threads = if cfg!(target_arch = "wasm32") {
            1
        } else {
            threads.clamp(1, MAX_THREADS)
        };
        models.set_threads(threads as usize);
        Ok(Engine(Arc::new(models)))
    }

    /// The pack's language codes, as a JSON array of strings.
    pub fn languages_json(&self) -> String {
        let mut o = String::from("[");
        for (i, code) in self.0.langs().iter().enumerate() {
            if i > 0 {
                o.push(',');
            }
            push_str(&mut o, code);
        }
        o.push(']');
        o
    }

    /// A finished recording in one call: the final words, as a JSON array. Times are those of `pcm`.
    pub fn transcribe(&self, lang: &str, beam: u32, pcm: &[f32]) -> Result<String> {
        check_audio(pcm)?;
        let beam = check_beam(beam)?;
        let mut t = Transcription::new(&self.0, lang, beam)
            .map_err(|e| Error::new(Status::BadLanguage, e))?;
        if pcm.is_empty() {
            return Ok("[]".into());
        }
        let silence = [0.0; PAD];
        for part in [&silence[..], pcm, &silence[..]] {
            t.push(part);
        }
        t.finish();
        let (pad, end) = (
            PAD as f32 / SAMPLE_RATE as f32,
            pcm.len() as f32 / SAMPLE_RATE as f32,
        );
        let mut words: Vec<Word> = t.flatten().collect();
        for w in &mut words {
            w.start = (w.start - pad).clamp(0.0, end);
            w.end = (w.end - pad).clamp(0.0, end);
        }
        let mut o = String::new();
        push_words(&mut o, &words);
        Ok(o)
    }
}

/// The fields drop in this order: the session first, then its share of the models it borrows from.
struct Live {
    session: Session<'static>,
    _models: Arc<Models>,
}

enum State {
    Live(Box<Live>),
    Finished,
    Failed,
}

/// A live recognition. Calls may come from any thread; they run one at a time.
pub struct LiveSession(Mutex<State>);

impl LiveSession {
    /// `lang`: one language code of the pack. `beam`: 0 for the default. `low_cpu`: for slow phones.
    pub fn new(engine: &Engine, lang: &str, beam: u32, low_cpu: bool) -> Result<LiveSession> {
        let opt = Options {
            clock: clock(),
            beam: check_beam(beam)?,
            low_cpu,
            ..Options::default()
        };
        let models = Arc::clone(&engine.0);
        // SAFETY: the Arc keeps the models at this address, and `Live` holds it until after the session is dropped.
        // Nothing takes `&mut Models` once it is in the Arc. The reference never leaves `Live`.
        let borrowed: &'static Models = unsafe { &*Arc::as_ptr(&models) };
        let session =
            Session::new(borrowed, lang, opt).map_err(|e| Error::new(Status::BadLanguage, e))?;
        Ok(LiveSession(Mutex::new(State::Live(Box::new(Live {
            session,
            _models: models,
        })))))
    }

    /// Feeds 16 kHz audio of any length; returns what changed, as a JSON array of events.
    pub fn push(&self, pcm: &[f32]) -> Result<String> {
        check_audio(pcm)?;
        self.run(false, |s| s.push(pcm))
    }

    /// End of audio: the last events. The session's memory is released; later calls answer `Finished`.
    pub fn finish(&self) -> Result<String> {
        self.run(true, Session::finish)
    }

    fn run(
        &self,
        last: bool,
        f: impl FnOnce(&mut Session<'static>) -> Vec<Event>,
    ) -> Result<String> {
        let mut state = lock(&self.0);
        let live = match &mut *state {
            State::Live(live) => live,
            State::Finished => return Err(Error::new(Status::Finished, "the session is finished")),
            State::Failed => {
                return Err(Error::new(
                    Status::Panicked,
                    "the session stopped after an internal error",
                ));
            }
        };
        match catch_unwind(AssertUnwindSafe(|| f(&mut live.session))) {
            Ok(events) => {
                if last {
                    *state = State::Finished;
                }
                Ok(events_json(&events))
            }
            // its state may be half written: never used again
            Err(payload) => {
                *state = State::Failed;
                Err(Error::panicked(&*payload))
            }
        }
    }
}

/// Streaming Silero: one speech probability per 512 samples. Calls may come from any thread; they run one at a time.
pub struct VadStream {
    vad: Vad,
    state: Mutex<VadState>,
}

impl VadStream {
    /// From the bytes of TinyASR's `silero_vad.onnx` (Silero v5 or v6).
    pub fn load(onnx: &[u8]) -> Result<VadStream> {
        let vad = Vad::from_onnx(onnx).map_err(|e| Error::new(Status::LoadFailed, e))?;
        Ok(VadStream {
            vad,
            state: Mutex::new(VadState::new()),
        })
    }

    pub fn load_file(path: &str) -> Result<VadStream> {
        let onnx = std::fs::read(path)
            .map_err(|e| Error::new(Status::LoadFailed, format!("vad file: {e}")))?;
        VadStream::load(&onnx)
    }

    /// Speech probability (0 to 1) of the next 512 samples.
    pub fn step(&self, pcm: &[f32]) -> Result<f32> {
        if pcm.len() != VAD_SAMPLES {
            return Err(Error::new(
                Status::BadLength,
                format!("a VAD step takes {VAD_SAMPLES} samples, got {}", pcm.len()),
            ));
        }
        check_audio(pcm)?;
        Ok(self.vad.chunk(&mut lock(&self.state), pcm))
    }

    /// Forgets the audio so far, for a new stream.
    pub fn reset(&self) {
        *lock(&self.state) = VadState::new();
    }
}

/// A poisoned lock is taken anyway: a session that panicked is marked `Failed`, and a VAD state is plain numbers.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// NaN or infinity would stay in the recognizer's running state and spoil everything after it.
fn check_audio(pcm: &[f32]) -> Result<()> {
    if pcm.len() > MAX_SAMPLES {
        return Err(Error::new(
            Status::BadLength,
            format!(
                "{} samples in one call; the most is {MAX_SAMPLES}",
                pcm.len()
            ),
        ));
    }
    if pcm.iter().all(|x| x.is_finite()) {
        Ok(())
    } else {
        Err(Error::new(
            Status::BadArgument,
            "the audio has NaN or infinite samples",
        ))
    }
}

fn check_beam(beam: u32) -> Result<usize> {
    match beam {
        0 => Ok(tinyasr::DEFAULT_BEAM),
        1..=MAX_BEAM => Ok(beam as usize),
        _ => Err(Error::new(
            Status::BadArgument,
            format!("beam {beam}; the most is {MAX_BEAM}"),
        )),
    }
}

/// tinyasr reads the system clock itself, except in the browser, where the page lends its own.
#[cfg(not(target_arch = "wasm32"))]
fn clock() -> Option<Box<dyn Fn() -> f64>> {
    None
}

#[cfg(target_arch = "wasm32")]
fn clock() -> Option<Box<dyn Fn() -> f64>> {
    #[link(wasm_import_module = "env")]
    unsafe extern "C" {
        /// performance.now() / 1000, given by the page.
        fn now() -> f64;
    }
    // SAFETY: a JavaScript function without arguments.
    Some(Box::new(|| unsafe { now() }))
}

/// The events as JSON, in the shape tinyasr's own C API documents.
fn events_json(events: &[Event]) -> String {
    let mut o = String::from("[");
    for (i, e) in events.iter().enumerate() {
        if i > 0 {
            o.push(',');
        }
        match e {
            Event::Commit(words) => {
                o.push_str(r#"{"type":"commit","words":"#);
                push_words(&mut o, words);
            }
            Event::Replace(words) => {
                o.push_str(r#"{"type":"replace","words":"#);
                push_words(&mut o, words);
            }
            Event::Partial { open, tail } => {
                o.push_str(r#"{"type":"partial","open":"#);
                push_words(&mut o, open);
                o.push_str(r#","tail":"#);
                push_words(&mut o, tail);
            }
            Event::Eou { at, p } => {
                let _ = write!(
                    o,
                    r#"{{"type":"eou","at":{:.2},"p":{:.3}"#,
                    finite(*at),
                    finite(*p)
                );
            }
        }
        o.push('}');
    }
    o.push(']');
    o
}

fn push_words(o: &mut String, words: &[Word]) {
    o.push('[');
    for (i, w) in words.iter().enumerate() {
        if i > 0 {
            o.push(',');
        }
        o.push_str(r#"{"text":"#);
        push_str(o, &w.text);
        let _ = write!(
            o,
            r#","start":{:.2},"end":{:.2}"#,
            finite(w.start),
            finite(w.end)
        );
        o.push_str(if w.join { r#","join":true}"# } else { "}" });
    }
    o.push(']');
}

/// JSON has no NaN or infinity.
fn finite(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

fn push_str(o: &mut String, s: &str) {
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            c if c < ' ' => {
                let _ = write!(o, "\\u{:04x}", c as u32);
            }
            c => o.push(c),
        }
    }
    o.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_cross_threads() {
        fn shared<T: Send + Sync>() {}
        shared::<Models>();
        shared::<VadStream>();
    }

    #[test]
    fn events_are_json() {
        let word = |text: &str, join| Word {
            text: text.into(),
            start: 0.0,
            end: 1.236,
            join,
        };
        let got = events_json(&[
            Event::Commit(vec![word("a\"\\\n", true), word("b", false)]),
            Event::Partial {
                open: vec![],
                tail: vec![word("é", false)],
            },
            Event::Eou {
                at: 12.344,
                p: f32::NAN,
            },
        ]);
        assert_eq!(
            got,
            concat!(
                r#"[{"type":"commit","words":[{"text":"a\"\\\u000a","start":0.00,"end":1.24,"join":true},{"text":"b","start":0.00,"end":1.24}]},"#,
                r#"{"type":"partial","open":[],"tail":[{"text":"é","start":0.00,"end":1.24}]},"#,
                r#"{"type":"eou","at":12.34,"p":0.000}]"#
            )
        );
        assert_eq!(events_json(&[]), "[]");
    }

    #[test]
    fn bad_audio_and_beam_are_errors() {
        assert_eq!(
            check_audio(&[0.0, f32::NAN]).unwrap_err().status,
            Status::BadArgument
        );
        assert_eq!(
            check_audio(&vec![0.0; MAX_SAMPLES + 1]).unwrap_err().status,
            Status::BadLength
        );
        assert!(check_audio(&[]).is_ok());
        assert_eq!(
            check_beam(MAX_BEAM + 1).unwrap_err().status,
            Status::BadArgument
        );
        assert_eq!(check_beam(0), Ok(tinyasr::DEFAULT_BEAM));
    }
}
