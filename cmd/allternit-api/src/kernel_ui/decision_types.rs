//! Section 3: decision types. Built-ins mirror the System One motif library
//! (tools/system-one-local/src/decision/motifs.ts); calibration comes from the
//! manifests file (ALLTERNIT_S1_MANIFESTS) and the shadow ledger
//! (ALLTERNIT_S1_SHADOW_DIR: decisions/*.jsonl joined to outcomes/*.jsonl).
//! A type is `live` only when an explicit promotion exists AND a gate-passing
//! manifest bound to the current S1 backend exists; changing the backend
//! clears every promotion (everything returns to shadow).

use super::*;
use axum::extract::{Path, Query, State};
use axum::Extension;
use serde::Deserialize;
use std::collections::HashMap;

/// Distinct labelled cases a certificate needs: 300 to tune plus 500 held out
/// (tools/system-one-local/src/decision/q26.ts min_tune_n + min_cert_n).
pub const NEEDED_ROWS: u64 = 800;
/// Q26.rules in the same file: manifests certified under older rules do not count.
const Q26_RULES: i64 = 2;
const AUTHORITY: &str = "advisory: cannot grant or close";

const MOTIFS: &[(&str, &str, &str, &str)] = &[
    ("ROUTE", "classify", "CHOICE", "pick one destination from a closed set"),
    ("TRIAGE", "classify", "CHOICE", "assign an urgency or category bucket"),
    ("RANK", "select", "RANK", "order candidates best-first"),
    ("GATE", "gate", "GATE", "yes/no: may this proceed"),
    ("JUDGE", "score", "SCORE", "ordinal quality rating against a rubric"),
    ("LABEL", "classify", "CHOICE", "assign one label from a closed vocabulary"),
    ("REFLEX", "reflex", "CHOICE", "fast lane: event to pre-authorized action"),
    ("CONFIDENCE_GATE", "gate", "GATE", "is the upstream answer trustworthy enough to keep"),
    ("BRANCH_PRUNE", "select", "SUBSET", "keep a subset of candidate branches"),
    ("COMPLETION_GATE", "gate", "VERIFY", "is the task done per the stated criteria"),
];

fn output_of(op: &str) -> &'static str {
    match op {
        "CHOICE" => "one candidate id", "RANK" => "ordered candidate ids", "SUBSET" => "subset of candidate ids",
        "GATE" => "yes or no", "SCORE" => "ordinal level", "VERIFY" => "pass or fail", _ => "value",
    }
}

fn norm(s: &str) -> String {
    s.to_lowercase().replace('-', "_")
}

fn manifests() -> Vec<Value> {
    std::env::var("ALLTERNIT_S1_MANIFESTS").ok().filter(|p| !p.trim().is_empty())
        .and_then(|p| std::fs::read_to_string(p.trim()).ok())
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.as_array().cloned()).unwrap_or_default()
}

fn jsonl(dir: &std::path::Path, sub: &str) -> Vec<Value> {
    let mut out = vec![];
    let Ok(rd) = std::fs::read_dir(dir.join(sub)) else { return out };
    for f in rd.flatten() {
        if let Ok(s) = std::fs::read_to_string(f.path()) {
            out.extend(s.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()));
        }
    }
    out
}

/// The ledger's backend id for a routing-policy backend. With the policy off,
/// the bundled head's record is shown (it is what shadow predictions ask for).
fn ledger_backend(policy: &str) -> &'static str {
    match policy {
        "system_one_local" => "backend.local_logit",
        "jev_api" => "backend.jev_api",
        _ => "backend.laya",
    }
}

fn same_backend(id: &str, policy: &str) -> bool {
    policy != "off" && (norm(id) == norm(policy) || id == ledger_backend(policy))
}

/// Labelled cases of one primitive on one backend. A repeated state counts once (its latest row).
#[derive(Default)]
struct Evidence {
    operation: String,
    rows: u64,
    correct: u64,
    most_common: u64,
}

fn shadow_evidence(backend: &str) -> std::collections::BTreeMap<String, Evidence> {
    let mut out = std::collections::BTreeMap::<String, Evidence>::new();
    let Some(dir) = std::env::var("ALLTERNIT_S1_SHADOW_DIR").ok().filter(|d| !d.trim().is_empty()) else { return out };
    let dir = std::path::PathBuf::from(dir.trim());
    let (mut by_id, mut by_subject) = (HashMap::new(), HashMap::new());
    for o in jsonl(&dir, "outcomes") {
        let Some(truth) = o["truth"].as_str().map(str::to_string) else { continue };
        if let Some(i) = o["decision_id"].as_str() {
            by_id.insert(i.to_string(), truth);
        } else if let Some(s) = o["subject_ref"].as_str() {
            by_subject.insert(s.to_string(), truth);
        }
    }
    // (primitive, state) -> (ts, right, truth)
    let mut latest: HashMap<(String, String), (String, bool, String)> = HashMap::new();
    for d in jsonl(&dir, "decisions") {
        let id = d["primitive_id"].as_str().unwrap_or_default().to_string();
        if id.is_empty() {
            continue;
        }
        let e = out.entry(id.clone()).or_default();
        if e.operation.is_empty() {
            e.operation = d["operation"].as_str().unwrap_or_default().to_string();
        }
        if d["scope"]["backend_id"].as_str().is_some_and(|b| b != backend) {
            continue;
        }
        let key = d["decision_id"].as_str().unwrap_or_default();
        let Some(truth) = by_id.get(key).or_else(|| d["subject_ref"].as_str().and_then(|s| by_subject.get(s))) else { continue };
        let probs: Vec<f64> = d["probs"].as_array().map(|p| p.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
        let top = (0..probs.len()).rev().max_by(|&a, &b| probs[a].total_cmp(&probs[b]));
        let right = top.and_then(|i| d["options"][i].as_str()) == Some(truth.as_str());
        let state = d["state_sha256"].as_str().unwrap_or(key).to_string();
        let ts = d["ts"].as_str().unwrap_or_default().to_string();
        let slot = latest.entry((id, state)).or_insert_with(|| (String::new(), false, String::new()));
        if ts >= slot.0 {
            *slot = (ts, right, truth.clone());
        }
    }
    let mut truths: HashMap<(String, String), u64> = HashMap::new();
    for ((id, _), (_, right, truth)) in latest {
        let e = out.entry(id.clone()).or_default();
        e.rows += 1;
        e.correct += right as u64;
        let n = truths.entry((id, truth)).or_default();
        *n += 1;
        e.most_common = e.most_common.max(*n);
    }
    out
}

/// A manifest that passed, under the current rules when it came from Q26.
fn certified(m: &Value) -> bool {
    m["gate"]["passed"] == json!(true)
        && (m["extensions"]["x-gate"] != json!("Q26") || m["extensions"]["x-q26"]["rules"].as_i64() == Some(Q26_RULES))
}

fn entry(id: &str, category: &str, op: &str, inputs: &str, output: &str, fallback: &str, builtin: bool) -> Value {
    json!({ "id": id, "category": category, "operation": op, "tier": "S1", "inputs": inputs, "output": output,
            "authority": AUTHORITY, "fallback": fallback, "builtin": builtin })
}

fn list_all(conn: &Connection, owner: &str, backend: &str) -> Result<Vec<Value>, KErr> {
    let mut types: Vec<Value> = MOTIFS.iter().map(|(id, cat, op, sum)| {
        let mut e = entry(id, cat, op, "state projection + candidates", output_of(op), "explicit deterministic F-node", true);
        e["summary"] = json!(sum);
        e
    }).collect();
    let mut stmt = conn.prepare("SELECT doc_json FROM kernel_ui_decision_types WHERE owner_id = ?1 ORDER BY created_at")?;
    let rows = stmt.query_map(params![owner], |r| r.get::<_, String>(0))?;
    for r in rows.flatten() {
        if let Ok(v) = serde_json::from_str::<Value>(&r) {
            types.push(v);
        }
    }
    let ms = manifests();
    let evidence = shadow_evidence(ledger_backend(backend));
    // What actually runs: every decision recorded under its own id.
    for (id, e) in &evidence {
        if !types.iter().any(|t| norm(t["id"].as_str().unwrap_or_default()) == norm(id)) {
            let op = if e.operation.is_empty() { "CHOICE" } else { e.operation.as_str() };
            let mut t = entry(id, "recorded", op, "recorded decisions", output_of(op), "the existing path decides", true);
            t["summary"] = json!("a decision this computer records in shadow");
            types.push(t);
        }
    }
    let mut st = conn.prepare("SELECT id, status FROM kernel_ui_decision_status")?;
    let promoted: HashMap<String, String> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.flatten().collect();
    for t in &mut types {
        let id = t["id"].as_str().unwrap_or_default().to_string();
        let qualified = ms.iter().any(|m| {
            norm(m["primitive_id"].as_str().unwrap_or_default()) == norm(&id)
                && certified(m)
                && same_backend(m["scope"]["backend_id"].as_str().unwrap_or_default(), backend)
        });
        let status = match promoted.get(&id).map(String::as_str) {
            Some("disabled") => "disabled",
            Some("live") if qualified => "live",
            _ => "shadow",
        };
        t["status"] = json!(status);
        let e = evidence.iter().find(|(k, _)| norm(k) == norm(&id)).map(|(_, e)| e);
        let rows = e.map_or(0, |e| e.rows);
        let share = |n: u64| if rows > 0 { json!((n as f64 / rows as f64 * 1000.0).round() / 1000.0) } else { Value::Null };
        t["calibration"] = json!({ "rows": rows, "needed": NEEDED_ROWS, "qualified": qualified,
            "backend": ledger_backend(backend), "accuracy": share(e.map_or(0, |e| e.correct)), "most_common": share(e.map_or(0, |e| e.most_common)) });
    }
    Ok(types)
}

#[derive(Deserialize)]
pub struct Q {
    scope: Option<String>,
    parents: Option<String>,
}

fn backend_of(conn: &Connection, u: &AuthUser, q: &Q) -> Result<String, KErr> {
    let scope = q.scope.clone().unwrap_or_else(|| format!("org:{}", u.organization_id.clone().filter(|o| !o.is_empty()).unwrap_or_else(|| "default".into())));
    let ch = chain(&scope, u, q.parents.as_deref())?;
    routing_policy::current_s1(conn, &ch)
}

pub async fn list(State(st): State<Arc<AppState>>, Extension(u): Extension<AuthUser>, Query(q): Query<Q>) -> KRes {
    let ch_check = q.scope.as_deref().map(|s| chain(s, &u, q.parents.as_deref())).transpose()?;
    drop(ch_check);
    Ok(Json(Value::Array(blocking(st.db.clone(), move |c| {
        let backend = backend_of(c, &u, &q)?;
        list_all(c, &u.user_id, &backend)
    }).await?)))
}

pub async fn create(State(st): State<Arc<AppState>>, Extension(u): Extension<AuthUser>, Query(q): Query<Q>, Json(b): Json<Value>) -> KRes {
    let s = |k: &str| b.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty() && s.len() <= 500).map(str::to_string);
    let id = s("id").filter(|i| i.len() <= 64 && i.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')).ok_or_else(|| KErr::bad("id must be 1-64 chars of [A-Za-z0-9_-]"))?;
    if MOTIFS.iter().any(|m| m.0.eq_ignore_ascii_case(&id)) {
        return Err(KErr::conflict("id collides with a built-in decision type"));
    }
    let op = s("operation").filter(|o| ["BELIEF", "CHOICE", "SCORE", "RANK", "SUBSET", "ESTIMATE", "GATE", "VERIFY", "PAIR_SCORE"].contains(&o.as_str())).ok_or_else(|| KErr::bad("unknown operation"))?;
    if let Some(a) = b.get("authority").and_then(Value::as_str) {
        let l = a.to_lowercase();
        if (l.contains("grant") || l.contains("close")) && !l.contains("cannot") && !l.contains("never") {
            return Err(KErr::bad("a decision type cannot grant or close"));
        }
    }
    let doc = entry(&id, &s("category").unwrap_or_else(|| "custom".into()), &op, &s("inputs").unwrap_or_default(),
        &s("output").unwrap_or_else(|| output_of(&op).into()), &s("fallback").unwrap_or_else(|| "explicit deterministic F-node".into()), false);
    let owner = u.user_id.clone();
    Ok(Json(blocking(st.db.clone(), move |c| {
        let n = c.execute("INSERT OR IGNORE INTO kernel_ui_decision_types (id, owner_id, doc_json, created_at) VALUES (?1, ?2, ?3, ?4)", params![id, owner, doc.to_string(), now()])?;
        if n == 0 {
            return Err(KErr::conflict("a decision type with that id already exists"));
        }
        let backend = backend_of(c, &u, &q)?;
        list_all(c, &owner, &backend)?.into_iter().find(|t| t["id"] == json!(id)).ok_or_else(|| KErr::internal("created type missing"))
    }).await?))
}

/// Promote / demote one type. `live` needs a gate-passing manifest bound to the
/// current backend; it is refused (409) otherwise.
pub async fn set_status(State(st): State<Arc<AppState>>, Extension(u): Extension<AuthUser>, Path(id): Path<String>, Query(q): Query<Q>, Json(b): Json<Value>) -> KRes {
    let want = b["status"].as_str().filter(|s| ["shadow", "live", "disabled"].contains(s)).ok_or_else(|| KErr::bad("status must be shadow, live or disabled"))?.to_string();
    Ok(Json(blocking(st.db.clone(), move |c| {
        let backend = backend_of(c, &u, &q)?;
        let cur = list_all(c, &u.user_id, &backend)?.into_iter().find(|t| t["id"] == json!(id)).ok_or_else(|| KErr::not_found("decision type not found"))?;
        if want == "live" && cur["calibration"]["qualified"] != json!(true) {
            return Err(KErr::conflict("no gate-passing manifest for the current S1 backend"));
        }
        c.execute("INSERT INTO kernel_ui_decision_status (id, status, updated_at) VALUES (?1, ?2, ?3)
                   ON CONFLICT(id) DO UPDATE SET status = excluded.status, updated_at = excluded.updated_at", params![id, want, now()])?;
        list_all(c, &u.user_id, &backend)?.into_iter().find(|t| t["id"] == json!(id)).ok_or_else(|| KErr::internal("type missing"))
    }).await?))
}
