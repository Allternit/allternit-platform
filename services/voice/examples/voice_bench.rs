//! Voice bench (Phase 1 acceptance gate): STT accuracy/latency and TTS
//! latency on the target-machine settings (CPU only, 2 inference threads).
//!
//! ```text
//! cargo run --release -p voice-service --example voice_bench -- \
//!     --data ~/.allternit/voice-bench [--threads 2] [--limit N] [--out FILE]
//! ```
//!
//! `--data` holds `wb/*.wav` (clean 16 kHz), `pstn/*.wav` (phone line:
//! 300–3400 Hz, 8 kHz μ-law, back to 16 kHz), `pstn/*.8k.wav` (raw 8 kHz
//! μ-law) and `refs.json` (key -> LibriSpeech test-clean reference).
//!
//! Run it with `--release`; a debug build is refused. Every row carries
//! `profile`, the Cargo profile directory the program was built in.
//!
//! Every model runs in its own child process (`--only <job>`), so the peak
//! RSS reported for a model is that model's alone. Output is JSONL, default
//! `services/voice/bench/results-<host>.jsonl`:
//! - `{"kind":"stt", job, model, cond, n, wer, stream_wer, digit_clips, fin_p50_ms, fin_p95_ms, rtf, peak_rss_mb, profile, threads}`
//! - `{"kind":"clip", job, cond, key, ref, hyp, stream_hyp}`, every transcript scored
//! - `{"kind":"dropped", job, cond, vs:"moonshine", batch:[{key, words}], stream:[...]}`
//! - `{"kind":"lid", cond, n, picked_en, p50_ms, peak_rss_mb}`, the `auto` language detector
//! - `{"kind":"tts", model, n, ttfa_p50_ms, ttfa_p95_ms, ttfa_max_ms, rtf, peak_rss_mb, child_peak_rss_mb, threads}`
//!   (`child_peak_rss_mb` is the `allternit-tts` process, where Kokoro runs)
//!
//! TinyASR runs twice: `tinyasr` is the live session (the default) and
//! `tinyasr-padded` the whole-recording pass with 0.5 s of silence at both ends.
//!
//! `--only omnilingual` is a job of its own (Somali, `transcribe()` only), not
//! part of a full run. Its `--data` holds `model/` (the unpacked archive),
//! `clips/**/*.wav` and `dl/dev.tsv` (FLEURS: file name in the second column,
//! text in the third). It never downloads. Output: one
//! `{"kind":"clip", job, key, sec, pieces, ref, hyp}` per clip, then
//! `{"kind":"stt", job, model, n, wer, cer, rtf, peak_rss_mb, profile, threads}`.
//!
//! Definitions:
//! - WER: corpus WER (total edits / total reference words) after lowercase,
//!   hyphens and dashes -> spaces, punctuation stripped, the same for every
//!   model. `wer` scores `transcribe()`, `stream_wer` the finals of `SttStream`.
//!   Numbers are not spelled out: a model that writes digits loses those words,
//!   and `digit_clips` counts the clips where it did.
//! - Dropped: 4 or more reference words in a row that are missing from the
//!   model's text and not from Moonshine's. Needs both jobs in one run.
//! - Finalisation latency: the utterance is streamed through `SttStream` in
//!   100 ms chunks as fast as possible; latency is the wall time of feeding
//!   the last chunk plus `finish()`, i.e. from the last audio sample arriving
//!   to the final transcript being available. Excludes the VAD's 0.3 s
//!   end-of-speech hangover (end-of-turn detection is Phase 1b's job).
//! - STT RTF: batch `transcribe()` wall time / audio duration.
//! - TTS time to first audio (ttfa): for each of 10 fixed sentences, wall
//!   time until `TtsEngine::synthesize_stream` delivers its first audio
//!   (the first clause, rendered by the `allternit-tts` child), as
//!   `/v1/tts/stream` does. Needs `allternit-tts` built next to the bench
//!   (`cargo build --release -p allternit-tts`).
//! - TTS RTF: synthesis wall time / audio duration.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use voice_service::audio::{decode_wav, resample_to_16k};
use voice_service::models::{omnilingual_dir, omnilingual_pack_name, PackManager};
use voice_service::stt::{SttEngine, SttError, SttEvent, SttModel, TinyAsrDecode};
use voice_service::tts::TtsEngine;

const TTS_SENTENCES: &[&str] = &[
    "The quick brown fox jumps over the lazy dog.",
    "Allternit turns your computer into an AI workspace.",
    "Voice input should feel instant, even on older hardware.",
    "She sells seashells by the seashore every Sunday morning.",
    "The committee approved the budget after a short recess.",
    "Please confirm your appointment by replying to this message.",
    "In nineteen sixty nine, Apollo eleven carried the first people to the Moon.",
    "The recipe calls for two cups of flour and a pinch of salt.",
    "Reliable software is built in small, verifiable steps.",
    "Thank you for calling; how may I direct your call today?",
];

const CONDITIONS: &[(&str, &str, bool)] = &[
    // (cond, dir, raw 8 kHz files only)
    ("wb", "wb", false),
    ("pstn", "pstn", false),
    ("pstn8k", "pstn", true),
];

const JOBS: &[&str] = &[
    "moonshine",
    "parakeet",
    "tinyasr",
    "tinyasr-padded",
    "tinylid",
    "tts",
];

/// Words in a row a model may not lose when Moonshine keeps them.
const DROPPED_WORDS: usize = 4;

struct Args {
    data: PathBuf,
    threads: usize,
    limit: Option<usize>,
    out: Option<PathBuf>,
    only: Option<String>,
}

fn parse_args() -> Args {
    let mut args = std::env::args().skip(1);
    let mut a = Args {
        data: PathBuf::new(),
        threads: 2,
        limit: None,
        out: None,
        only: None,
    };
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--data" => a.data = args.next().map(expand_home).unwrap_or_default(),
            "--threads" => a.threads = args.next().and_then(|v| v.parse().ok()).unwrap_or(2),
            "--limit" => a.limit = args.next().and_then(|v| v.parse().ok()),
            "--out" => a.out = args.next().map(PathBuf::from),
            "--only" => a.only = args.next(),
            other => {
                eprintln!("unknown arg: {other}");
                std::process::exit(2);
            }
        }
    }
    if a.data.as_os_str().is_empty() {
        eprintln!("--data <dir> is required");
        std::process::exit(2);
    }
    a
}

fn expand_home(p: String) -> PathBuf {
    match p.strip_prefix("~/") {
        Some(rest) => std::env::var_os("HOME")
            .map(|h| PathBuf::from(h).join(rest))
            .unwrap_or_else(|| PathBuf::from(&p)),
        None => PathBuf::from(p),
    }
}

fn main() -> anyhow::Result<()> {
    let args = parse_args();
    anyhow::ensure!(
        !cfg!(debug_assertions),
        "timings need `cargo run --release`"
    );
    std::env::set_var("ALLTERNIT_VOICE_THREADS", args.threads.to_string());
    match args.only.as_deref() {
        Some(job) => run_job(job, &args),
        None => run_all(&args),
    }
}

/// Parent: run each job in a child process and collect its JSONL.
fn run_all(args: &Args) -> anyhow::Result<()> {
    let exe = std::env::current_exe()?;
    let mut lines = Vec::new();
    for job in JOBS {
        eprintln!("== {job}");
        let mut cmd = std::process::Command::new(&exe);
        cmd.arg("--data")
            .arg(&args.data)
            .arg("--threads")
            .arg(args.threads.to_string())
            .arg("--only")
            .arg(job)
            .stderr(std::process::Stdio::inherit());
        if let Some(l) = args.limit {
            cmd.arg("--limit").arg(l.to_string());
        }
        let out = cmd.output()?;
        if !out.status.success() {
            anyhow::bail!("job {job} failed: {}", out.status);
        }
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            if line.starts_with('{') {
                println!("{line}");
                lines.push(line.to_string());
            }
        }
    }
    let rows: Vec<serde_json::Value> = lines
        .iter()
        .map(|l| serde_json::from_str(l))
        .collect::<Result<_, _>>()?;
    for row in dropped_rows(&rows) {
        println!("{row}");
        lines.push(row.to_string());
    }
    let path = args.out.clone().unwrap_or_else(default_out);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&path, lines.join("\n") + "\n")?;
    eprintln!("wrote {}", path.display());
    Ok(())
}

fn default_out() -> PathBuf {
    let host = hostname();
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("bench")
        .join(format!("results-{host}.jsonl"))
}

/// `release` for `target/release/examples/voice_bench`.
fn profile() -> String {
    let exe = std::env::current_exe().unwrap_or_default();
    let dir = exe
        .parent()
        .and_then(Path::parent)
        .and_then(Path::file_name);
    dir.map_or("unknown".into(), |d| d.to_string_lossy().into_owned())
}

fn hostname() -> String {
    std::process::Command::new("hostname")
        .arg("-s")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".to_string())
}

/// Child: one model, all conditions. JSONL on stdout, progress on stderr.
fn run_job(job: &str, args: &Args) -> anyhow::Result<()> {
    // The pack manager needs a runtime context only to download missing
    // packs; enter one for the whole job.
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()?;
    let _enter = rt.enter();
    let packs = Arc::new(PackManager::new());
    match job {
        "moonshine" => bench_stt(job, SttModel::Moonshine, TinyAsrDecode::Live, packs, args),
        "parakeet" => bench_stt(job, SttModel::Parakeet, TinyAsrDecode::Live, packs, args),
        "tinyasr" => bench_stt(job, tinyasr_en()?, TinyAsrDecode::Live, packs, args),
        "tinyasr-padded" => bench_stt(job, tinyasr_en()?, TinyAsrDecode::Padded, packs, args),
        "tinylid" => bench_lid(packs, args),
        "tts" => bench_tts(packs, args),
        "omnilingual" => bench_omnilingual(args),
        other => anyhow::bail!("unknown job {other}"),
    }
}

/// Somali through the service's own recording path, over a throwaway model
/// root that points at the unpacked model in `--data`.
fn bench_omnilingual(args: &Args) -> anyhow::Result<()> {
    let data = args.data.canonicalize()?;
    let root = tempfile::tempdir()?;
    let pack = root.path().join(omnilingual_pack_name());
    std::fs::create_dir_all(&pack)?;
    let model = data.join("model").join(omnilingual_dir());
    anyhow::ensure!(model.is_dir(), "{} is missing", model.display());
    #[cfg(unix)]
    std::os::unix::fs::symlink(&model, pack.join(omnilingual_dir()))?;
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(&model, pack.join(omnilingual_dir()))?;
    std::fs::write(
        pack.join(format!(".{}.tar.bz2.extracted", omnilingual_dir())),
        b"ok\n",
    )?;
    // Nothing answers at this base, so nothing can be downloaded.
    let base = Some("http://127.0.0.1:9".to_string());
    let packs = PackManager::with_options(root.path().to_path_buf(), base, true);
    let engine = SttEngine::new(Arc::new(packs));
    let model = engine.select(None, "so")?;
    anyhow::ensure!(model == SttModel::Omnilingual("so"), "chose {model:?}");

    let tsv = std::fs::read_to_string(data.join("dl/dev.tsv"))?;
    let refs: BTreeMap<&str, &str> = tsv
        .lines()
        .filter_map(|line| {
            let mut columns = line.split('\t').skip(1);
            Some((columns.next()?, columns.next()?))
        })
        .collect();
    let mut files: Vec<PathBuf> = Vec::new();
    let mut dirs = vec![data.join("clips")];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(dir)? {
            let path = entry?.path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().is_some_and(|e| e == "wav") {
                files.push(path);
            }
        }
    }
    files.sort();
    files.truncate(args.limit.unwrap_or(usize::MAX));

    let (mut n, mut audio, mut wall) = (0usize, 0f64, 0f64);
    let (mut words, mut word_errors, mut chars, mut char_errors) = (0, 0, 0, 0);
    let spell = |text: &str| -> Vec<char> { normalize(text).join(" ").chars().collect() };
    for path in &files {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let Some(&reference) = refs.get(name.as_ref()) else {
            continue;
        };
        // The last clip of a partial archive can be cut off.
        let samples = match load_clip(path) {
            Ok(samples) => samples,
            Err(e) => {
                eprintln!("  skipped {name}: {e}");
                continue;
            }
        };
        let t = Instant::now();
        let segments = engine.transcribe(&samples, model);
        let segments = segments.map_err(anyhow::Error::msg)?;
        wall += t.elapsed().as_secs_f64();
        let sec = samples.len() as f64 / 16_000.0;
        audio += sec;
        n += 1;
        let hyp: Vec<&str> = segments.iter().map(|s| s.text.as_str()).collect();
        let hyp = hyp.join(" ");
        let (errors, total) = word_edits(reference, &hyp);
        word_errors += errors;
        words += total;
        let spelled = spell(reference);
        char_errors += edits(&spelled, &spell(&hyp));
        chars += spelled.len();
        println!(
            "{}",
            serde_json::json!({
                "kind": "clip", "job": "omnilingual", "key": name, "sec": round2(sec),
                "pieces": segments.len(), "ref": reference, "hyp": hyp,
            })
        );
    }
    anyhow::ensure!(n > 0, "no clip in {} has a reference", data.display());
    let row = serde_json::json!({
        "kind": "stt",
        "job": "omnilingual",
        "model": model.id(),
        "n": n,
        "wer": round2(100.0 * word_errors as f64 / words as f64),
        "cer": round2(100.0 * char_errors as f64 / chars as f64),
        "rtf": round3(wall / audio),
        "peak_rss_mb": peak_rss_mb(),
        "profile": profile(),
        "threads": engine.num_threads(),
    });
    eprintln!("{row}");
    println!("{row}");
    Ok(())
}

fn tinyasr_en() -> anyhow::Result<SttModel> {
    Ok(SttModel::for_language(Some("tinyasr"), "en")?)
}

/// 16 kHz mono samples of a clip.
fn load_clip(path: &Path) -> anyhow::Result<Vec<f32>> {
    let (raw, rate) = decode_wav(&std::fs::read(path)?)?;
    Ok(resample_to_16k(&raw, rate))
}

/// The language detector on the (English) clips, among the languages of the
/// installed TinyASR packs. Times include loading it, as a request does.
fn bench_lid(packs: Arc<PackManager>, args: &Args) -> anyhow::Result<()> {
    let english = PackManager::tinyasr_english_pack().expect("an English pack in the catalog");
    packs.ensure_blocking(english).map_err(anyhow::Error::msg)?;
    let engine = SttEngine::new(packs);
    for &(cond, dir, raw8k) in CONDITIONS {
        let files = list_wavs(&args.data.join(dir), raw8k, args.limit)?;
        let (mut picked_en, mut ms) = (0usize, Vec::new());
        for path in &files {
            let samples = load_clip(path)?;
            let t = Instant::now();
            let language = match engine.detect_language(&samples) {
                Ok(model) => model.language(),
                Err(SttError::LanguageUnknown) => None,
                Err(e) => return Err(e.into()),
            };
            ms.push(t.elapsed().as_secs_f64() * 1000.0);
            if language == Some("en") {
                picked_en += 1;
            } else {
                eprintln!("  {cond}/{} detected as {language:?}", utt_key(path));
            }
        }
        let row = serde_json::json!({
            "kind": "lid",
            "cond": cond,
            "n": files.len(),
            "picked_en": picked_en,
            "p50_ms": percentile(&mut ms, 50.0).round(),
            "peak_rss_mb": peak_rss_mb(),
            "profile": profile(),
        });
        eprintln!("{row}");
        println!("{row}");
    }
    Ok(())
}

fn bench_stt(
    job: &str,
    model: SttModel,
    decode: TinyAsrDecode,
    packs: Arc<PackManager>,
    args: &Args,
) -> anyhow::Result<()> {
    let refs: BTreeMap<String, String> =
        serde_json::from_slice(&std::fs::read(args.data.join("refs.json"))?)?;
    let engine = Arc::new(SttEngine::new(packs).with_tinyasr_decode(decode));
    let load = Instant::now();
    engine.prepare(model).map_err(anyhow::Error::msg)?;
    // The engine may stay on Moonshine when TinyASR fails; never score that.
    anyhow::ensure!(engine.is_ready(model), "{} did not load", model.id());
    eprintln!("{job} loaded in {:?}", load.elapsed());

    for &(cond, dir, raw8k) in CONDITIONS {
        let files = list_wavs(&args.data.join(dir), raw8k, args.limit)?;
        let (mut edits, mut stream_edits, mut ref_words) = (0usize, 0usize, 0usize);
        let mut digit_clips = 0usize;
        let mut fin_ms = Vec::new();
        let (mut proc_secs, mut audio_secs) = (0f64, 0f64);
        for path in &files {
            let key = utt_key(path);
            let Some(reference) = refs.get(&key) else {
                continue;
            };
            let samples = load_clip(path)?;
            let dur = samples.len() as f64 / 16_000.0;

            // Batch: RTF + the transcript scored for WER.
            let t = Instant::now();
            let segments = engine
                .transcribe(&samples, model)
                .map_err(anyhow::Error::msg)?;
            proc_secs += t.elapsed().as_secs_f64();
            audio_secs += dur;
            let hyp = segments
                .iter()
                .map(|s| s.text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            let (e, n) = word_edits(reference, &hyp);
            edits += e;
            ref_words += n;

            // Streaming: finalisation latency after the last sample.
            let mut stream = engine.stream(model).map_err(anyhow::Error::msg)?;
            let chunks: Vec<&[f32]> = samples.chunks(1_600).collect();
            let (last, rest) = chunks.split_last().expect("non-empty audio");
            let mut events = Vec::new();
            for c in rest {
                events.extend(stream.feed(c));
            }
            let t = Instant::now();
            events.extend(stream.feed(last));
            events.extend(stream.finish());
            fin_ms.push(t.elapsed().as_secs_f64() * 1000.0);
            let mut finals = Vec::new();
            for event in events {
                match event {
                    SttEvent::Final(segment) => finals.push(segment.text),
                    SttEvent::Partial(_) => {}
                    SttEvent::Failed(e) => anyhow::bail!("{cond}/{key}: {e}"),
                }
            }
            let stream_hyp = finals.join(" ");
            stream_edits += word_edits(reference, &stream_hyp).0;
            digit_clips += usize::from(hyp.contains(|c: char| c.is_ascii_digit()));
            let clip = serde_json::json!({
                "kind": "clip",
                "job": job,
                "cond": cond,
                "key": &key,
                "ref": reference,
                "hyp": &hyp,
                "stream_hyp": stream_hyp,
            });
            println!("{clip}");
            if e > 0 && std::env::var_os("BENCH_VERBOSE").is_some() {
                eprintln!("  {cond}/{key} edits={e}/{n}\n    ref: {reference}\n    hyp: {hyp}");
            }
        }
        let row = serde_json::json!({
            "kind": "stt",
            "job": job,
            "model": model.id(),
            "cond": cond,
            "n": fin_ms.len(),
            "wer": round2(100.0 * edits as f64 / ref_words.max(1) as f64),
            "stream_wer": round2(100.0 * stream_edits as f64 / ref_words.max(1) as f64),
            "digit_clips": digit_clips,
            "fin_p50_ms": percentile(&mut fin_ms, 50.0).round(),
            "fin_p95_ms": percentile(&mut fin_ms, 95.0).round(),
            "rtf": round3(proc_secs / audio_secs.max(1e-9)),
            "peak_rss_mb": peak_rss_mb(),
            "profile": profile(),
            "threads": args.threads,
        });
        eprintln!("{row}");
        println!("{row}");
    }
    Ok(())
}

fn bench_tts(packs: Arc<PackManager>, args: &Args) -> anyhow::Result<()> {
    let engine = TtsEngine::new(packs);
    let load = Instant::now();
    engine.prepare().map_err(anyhow::Error::msg)?;
    eprintln!("kokoro loaded in {:?}", load.elapsed());
    // Warm-up (first inference allocates arenas); not counted.
    engine
        .synthesize("Warm up.", None, None)
        .map_err(anyhow::Error::msg)?;

    let mut ttfa = Vec::new();
    let (mut proc_secs, mut audio_secs) = (0f64, 0f64);
    for text in TTS_SENTENCES {
        let t = Instant::now();
        let mut first = None;
        engine
            .synthesize_stream(text, None, None, |_, _, samples, rate| {
                first.get_or_insert(t.elapsed().as_secs_f64() * 1000.0);
                audio_secs += samples.len() as f64 / rate as f64;
                true
            })
            .map_err(anyhow::Error::msg)?;
        proc_secs += t.elapsed().as_secs_f64();
        ttfa.push(first.unwrap_or(0.0));
    }
    // Kokoro runs in the allternit-tts child: stop it (drop = kill + wait)
    // so its peak RSS is reported through RUSAGE_CHILDREN.
    drop(engine);
    let child_rss = peak_rss_children_mb();
    let max = ttfa.iter().cloned().fold(0.0, f64::max);
    let row = serde_json::json!({
        "kind": "tts",
        "model": "kokoro-multi-lang-v1_0 (fp32, allternit-tts)",
        "n": ttfa.len(),
        "ttfa_p50_ms": percentile(&mut ttfa, 50.0).round(),
        "ttfa_p95_ms": percentile(&mut ttfa, 95.0).round(),
        "ttfa_max_ms": max.round(),
        "rtf": round3(proc_secs / audio_secs.max(1e-9)),
        "peak_rss_mb": peak_rss_mb(),
        "profile": profile(),
        "child_peak_rss_mb": child_rss,
        "threads": args.threads,
    });
    eprintln!("{row}");
    println!("{row}");
    Ok(())
}

/// Peak RSS of reaped child processes in MB (None on Windows).
fn peak_rss_children_mb() -> Option<f64> {
    #[cfg(unix)]
    {
        let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
        if unsafe { libc::getrusage(libc::RUSAGE_CHILDREN, &mut usage) } != 0 {
            return None;
        }
        let raw = usage.ru_maxrss as f64;
        let bytes = if cfg!(target_os = "macos") {
            raw
        } else {
            raw * 1024.0
        };
        Some((bytes / 1_048_576.0).round())
    }
    #[cfg(not(unix))]
    {
        None
    }
}

fn list_wavs(dir: &Path, raw8k: bool, limit: Option<usize>) -> anyhow::Result<Vec<PathBuf>> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            name.ends_with(".wav") && name.ends_with(".8k.wav") == raw8k
        })
        .collect();
    out.sort();
    if let Some(l) = limit {
        out.truncate(l);
    }
    Ok(out)
}

/// `u07.8k.wav` / `u07.wav` -> `u07`.
fn utt_key(path: &Path) -> String {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    name.split('.').next().unwrap_or("").to_string()
}

fn normalize(text: &str) -> Vec<String> {
    text.to_lowercase()
        .replace(['-', '\u{2013}', '\u{2014}'], " ")
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect::<String>()
        .split_whitespace()
        .map(str::to_string)
        .collect()
}

/// (word edit distance, reference word count).
fn word_edits(reference: &str, hypothesis: &str) -> (usize, usize) {
    let r = normalize(reference);
    (edits(&r, &normalize(hypothesis)), r.len())
}

/// Edit distance between two sequences.
fn edits<T: PartialEq>(r: &[T], h: &[T]) -> usize {
    let mut prev: Vec<usize> = (0..=h.len()).collect();
    for i in 1..=r.len() {
        let mut cur = vec![i; h.len() + 1];
        for j in 1..=h.len() {
            let sub = prev[j - 1] + usize::from(r[i - 1] != h[j - 1]);
            cur[j] = sub.min(prev[j] + 1).min(cur[j - 1] + 1);
        }
        prev = cur;
    }
    prev[h.len()]
}

/// For every reference word, whether the hypothesis has a word in its place
/// (right or wrong). `false`: the word was left out.
fn words_present(reference: &[String], hypothesis: &[String]) -> Vec<bool> {
    let (n, m) = (reference.len(), hypothesis.len());
    let mut cost = vec![vec![0usize; m + 1]; n + 1];
    for i in 0..=n {
        for j in 0..=m {
            cost[i][j] = if i == 0 || j == 0 {
                i + j
            } else {
                let sub = cost[i - 1][j - 1] + usize::from(reference[i - 1] != hypothesis[j - 1]);
                sub.min(cost[i - 1][j] + 1).min(cost[i][j - 1] + 1)
            };
        }
    }
    let mut present = vec![false; n];
    let (mut i, mut j) = (n, m);
    while i > 0 && j > 0 {
        let sub = cost[i - 1][j - 1] + usize::from(reference[i - 1] != hypothesis[j - 1]);
        if cost[i][j] == sub {
            present[i - 1] = true;
            i -= 1;
            j -= 1;
        } else if cost[i][j] == cost[i - 1][j] + 1 {
            i -= 1;
        } else {
            j -= 1;
        }
    }
    present
}

/// Phrases of [`DROPPED_WORDS`] or more words that `hypothesis` left out and
/// `baseline` did not.
fn dropped_phrases(reference: &str, hypothesis: &str, baseline: &str) -> Vec<String> {
    let words = normalize(reference);
    let here = words_present(&words, &normalize(hypothesis));
    let there = words_present(&words, &normalize(baseline));
    let lost: Vec<usize> = (0..words.len()).filter(|&i| !here[i] && there[i]).collect();
    lost.chunk_by(|a, b| a + 1 == *b)
        .filter(|run| run.len() >= DROPPED_WORDS)
        .map(|run| words[run[0]..=run[run.len() - 1]].join(" "))
        .collect()
}

/// One `dropped` row per job and condition, compared with Moonshine.
fn dropped_rows(rows: &[serde_json::Value]) -> Vec<serde_json::Value> {
    let text = |row: &serde_json::Value, k: &str| row[k].as_str().unwrap_or_default().to_string();
    let clips: Vec<_> = rows.iter().filter(|r| r["kind"] == "clip").collect();
    let baseline: BTreeMap<(String, String), &serde_json::Value> = clips
        .iter()
        .filter(|r| r["job"] == "moonshine")
        .map(|&r| ((text(r, "cond"), text(r, "key")), r))
        .collect();
    // (job, cond) -> phrases lost in `hyp` and in `stream_hyp`
    let mut lost: BTreeMap<(String, String), [Vec<serde_json::Value>; 2]> = BTreeMap::new();
    for clip in clips.iter().filter(|r| r["job"] != "moonshine") {
        let (cond, key) = (text(clip, "cond"), text(clip, "key"));
        let Some(moonshine) = baseline.get(&(cond.clone(), key.clone())) else {
            continue;
        };
        let found = lost.entry((text(clip, "job"), cond)).or_default();
        for (found, hyp) in found.iter_mut().zip(["hyp", "stream_hyp"]) {
            let (here, there) = (text(clip, hyp), text(moonshine, hyp));
            for words in dropped_phrases(&text(clip, "ref"), &here, &there) {
                found.push(serde_json::json!({ "key": &key, "words": words }));
            }
        }
    }
    lost.into_iter()
        .map(|((job, cond), [batch, stream])| {
            serde_json::json!({
                "kind": "dropped",
                "job": job,
                "cond": cond,
                "vs": "moonshine",
                "batch": batch,
                "stream": stream,
            })
        })
        .collect()
}

fn percentile(v: &mut [f64], p: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let idx = ((p / 100.0) * (v.len() - 1) as f64).round() as usize;
    v[idx.min(v.len() - 1)]
}

fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

fn round3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

/// Peak resident set size of this process in MB (None on Windows).
fn peak_rss_mb() -> Option<f64> {
    #[cfg(unix)]
    {
        let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
        if unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) } != 0 {
            return None;
        }
        let raw = usage.ru_maxrss as f64;
        // macOS reports bytes, Linux kilobytes.
        let bytes = if cfg!(target_os = "macos") {
            raw
        } else {
            raw * 1024.0
        };
        Some((bytes / 1_048_576.0).round())
    }
    #[cfg(not(unix))]
    {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wer_normalisation() {
        assert_eq!(word_edits("Hello, world!", "hello world"), (0, 2));
        assert_eq!(word_edits("well-known fact", "well known fact"), (0, 3));
        assert_eq!(word_edits("a b c", "a x c d"), (2, 3));
        assert_eq!(word_edits("yes no", "Yes\u{2014}no."), (0, 2));
    }

    #[test]
    fn a_dropped_phrase_counts_only_when_moonshine_kept_it() {
        let reference = "one two three four five six seven eight";
        // Moonshine gets a word wrong in the middle: it still heard the phrase.
        let moonshine = "one two tree four five six seven eight";
        let lost = "one seven eight";
        let want = vec!["two three four five six".to_string()];
        assert_eq!(dropped_phrases(reference, lost, moonshine), want);
        assert!(dropped_phrases(reference, lost, lost).is_empty());
        let three = "one two three seven eight";
        assert!(dropped_phrases(reference, three, moonshine).is_empty());
        // Wrong words are errors, not a dropped phrase.
        let wrong = "one a b c d six seven eight";
        assert!(dropped_phrases(reference, wrong, moonshine).is_empty());
    }
}
