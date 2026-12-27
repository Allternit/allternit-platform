//! Improve loop (plan step 159): candidate -> verify -> eval -> shadow -> promote -> watch ->
//! (maybe) roll back. Decisions are pure over two traits so CI and unit tests need no model:
//!
//! - [`Engine`]: `generate` runs a prompt on a pack slot; `score` asks the Evaluator slot to
//!   grade an output. [`FakeEngine`] is deterministic. The real engine (llama-server on
//!   127.0.0.1:8080, the `model` service in init/src/config.rs, one model loaded at a time)
//!   is NOT wired yet: [`RealEngine`] returns "unsupported". Running two slots side by side
//!   needs a second llama-server per slot, which is a later step.
//! - [`Host`]: reads the registry, checks the candidate slot, asks for admission, switches the
//!   pack. [`PidOneHost`] switches through PID 1 (`pack-switch <slot>` on init.sock, the same
//!   path heal uses) and reads the real registry; its candidate lookup and admission are stubs.
//!
//! Hard rules (all tested):
//! 1. The Evaluator role ([`EVALUATOR_ROLE`] = `judge`) is never promoted into or changed. A
//!    candidate whose judge file differs from the active one, or any role sharing the judge's
//!    weights (the judge reuses the router weights), is refused ([`guard`]). Config keys that
//!    start with `judge` or `evaluator` are refused.
//! 2. Promotion is a weight change: it needs os/authority admission (`Host::admit`; the receipt's
//!    admission note comes from `heal::admission_note("improve-promote")` = "required"). Without
//!    admission nothing is switched ("improve: held").
//! 3. Promotion is `pack-switch` of the inactive slot (B) to active; the old slot stays on disk,
//!    so rollback is `pack-switch` back. Every outcome writes a receipt.
//!
//! Scoring rule (the fixed suite is os/model/pack/evals/base.jsonl, 30 items, 3 categories):
//! each item scores 1.0 or 0.0 ([`grade`]); a slot's score is the mean over items.
//! - kind `exact`: the output trimmed equals `expect` (a string), case-sensitive.
//! - kind `contains`: every string in `expect` (array) occurs in the output.
//! - kind `json`: the output (a ```json fence is stripped) parses to an object and every key of
//!   `expect` is present with an equal value (extra keys are fine; 34 and 34.0 are not equal).
//! The real Evaluator slot is asked for the same verdict with these rules as its rubric; the fake
//! engine calls [`grade`] directly.
//!
//! Gates (constants below): suite `candidate >= base + MIN_GAIN` and `>= MIN_SUITE_SCORE`, no
//! category more than `CATEGORY_TOL` below base; shadow (N requests, default [`SHADOW_DEFAULT`],
//! prompts cycled from the suite) `candidate >= base - REGRESSION_TOL`; after the switch the same
//! N requests run on the new active slot and `>= candidate shadow - REGRESSION_TOL` or the loop
//! switches back and writes an `improve-rollback` receipt.

use crate::{heal, init_request, Receipts};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

pub const EVALUATOR_ROLE: &str = "judge";
pub const SHADOW_DEFAULT: usize = 50;
/// The candidate must beat the active slot on the suite by at least this much.
pub const MIN_GAIN: f64 = 0.02;
/// ...and reach at least this score outright.
pub const MIN_SUITE_SCORE: f64 = 0.5;
/// No category may drop more than this below the active slot's category score.
pub const CATEGORY_TOL: f64 = 0.10;
/// Shadow and post-promotion scores may drop at most this much.
pub const REGRESSION_TOL: f64 = 0.02;
/// The shipped suite (also read at run time from `--suite`).
pub const BASE_SUITE: &str = include_str!("../../model/pack/evals/base.jsonl");

#[derive(Debug, Clone)]
pub struct Item {
    pub id: String,
    pub cat: String,
    pub kind: String,
    pub prompt: String,
    pub expect: Value,
}

pub fn parse_suite(text: &str) -> Result<Vec<Item>, String> {
    let mut out: Vec<Item> = Vec::new();
    for (n, line) in text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty()) {
        let v: Value = serde_json::from_str(line).map_err(|e| format!("suite line {}: {e}", n + 1))?;
        let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string).ok_or(format!("suite line {}: missing {k}", n + 1));
        let item = Item { id: s("id")?, cat: s("cat")?, kind: s("kind")?, prompt: s("prompt")?, expect: v.get("expect").cloned().ok_or(format!("suite line {}: missing expect", n + 1))? };
        if !matches!(item.kind.as_str(), "exact" | "contains" | "json") {
            return Err(format!("suite line {}: unknown kind {}", n + 1, item.kind));
        }
        if out.iter().any(|i| i.id == item.id) {
            return Err(format!("suite line {}: duplicate id {}", n + 1, item.id));
        }
        out.push(item);
    }
    if out.is_empty() {
        return Err("suite is empty".into());
    }
    Ok(out)
}

fn strip_fence(s: &str) -> &str {
    let t = s.trim();
    match t.strip_prefix("```") {
        Some(rest) => {
            let rest = rest.strip_prefix("json").unwrap_or(rest);
            rest.trim().strip_suffix("```").unwrap_or(rest).trim()
        }
        None => t,
    }
}

/// 1.0 or 0.0 per the scoring rule in the module doc.
pub fn grade(item: &Item, output: &str) -> f64 {
    let out = output.trim();
    let ok = match item.kind.as_str() {
        "exact" => item.expect.as_str().map_or(false, |e| out == e),
        "contains" => item.expect.as_array().map_or(false, |a| !a.is_empty() && a.iter().all(|s| s.as_str().map_or(false, |s| out.contains(s)))),
        "json" => match (serde_json::from_str::<Value>(strip_fence(out)), &item.expect) {
            (Ok(Value::Object(got)), Value::Object(want)) => want.iter().all(|(k, w)| got.get(k) == Some(w)),
            _ => false,
        },
        _ => false,
    };
    if ok {
        1.0
    } else {
        0.0
    }
}

pub trait Engine {
    /// Run `prompt` on pack slot `slot` ("a" or "b").
    fn generate(&mut self, slot: &str, prompt: &str) -> Result<String, String>;
    /// The Evaluator slot's score (0.0..=1.0) of `output` for `item`.
    fn score(&mut self, item: &Item, output: &str) -> Result<f64, String>;
    /// The active slot changed (a fake engine models a candidate that degrades once live).
    fn on_switch(&mut self, _active: &str) {}
}

/// Not wired: needs one llama-server per slot (the `model` service runs one on 127.0.0.1:8080).
pub struct RealEngine;

impl Engine for RealEngine {
    fn generate(&mut self, _slot: &str, _prompt: &str) -> Result<String, String> {
        Err("unsupported: the real engine is not wired yet (one llama-server per pack slot is a later step); use --fake-engine".into())
    }
    fn score(&mut self, _item: &Item, _output: &str) -> Result<f64, String> {
        Err("unsupported: the Evaluator (judge role) client is not wired yet".into())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quality {
    /// Candidate answers every suite item correctly.
    Better,
    /// Candidate answers half of them.
    Worse,
    /// Passes eval and shadow, then degrades once it is the active slot (exercises rollback).
    Flaky,
}

impl Quality {
    pub fn parse(s: &str) -> Option<Quality> {
        match s {
            "better" => Some(Quality::Better),
            "worse" => Some(Quality::Worse),
            "flaky" => Some(Quality::Flaky),
            _ => None,
        }
    }
}

/// Deterministic engine: the active slot answers item `i` correctly unless `i % 5 == 0` (0.8 on
/// a 30-item suite); the candidate slot follows [`Quality`]. A wrong answer is the text `wrong`.
pub struct FakeEngine {
    answers: HashMap<String, (usize, String)>,
    cand_slot: String,
    quality: Quality,
    active: String,
}

impl FakeEngine {
    pub fn new(suite: &[Item], active: &str, cand_slot: &str, quality: Quality) -> FakeEngine {
        let answers = suite
            .iter()
            .enumerate()
            .map(|(i, it)| {
                let text = match &it.expect {
                    Value::String(s) => s.clone(),
                    Value::Array(a) => a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" "),
                    other => other.to_string(),
                };
                (it.prompt.clone(), (i, text))
            })
            .collect();
        FakeEngine { answers, cand_slot: cand_slot.to_string(), quality, active: active.to_string() }
    }
}

impl Engine for FakeEngine {
    fn generate(&mut self, slot: &str, prompt: &str) -> Result<String, String> {
        let (i, text) = self.answers.get(prompt).ok_or("fake engine: unknown prompt")?;
        let good = if slot == self.cand_slot {
            match self.quality {
                Quality::Better => true,
                Quality::Worse => i % 2 == 0,
                Quality::Flaky => self.active != self.cand_slot || i % 3 == 0,
            }
        } else {
            i % 5 != 0
        };
        Ok(if good { text.clone() } else { "wrong".to_string() })
    }
    fn score(&mut self, item: &Item, output: &str) -> Result<f64, String> {
        Ok(grade(item, output))
    }
    fn on_switch(&mut self, active: &str) {
        self.active = active.to_string();
    }
}

/// role -> (file path, signed size), the active slot as `registry.json` lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct Registry {
    pub active: String,
    pub previous: Option<String>,
    pub roles: Vec<(String, String, u64)>,
}

pub fn parse_registry(bytes: &[u8]) -> Option<Registry> {
    let view = heal::parse_registry(bytes)?;
    let v: Value = serde_json::from_slice(bytes).ok()?;
    let roles = v
        .get("roles")?
        .as_object()?
        .iter()
        .filter_map(|(r, o)| Some((r.clone(), o.get("path")?.as_str()?.to_string(), o.get("size")?.as_u64()?)))
        .collect();
    Some(Registry { active: view.active, previous: view.previous, roles })
}

#[derive(Debug, Clone)]
pub struct Candidate {
    /// The inactive slot the candidate pack sits in.
    pub slot: String,
    /// Its role files (empty for a config-only candidate).
    pub roles: Vec<(String, String, u64)>,
    /// A config change `(key, value)`; applying one is not wired (Host::apply_config).
    pub config: Option<(String, String)>,
}

/// Refuse anything that would touch the Evaluator or is not a plain B-slot candidate.
pub fn guard(active: &Registry, cand: &Candidate) -> Result<(), String> {
    if cand.slot == active.active {
        return Err(format!("candidate slot {} is the active slot", cand.slot));
    }
    if !(cand.slot == "a" || cand.slot == "b") {
        return Err(format!("candidate slot {} is not a or b", cand.slot));
    }
    if cand.roles.is_empty() && cand.config.is_none() {
        return Err("empty candidate".into());
    }
    if let Some((k, _)) = &cand.config {
        let k = k.to_ascii_lowercase();
        if k.starts_with(EVALUATOR_ROLE) || k.starts_with("evaluator") {
            return Err(format!("config key {k} changes the Evaluator"));
        }
    }
    if cand.roles.is_empty() {
        return Ok(());
    }
    let Some(aj) = active.roles.iter().find(|r| r.0 == EVALUATOR_ROLE) else {
        return Err("active registry has no judge role".into());
    };
    let Some(cj) = cand.roles.iter().find(|r| r.0 == EVALUATOR_ROLE) else {
        return Err("candidate pack has no judge role".into());
    };
    if cj.1 != aj.1 || cj.2 != aj.2 {
        return Err(format!("candidate changes the Evaluator file ({} -> {})", aj.1, cj.1));
    }
    for (role, path, size) in &cand.roles {
        if active.roles.iter().any(|a| a.0 == *role && a.1 == aj.1) && (*path != aj.1 || *size != aj.2) {
            return Err(format!("candidate changes role {role}, which shares the Evaluator's weights ({})", aj.1));
        }
    }
    Ok(())
}

pub trait Host {
    fn registry(&mut self) -> Result<Registry, String>;
    /// The candidate slot is complete and its manifest verifies (`allternit-pack switch` checks
    /// the signature and sizes again when it flips the registry).
    fn verify_slot(&mut self, slot: &str) -> Result<(), String>;
    /// os/authority admission for a weight change. Err = not admitted (nothing is switched).
    fn admit(&mut self, action: &str, detail: &str) -> Result<(), String>;
    fn switch(&mut self, slot: &str) -> Result<(), String>;
    fn apply_config(&mut self, _key: &str, _value: &str) -> Result<(), String> {
        Err("unsupported: config candidates are not wired yet".into())
    }
    fn receipt(&mut self, action: &str, detail: &str, result: &str, ok: bool);
}

/// The real host: registry from `/state/models`, switch through PID 1. Candidate lookup and the
/// authority `admit` call are stubs (admit needs a person's proof; the loop cannot supply one),
/// so a real promotion stays "held" until step-level wiring lands. Unused by `--fake-engine`.
#[allow(dead_code)]
pub struct PidOneHost {
    pub receipts: Receipts,
}

impl Host for PidOneHost {
    fn registry(&mut self) -> Result<Registry, String> {
        let b = std::fs::read(Path::new(crate::MODELS).join("registry.json")).map_err(|e| format!("registry.json: {e}"))?;
        parse_registry(&b).ok_or_else(|| "registry.json is malformed".to_string())
    }
    fn verify_slot(&mut self, slot: &str) -> Result<(), String> {
        let c = Path::new(crate::MODELS).join(slot).join("complete.json");
        if c.is_file() {
            Ok(())
        } else {
            Err(format!("slot {slot} has no complete.json"))
        }
    }
    fn admit(&mut self, action: &str, _detail: &str) -> Result<(), String> {
        Err(format!("{action}: os/authority admit needs the person's approval; none wired for the loop yet"))
    }
    fn switch(&mut self, slot: &str) -> Result<(), String> {
        let r = init_request(&format!("pack-switch {slot}"));
        if r.first == "ok" && r.exit.as_deref() == Some("exit 0") {
            Ok(())
        } else {
            Err(r.summary())
        }
    }
    fn receipt(&mut self, action: &str, detail: &str, result: &str, ok: bool) {
        self.receipts.write(action, detail, result, ok);
    }
}

/// In-memory host for `--fake-engine` and tests: switching only edits the held registry.
pub struct FakeHost {
    pub reg: Registry,
    pub admit_ok: bool,
    pub slot_ok: bool,
    pub switches: Vec<String>,
    pub receipts: Vec<(String, String, bool)>,
    pub sink: Option<Receipts>,
}

impl FakeHost {
    pub fn new(reg: Registry) -> FakeHost {
        FakeHost { reg, admit_ok: true, slot_ok: true, switches: Vec::new(), receipts: Vec::new(), sink: None }
    }
}

impl Host for FakeHost {
    fn registry(&mut self) -> Result<Registry, String> {
        Ok(self.reg.clone())
    }
    fn verify_slot(&mut self, slot: &str) -> Result<(), String> {
        if self.slot_ok {
            Ok(())
        } else {
            Err(format!("slot {slot} is not complete"))
        }
    }
    fn admit(&mut self, _action: &str, _detail: &str) -> Result<(), String> {
        if self.admit_ok {
            Ok(())
        } else {
            Err("not admitted".into())
        }
    }
    fn switch(&mut self, slot: &str) -> Result<(), String> {
        self.switches.push(slot.to_string());
        self.reg.previous = Some(self.reg.active.clone());
        self.reg.active = slot.to_string();
        Ok(())
    }
    fn receipt(&mut self, action: &str, detail: &str, result: &str, ok: bool) {
        self.receipts.push((action.to_string(), detail.to_string(), ok));
        if let Some(s) = self.sink.as_mut() {
            s.write(action, detail, result, ok);
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Refused(String),
    Rejected(String),
    /// Everything passed but admission was not granted: nothing switched.
    Held(String),
    Promoted { slot: String, suite: f64, shadow: f64, post: f64 },
    RolledBack { slot: String, reason: String },
}

/// (overall mean, per-category mean) of `slot` on the suite.
fn eval_slot(e: &mut dyn Engine, slot: &str, suite: &[Item]) -> Result<(f64, BTreeMap<String, f64>), String> {
    let mut cats: BTreeMap<String, (f64, f64)> = BTreeMap::new();
    let mut total = 0.0;
    for it in suite {
        let out = e.generate(slot, &it.prompt)?;
        let s = e.score(it, &out)?.clamp(0.0, 1.0);
        total += s;
        let c = cats.entry(it.cat.clone()).or_insert((0.0, 0.0));
        c.0 += s;
        c.1 += 1.0;
    }
    Ok((total / suite.len() as f64, cats.into_iter().map(|(k, (s, n))| (k, s / n)).collect()))
}

/// Mean score of `slot` over `n` requests (suite prompts cycled).
fn shadow_slot(e: &mut dyn Engine, slot: &str, suite: &[Item], n: usize) -> Result<f64, String> {
    let mut total = 0.0;
    for k in 0..n {
        let it = &suite[k % suite.len()];
        let out = e.generate(slot, &it.prompt)?;
        total += e.score(it, &out)?.clamp(0.0, 1.0);
    }
    Ok(total / n as f64)
}

fn rejected(host: &mut dyn Host, slot: &str, why: String) -> Outcome {
    println!("improve: rejected ({why})");
    host.receipt("improve-reject", &format!("slot={slot} {why}"), "nothing changed", true);
    Outcome::Rejected(why)
}

/// The whole loop for one candidate. `shadow_n` is clamped to at least 1.
pub fn run_candidate(e: &mut dyn Engine, host: &mut dyn Host, suite: &[Item], cand: &Candidate, shadow_n: usize) -> Outcome {
    let n = shadow_n.max(1);
    let reg = match host.registry() {
        Ok(r) => r,
        Err(why) => return rejected(host, &cand.slot, format!("registry: {why}")),
    };
    if let Err(why) = guard(&reg, cand) {
        println!("improve: refused ({why})");
        host.receipt("improve-reject", &format!("slot={} refused: {why}", cand.slot), "nothing changed", true);
        return Outcome::Refused(why);
    }
    if cand.roles.is_empty() {
        // Config candidates are checked above, but applying one is not wired.
        let why = host.apply_config("", "").err().unwrap_or_default();
        return rejected(host, &cand.slot, why);
    }
    if let Err(why) = host.verify_slot(&cand.slot) {
        return rejected(host, &cand.slot, format!("verify: {why}"));
    }
    // Eval on the fixed suite.
    let (base, base_cats) = match eval_slot(e, &reg.active, suite) {
        Ok(x) => x,
        Err(why) => return rejected(host, &cand.slot, format!("engine: {why}")),
    };
    let (cs, cand_cats) = match eval_slot(e, &cand.slot, suite) {
        Ok(x) => x,
        Err(why) => return rejected(host, &cand.slot, format!("engine: {why}")),
    };
    println!("improve: eval base={base:.3} candidate={cs:.3} items={}", suite.len());
    if cs < MIN_SUITE_SCORE || cs < base + MIN_GAIN {
        return rejected(host, &cand.slot, format!("suite candidate={cs:.3} base={base:.3} needs +{MIN_GAIN} and >= {MIN_SUITE_SCORE}"));
    }
    for (cat, b) in &base_cats {
        let c = cand_cats.get(cat).copied().unwrap_or(0.0);
        if c < b - CATEGORY_TOL {
            return rejected(host, &cand.slot, format!("category {cat} candidate={c:.3} base={b:.3}"));
        }
    }
    // Shadow N requests on both.
    let (sb, sc) = match (shadow_slot(e, &reg.active, suite, n), shadow_slot(e, &cand.slot, suite, n)) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(why), _) | (_, Err(why)) => return rejected(host, &cand.slot, format!("engine: {why}")),
    };
    println!("improve: shadow n={n} base={sb:.3} candidate={sc:.3}");
    if sc < sb - REGRESSION_TOL {
        return rejected(host, &cand.slot, format!("shadow candidate={sc:.3} base={sb:.3} tolerance {REGRESSION_TOL}"));
    }
    // Promote: a weight change, so admission first.
    let detail = format!("slot={} from={} suite={cs:.3} shadow={sc:.3}", cand.slot, reg.active);
    if let Err(why) = host.admit("improve-promote", &detail) {
        println!("improve: held (admission: {why})");
        host.receipt("improve-promote", &format!("{detail} held: {why}"), "not switched", false);
        return Outcome::Held(why);
    }
    if let Err(why) = host.switch(&cand.slot) {
        println!("improve: held (switch: {why})");
        host.receipt("improve-promote", &format!("{detail} switch failed: {why}"), "not switched", false);
        return Outcome::Held(why);
    }
    e.on_switch(&cand.slot);
    println!("improve: switched slot={}", cand.slot);
    // Watch the live slot; roll back on regression.
    let post = shadow_slot(e, &cand.slot, suite, n).unwrap_or(0.0);
    if post < sc - REGRESSION_TOL {
        let reason = format!("post-promotion score {post:.3} below shadow {sc:.3} by more than {REGRESSION_TOL}");
        let back = host.switch(&reg.active);
        e.on_switch(&reg.active);
        let ok = back.is_ok();
        println!("improve: rolled back slot={} ({reason}){}", reg.active, if ok { String::new() } else { " SWITCH BACK FAILED".to_string() });
        host.receipt("improve-rollback", &format!("slot={} to={} {reason}", cand.slot, reg.active), &back.err().unwrap_or_else(|| "ok".into()), ok);
        return Outcome::RolledBack { slot: reg.active, reason };
    }
    println!("improve: promoted slot={} suite={cs:.3} shadow={sc:.3} post={post:.3}", cand.slot);
    host.receipt("improve-promote", &detail, &format!("ok post={post:.3}"), true);
    Outcome::Promoted { slot: cand.slot.clone(), suite: cs, shadow: sc, post }
}

/// The registry the fake CLI run starts from: slot a active, judge/router sharing one file.
fn fake_registry() -> Registry {
    let r = |role: &str, path: &str, size: u64| (role.to_string(), path.to_string(), size);
    Registry {
        active: "a".into(),
        previous: None,
        roles: vec![r("router", "/state/models/a/router.gguf", 1_000), r("judge", "/state/models/a/router.gguf", 1_000), r("coder", "/state/models/a/coder-1.gguf", 2_000)],
    }
}

/// `allternit-loops improve --fake-engine [--candidate better|worse|flaky] [--shadow N]
/// [--suite PATH] [--receipts PATH]`. Exit 0 for any decided outcome, 2 usage, 1 unsupported.
pub fn cli(args: &[String]) -> i32 {
    let (mut fake, mut quality, mut shadow, mut suite_path, mut receipts) = (false, Quality::Better, SHADOW_DEFAULT, None, crate::RECEIPTS.to_string());
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut val = |name: &str| it.next().cloned().ok_or(format!("{name} needs a value"));
        let r: Result<(), String> = match a.as_str() {
            "--fake-engine" => {
                fake = true;
                Ok(())
            }
            "--candidate" => val("--candidate").and_then(|v| Quality::parse(&v).map(|q| quality = q).ok_or(format!("unknown candidate {v}; use better, worse or flaky"))),
            "--shadow" => val("--shadow").and_then(|v| v.parse::<usize>().map(|n| shadow = n).map_err(|_| "--shadow takes a number".to_string())),
            "--suite" => val("--suite").map(|v| suite_path = Some(v)),
            "--receipts" => val("--receipts").map(|v| receipts = v),
            other => Err(format!("unknown argument {other}")),
        };
        if let Err(e) = r {
            eprintln!("improve: {e}");
            return 2;
        }
    }
    if !fake {
        println!("improve: unsupported ({})", RealEngine.generate("a", "").unwrap_err());
        return 1;
    }
    let text = match &suite_path {
        Some(p) => std::fs::read_to_string(p).map_err(|e| format!("{p}: {e}")),
        None => Ok(BASE_SUITE.to_string()),
    };
    let suite = match text.and_then(|t| parse_suite(&t)) {
        Ok(s) => s,
        Err(e) => {
            println!("improve: FAIL {e}");
            return 1;
        }
    };
    println!("improve: fake engine candidate={quality:?} suite={} items", suite.len());
    let reg = fake_registry();
    let mut roles = reg.roles.clone();
    for r in roles.iter_mut().filter(|r| r.0 == "coder") {
        r.1 = "/state/models/b/coder-2.gguf".into();
    }
    let cand = Candidate { slot: "b".into(), roles, config: None };
    let mut engine = FakeEngine::new(&suite, "a", "b", quality);
    let mut host = FakeHost::new(reg);
    host.sink = Some(Receipts::open(Path::new(&receipts)));
    run_candidate(&mut engine, &mut host, &suite, &cand, shadow);
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn setup(q: Quality) -> (Vec<Item>, FakeEngine, FakeHost, Candidate) {
        let suite = parse_suite(BASE_SUITE).unwrap();
        let reg = fake_registry();
        let mut roles = reg.roles.clone();
        roles[2].1 = "/state/models/b/coder-2.gguf".into();
        (suite.clone(), FakeEngine::new(&suite, "a", "b", q), FakeHost::new(reg), Candidate { slot: "b".into(), roles, config: None })
    }

    #[test]
    fn suite_has_30_real_items_and_the_grader_agrees_with_it() {
        let s = parse_suite(BASE_SUITE).unwrap();
        assert_eq!(s.len(), 30);
        let mut e = FakeEngine::new(&s, "a", "b", Quality::Better);
        for it in &s {
            let out = e.generate("b", &it.prompt).unwrap();
            assert_eq!(grade(it, &out), 1.0, "{}", it.id);
            assert_eq!(grade(it, "wrong"), 0.0, "{}", it.id);
        }
    }

    #[test]
    fn grade_rules() {
        let it = |kind: &str, expect: Value| Item { id: "x".into(), cat: "c".into(), kind: kind.into(), prompt: "p".into(), expect };
        assert_eq!(grade(&it("exact", json!("asr")), " asr\n"), 1.0);
        assert_eq!(grade(&it("exact", json!("asr")), "ASR"), 0.0);
        assert_eq!(grade(&it("contains", json!(["a", "b"])), "b and a"), 1.0);
        assert_eq!(grade(&it("contains", json!(["a", "z"])), "a"), 0.0);
        let j = it("json", json!({"n": 34, "s": "x"}));
        assert_eq!(grade(&j, "```json\n{\"n\":34,\"s\":\"x\",\"extra\":1}\n```"), 1.0);
        assert_eq!(grade(&j, "{\"n\":34.0,\"s\":\"x\"}"), 0.0);
        assert_eq!(grade(&j, "not json"), 0.0);
    }

    #[test]
    fn better_candidate_is_promoted() {
        let (suite, mut e, mut h, c) = setup(Quality::Better);
        let o = run_candidate(&mut e, &mut h, &suite, &c, 50);
        assert!(matches!(o, Outcome::Promoted { ref slot, .. } if slot == "b"), "{o:?}");
        assert_eq!(h.switches, vec!["b"]);
        assert_eq!(h.reg.active, "b");
        assert!(h.receipts.iter().any(|r| r.0 == "improve-promote" && r.2));
    }

    #[test]
    fn worse_candidate_is_rejected_and_nothing_switches() {
        let (suite, mut e, mut h, c) = setup(Quality::Worse);
        let o = run_candidate(&mut e, &mut h, &suite, &c, 50);
        assert!(matches!(o, Outcome::Rejected(_)), "{o:?}");
        assert!(h.switches.is_empty());
        assert_eq!(h.reg.active, "a");
        assert_eq!(h.receipts[0].0, "improve-reject");
    }

    #[test]
    fn flaky_candidate_rolls_back_with_a_receipt() {
        let (suite, mut e, mut h, c) = setup(Quality::Flaky);
        let o = run_candidate(&mut e, &mut h, &suite, &c, 50);
        assert!(matches!(o, Outcome::RolledBack { ref slot, .. } if slot == "a"), "{o:?}");
        assert_eq!(h.switches, vec!["b", "a"]);
        assert_eq!(h.reg.active, "a");
        assert!(h.receipts.iter().any(|r| r.0 == "improve-rollback" && r.2));
    }

    #[test]
    fn promotion_needs_admission() {
        let (suite, mut e, mut h, c) = setup(Quality::Better);
        h.admit_ok = false;
        let o = run_candidate(&mut e, &mut h, &suite, &c, 10);
        assert!(matches!(o, Outcome::Held(_)), "{o:?}");
        assert!(h.switches.is_empty());
        assert_eq!(heal::admission_note("improve-promote"), "required");
    }

    #[test]
    fn evaluator_is_never_touched() {
        let (suite, mut e, mut h, c) = setup(Quality::Better);
        // A different judge file.
        let mut bad = c.clone();
        bad.roles[1].1 = "/state/models/b/judge-new.gguf".into();
        assert!(matches!(run_candidate(&mut e, &mut h, &suite, &bad, 10), Outcome::Refused(_)));
        // The router shares the judge's weights, so changing it changes the judge.
        let mut bad = c.clone();
        bad.roles[0].2 = 999;
        assert!(matches!(run_candidate(&mut e, &mut h, &suite, &bad, 10), Outcome::Refused(_)));
        // Evaluator config keys and the active slot.
        let cfg = Candidate { slot: "b".into(), roles: vec![], config: Some(("judge.rubric".into(), "x".into())) };
        assert!(guard(&h.reg, &cfg).is_err());
        let same = Candidate { slot: "a".into(), ..c.clone() };
        assert!(guard(&h.reg, &same).is_err());
        assert!(h.switches.is_empty());
        assert!(guard(&h.reg, &c).is_ok());
    }

    #[test]
    fn real_engine_is_unsupported() {
        assert!(RealEngine.generate("a", "x").is_err());
    }
}
