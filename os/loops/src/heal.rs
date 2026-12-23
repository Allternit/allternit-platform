//! Heal loop decisions (plan step 158). Pure: events in, actions out; the I/O is in main.rs.
//!
//! 1. The `desktop` service crashes [`CRASH_LIMIT`] times within [`CRASH_WINDOW_MS`] (PID 1's
//!    monotonic clock) -> [`Action::DesktopFallback`]: PID 1 stops the desktop and starts the
//!    Gizzi TUI (`heal-desktop-fallback`). Once per boot.
//! 2. `/state` low (`disk_low`) -> [`Action::ClearCache`] (`heal-clear-cache`), at most once per
//!    [`CACHE_COOLDOWN_MS`]. Only paths [`clearable`] allows are ever deleted.
//! 3. The active model pack slot is broken (registry files missing or the wrong size,
//!    `complete.json` gone) or the `model` service crashes [`CRASH_LIMIT`] times within the window
//!    -> [`Action::PackRollback`] to the registry's `previous` slot (`pack-switch <slot>`). Once
//!    per boot, so two broken slots never flap.
//!
//! Admission: none of these change code or weights the person has not already approved. A
//! fallback stops one installed service and starts another; a cache clear deletes regenerable
//! files; a rollback re-activates a slot whose signed manifest was admitted when it was
//! installed, and `allternit-pack switch` checks its signature and sizes again. New code or new
//! weights (an update, a pack install, the improve loop's promotions in step 159) always go
//! through os/authority `admit`. Every heal action still gets a receipt ([`receipt_line`]).

use allternit_init::events::{Envelope, Event};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::path::{Component, Path};

pub const CRASH_LIMIT: usize = 3;
pub const CRASH_WINDOW_MS: u64 = 5 * 60 * 1000;
pub const CACHE_COOLDOWN_MS: u64 = 30 * 60 * 1000;
/// A `.part` download in a non-active pack slot is cleared only when this old (paused for a week).
pub const PART_MIN_AGE_SECS: u64 = 7 * 86_400;
/// `/state/tmp` entries are cleared when this old.
pub const TMP_MIN_AGE_SECS: u64 = 86_400;
/// Chromium/Electron cache directories inside `/state/desktop/.config/<app>/` (regenerated on
/// the next start). Nothing else under `.config` is ever touched.
pub const DESKTOP_CACHE_DIRS: &[&str] =
    &["Cache", "Code Cache", "GPUCache", "DawnCache", "DawnGraphiteCache", "DawnWebGPUCache", "GrShaderCache", "ShaderCache"];
pub const DESKTOP_SERVICE: &str = allternit_init::control::DESKTOP_SERVICE;
pub const MODEL_SERVICE: &str = "model";
pub const GENESIS: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// The last `limit` crash times; fires when all of them fit in `window_ms`.
#[derive(Debug, Clone)]
pub struct CrashWindow {
    limit: usize,
    window_ms: u64,
    times: VecDeque<u64>,
}

impl CrashWindow {
    pub fn new(limit: usize, window_ms: u64) -> Self {
        CrashWindow { limit: limit.max(1), window_ms, times: VecDeque::new() }
    }

    /// Record a crash at `at_ms`; true when this makes `limit` crashes within the window.
    pub fn record(&mut self, at_ms: u64) -> bool {
        self.times.push_back(at_ms);
        while self.times.len() > self.limit {
            self.times.pop_front();
        }
        match self.times.front() {
            Some(first) if self.times.len() == self.limit => at_ms.saturating_sub(*first) <= self.window_ms,
            _ => false,
        }
    }

    pub fn clear(&mut self) {
        self.times.clear();
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    DesktopFallback { crashes: usize },
    ClearCache { free_bytes: u64, free_pct: f64 },
    PackRollback { from: String, to: String, reason: String },
}

impl Action {
    pub fn name(&self) -> &'static str {
        match self {
            Action::DesktopFallback { .. } => "desktop-fallback",
            Action::ClearCache { .. } => "clear-cache",
            Action::PackRollback { .. } => "pack-rollback",
        }
    }
}

/// The heal loop's state for one boot.
#[derive(Debug, Clone)]
pub struct Heal {
    desktop: CrashWindow,
    model: CrashWindow,
    fell_back: bool,
    model_failing: bool,
    rolled_back: bool,
    last_clear_ms: Option<u64>,
    last_seq: u64,
}

impl Default for Heal {
    fn default() -> Self {
        Heal::new()
    }
}

impl Heal {
    pub fn new() -> Self {
        Heal {
            desktop: CrashWindow::new(CRASH_LIMIT, CRASH_WINDOW_MS),
            model: CrashWindow::new(CRASH_LIMIT, CRASH_WINDOW_MS),
            fell_back: false,
            model_failing: false,
            rolled_back: false,
            last_clear_ms: None,
            last_seq: 0,
        }
    }

    /// One event in, at most one action out. Events replayed after a reconnect (seq already
    /// seen) are skipped, so a crash is never counted twice.
    pub fn on_event(&mut self, env: &Envelope) -> Option<Action> {
        if env.seq != 0 {
            if env.seq <= self.last_seq {
                return None;
            }
            self.last_seq = env.seq;
        }
        let ev = &env.event;
        if ev.is_crash_of(DESKTOP_SERVICE) {
            if !self.fell_back && self.desktop.record(env.mono_ms) {
                self.fell_back = true;
                return Some(Action::DesktopFallback { crashes: CRASH_LIMIT });
            }
            return None;
        }
        if ev.is_crash_of(MODEL_SERVICE) {
            if self.model.record(env.mono_ms) {
                self.model_failing = true;
            }
            return None;
        }
        if let Event::DiskLow { free_bytes, free_pct, .. } = ev {
            let due = self.last_clear_ms.map_or(true, |t| env.mono_ms.saturating_sub(t) >= CACHE_COOLDOWN_MS);
            if due {
                self.last_clear_ms = Some(env.mono_ms);
                return Some(Action::ClearCache { free_bytes: *free_bytes, free_pct: *free_pct });
            }
        }
        None
    }

    /// The model service hit the crash limit and no rollback has been tried yet.
    pub fn model_failing(&self) -> bool {
        self.model_failing && !self.rolled_back
    }

    /// Pack check (on start, every few minutes, after model crashes). `file_len` gives a file's
    /// size; `complete` says whether the active slot's `complete.json` exists.
    pub fn check_pack(&mut self, view: Option<&PackView>, file_len: &dyn Fn(&str) -> Option<u64>, complete: bool) -> Option<Action> {
        if self.rolled_back {
            return None;
        }
        let (from, to, reason) = pack_decision(view?, file_len, complete, self.model_failing)?;
        self.rolled_back = true;
        self.model_failing = false;
        self.model.clear();
        Some(Action::PackRollback { from, to, reason })
    }

    /// PID 1 refused or failed the action. A refused fallback may fire again after another
    /// `CRASH_LIMIT` crashes; a rollback is never retried this boot (no flapping).
    pub fn action_failed(&mut self, a: &Action) {
        if let Action::DesktopFallback { .. } = a {
            self.fell_back = false;
            self.desktop.clear();
        }
    }
}

/// What the heal loop reads from `/state/models/registry.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackView {
    pub active: String,
    pub previous: Option<String>,
    /// (path, signed size) of every role's file, no duplicates.
    pub files: Vec<(String, u64)>,
}

fn valid_slot(s: &str) -> bool {
    s == "a" || s == "b"
}

/// Parse registry.json (os/pack manifest.rs `registry`, schema 1). None for anything malformed.
pub fn parse_registry(bytes: &[u8]) -> Option<PackView> {
    let v: Value = serde_json::from_slice(bytes).ok()?;
    if v.get("schema").and_then(Value::as_u64) != Some(1) {
        return None;
    }
    let active = v.get("active").and_then(Value::as_str).filter(|s| valid_slot(s))?.to_string();
    let previous = match v.get("previous") {
        None | Some(Value::Null) => None,
        Some(Value::String(p)) if valid_slot(p) && *p != active => Some(p.clone()),
        Some(_) => return None,
    };
    let mut files: Vec<(String, u64)> = Vec::new();
    for role in v.get("roles").and_then(Value::as_object)?.values() {
        let path = role.get("path").and_then(Value::as_str)?.to_string();
        let size = role.get("size").and_then(Value::as_u64)?;
        if !files.iter().any(|(p, _)| *p == path) {
            files.push((path, size));
        }
    }
    Some(PackView { active, previous, files })
}

/// (from, to, reason) when the active slot should be rolled back to `previous`. Never without a
/// previous slot. Sizes, not hashes: hashing ~10 GB on every check is too slow; `switch`
/// re-checks the target slot's signature and sizes before it flips the registry.
pub fn pack_decision(v: &PackView, file_len: &dyn Fn(&str) -> Option<u64>, complete: bool, model_failing: bool) -> Option<(String, String, String)> {
    let to = v.previous.clone()?;
    let reason = if !complete {
        "incomplete".to_string()
    } else if let Some((path, size)) = v.files.iter().find(|(p, sz)| file_len(p.as_str()) != Some(*sz)) {
        let name = Path::new(path).file_name().and_then(|n| n.to_str()).unwrap_or("?");
        match file_len(path.as_str()) {
            None => format!("missing {name}"),
            Some(n) => format!("size {name} {n}!={size}"),
        }
    } else if model_failing {
        "model-crashes".to_string()
    } else {
        return None;
    };
    Some((v.active.clone(), to, reason))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheKind {
    ModelPart,
    Desktop,
    Tmp,
}

/// The allowlist: whether `rel` (relative to the state root, e.g. `models/b/x.gguf.part`) may be
/// deleted, given the active pack slot and the entry's age. Anything not listed is user or system
/// data and is never deleted:
///
/// - `models/<a|b>/<file>.part` in a slot that is not active, at least [`PART_MIN_AGE_SECS`] old
/// - `desktop/.cache/<entry>`
/// - `desktop/.config/<app>/<one of DESKTOP_CACHE_DIRS>`
/// - `tmp/<entry>`, at least [`TMP_MIN_AGE_SECS`] old
pub fn clearable(rel: &Path, active_slot: Option<&str>, age_secs: u64) -> Option<CacheKind> {
    let mut parts: Vec<&str> = Vec::new();
    for c in rel.components() {
        match c {
            Component::Normal(s) => parts.push(s.to_str()?),
            _ => return None,
        }
    }
    match parts.as_slice() {
        ["models", slot, file]
            if valid_slot(slot) && Some(*slot) != active_slot && file.len() > ".part".len() && file.ends_with(".part") && age_secs >= PART_MIN_AGE_SECS =>
        {
            Some(CacheKind::ModelPart)
        }
        ["desktop", ".cache", _] => Some(CacheKind::Desktop),
        ["desktop", ".config", _, dir] if DESKTOP_CACHE_DIRS.contains(dir) => Some(CacheKind::Desktop),
        ["tmp", _] if age_secs >= TMP_MIN_AGE_SECS => Some(CacheKind::Tmp),
        _ => None,
    }
}

/// Why an action needs no `admit` (written into its receipt).
pub fn admission_note(action: &str) -> &'static str {
    match action {
        "desktop-fallback" => "not required: stops one installed service and starts another; no code or weights change",
        "clear-cache" => "not required: deletes allowlisted, regenerable cache files only",
        "pack-rollback" => "not required: re-activates a slot admitted at install; allternit-pack switch re-checks signature and sizes",
        _ => "required",
    }
}

/// SHA-256 hex of a receipt line (the next line's `prev`).
pub fn line_hash(line: &str) -> String {
    Sha256::digest(line.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// One receipt line (JSON, no newline). The chain: each line carries the SHA-256 of the line
/// before it, so a removed or edited line shows. The default ledger sends this line to
/// os/authority's `receipt` call (signed, chained there) and keeps this file as the fallback
/// when the socket is down (main.rs `Receipts::write`).
pub fn receipt_line(seq: u64, at: u64, prev: &str, action: &str, detail: &str, result: &str, ok: bool) -> String {
    json!({
        "v": 1, "seq": seq, "at": at, "prev": prev, "source": "os.loops.heal",
        "action": action, "detail": detail, "result": result, "ok": ok,
        "admission": admission_note(action),
    })
    .to_string()
}

/// An inbox item for `/state/inbox/` (see os/README.md "Heal loop").
pub fn inbox_item(id: &str, at: u64, kind: &str, title: &str, body: &str) -> Value {
    json!({
        "v": 1, "id": id, "created_at": at, "source": "os.loops.heal", "kind": kind,
        "severity": "warning", "title": title, "body": body, "read": false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use allternit_init::events::Envelope;

    const MIN: u64 = 60_000;

    fn env(seq: u64, mono_ms: u64, event: Event) -> Envelope {
        Envelope { seq, mono_ms, at: 0, event }
    }
    fn crash(name: &str) -> Event {
        Event::ServiceExit { name: name.into(), code: None, signal: Some(11), uptime_ms: 100, restart: true }
    }

    #[test]
    fn crash_window_counting() {
        // Two crashes: no action.
        let mut w = CrashWindow::new(3, 5 * MIN);
        assert!(!w.record(0));
        assert!(!w.record(MIN));
        // Three within five minutes: act.
        let mut w = CrashWindow::new(3, 5 * MIN);
        assert!(!w.record(0) && !w.record(2 * MIN));
        assert!(w.record(4 * MIN));
        // Three spread over six minutes: no action.
        let mut w = CrashWindow::new(3, 5 * MIN);
        assert!(!w.record(0) && !w.record(3 * MIN));
        assert!(!w.record(6 * MIN));
        // ...but the next one makes the last three fit (3, 6, 7 min).
        assert!(w.record(7 * MIN));
    }

    #[test]
    fn desktop_fallback_once_and_clean_exits_ignored() {
        let mut h = Heal::new();
        let clean = Event::ServiceExit { name: "desktop".into(), code: Some(0), signal: None, uptime_ms: 1, restart: false };
        assert_eq!(h.on_event(&env(1, 0, clean.clone())), None);
        assert_eq!(h.on_event(&env(2, 10, crash("desktop"))), None);
        assert_eq!(h.on_event(&env(3, MIN, crash("desktop"))), None);
        assert_eq!(h.on_event(&env(4, MIN, clean)), None);
        // A replayed event (seq already seen) is not counted.
        assert_eq!(h.on_event(&env(3, MIN, crash("desktop"))), None);
        assert_eq!(h.on_event(&env(5, 2 * MIN, crash("desktop"))), Some(Action::DesktopFallback { crashes: 3 }));
        assert_eq!(h.on_event(&env(6, 3 * MIN, crash("desktop"))), None, "once per boot");
        // A refused fallback may fire again after three more crashes.
        h.action_failed(&Action::DesktopFallback { crashes: 3 });
        assert_eq!(h.on_event(&env(7, 4 * MIN, crash("desktop"))), None);
        assert_eq!(h.on_event(&env(8, 4 * MIN, crash("desktop"))), None);
        assert!(h.on_event(&env(9, 5 * MIN, crash("desktop"))).is_some());
    }

    #[test]
    fn disk_low_clears_with_cooldown() {
        let mut h = Heal::new();
        let low = |pct: f64| Event::DiskLow { mount: "/state".into(), free_bytes: 1, total_bytes: 100, free_pct: pct };
        assert_eq!(h.on_event(&env(1, 0, low(1.0))), Some(Action::ClearCache { free_bytes: 1, free_pct: 1.0 }));
        assert_eq!(h.on_event(&env(2, 10 * MIN, low(1.0))), None);
        assert!(h.on_event(&env(3, 31 * MIN, low(1.0))).is_some());
    }

    fn view(prev: Option<&str>) -> PackView {
        PackView {
            active: "b".into(),
            previous: prev.map(str::to_string),
            files: vec![("/state/models/b/router.gguf".into(), 100), ("/state/models/b/embed.gguf".into(), 50)],
        }
    }

    #[test]
    fn pack_rollback_decision() {
        let all_ok = |p: &str| -> Option<u64> { Some(if p.ends_with("router.gguf") { 100 } else { 50 }) };
        let missing = |p: &str| -> Option<u64> { if p.ends_with("router.gguf") { None } else { Some(50) } };
        let short = |p: &str| -> Option<u64> { Some(if p.ends_with("router.gguf") { 99 } else { 50 }) };
        assert_eq!(pack_decision(&view(Some("a")), &all_ok, true, false), None, "healthy slot");
        assert_eq!(pack_decision(&view(Some("a")), &missing, true, false), Some(("b".into(), "a".into(), "missing router.gguf".into())));
        assert_eq!(pack_decision(&view(Some("a")), &short, true, false).map(|d| d.2), Some("size router.gguf 99!=100".into()));
        assert_eq!(pack_decision(&view(Some("a")), &all_ok, false, false).map(|d| d.2), Some("incomplete".into()));
        assert_eq!(pack_decision(&view(Some("a")), &all_ok, true, true).map(|d| d.2), Some("model-crashes".into()));
        assert_eq!(pack_decision(&view(None), &missing, false, true), None, "no previous slot: never");

        // Model crashes feed the decision, and a rollback happens once per boot.
        let mut h = Heal::new();
        for (i, t) in [0, MIN, 2 * MIN].iter().enumerate() {
            assert_eq!(h.on_event(&env(i as u64 + 1, *t, crash("model"))), None);
        }
        assert!(h.model_failing());
        assert_eq!(
            h.check_pack(Some(&view(Some("a"))), &all_ok, true),
            Some(Action::PackRollback { from: "b".into(), to: "a".into(), reason: "model-crashes".into() })
        );
        assert!(!h.model_failing());
        assert_eq!(h.check_pack(Some(&view(Some("a"))), &missing, true), None, "no second rollback");
    }

    #[test]
    fn registry_parse() {
        let reg = br#"{"schema":1,"active":"b","previous":"a","switched_at":5,"pack":{"name":"base","version":2,"digest":"x"},
            "fallback":"/state/model/model.gguf","roles":{
            "router":{"model":"r","path":"/state/models/b/r.gguf","size":10},
            "judge":{"model":"r","path":"/state/models/b/r.gguf","size":10},
            "embedder":{"model":"e","path":"/state/models/b/e.gguf","size":5}}}"#;
        let v = parse_registry(reg).unwrap();
        assert_eq!((v.active.as_str(), v.previous.as_deref(), v.files.len()), ("b", Some("a"), 2));
        assert_eq!(parse_registry(br#"{"schema":1,"active":"a","previous":null,"roles":{}}"#).map(|v| v.previous), Some(None));
        for bad in [
            &br#"{"schema":2,"active":"a","roles":{}}"#[..],
            br#"{"schema":1,"active":"c","roles":{}}"#,
            br#"{"schema":1,"active":"a","previous":"a","roles":{}}"#,
            br#"{"schema":1,"active":"a","roles":{"x":{"path":"/p"}}}"#,
            b"nope",
        ] {
            assert_eq!(parse_registry(bad), None);
        }
    }

    #[test]
    fn cache_clear_allowlist() {
        let week = PART_MIN_AGE_SECS;
        let day = TMP_MIN_AGE_SECS;
        let ok = |p: &str, active: Option<&str>, age: u64| clearable(Path::new(p), active, age);
        assert_eq!(ok("models/a/router.gguf.part", Some("b"), week), Some(CacheKind::ModelPart));
        assert_eq!(ok("models/a/router.gguf.part", None, week), Some(CacheKind::ModelPart));
        assert_eq!(ok("models/b/router.gguf.part", Some("b"), week), None, "active slot");
        assert_eq!(ok("models/a/router.gguf.part", Some("b"), week - 1), None, "too new");
        assert_eq!(ok("models/a/router.gguf", Some("b"), week), None, "finished model file");
        assert_eq!(ok("models/a/.part", Some("b"), week), None);
        assert_eq!(ok("models/a/complete.json", Some("b"), week), None);
        assert_eq!(ok("models/registry.json", Some("b"), week), None);
        assert_eq!(ok("models/a/sub/x.part", Some("b"), week), None);
        assert_eq!(ok("desktop/.cache/fontconfig", None, 0), Some(CacheKind::Desktop));
        assert_eq!(ok("desktop/.config/Allternit/GPUCache", None, 0), Some(CacheKind::Desktop));
        assert_eq!(ok("desktop/.config/Allternit/Code Cache", None, 0), Some(CacheKind::Desktop));
        assert_eq!(ok("desktop/.config/Allternit/Local Storage", None, 0), None, "user data");
        assert_eq!(ok("desktop/.config/Allternit", None, 0), None);
        assert_eq!(ok("desktop/Documents/report.pdf", None, week), None);
        assert_eq!(ok("desktop/.cache", None, week), None, "the dir itself stays");
        assert_eq!(ok("tmp/build-123", None, day), Some(CacheKind::Tmp));
        assert_eq!(ok("tmp/build-123", None, day - 1), None);
        for never in [
            "authority/accounts.json",
            "loops/receipts.jsonl",
            "inbox/x.json",
            "shell/history",
            "tmp/../authority",
            "../state/tmp/x",
            "/state/tmp/x",
            "desktop/.cache/../.config",
            "tmp/./x/../../authority",
        ] {
            assert_eq!(ok(never, None, u64::MAX), None, "{never}");
        }
    }

    #[test]
    fn receipts_chain() {
        let l1 = receipt_line(1, 10, GENESIS, "pack-rollback", "from=b to=a", "exit 0", true);
        let v: Value = serde_json::from_str(&l1).unwrap();
        assert_eq!((v["seq"].as_u64(), v["prev"].as_str(), v["ok"].as_bool()), (Some(1), Some(GENESIS), Some(true)));
        assert!(v["admission"].as_str().unwrap().starts_with("not required"));
        let h1 = line_hash(&l1);
        assert_eq!(h1.len(), 64);
        let l2 = receipt_line(2, 11, &h1, "clear-cache", "", "ok", true);
        assert_ne!(line_hash(&l2), h1);
        assert_eq!(admission_note("promote"), "required");
    }
}
