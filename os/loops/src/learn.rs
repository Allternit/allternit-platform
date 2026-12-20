//! Learn loop (plan step 160): trace collection -> curation -> LoRA job spec -> a plan run by the
//! FAKE trainer only. Nothing here trains, downloads weights, or touches a model (Eoj's rule: no
//! real training runs, dry-run / fake engine only). [`RealTrainer`] returns "unsupported".
//!
//! Trace contract (for the step that writes them; allternit-api does not log requests today, so
//! this is a new writer, not something that exists yet):
//! - Directory `/state/traces/` (mode 0750, group 903 so the loops uid 904 reads it through its
//!   supplementary group; the writer is allternit-api, uid 903, or a model-service shim).
//! - One file per UTC day, `YYYY-MM-DD.jsonl`, append-only, one JSON object per line:
//!   `{"v":1,"at":<unix secs>,"role":"router|coder|...","prompt":"...","response":"...",`
//!   ` "ok":true|false (optional),"score":0.0..1.0 (optional, from the Evaluator)}`
//! - Only requests the person allowed to be kept; a request with no consent never lands here.
//!
//! Curation ([`curate`]), in this order: drop lines that do not parse or lack role/prompt/response
//! (`bad`); drop `ok:false` or `score < MIN_SCORE` (`low`); drop empty or over [`MAX_CHARS`]
//! (`size`); drop PII- or secret-looking text (`pii`, simple rules in [`looks_private`]); drop
//! exact duplicates of the normalised prompt+response, SHA-256 (`dup`); keep the newest
//! [`MAX_EXAMPLES`]. The curated file is JSONL `{"role","prompt","response"}`.
//!
//! Job spec ([`job_spec`]): JSON `{v, id, kind:"lora", dry_run, base_model:{role,file},
//! data:{path,examples,sha256}, hyperparams:{...}, output:{adapter_dir}, requires:{admission,
//! evaluator_gate}}`. An adapter changes weights, so using it needs os/authority admission and
//! has to pass the improve loop's eval and shadow gates as a candidate; the learn loop never
//! activates anything.

use crate::Receipts;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::path::Path;

pub const TRACES: &str = "/state/traces";
pub const OUT: &str = "/state/loops/learn";
pub const MIN_SCORE: f64 = 0.8;
pub const MAX_CHARS: usize = 8000;
pub const MAX_EXAMPLES: usize = 2000;
/// Fewer curated examples than this and the plan is not worth a training run.
pub const MIN_EXAMPLES: usize = 3;

#[derive(Debug, Clone, PartialEq)]
pub struct Example {
    pub at: u64,
    pub role: String,
    pub prompt: String,
    pub response: String,
}

#[derive(Debug, Default, PartialEq)]
pub struct Stats {
    pub read: usize,
    pub bad: usize,
    pub low: usize,
    pub size: usize,
    pub pii: usize,
    pub dup: usize,
    pub kept: usize,
}

/// Simple rules, on purpose conservative (a false positive only drops one example): an email
/// address, a phone- or card-like digit run (10+ digits ignoring spaces, dashes, dots, parens,
/// plus), a US SSN shape, a key or credential marker, a private key block.
pub fn looks_private(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    for m in ["-----begin", "api_key", "apikey", "api-key", "password", "passwd", "secret", "bearer ", "authorization:", "sk-", "ghp_", "xoxb-", "akia"] {
        if lower.contains(m) {
            return true;
        }
    }
    // email: a token with '@' that has a '.' after it
    for tok in text.split_whitespace() {
        if let Some(at) = tok.find('@') {
            if at > 0 && tok[at + 1..].contains('.') {
                return true;
            }
        }
    }
    // digit runs, allowing separators between digits
    let mut digits = 0usize;
    let mut gap = 0usize;
    for c in text.chars() {
        if c.is_ascii_digit() {
            digits += 1;
            gap = 0;
        } else if matches!(c, ' ' | '-' | '.' | '(' | ')' | '+') && digits > 0 {
            gap += 1;
            if gap > 2 {
                digits = 0;
                gap = 0;
            }
        } else {
            digits = 0;
            gap = 0;
        }
        if digits >= 10 {
            return true;
        }
    }
    // ddd-dd-dddd
    let b = text.as_bytes();
    b.windows(11).any(|w| {
        w.iter().enumerate().all(|(i, c)| if i == 3 || i == 6 { *c == b'-' } else { c.is_ascii_digit() })
    })
}

fn norm(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_ascii_lowercase()
}

/// Parse and curate raw trace lines.
pub fn curate(lines: &[String]) -> (Vec<Example>, Stats) {
    let mut st = Stats::default();
    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<Example> = Vec::new();
    for line in lines.iter().filter(|l| !l.trim().is_empty()) {
        st.read += 1;
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            st.bad += 1;
            continue;
        };
        let get = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
        let (Some(role), Some(prompt), Some(response)) = (get("role"), get("prompt"), get("response")) else {
            st.bad += 1;
            continue;
        };
        if v.get("ok").and_then(Value::as_bool) == Some(false) || v.get("score").and_then(Value::as_f64).map_or(false, |s| s < MIN_SCORE) {
            st.low += 1;
            continue;
        }
        if prompt.trim().is_empty() || response.trim().is_empty() || prompt.len() + response.len() > MAX_CHARS {
            st.size += 1;
            continue;
        }
        if looks_private(&prompt) || looks_private(&response) {
            st.pii += 1;
            continue;
        }
        let key: String = Sha256::digest(format!("{}\n{}", norm(&prompt), norm(&response)).as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
        if !seen.insert(key) {
            st.dup += 1;
            continue;
        }
        out.push(Example { at: v.get("at").and_then(Value::as_u64).unwrap_or(0), role, prompt, response });
    }
    if out.len() > MAX_EXAMPLES {
        out.sort_by(|a, b| b.at.cmp(&a.at));
        out.truncate(MAX_EXAMPLES);
        out.sort_by_key(|e| e.at);
    }
    st.kept = out.len();
    (out, st)
}

/// The curated file's text (JSONL) and its SHA-256.
pub fn data_file(ex: &[Example]) -> (String, String) {
    let text: String = ex.iter().map(|e| format!("{}\n", json!({"role": e.role, "prompt": e.prompt, "response": e.response}))).collect();
    let sha = Sha256::digest(text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    (text, sha)
}

/// The LoRA job spec. `base_file` is read from the active registry when there is one.
pub fn job_spec(id: &str, base_role: &str, base_file: Option<&str>, data_path: &str, examples: usize, data_sha: &str, out_dir: &str) -> Value {
    json!({
        "v": 1,
        "id": id,
        "kind": "lora",
        "dry_run": true,
        "base_model": {"role": base_role, "file": base_file.unwrap_or("unresolved (dry run)")},
        "data": {"path": data_path, "format": "jsonl role/prompt/response", "examples": examples, "sha256": data_sha},
        "hyperparams": {
            "rank": 16, "alpha": 32, "dropout": 0.05, "learning_rate": 0.0002, "epochs": 2,
            "batch_size": 4, "max_seq_len": 2048,
            "target_modules": ["q_proj", "k_proj", "v_proj", "o_proj"]
        },
        "output": {"adapter_dir": format!("{out_dir}/{id}")},
        "requires": {"admission": "required", "evaluator_gate": "improve"},
    })
}

pub trait Trainer {
    /// Returns the plan lines it would act on. A real trainer would start training here.
    fn run(&mut self, spec: &Value) -> Result<Vec<String>, String>;
}

/// Not wired, and not to be: real training is outside the rules for now.
pub struct RealTrainer;

impl Trainer for RealTrainer {
    fn run(&mut self, _spec: &Value) -> Result<Vec<String>, String> {
        Err("unsupported: real LoRA training is not wired (dry-run only)".into())
    }
}

/// Validates the spec and describes the run; trains nothing, reads no weights.
pub struct FakeTrainer;

impl Trainer for FakeTrainer {
    fn run(&mut self, spec: &Value) -> Result<Vec<String>, String> {
        let n = spec.pointer("/data/examples").and_then(Value::as_u64).ok_or("spec has no data.examples")?;
        if n < MIN_EXAMPLES as u64 {
            return Err(format!("only {n} curated examples, need {MIN_EXAMPLES}"));
        }
        if spec.get("dry_run") != Some(&Value::Bool(true)) {
            return Err("fake trainer only runs dry_run specs".into());
        }
        let rank = spec.pointer("/hyperparams/rank").and_then(Value::as_u64).ok_or("spec has no hyperparams.rank")?;
        let epochs = spec.pointer("/hyperparams/epochs").and_then(Value::as_u64).ok_or("spec has no hyperparams.epochs")?;
        let bs = spec.pointer("/hyperparams/batch_size").and_then(Value::as_u64).filter(|b| *b > 0).ok_or("spec has no hyperparams.batch_size")?;
        let steps = (n + bs - 1) / bs * epochs;
        Ok(vec![
            format!("plan: lora rank={rank} on {} examples, {epochs} epochs, {steps} steps (not run)", n),
            format!("plan: adapter would be written to {}", spec.pointer("/output/adapter_dir").and_then(Value::as_str).unwrap_or("?")),
            "plan: the adapter needs os/authority admission and the improve loop's gates before any use".to_string(),
        ])
    }
}

/// Built-in traces for a dry run when `/state/traces` has nothing (CI): good lines plus one of
/// each thing curation must drop.
pub fn sample_traces() -> Vec<String> {
    let l = |at: u64, role: &str, p: &str, r: &str, extra: &str| format!("{{\"v\":1,\"at\":{at},\"role\":\"{role}\",\"prompt\":\"{p}\",\"response\":\"{r}\"{extra}}}");
    vec![
        l(1, "router", "Which role reads this scanned page aloud?", "tts", ",\"score\":0.95"),
        l(2, "router", "Which role turns this recording into text?", "asr", ",\"ok\":true"),
        l(3, "coder", "Show disk use of /state/models.", "{\\\"tool\\\":\\\"shell\\\",\\\"command\\\":\\\"du -sh /state/models\\\"}", ""),
        l(4, "coder", "Count lines in /state/loops/receipts.jsonl.", "{\\\"tool\\\":\\\"shell\\\",\\\"command\\\":\\\"wc -l /state/loops/receipts.jsonl\\\"}", ",\"score\":0.9"),
        l(5, "router", "Which role turns this recording into text?", "asr", ""),
        l(6, "router", "Email jane.doe@example.com the report.", "sent", ""),
        l(7, "router", "Call 612 555 0142 now.", "dialing", ""),
        l(8, "router", "A low scored answer.", "bad", ",\"score\":0.2"),
        "not json at all".to_string(),
    ]
}

fn read_traces(dir: &Path) -> Vec<String> {
    let mut files: Vec<_> = std::fs::read_dir(dir).map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.extension().map_or(false, |x| x == "jsonl")).collect()).unwrap_or_default();
    files.sort();
    files.iter().flat_map(|p| std::fs::read_to_string(p).unwrap_or_default().lines().map(str::to_string).collect::<Vec<_>>()).collect()
}

/// `allternit-loops learn --dry-run [--traces DIR] [--out DIR] [--receipts F]`. Prints
/// `learn: dry-run plan ok` when the plan is sound. Without `--dry-run` it refuses (exit 1).
pub fn cli(args: &[String]) -> i32 {
    let (mut dry, mut traces, mut out, mut receipts) = (false, TRACES.to_string(), OUT.to_string(), crate::RECEIPTS.to_string());
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let r: Result<(), String> = match a.as_str() {
            "--dry-run" => {
                dry = true;
                Ok(())
            }
            "--traces" => it.next().map(|v| traces = v.clone()).ok_or("--traces needs a value".to_string()),
            "--out" => it.next().map(|v| out = v.clone()).ok_or("--out needs a value".to_string()),
            "--receipts" => it.next().map(|v| receipts = v.clone()).ok_or("--receipts needs a value".to_string()),
            other => Err(format!("unknown argument {other}")),
        };
        if let Err(e) = r {
            eprintln!("learn: {e}");
            return 2;
        }
    }
    if !dry {
        println!("learn: unsupported ({})", RealTrainer.run(&Value::Null).unwrap_err());
        return 1;
    }
    let mut lines = read_traces(Path::new(&traces));
    if lines.is_empty() {
        println!("learn: no traces in {traces}, using the built-in sample");
        lines = sample_traces();
    }
    let (examples, st) = curate(&lines);
    println!("learn: traces read={} kept={} bad={} low={} size={} pii={} dup={}", st.read, st.kept, st.bad, st.low, st.size, st.pii, st.dup);
    let (text, sha) = data_file(&examples);
    let id = format!("lora-{}", &sha[..12]);
    let data_path = format!("{out}/{id}.data.jsonl");
    let registry = std::fs::read(Path::new(crate::MODELS).join("registry.json")).ok().and_then(|b| crate::improve::parse_registry(&b));
    let base_file = registry.as_ref().and_then(|r| r.roles.iter().find(|x| x.0 == "router").map(|x| x.1.clone()));
    let spec = job_spec(&id, "router", base_file.as_deref(), &data_path, examples.len(), &sha, &out);
    let spec_path = format!("{out}/{id}.job.json");
    // Best effort: /state/loops/learn may not exist (state=none boots).
    match std::fs::create_dir_all(&out).and_then(|_| std::fs::write(&data_path, &text)).and_then(|_| std::fs::write(&spec_path, spec.to_string())) {
        Ok(()) => println!("learn: job spec {spec_path}"),
        Err(e) => println!("learn: job spec not written ({e}); plan only"),
    }
    match FakeTrainer.run(&spec) {
        Ok(plan) => {
            for p in plan {
                println!("learn: {p}");
            }
            Receipts::open(Path::new(&receipts)).write("learn-plan", &format!("id={id} examples={} sha256={sha}", examples.len()), "dry-run plan ok; nothing trained", true);
            println!("learn: dry-run plan ok");
            0
        }
        Err(e) => {
            println!("learn: plan FAIL ({e})");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heal;

    #[test]
    fn private_text_is_caught() {
        for t in ["mail me at jane@example.com", "call 612-555-0142", "+1 (612) 555 0142", "card 4111 1111 1111 1111", "ssn 123-45-6789", "my password is x", "key sk-abc123", "-----BEGIN PRIVATE KEY-----"] {
            assert!(looks_private(t), "{t}");
        }
        for t in ["du -sh /state/models", "built in 2026 with 3 retries", "version 1.2.3 build 456", "user@host", "wc -l file"] {
            assert!(!looks_private(t), "{t}");
        }
    }

    #[test]
    fn curation_drops_dedupes_and_caps() {
        let (ex, st) = curate(&sample_traces());
        assert_eq!(st, Stats { read: 9, bad: 1, low: 1, size: 0, pii: 2, dup: 1, kept: 4 });
        assert_eq!(ex.len(), 4);
        // cap keeps the newest
        let many: Vec<String> = (0..MAX_EXAMPLES + 10).map(|i| format!("{{\"at\":{i},\"role\":\"r\",\"prompt\":\"p{i}\",\"response\":\"x{i}\"}}")).collect();
        let (ex, st) = curate(&many);
        assert_eq!(ex.len(), MAX_EXAMPLES);
        assert_eq!(st.kept, MAX_EXAMPLES);
        assert_eq!(ex.first().unwrap().at, 10);
        // oversize
        let big = format!("{{\"role\":\"r\",\"prompt\":\"{}\",\"response\":\"x\"}}", "a".repeat(MAX_CHARS));
        assert_eq!(curate(&[big]).1.size, 1);
    }

    #[test]
    fn dry_run_plan_is_ok_and_trains_nothing() {
        let (ex, _) = curate(&sample_traces());
        let (text, sha) = data_file(&ex);
        assert_eq!(text.lines().count(), 4);
        let spec = job_spec("lora-x", "router", None, "/state/loops/learn/x.jsonl", ex.len(), &sha, "/state/loops/learn");
        assert_eq!(spec["dry_run"], true);
        assert_eq!(spec["requires"]["admission"], "required");
        let plan = FakeTrainer.run(&spec).unwrap();
        assert!(plan[0].contains("(not run)"));
        assert_eq!(heal::admission_note("learn-plan"), "required");
        assert!(RealTrainer.run(&spec).is_err());
        println!("learn: dry-run plan ok");
    }

    #[test]
    fn too_few_examples_fail_the_plan() {
        let spec = job_spec("x", "router", None, "p", 1, "s", "o");
        assert!(FakeTrainer.run(&spec).is_err());
    }
}
