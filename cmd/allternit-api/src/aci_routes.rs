//! ACI (Agent-Computer Interface) routes
//!
//! Proxy/adaptation layer over the ACU computer-use gateway
//! (`domains/computer-use/core`, FastAPI, default :8760, prefix
//! `/v1/computer-use`). Keeps the `/api/aci/*` contract the iOS and web
//! clients expect while the real planning loop runs in the ACU process.
//! Base URL: `AppConfig::acu_url()` (env `ALLTERNIT_ACU_URL`).

use axum::{
    extract::{Extension, Path, Query, State},
    http::StatusCode,
    response::{
        sse::{Event, KeepAlive, Sse},
        IntoResponse, Response,
    },
    routing::{get, post},
    Json, Router,
};
use futures::StreamExt;
use once_cell::sync::Lazy;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tracing::warn;

use crate::{auth::AuthUser, AppState};

pub fn aci_router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/aci/run", post(aci_run))
        .route("/aci/stream/:id", get(aci_stream))
        .route("/aci/stop/:id", post(aci_stop))
        .route("/aci/approve/:id", post(aci_approve))
        .route("/aci/approvals/:id", get(aci_approval_status))
        .route("/aci/handoff/:id", get(aci_handoff_status))
        .route("/aci/handoff/:id/approve", post(aci_handoff_approve))
        .route("/aci/handoff/:id/deny", post(aci_handoff_deny))
        .route("/aci/batch", post(crate::aci_batch::aci_batch_execute))
        .route(
            "/aci/batch/receipts/:id",
            get(crate::aci_batch::aci_batch_receipt),
        )
        .route("/aci/code", post(crate::aci_code::aci_code_execute))
        .route(
            "/aci/code/receipts/:id",
            get(crate::aci_code::aci_code_receipt),
        )
        .route("/aci/policy/audit", get(aci_policy_audit))
        // The credential vault lives under /aci too (POST /api/aci/credentials,
        // matching this module's documented surface).
        .nest("/aci", crate::aci_credentials::credential_routes())
        .route("/aci/credentials/:name/totp", get(crate::aci_credentials::get_credential_totp))
}

fn acu_base(state: &AppState) -> String {
    state.config.acu_url().trim_end_matches('/').to_string()
}

/// ACU could not be reached at all — a real 502, never a decoy 200.
fn acu_unavailable(e: impl std::fmt::Display) -> Response {
    (
        StatusCode::BAD_GATEWAY,
        Json(json!({
            "error": "acu_unavailable",
            "message": format!("ACU computer-use gateway unavailable: {}", e),
        })),
    )
        .into_response()
}

/// Forward a non-success ACU response honestly (status + detail).
async fn forward_acu_error(resp: reqwest::Response) -> Response {
    let status =
        StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    let text = resp.text().await.unwrap_or_default();
    (
        status,
        Json(json!({
            "error": "acu_error",
            "message": format!("ACU gateway returned {}: {}", status, text),
        })),
    )
        .into_response()
}

// ─── Per-run event buffer ─────────────────────────────────────────────────────

/// ACU keeps one asyncio.Queue per run as a single-consumer replay buffer:
/// `/execute?stream=true` and `/runs/:id/events` read from that same queue,
/// so whichever consumer attaches first eats the history — and a short run
/// can be entirely over before `/api/aci/stream` attaches. To keep the client
/// contract (attach any time, see the full history, end with `done`), the run
/// handler drains the execute stream into this in-process buffer and the
/// stream endpoint serves from it.
///
/// Durability: each buffer is snapshot-throttled to disk (one JSON file per
/// run id under `<computer_use_dir>/run-buffers/`) and restored at boot, so
/// SSE late-join and run history survive a gateway restart. The upstream ACU
/// stream keeps running in the draining task and simply repopulates the
/// restored buffer.
struct RunEventBuffer {
    /// Mapped frames (the `/api/aci/stream` envelope), in arrival order.
    frames: Vec<serde_json::Value>,
    /// True once run.ended arrived or the upstream stream closed.
    done: bool,
    /// Snapshot throttle state.
    last_snapshot: Option<std::time::Instant>,
    /// Frames arrived since the last snapshot.
    dirty: bool,
}

/// On-disk snapshot shape for one run's buffer.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct RunBufferSnapshot {
    frames: Vec<serde_json::Value>,
    done: bool,
}

/// Minimum interval between on-disk snapshots of one run's buffer.
const SNAPSHOT_INTERVAL: std::time::Duration = std::time::Duration::from_secs(2);

fn run_buffer_dir() -> std::path::PathBuf {
    crate::aci_approvals::computer_use_dir().join("run-buffers")
}

/// Write one run's buffer to its run-id-keyed snapshot file inside `dir`
/// (tmp + rename so a crash mid-write cannot corrupt the file).
fn snapshot_run_buffer_in(dir: &std::path::Path, run_id: &str, buf: &RunEventBuffer) {
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let snapshot = RunBufferSnapshot {
        frames: buf.frames.clone(),
        done: buf.done,
    };
    let Ok(json) = serde_json::to_string(&snapshot) else {
        return;
    };
    let path = dir.join(format!("{run_id}.json"));
    let tmp = dir.join(format!("{run_id}.json.tmp"));
    if std::fs::write(&tmp, json).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

fn snapshot_run_buffer(run_id: &str, buf: &RunEventBuffer) {
    snapshot_run_buffer_in(&run_buffer_dir(), run_id, buf);
}

/// Load every run-buffer snapshot written by a previous gateway process.
/// Corrupt files are skipped with a warning — a lost history buffer must
/// never take the gateway down.
fn restore_run_buffers_from(dir: &std::path::Path) -> HashMap<String, RunEventBuffer> {
    let mut store = HashMap::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return store;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Some(run_id) = path
            .file_stem()
            .and_then(|s| s.to_str())
            .map(|s| s.to_string())
        else {
            continue;
        };
        match std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<RunBufferSnapshot>(&text).ok())
        {
            Some(snapshot) => {
                store.insert(
                    run_id,
                    RunEventBuffer {
                        frames: snapshot.frames,
                        done: snapshot.done,
                        last_snapshot: Some(std::time::Instant::now()),
                        dirty: false,
                    },
                );
            }
            None => warn!("aci run-buffer restore: skipping unparseable {path:?}"),
        }
    }
    store
}

fn restore_run_buffers() -> HashMap<String, RunEventBuffer> {
    restore_run_buffers_from(&run_buffer_dir())
}

static ACI_RUN_EVENTS: Lazy<Mutex<HashMap<String, RunEventBuffer>>> =
    Lazy::new(|| Mutex::new(restore_run_buffers()));

/// Cap buffered frames per run so a long loop can't grow memory without
/// bound; the oldest frames drop first.
const MAX_BUFFERED_FRAMES: usize = 1000;

/// Phone web runs in flight (run id -> stop requested). `aci_stop` sets the
/// flag; the loop checks it before each step.
static PHONE_WEB_RUNS: Lazy<Mutex<HashMap<String, bool>>> = Lazy::new(|| Mutex::new(HashMap::new()));

fn buffer_create(run_id: &str) {
    if let Ok(mut store) = ACI_RUN_EVENTS.lock() {
        store.entry(run_id.to_string()).or_insert_with(|| RunEventBuffer {
            frames: Vec::new(),
            done: false,
            last_snapshot: Some(std::time::Instant::now()),
            dirty: false,
        });
    }
}

/// Throttled snapshot: flush the buffer to disk at most once per
/// `SNAPSHOT_INTERVAL` while frames are arriving, always honoring the `done`
/// flag. Snapshots are best-effort; I/O failures are logged, never fatal.
fn snapshot_if_due(run_id: &str, buf: &mut RunEventBuffer, force: bool) {
    let now = std::time::Instant::now();
    let due = match buf.last_snapshot {
        None => true,
        Some(last) => now.duration_since(last) >= SNAPSHOT_INTERVAL,
    };
    if !(force || (buf.dirty && due)) {
        return;
    }
    snapshot_run_buffer(run_id, buf);
    buf.last_snapshot = Some(now);
    buf.dirty = false;
}

fn buffer_push(run_id: &str, mut frame: serde_json::Value, done: bool) {
    // Scrub credential values before a frame can enter the buffer (and its
    // on-disk snapshot): a sandbox that echoes its own environment must not
    // be able to smuggle a bound value into streamed/replayed output.
    // Frames of a run with no bound credential still get the credential-shape rules.
    let bound = crate::aci_credentials::RUN_BINDINGS.get(run_id);
    crate::aci_credentials::scrub_frame(&mut frame, bound.as_ref().map(|b| b.secrets()).unwrap_or(&[]));
    // The chat card for a computer run follows the same (scrubbed) frames.
    if let Some((db, _)) = crate::phone_guard::installed() {
        post_frame_cards(&db, run_id, &frame, done);
    }
    if let Ok(mut store) = ACI_RUN_EVENTS.lock() {
        if let Some(buf) = store.get_mut(run_id) {
            if buf.frames.len() >= MAX_BUFFERED_FRAMES {
                buf.frames.remove(0);
            }
            buf.frames.push(frame);
            buf.dirty = true;
            if done {
                buf.done = true;
            }
            snapshot_if_due(run_id, buf, done);
        }
    }
}

// ─── computer_task cards (a computer run on a bot thread) ─────────────────

/// What one computer run has posted so far.
struct RunCards {
    ctx: crate::phone_guard::TaskCtx,
    goal: String,
    step: u32,
    label: String,
    /// The steps before the current one, `[{n, label, ok}]`.
    trail: Vec<serde_json::Value>,
    closed: bool,
}

static RUN_CARDS: Lazy<Mutex<HashMap<String, RunCards>>> = Lazy::new(Default::default);

const COMPUTER_SERIAL: &str = "browser";

fn post_computer_card(db: &crate::db::DbHandle, rc: &RunCards, run_id: &str, status: &str, label: Option<&str>, summary: Option<&str>, trail: Option<&[serde_json::Value]>) {
    crate::phone_runs::post_run_card(
        db,
        &rc.ctx,
        &crate::phone_runs::RunCard { kind: "computer_task", run_id, serial: COMPUTER_SERIAL, goal: &rc.goal, status, step: rc.step, step_label: label, inbox_id: None, summary, trail },
    );
}

/// Start `computer_task` cards for a run on a bot thread: posts the first card and
/// remembers the run so `buffer_push` can follow it. Nothing for a run without a bot and
/// a thread the caller owns. `app:` phone web tasks never come here (they post `phone_task`).
fn register_run_cards(db: &crate::db::DbHandle, run_id: &str, owner: &str, bot_id: Option<&str>, thread_id: Option<&str>, goal: &str) -> bool {
    let (Some(bot), Some(thread)) = (bot_id.map(str::trim).filter(|b| !b.is_empty()), thread_id.map(str::trim).filter(|t| !t.is_empty())) else {
        return false;
    };
    let owned = db
        .connect()
        .ok()
        .and_then(|c| c.query_row("SELECT COUNT(*) FROM bot_threads WHERE id = ?1 AND user_id = ?2 AND bot_id = ?3", rusqlite::params![thread, owner, bot], |r| r.get::<_, i64>(0)).ok())
        .unwrap_or(0)
        > 0;
    if !owned {
        return false;
    }
    let rc = RunCards {
        ctx: crate::phone_guard::TaskCtx { owner: owner.into(), bot_id: Some(bot.into()), thread_id: Some(thread.into()), session_id: None, source: "api".into() },
        goal: goal.into(),
        step: 0,
        label: "Starting".into(),
        trail: Vec::new(),
        closed: false,
    };
    crate::phone_guard::merge_live(run_id, json!({ "status": "running", "step": 0, "step_label": "Starting", "trail": [] }));
    post_computer_card(db, &rc, run_id, "running", Some("Starting"), None, None);
    if let Ok(mut m) = RUN_CARDS.lock() {
        m.insert(run_id.to_string(), rc);
    }
    true
}

fn u32_of(v: &serde_json::Value) -> Option<u32> {
    v.as_u64().and_then(|n| u32::try_from(n).ok())
}

/// Follow one stream frame of a registered run: a new step index posts a `running` card with
/// its label, the approval wait posts `waiting_approval`, and `done` closes it with the trail.
/// Labels come from `phone_task::step_label` (never typed text). No-op for any other run.
fn post_frame_cards(db: &crate::db::DbHandle, run_id: &str, frame: &serde_json::Value, done: bool) {
    let Ok(mut m) = RUN_CARDS.lock() else { return };
    let Some(rc) = m.get_mut(run_id) else { return };
    if rc.closed {
        return;
    }
    let ty = frame.get("type").and_then(|t| t.as_str()).unwrap_or("");
    if done || ty == "done" {
        let d = frame.get("data").cloned().unwrap_or(serde_json::Value::Null);
        let raw = d.get("status").and_then(|s| s.as_str()).unwrap_or("");
        let status = match raw {
            "done" | "completed" | "success" | "succeeded" => "done",
            "denied" => "denied",
            "approval_timeout" => "approval_timeout",
            _ if d.get("success").and_then(|b| b.as_bool()) == Some(true) => "done",
            _ => "failed",
        };
        let summary = ["result", "summary", "message"].iter().find_map(|k| d.get(*k).and_then(|v| v.as_str())).map(str::to_string);
        let mut trail = rc.trail.clone();
        if rc.step > 0 {
            trail.push(json!({ "n": rc.step, "label": rc.label, "ok": status == "done" }));
        }
        let trail = trail[trail.len().saturating_sub(crate::phone_runs::TRAIL_MAX)..].to_vec();
        post_computer_card(db, rc, run_id, status, None, summary.as_deref(), Some(&trail));
        rc.closed = true;
        m.remove(run_id);
        crate::phone_guard::set_live(run_id, None);
        return;
    }
    if ty != "trace" && ty != "state" {
        return;
    }
    let data = frame.get("data").unwrap_or(&serde_json::Value::Null);
    let event = data.get("event_type").and_then(|e| e.as_str()).unwrap_or("");
    let payload = if ty == "trace" { data.get("data").unwrap_or(&serde_json::Value::Null) } else { data };
    if event == "approval.required" {
        let label = crate::phone_task::step_label("approval", "", "", true, None);
        crate::phone_guard::merge_live(run_id, json!({ "status": "waiting_approval", "step_label": label }));
        post_computer_card(db, rc, run_id, "waiting_approval", Some(&label), None, None);
        return;
    }
    if event == "approval.resolved" {
        crate::phone_guard::merge_live(run_id, json!({ "status": "running", "step_label": rc.label.clone() }));
        return;
    }
    let step = ["step", "stepIndex", "step_index"].iter().find_map(|k| payload.get(*k).and_then(u32_of));
    let Some(step) = step.filter(|s| *s > rc.step) else { return };
    let text = |k: &str| payload.get(k).and_then(|v| v.as_str()).unwrap_or("");
    let tool = ["kind", "tool", "action"].iter().map(|k| text(k)).find(|t| !t.is_empty()).unwrap_or("");
    let fallback = format!("Step {step}");
    let label = crate::phone_task::step_label(tool, &fallback, text("reason"), payload.get("sensitive").and_then(|b| b.as_bool()).unwrap_or(false), payload.get("effect").and_then(|e| e.as_str()));
    if rc.step > 0 {
        rc.trail.push(json!({ "n": rc.step, "label": rc.label, "ok": true }));
        if rc.trail.len() > crate::phone_runs::TRAIL_MAX {
            rc.trail.remove(0);
        }
    }
    rc.step = step;
    rc.label = label.clone();
    crate::phone_guard::merge_live(run_id, json!({ "status": "running", "step": step, "step_label": label, "trail": rc.trail }));
    post_computer_card(db, rc, run_id, "running", Some(&label), None, None);
}

fn buffer_mark_done(run_id: &str) {
    // The run ended: its agent display (Linux guests) and run-scoped memory go.
    crate::computer_agent_display::end_run(run_id);
    if let Ok(mut store) = ACI_RUN_EVENTS.lock() {
        if let Some(buf) = store.get_mut(run_id) {
            buf.done = true;
            snapshot_if_due(run_id, buf, true);
        }
    }
}

/// Drain one ACU SSE response into the per-run buffer (runs detached).
/// Returns the `data` of the run's `done` frame (ACU `run.ended`), or `None`
/// when the stream ended without one.
async fn drain_acu_events(run_id: String, resp: reqwest::Response) -> Option<serde_json::Value> {
    let mut byte_stream = resp.bytes_stream();
    let mut buf = String::new();
    let mut ended: Option<serde_json::Value> = None;
    while let Some(chunk) = byte_stream.next().await {
        let bytes = match chunk {
            Ok(b) => b,
            Err(e) => {
                warn!("aci run {}: upstream read error: {}", run_id, e);
                break;
            }
        };
        buf.push_str(&String::from_utf8_lossy(&bytes));
        // SSE blocks are separated by double newlines.
        while let Some(end) = buf.find("\n\n") {
            let block = buf[..end].to_string();
            buf = buf[end + 2..].to_string();
            let data = block
                .lines()
                .find(|l| l.starts_with("data:"))
                .and_then(|l| l.strip_prefix("data:"))
                .map(str::trim)
                .unwrap_or("");
            if data.is_empty() {
                continue;
            }
            match serde_json::from_str::<serde_json::Value>(data)
                .ok()
                .and_then(|frame| map_acu_frame(&frame))
            {
                Some(mapped) => {
                    let done =
                        mapped.get("type").and_then(|t| t.as_str()) == Some("done");
                    if done {
                        ended = Some(mapped.get("data").cloned().unwrap_or(serde_json::Value::Null));
                    }
                    buffer_push(&run_id, mapped, done);
                }
                None => warn!("aci run {}: unparseable frame skipped", run_id),
            }
        }
    }
    buffer_mark_done(&run_id);
    ended
}

/// The Agents wall status of a finished ACU run (`computer_agents`): from the
/// `run.ended` data's `status`, else failed (the stream broke off).
fn acu_end_status(ended: Option<&serde_json::Value>) -> (&'static str, Option<String>) {
    let Some(data) = ended else { return ("failed", Some("stream_ended".into())) };
    let status = data.get("status").and_then(|s| s.as_str()).unwrap_or("completed").to_ascii_lowercase();
    match status.as_str() {
        "completed" | "complete" | "succeeded" | "success" | "done" => ("done", None),
        "cancelled" | "canceled" | "stopped" => ("stopped", Some("cancelled".into())),
        other => ("failed", Some(other.chars().take(80).collect())),
    }
}

/// True when the owner gave a live one-task grant on this bot thread covering
/// every sensitive action in the goal. Payment, captcha, identity checks and
/// downloads have no grant action, so any of them keeps the handoff; so does a
/// thread with outside content in it (trust floor).
pub(crate) fn task_grant_covers(
    db: &crate::db::DbHandle,
    owner: &str,
    bot_id: Option<&str>,
    thread_id: Option<&str>,
    actions: &[crate::aci_safety::SensitiveActionType],
) -> bool {
    let (Some(bot), Some(thread)) = (bot_id.map(str::trim).filter(|b| !b.is_empty()), thread_id.map(str::trim).filter(|t| !t.is_empty())) else {
        return false;
    };
    if actions.is_empty() {
        return false;
    }
    if let Ok(conn) = db.connect() {
        if crate::netops::provenance::trust_floor(&conn, thread).is_some_and(|f| f.tainted()) {
            return false;
        }
    } else {
        return false;
    }
    actions.iter().all(|a| match a.grant_action() {
        Some(action) if !crate::task_grants::never_granted(action) => crate::task_grants::live_grant_for(db, owner, bot, thread, action).is_some(),
        _ => false,
    })
}

// ─── POST /api/aci/run ────────────────────────────────────────────────────────

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct AciRunBody {
    goal: String,
    model: Option<String>,
    /// Optional bot id when the run is launched on behalf of a bot session.
    /// Threaded into the declarative policy seat descriptor (botId rule
    /// field) and the policy audit rows so per-bot filtering works.
    bot_id: Option<String>,
    /// The bot thread the run belongs to. With `bot_id`, a live one-task grant
    /// on it (`task_grants`) covering every sensitive action (form submission
    /// → `submit`, file upload → `upload`) lifts the human handoff.
    thread_id: Option<String>,
    allowed_sites: Option<serde_json::Value>,
    open_links_in_browser: Option<bool>,
    auto_verify: Option<bool>,
    /// The deleted TS route + both clients send a STRING ("dont-keep");
    /// accept any JSON and pass it through verbatim (contract fidelity —
    /// a bool here 422'd every real client).
    session_persistence: Option<serde_json::Value>,
    /// Grant id from a prior `handoff_required` response. When the safety
    /// policy flags the goal as sensitive, presenting a valid grant bound to
    /// this exact action payload (same hash) authorizes the run; a missing,
    /// expired, consumed, or hash-mismatched grant is denied.
    approval_id: Option<String>,
    /// Names of vault credentials (`POST /api/aci/credentials`) to bind to
    /// this run. Only names travel from the client: values are resolved
    /// server-side at provision time and injected into the sandbox
    /// environment (`sandbox_env`) — never into `task`/model context, never
    /// into logs, receipts, or stream frames (see `aci_credentials`).
    credential_names: Option<Vec<String>>,
    /// The device whose browser the run drives. `app:<phoneId>` is the
    /// Allternit iOS app's in-app browser (`phone_app`); absent = this
    /// runtime's browser.
    target_device: Option<String>,
    /// The run this run re-runs (a blocked cloud run started again on the
    /// person's Mac). Recorded on the new run (`computer_block::
    /// remember_rerun_of`): its audit rows and `computer.action` events
    /// carry it. Accepted as `rerunOf` or `rerun_of`. Not part of the
    /// approval hash: a re-run is the same task.
    #[serde(alias = "rerun_of")]
    rerun_of: Option<String>,
    /// The computer the run drives (set by `POST /computers/:id/runs`, never
    /// read from the wire). Absent = this device.
    #[serde(skip)]
    computer_id: Option<String>,
}

/// Canonical action descriptor for the ACU loop route. Ephemeral ids
/// (session/run) are excluded so a client retrying the same body after a
/// handoff approval hashes identically. `approval_id` is never part of the
/// descriptor — it rides alongside, not inside, the hashed payload.
/// Credential NAMES (never values) are included so approving a run bound to
/// credentials {A, B} cannot be replayed with {A, C}.
fn aci_action_descriptor(body: &AciRunBody, goal: &str) -> serde_json::Value {
    let mut credential_names: Vec<&String> = body
        .credential_names
        .as_deref()
        .unwrap_or_default()
        .iter()
        .collect();
    credential_names.sort();
    credential_names.dedup();
    json!({
        "route": "aci.run",
        "goal": goal,
        "model": body.model,
        "allowedSites": body.allowed_sites,
        "openLinksInBrowser": body.open_links_in_browser,
        "autoVerify": body.auto_verify,
        "sessionPersistence": body.session_persistence,
        "credentialNames": credential_names,
    })
}

/// Extract the first host-like string from the `allowedSites` run metadata
/// for policy matching. Accepts a single string or an array of strings; URLs
/// are reduced to their host portion.
fn first_policy_host(allowed_sites: &Option<serde_json::Value>) -> Option<String> {
    let hosts = allowed_sites.as_ref()?;
    let mut candidates: Vec<&str> = Vec::new();
    match hosts {
        serde_json::Value::String(single) => candidates.push(single),
        serde_json::Value::Array(items) => {
            for item in items {
                if let Some(s) = item.as_str() {
                    candidates.push(s);
                }
            }
        }
        _ => return None,
    }
    candidates
        .into_iter()
        .find_map(|raw| {
            let without_scheme = raw
                .split_once("://")
                .map(|(_, rest)| rest)
                .unwrap_or(raw);
            let host = without_scheme
                .split('/')
                .next()
                .unwrap_or("")
                .trim()
                .to_string();
            (!host.is_empty()).then_some(host)
        })
}

async fn aci_run(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<crate::enterprise_auth::CredentialContext>>,
    headers: axum::http::HeaderMap,
    Json(body): Json<AciRunBody>,
) -> Response {
    let by_person = body.credential_names.is_some()
        && crate::allternit_vault::vault_items::acted_by_person(&state, &headers, credential.is_some(), &user.user_id).await;
    start_run(state, user, body, by_person).await
}

// ─── POST /api/v1/computers/:id/runs ──────────────────────────────────────────

/// Body of `POST /api/v1/computers/:id/runs`.
#[derive(Deserialize)]
pub(crate) struct ComputerRunBody {
    task: String,
    #[serde(default, alias = "rerunOf")]
    rerun_of: Option<String>,
    #[serde(default, alias = "botId")]
    bot_id: Option<String>,
}

/// Start an agent run on one computer, the same way `POST /api/aci/run`
/// does (safety gate, handoff, ACU planning loop, run buffer, run cards),
/// with the engine's toolset calls aimed at that computer and `rerun_of`
/// recorded on the new run. The "Re-run on my Mac" button of a
/// `computer.block_detected` card calls this on a `rerun_targets` entry.
/// `:id` is a computer id, `this-device`, or this runtime's own runtime id
/// (a re-run target listed from cloud-api). Answers what `/api/aci/run`
/// answers (`{sessionId, adapterId, run_id, computer_id, rerun_of}`, or 202
/// `handoff_required`); 404 for a computer the caller can't use.
pub(crate) async fn start_computer_run(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<String>,
    headers: axum::http::HeaderMap,
    Json(req): Json<ComputerRunBody>,
) -> Response {
    let own_runtime = crate::relay_auth::RelaySecret::runtime_id(crate::relay_auth::process_secret().as_ref());
    let id = if own_runtime.as_deref() == Some(id.as_str()) { crate::computer_toolset::THIS_DEVICE_ID.to_string() } else { id };
    let computer = match crate::computer_toolset::resolve_computer(&state, &user, &id, &headers).await {
        Ok(c) => c,
        Err((status, message)) => return (status, Json(json!({ "error": "computer_unavailable", "message": message }))).into_response(),
    };
    let rerun_of = match req.rerun_of.as_deref().map(str::trim).filter(|r| !r.is_empty()) {
        None => None,
        Some(raw) => match crate::computer_block::clean_run_id(Some(raw)) {
            Some(r) => Some(r),
            None => return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid_rerun_of", "message": "rerun_of must be a run id." }))).into_response(),
        },
    };
    let body = AciRunBody {
        goal: req.task,
        model: None,
        bot_id: req.bot_id,
        thread_id: None,
        allowed_sites: None,
        open_links_in_browser: None,
        auto_verify: None,
        session_persistence: None,
        approval_id: None,
        credential_names: None,
        target_device: None,
        rerun_of,
        computer_id: Some(computer.id),
    };
    // Names no saved login, so who started it changes nothing here.
    start_run(state, user, body, false).await
}

/// `by_person`: a signed-in person started this run themselves. Anyone else (a bot, a tool, an API
/// key) that names saved logins needs the owner's yes first: `botId` is the caller's own word, so
/// no Vault rule can answer for it.
async fn start_run(state: Arc<AppState>, user: AuthUser, mut body: AciRunBody, by_person: bool) -> Response {
    // Settings → Cowork → Allowed sites: when the client sends none, the run
    // uses the saved list. Filled before the action descriptor is hashed, so
    // a retried run (same body, same settings) hashes identically.
    if body.allowed_sites.is_none() {
        let db = state.db.clone();
        let user_id = user.user_id.clone();
        let saved = tokio::task::spawn_blocking(move || {
            db.connect()
                .map(|conn| crate::cowork_preferences_routes::load_prefs(&conn, &user_id).allowed_sites)
                .unwrap_or_default()
        })
        .await
        .unwrap_or_default();
        if !saved.is_empty() {
            body.allowed_sites = Some(json!(saved));
        }
    }
    let goal = body.goal.trim().to_string();
    if goal.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "goal is required"})),
        )
            .into_response();
    }
    // The breaker (computer_breaker): a paused owner (or the named computer)
    // starts nothing until a person resumes it.
    if let Some(block) = crate::computer_breaker::gate(&state, &user.user_id, None, body.computer_id.as_deref()).await {
        return (StatusCode::CONFLICT, Json(json!({ "error": block.code(), "message": block.message() }))).into_response();
    }
    // A run aimed at the iPhone app's browser must never fall through to this
    // runtime's own browser: it runs as a phone web task (phone_task.rs) that
    // drives the app's ACI browser over its control socket, streamed through
    // the same run buffer as an ACU run.
    let app_target: Option<String> = match body
        .target_device
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty() && *d != "this-device")
    {
        None => None,
        Some(device) => {
            let refusal = match device.strip_prefix(crate::phone_app::APP_SERIAL_PREFIX) {
                Some(phone_id) if !crate::phone_app::control_open(&user.user_id, phone_id).await => {
                    Some((StatusCode::CONFLICT, "app_not_open", "Open the Allternit app on the iPhone and try again."))
                }
                Some(_) => None,
                None => Some((StatusCode::BAD_REQUEST, "unknown_target_device", "targetDevice must be app:<phoneId>.")),
            };
            if let Some((code, error, message)) = refusal {
                return (code, Json(json!({ "error": error, "message": message }))).into_response();
            }
            Some(device.to_string())
        }
    };

    let run_id = uuid::Uuid::new_v4().to_string();
    // A re-run of a blocked run: the link rides on the new run's audit rows
    // and computer.action events (the engine's toolset calls use this id).
    let rerun_of = crate::computer_block::clean_run_id(body.rerun_of.as_deref());
    if let Some(prior) = rerun_of.as_deref() {
        crate::computer_block::remember_rerun_of(&run_id, prior);
    }

    // Declarative policy gate (env-configured; entirely absent when
    // ALLTERNIT_ACI_POLICY_FILE is unset). Policy verdict first, existing
    // safety/grant flow second — a denial here never reaches aci_safety,
    // grant redemption, or ACU dispatch. The audit row is fsynced before
    // either outcome (audit-before-act).
    let policy_desc = crate::policy_config::PolicyDescriptor {
        tool: "aci.run".to_string(),
        intent: Some(goal.chars().take(200).collect()),
        bot_id: body
            .bot_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_string),
        session_id: None,
        mcp_tool: None,
        network_host: first_policy_host(&body.allowed_sites),
        file_path: None,
    };
    if let Some(verdict) = crate::policy_config::evaluate_descriptor(&policy_desc) {
        if let Err(e) = crate::policy_config::record_decision(
            &policy_desc,
            &verdict,
            Some(&user.user_id),
            Some(&run_id),
        ) {
            warn!(error = %e, "policy audit write failed; refusing to dispatch");
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "policy_audit_unavailable"})),
            )
                .into_response();
        }
        if verdict.action == crate::permission_policy::PermissionAction::Deny {
            warn!(
                rule_id = ?verdict.rule_id,
                user_id = %user.user_id,
                "aci.run denied by declarative policy"
            );
            return (
                StatusCode::FORBIDDEN,
                Json(crate::policy_config::refusal_json(&verdict)),
            )
                .into_response();
        }
    }

    // Backend safety policy enforcement: host allowlist, sensitive-data
    // masking, and circuit-breaker rate limits. This mirrors the extension's
    // `browser-agent/safety/` layer so a rogue client cannot bypass it.
    let actor_key = format!(
        "{}:{}",
        user.organization_id.as_deref().unwrap_or("no-org"),
        &user.user_id
    );
    let decision = crate::aci_safety::evaluate_request(&goal, &actor_key);
    let mut granted = false;
    let credential_names: Vec<String> = {
        let mut names: Vec<String> = body
            .credential_names
            .clone()
            .unwrap_or_default()
            .into_iter()
            .map(|name| name.trim().to_string())
            .filter(|name| !name.is_empty())
            .collect();
        names.sort();
        names.dedup();
        names
    };
    let logins_ask = !by_person && !credential_names.is_empty();
    if !decision.allowed || logins_ask {
        if !decision.allowed {
            crate::computer_breaker::run_start_error(&actor_key);
        }

        // One approval covers the goal and the logins it names: the action hash holds both.
        if decision.allowed || decision.handoff_required {
            // The action payload the grant is bound to: the goal the client
            // actually submitted, not the (possibly masked) variant.
            let action_hash =
                crate::aci_approvals::hash_action_payload(&aci_action_descriptor(&body, &goal));

            // A client retrying after a handoff approval presents the grant
            // id. Redemption enforces approval state, ownership, expiry,
            // single-use, and — critically — that this payload hashes to the
            // granted action hash.
            if let Some(ref approval_id) = body.approval_id {
                match crate::aci_approvals::GRANTS
                    .redeem(&user.user_id, approval_id, &action_hash)
                    .map_err(|d| d.reason().to_string())
                    // Plan step 11a: the grant is the kernel token's old-client view; spend the
                    // kernel token too (enforce refuses without it).
                    .and_then(|_| crate::authority::adapters::tool_approvals::redeem(&state, approval_id))
                {
                    Ok(_) => granted = true,
                    Err(reason) => {
                        return (
                            StatusCode::FORBIDDEN,
                            Json(json!({
                                "error": "approval_denied",
                                "approval_id": approval_id,
                                "action_hash": action_hash,
                                "reason": reason,
                            })),
                        )
                            .into_response();
                    }
                }
            }

            // A one-task grant is about the goal's sensitive actions, never about logins.
            if !granted && !logins_ask {
                granted = task_grant_covers(&state.db, &user.user_id, body.bot_id.as_deref(), body.thread_id.as_deref(), &decision.sensitive_actions);
                if granted {
                    tracing::info!(user_id = %user.user_id, thread = ?body.thread_id, "aci.run: sensitive actions covered by a one-task grant");
                }
            }

            if !granted {
                let message = if logins_ask && decision.allowed {
                    Some(format!("This run wants to use your saved logins: {}.", credential_names.join(", ")))
                } else {
                    decision.reason.clone()
                };
                let approval_id = state.approval_store.create_in(
                    &user.user_id,
                    crate::authority::org_or_tenant(&user),
                    "aci.sensitive_action",
                    &json!({
                        "goal": decision.sanitized_goal,
                        "sensitive_actions": decision.sensitive_actions,
                        "credential_names": credential_names,
                        "reason": message,
                    }),
                );
                // Bind the grant to the same id and action hash so approving
                // the handoff authorizes exactly this payload — and only it.
                crate::aci_approvals::GRANTS.issue_with_id(
                    &approval_id,
                    &user.user_id,
                    &action_hash,
                    crate::aci_approvals::grant_ttl_secs(),
                );
                return (
                    StatusCode::ACCEPTED,
                    Json(json!({
                        "status": "handoff_required",
                        "approval_id": approval_id,
                        "action_hash": action_hash,
                        "message": message,
                        "sensitive_actions": decision.sensitive_actions,
                        "credential_names": credential_names,
                    })),
                )
                    .into_response();
            }
        } else {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({
                    "error": "aci_safety_violation",
                    "message": decision.reason.unwrap_or_else(|| "request blocked by safety policy".to_string()),
                })),
            )
                .into_response();
        }
    }

    let acu = acu_base(&state);

    // Credential binding: resolve names → plaintext material server-side.
    // The client never sees values; they flow only into the sandbox env of
    // the execute payload. Unknown names fail the run before ACU is called
    // (names only in the error — never values). TOTP seeds are resolved but
    // excluded from the sandbox env by CredentialStore::sandbox_env.
    let bound_credentials = if credential_names.is_empty() {
        Vec::new()
    } else {
        match crate::aci_credentials::CREDENTIALS.resolve(&user.user_id, &credential_names) {
            Ok(resolved) => resolved,
            Err(missing) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({
                        "error": "unknown_credentials",
                        "message": "Some credential names do not exist in your vault.",
                        "missing": missing,
                    })),
                )
                    .into_response();
            }
        }
    };
    let sandbox_env = crate::aci_credentials::CredentialStore::sandbox_env(&bound_credentials);
    crate::aci_credentials::record_run_binding(&run_id, &user.user_id, &bound_credentials);
    for name in &credential_names {
        crate::allternit_vault::vault_items::mark_login_used(&state.db, &user.user_id, name);
    }

    if let Some(serial) = app_target {
        if !crate::phone_replay::gateway_available() {
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({ "error": "phone_gateway_unavailable", "message": "Allternit Desktop's phone gateway isn't running on this computer." })),
            )
                .into_response();
        }
        let model = crate::phone_replay::brain(&state.db, body.bot_id.as_deref(), body.model.as_deref());
        buffer_create(&run_id);
        PHONE_WEB_RUNS.lock().map(|mut m| m.insert(run_id.clone(), false)).ok();
        crate::computer_agents::on_run_started(
            &state.db,
            crate::computer_agents::NewRun {
                run_id: run_id.clone(),
                owner: user.user_id.clone(),
                target: "phone".into(),
                computer_name: Some("iPhone".into()),
                bot_id: body.bot_id.clone(),
                thread_id: body.thread_id.clone(),
                step: Some(decision.sanitized_goal.clone()),
                ..Default::default()
            },
        )
        .await;
        let (id, goal, db) = (run_id.clone(), decision.sanitized_goal.clone(), state.db.clone());
        // The signed-in caller owns the run: its approval holds ask them.
        let (data_dir, ctx) = (
            state.data_dir.clone(),
            crate::phone_guard::TaskCtx { owner: user.user_id.clone(), bot_id: body.bot_id.clone(), source: "api".into(), ..Default::default() },
        );
        let ctx_owner = user.user_id.clone();
        tokio::spawn(async move {
            let push_id = id.clone();
            let cancel_id = id.clone();
            let report = crate::phone_task::run_web_task_as(
                &db,
                Some(data_dir.as_path()),
                &ctx,
                id.clone(),
                &serial,
                &goal,
                20,
                model,
                move |frame| buffer_push(&push_id, frame, false),
                move || PHONE_WEB_RUNS.lock().map(|m| m.get(&cancel_id).copied().unwrap_or(false)).unwrap_or(false),
            )
            .await;
            crate::phone_runs::record_run_completed(&db, &report, "aci");
            let (wall_status, wall_reason) = match report["status"].as_str() {
                Some("done") => ("done", None),
                Some("cancelled") => ("stopped", Some("cancelled")),
                _ => ("failed", report["status"].as_str()),
            };
            crate::computer_agents::on_run_ended(&db, &ctx_owner, &id, wall_status, wall_reason).await;
            let status = match report["status"].as_str() {
                Some("done") => "Done",
                Some("cancelled") => "Idle",
                _ => "Error",
            };
            let message = report["result"].as_str().unwrap_or(report["status"].as_str().unwrap_or_default()).to_string();
            buffer_push(&id, json!({ "type": "state", "data": { "status": status, "lastMessage": message } }), false);
            buffer_push(&id, json!({ "type": "done", "data": report }), true);
            PHONE_WEB_RUNS.lock().map(|mut m| m.remove(&id)).ok();
        });
        return (StatusCode::OK, Json(json!({ "sessionId": run_id, "run_id": run_id, "adapterId": "phone-browser", "computer_id": null, "rerun_of": rerun_of }))).into_response();
    }

    // Start the run in ACU's streaming mode: the planning loop launches in
    // the gateway's background and the HTTP response is an SSE stream of
    // progress. We drain that stream into ACI_RUN_EVENTS (see the buffer
    // comment) so /api/aci/stream/:id can replay it to any number of clients
    // regardless of when they attach.
    //
    // `sandbox_env` is the credential-injection channel: the sandbox/VM
    // provision layer writes these variables into the run environment (the
    // `extra_env` → /etc/environment pattern from vm_session_routes). It is
    // deliberately a top-level field, separate from `options` and `task`, so
    // the planning loop's model context never carries credential values.
    let payload = json!({
        "mode": "intent",
        "task": decision.sanitized_goal,
        "session_id": run_id,
        "run_id": run_id,
        "target_scope": "browser",
        "sandbox_env": sandbox_env,
        "options": {
            "model": body.model,
            "allowedSites": body.allowed_sites,
            "autoVerify": body.auto_verify,
            "sessionPersistence": body.session_persistence,
            "openLinksInBrowser": body.open_links_in_browser,
            // The run's owner: the engine calls the computer toolset executor
            // (/computers/:id/toolset) on this user's behalf.
            "userId": user.user_id,
            // The bot it runs for, so the engine's toolset calls (and its
            // cursor.moved events) name who is driving the agent cursor.
            "botId": body.bot_id,
            // The computer the engine's toolset calls go to
            // (`/computers/:id/toolset`); absent = this device.
            "computerId": body.computer_id,
            "rerunOf": rerun_of,
        },
    });

    let client = crate::net_client::client();
    let resp = match client
        .post(format!("{}/v1/computer-use/execute?stream=true", acu))
        .json(&payload)
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            crate::computer_breaker::run_start_error(&actor_key);
            return acu_unavailable(e);
        }
    };
    if !resp.status().is_success() {
        crate::computer_breaker::run_start_error(&actor_key);
        return forward_acu_error(resp).await;
    }
    crate::computer_breaker::run_start_ok(&actor_key);
    buffer_create(&run_id);
    register_run_cards(&state.db, &run_id, &user.user_id, body.bot_id.as_deref(), body.thread_id.as_deref(), &decision.sanitized_goal);
    // A browser run's first toolset call on this device (macOS) opens its
    // own Safari window (computer_safari_window).
    crate::computer_safari_window::mark_browser_run(&run_id);
    // The Agents wall row; the engine's toolset calls (same run id) count
    // its steps and fill in the computer.
    // No computer named: the engine drives this device's browser.
    let (computer_id, computer_name, target) = match body.computer_id.as_deref() {
        Some(cid) => match crate::computer_routes::fetch_computer(&state, &user, cid).await {
            Ok(Some(c)) => {
                let target = if crate::computer_routes::is_this_device(&c) { "this_device" } else { "cloud" };
                (Some(c.id), Some(c.name), target)
            }
            _ => (None, None, "browser"),
        },
        None => (None, None, "browser"),
    };
    crate::computer_agents::on_run_started(
        &state.db,
        crate::computer_agents::NewRun {
            run_id: run_id.clone(),
            owner: user.user_id.clone(),
            target: target.into(),
            computer_id,
            computer_name,
            bot_id: body.bot_id.clone(),
            thread_id: body.thread_id.clone(),
            step: Some(decision.sanitized_goal.clone()),
        },
    )
    .await;
    {
        let (id, owner, db) = (run_id.clone(), user.user_id.clone(), state.db.clone());
        tokio::spawn(async move {
            let ended = drain_acu_events(id.clone(), resp).await;
            let (status, reason) = acu_end_status(ended.as_ref());
            crate::computer_agents::on_run_ended(&db, &owner, &id, status, reason.as_deref()).await;
        });
    }

    (
        StatusCode::OK,
        Json(json!({
            "sessionId": run_id,
            "run_id": run_id,
            "adapterId": "browser",
            "computer_id": body.computer_id,
            "rerun_of": rerun_of,
        })),
    )
        .into_response()
}

// ─── GET /api/aci/policy/audit ────────────────────────────────────────────────

#[derive(Deserialize)]
struct PolicyAuditQuery {
    bot_id: Option<String>,
    limit: Option<usize>,
}

/// Read the policy decision audit log: newest-first rows, filtered by bot id
/// when given. Writes are audit-before-act on the policy seats, so a row
/// here predates the action it authorized (or the refusal that stopped it).
async fn aci_policy_audit(
    State(_state): State<Arc<AppState>>,
    Extension(_user): Extension<AuthUser>,
    Query(query): Query<PolicyAuditQuery>,
) -> impl IntoResponse {
    let limit = query.limit.unwrap_or(100).clamp(1, 1000);
    let rows = crate::policy_audit::read_rows(query.bot_id.as_deref(), limit);
    Json(json!({ "rows": rows }))
}

// ─── GET /api/aci/stream/:id ──────────────────────────────────────────────────

/// Pull a screenshot payload out of an ACU frame or nested `data`.
/// Planning-loop events use `screenshot_b64`; some adapters use `screenshot`
/// or an artifacts array.
fn screenshot_from_value(value: &serde_json::Value) -> Option<String> {
    if let Some(s) = value
        .get("screenshot_b64")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    {
        return Some(s.to_string());
    }
    if let Some(s) = value
        .get("screenshot")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    {
        return Some(s.to_string());
    }
    if let Some(s) = value
        .get("data_url")
        .and_then(|v| v.as_str())
        .filter(|s| s.starts_with("data:image"))
    {
        return Some(s.to_string());
    }
    if let Some(arr) = value.get("artifacts").and_then(|v| v.as_array()) {
        for art in arr {
            let ty = art.get("type").and_then(|v| v.as_str()).unwrap_or("");
            if ty != "screenshot" {
                continue;
            }
            if let Some(c) = art
                .get("content")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
            {
                return Some(c.to_string());
            }
        }
    }
    value
        .get("data")
        .and_then(|inner| inner.is_object().then_some(inner))
        .and_then(screenshot_from_value)
}

/// Map one ACU SSE frame (`{event_type, run_id, message, data}`) to the
/// `/api/aci/stream` envelope the clients decode.
///
/// ACU planning-loop emits `screenshot.captured` with `screenshot_b64`. That
/// must become `type:"screenshot"` so Fabric Transport can show the live
/// computer. Other events with a human-readable `message` are `trace`; the
/// rest are `state`.
fn map_acu_frame(frame: &serde_json::Value) -> Option<serde_json::Value> {
    let event_type = frame.get("event_type").and_then(|v| v.as_str())?;
    let data = frame.get("data").cloned().unwrap_or(serde_json::Value::Null);
    let ts = chrono::Utc::now().timestamp_millis();

    if event_type == "run.ended" {
        return Some(json!({ "type": "done", "data": data, "ts": ts }));
    }

    if let Some(screenshot) = screenshot_from_value(frame).or_else(|| screenshot_from_value(&data))
    {
        return Some(json!({
            "type": "screenshot",
            "data": { "screenshot": screenshot },
            "ts": ts,
        }));
    }

    let message = frame
        .get("message")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let mapped = if !message.is_empty() {
        json!({
            "type": "trace",
            "data": { "message": message, "event_type": event_type, "data": data },
            "ts": ts,
        })
    } else {
        json!({ "type": "state", "data": data, "ts": ts })
    };
    Some(mapped)
}

async fn aci_stream(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    // Runs started through this API process are served from the in-process
    // buffer (replay + live tail, ending at done). Anything else — a run
    // created before this process booted, or by another ACU client — falls
    // back to proxying ACU's own events endpoint, which shares ACU's
    // single-consumer queue (see the RunEventBuffer comment).
    let known = ACI_RUN_EVENTS
        .lock()
        .map(|store| store.contains_key(&id))
        .unwrap_or(false);
    if !known {
        return aci_stream_passthrough(state, id).await;
    }

    let stream = async_stream::stream! {
        let mut cursor = 0usize;
        loop {
            let (batch, done) = match ACI_RUN_EVENTS.lock() {
                Ok(store) => match store.get(&id) {
                    Some(buf) => (buf.frames[cursor.min(buf.frames.len())..].to_vec(), buf.done),
                    None => (Vec::new(), true),
                },
                Err(_) => (Vec::new(), true),
            };
            cursor += batch.len();
            for frame in batch {
                yield Ok::<Event, std::convert::Infallible>(
                    Event::default().data(frame.to_string()),
                );
            }
            if done {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        }
    };

    Sse::new(stream)
        .keep_alive(KeepAlive::default())
        .into_response()
}

/// Direct proxy of ACU's `/runs/:id/events` for runs this process did not
/// start. Only one consumer can ever see such a run's history (ACU's queue is
/// single-consumer) — first attached client wins.
async fn aci_stream_passthrough(state: Arc<AppState>, id: String) -> Response {
    let acu = acu_base(&state);
    let client = crate::net_client::client();
    let resp = match client
        .get(format!("{}/v1/computer-use/runs/{}/events", acu, id))
        .header("Accept", "text/event-stream")
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => return acu_unavailable(e),
    };
    if !resp.status().is_success() {
        return forward_acu_error(resp).await;
    }

    let stream = async_stream::stream! {
        let mut byte_stream = resp.bytes_stream();
        let mut buf = String::new();
        while let Some(chunk) = byte_stream.next().await {
            match chunk {
                Ok(bytes) => {
                    buf.push_str(&String::from_utf8_lossy(&bytes));
                    // SSE blocks are separated by double newlines.
                    while let Some(end) = buf.find("\n\n") {
                        let block = buf[..end].to_string();
                        buf = buf[end + 2..].to_string();
                        let data = block
                            .lines()
                            .find(|l| l.starts_with("data:"))
                            .and_then(|l| l.strip_prefix("data:"))
                            .map(str::trim)
                            .unwrap_or("");
                        if data.is_empty() {
                            continue;
                        }
                        match serde_json::from_str::<serde_json::Value>(data)
                            .ok()
                            .and_then(|frame| map_acu_frame(&frame))
                        {
                            Some(mapped) => {
                                let is_done = mapped.get("type").and_then(|t| t.as_str()) == Some("done");
                                yield Ok::<Event, std::convert::Infallible>(
                                    Event::default().data(mapped.to_string()),
                                );
                                if is_done {
                                    return;
                                }
                            }
                            None => warn!("aci stream: unparseable frame skipped"),
                        }
                    }
                }
                Err(e) => {
                    warn!("aci stream: upstream read error: {}", e);
                    break;
                }
            }
        }
    };

    Sse::new(stream)
        .keep_alive(KeepAlive::default())
        .into_response()
}

// ─── POST /api/aci/stop/:id ───────────────────────────────────────────────────

/// A thin caller of the one stop path (`computer_agents::stop_run`): ACU,
/// phone web, phone task / skill / Explore and toolset-driven runs. Owner
/// only: another owner's run (or an unknown id) answers 404. The answer keeps
/// the old shape, `{run_id, status: "cancelled"}`, plus the run's `agent` row.
pub(crate) async fn aci_stop(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<crate::enterprise_auth::CredentialContext>>,
    headers: axum::http::HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let actor = crate::computer_breaker::actor_for(&headers, credential.is_some(), &user);
    match crate::computer_agents::stop_run(&state, &user.user_id, &id, Some("stopped"), &actor).await {
        Ok(stopped) => Json(json!({"run_id": stopped.run_id, "status": "cancelled", "agent": stopped.agent})).into_response(),
        Err(crate::computer_agents::StopError::NotFound) => (
            StatusCode::NOT_FOUND,
            Json(json!({"error": "run_not_found", "message": "No run with that id on your account."})),
        )
            .into_response(),
        Err(crate::computer_agents::StopError::Db(_)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": "db_error", "message": "The run couldn't be stopped."})),
        )
            .into_response(),
    }
}

/// Set a phone web run's stop flag (its loop checks it before each step).
/// `false` when no such run is in flight.
pub(crate) fn request_phone_web_stop(run_id: &str) -> bool {
    match PHONE_WEB_RUNS.lock() {
        Ok(mut runs) => runs.get_mut(run_id).map(|stop| *stop = true).is_some(),
        Err(_) => false,
    }
}

/// Ask the ACU engine to cancel a run it plans (detached, 5 s cap): the
/// run's row is already `stopped`, so its next toolset call is refused even
/// when ACU can't be reached.
pub(crate) fn cancel_acu_run(state: &AppState, run_id: &str) {
    let url = format!("{}/v1/computer-use/runs/{}/cancel", acu_base(state), run_id);
    let id = run_id.to_string();
    tokio::spawn(async move {
        let sent = crate::net_client::client().post(url).timeout(std::time::Duration::from_secs(5)).send().await;
        match sent {
            Ok(r) if r.status().is_success() => {}
            Ok(r) => warn!(run_id = %id, status = %r.status(), "ACU cancel answered an error"),
            Err(e) => warn!(run_id = %id, error = %e, "ACU cancel not sent"),
        }
    });
}

// ─── POST /api/aci/approve/:id[?deny=true] ────────────────────────────────────

#[derive(Deserialize)]
struct AciApproveQuery {
    deny: Option<bool>,
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum AciDecision {
    Approve,
    Deny,
}

/// The body may be left out. Fields not named here are ignored.
#[derive(Default, Deserialize)]
struct AciApproveBody {
    decision: Option<AciDecision>,
    comment: Option<String>,
}

/// The one way to answer a waiting run: a gateway that Desktop started takes answers only from here.
/// Only a person says yes, as for a handoff ([`kernel_decide`]): agent, run, API-key, MCP and service
/// credentials are refused in every kernel mode. A no does no harm, so it always goes through.
async fn aci_approve(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<crate::enterprise_auth::CredentialContext>>,
    headers: axum::http::HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<AciApproveQuery>,
    body: axum::body::Bytes,
) -> Response {
    let deny = query.deny.unwrap_or(false);
    let body = match serde_json::from_slice::<AciApproveBody>(&body) {
        Ok(body) => body,
        Err(_) if body.is_empty() || deny => AciApproveBody::default(),
        Err(_) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": "bad_request", "message": "Send { decision: \"approve\" or \"deny\", comment? }."})),
            )
                .into_response();
        }
    };
    let decision = if deny || body.decision == Some(AciDecision::Deny) { "deny" } else { "approve" };
    if decision == "approve" {
        let gate = crate::authority::adapters::gate(&state, &headers, &user, credential.is_some()).await;
        if let crate::authority::adapters::Gate::Refuse(why) = &gate {
            warn!(run_id = %id, "run approval refused: not a person's session");
            return (StatusCode::FORBIDDEN, Json(json!({"error": "forbidden_caller", "message": why}))).into_response();
        }
    }
    let mut request = crate::net_client::client()
        .post(format!("{}/v1/computer-use/runs/{}/approve", acu_base(&state), urlencoding::encode(&id)))
        .json(&json!({ "decision": decision, "comment": body.comment.unwrap_or_default() }));
    // Any process and any web page on this computer can reach the gateway's port, so one that
    // Desktop started asks for the token Desktop gave both of us.
    if let Some(token) = state.config.desktop_access_token() {
        request = request.header("x-allternit-desktop-access-token", token);
    }
    match request.send().await {
        Ok(r) if r.status().is_success() => match r.json::<serde_json::Value>().await {
            Ok(v) => Json(v).into_response(),
            Err(_) => Json(json!({"run_id": id, "decision": decision})).into_response(),
        },
        Ok(r) if r.status().as_u16() == 404 => (
            StatusCode::NOT_FOUND,
            Json(json!({"error": "run_not_found", "message": "That run isn't there any more."})),
        )
            .into_response(),
        Ok(r) if r.status().as_u16() == 409 => (
            StatusCode::CONFLICT,
            Json(json!({"error": "approval_not_pending", "message": "Nothing is waiting for an answer in this run."})),
        )
            .into_response(),
        Ok(r) => forward_acu_error(r).await,
        Err(e) => acu_unavailable(e),
    }
}

// ─── Handoff endpoints for sensitive actions ──────────────────────────────────

/// One user-facing approval status model (see `aci_approvals` for the
/// vocabulary). Resolution order: Rust hash grant → handoff record → proxied
/// ACU run. Grant and handoff state are in-memory, so after a gateway restart
/// only the ACU-run lookup can still resolve (matching the Python side, where
/// `approval_future`s also die with their process).
#[derive(Debug, Serialize)]
struct UnifiedApprovalResponse {
    approval_id: String,
    status: &'static str,
    /// Where the answer came from: `hash_grant`, `handoff`, or `acu_run`.
    source: &'static str,
    expires_at: Option<i64>,
    message: Option<String>,
}

/// Map an ACU run record (GET /v1/computer-use/runs/{id}) to the unified
/// status. A run awaiting a decision is `pending`; a timed-out
/// `approval_future` is `expired`; anything else means the approval gate was
/// resolved (or never needed one) and the run moved on — `consumed`.
fn unified_status_from_acu_run(run: &serde_json::Value) -> UnifiedApprovalResponse {
    let status = run.get("status").and_then(|s| s.as_str()).unwrap_or("");
    let timed_out = run
        .get("approval_timed_out")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let unified = if status == "awaiting_approval" {
        crate::aci_approvals::UnifiedApprovalStatus::Pending
    } else if timed_out {
        crate::aci_approvals::UnifiedApprovalStatus::Expired
    } else {
        crate::aci_approvals::UnifiedApprovalStatus::Consumed
    };
    UnifiedApprovalResponse {
        approval_id: run
            .get("run_id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        status: unified.as_str(),
        source: "acu_run",
        expires_at: None,
        message: if status == "awaiting_approval" {
            Some(format!("run is awaiting approval (run status: {status})"))
        } else {
            Some(format!("run status: {status}"))
        },
    }
}

async fn aci_approval_status(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Response {
    // 1. Rust hash grant (covers handoffs issued by aci_run: grant and
    //    handoff record share the same id).
    if let Some(grant) = crate::aci_approvals::GRANTS.get(&id) {
        let unified = crate::aci_approvals::unified_status(
            &grant,
            chrono::Utc::now().timestamp_millis(),
        );
        return Json(UnifiedApprovalResponse {
            approval_id: id,
            status: unified.as_str(),
            source: "hash_grant",
            expires_at: Some(grant.expires_at),
            message: None,
        })
            .into_response();
    }

    // 2. Handoff record without a live grant (e.g. grant swept by the
    //    retention cutoff). Handoff records carry no TTL of their own.
    if let Some(req) = state.approval_store.get(&id) {
        let status = match req.status {
            crate::permission_policy::ApprovalStatus::Pending => {
                crate::aci_approvals::UnifiedApprovalStatus::Pending
            }
            crate::permission_policy::ApprovalStatus::Approved => {
                crate::aci_approvals::UnifiedApprovalStatus::Approved
            }
            crate::permission_policy::ApprovalStatus::Denied => {
                crate::aci_approvals::UnifiedApprovalStatus::Denied
            }
        };
        return Json(UnifiedApprovalResponse {
            approval_id: id,
            status: status.as_str(),
            source: "handoff",
            expires_at: None,
            message: None,
        })
            .into_response();
    }

    // 3. Proxied Python approval_future: the id is an ACU run id.
    let acu = acu_base(&state);
    let client = crate::net_client::client();
    match client
        .get(format!("{}/v1/computer-use/runs/{}", acu, id))
        .send()
        .await
    {
        Ok(r) if r.status().is_success() => match r.json::<serde_json::Value>().await {
            Ok(run) => Json(unified_status_from_acu_run(&run)).into_response(),
            Err(_) => (
                StatusCode::BAD_GATEWAY,
                Json(json!({"error": "acu_error", "message": "ACU returned an unparseable run record"})),
            )
                .into_response(),
        },
        // ACU answered but doesn't know this run either — the approval id is
        // unknown to every backend.
        Ok(r) if r.status().as_u16() == 404 => (
            StatusCode::NOT_FOUND,
            Json(json!({
                "error": "approval_not_found",
                "message": "No approval with this id in the Rust grant store, handoff store, or ACU run store.",
            })),
        )
            .into_response(),
        Ok(r) => forward_acu_error(r).await,
        Err(e) => acu_unavailable(e),
    }
}

async fn aci_handoff_status(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    match state.approval_store.get(&id) {
        Some(req) => Json(req).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({"error": "handoff_not_found", "message": "No such handoff request."})),
        )
            .into_response(),
    }
}

/// Who may answer a handoff: the run's owner. That is the user the approval
/// was raised for (the run's caller), the owner of the computer it names (a
/// bot-owned computer counts for the bot's owner), or the Desktop app on this
/// device itself (its spawn-time access token, not a call the desktop relay
/// forwarded from another device). Anyone else gets 403 and the approval
/// stays pending. cloud-api forwards console decisions signed as the
/// computer's owner (`platform_v1/computers.rs` `decide_on_computer`).
pub(crate) fn may_decide(state: &AppState, user: &AuthUser, headers: &axum::http::HeaderMap, req: &crate::permission_policy::ApprovalRequest) -> bool {
    if !req.user_id.is_empty() && user.user_id == req.user_id {
        return true;
    }
    if headers.get(crate::cowork_devices_routes::RELAYED_HEADER).is_none()
        && crate::auth::verify_desktop_access_token(headers, &state.config)
    {
        return true;
    }
    let Some(computer_id) = req.args.get("computer_id").and_then(serde_json::Value::as_str).filter(|c| !c.is_empty()) else {
        return false;
    };
    let Ok(conn) = state.db.connect() else { return false };
    conn.query_row(
        "SELECT COUNT(*) FROM computers WHERE id = ?1 AND status != 'deleted' AND (
             (owner_type = 'user' AND owner_id = ?2)
             OR (owner_type = 'bot' AND owner_id IN (SELECT id FROM agents WHERE user_id = ?2)))",
        rusqlite::params![computer_id, user.user_id],
        |r| r.get::<_, i64>(0),
    )
    .map(|n| n > 0)
    .unwrap_or(false)
}

/// Plan step 11a: only a person answers a handoff (agent, run, API-key, MCP and service
/// credentials are refused, in every kernel mode), and the authority kernel resolves the linked
/// `approval_requests` row first, so the approval has one kernel row and one receipt.
/// A yes to a saved login also needs that person's session proof, in every kernel mode.
async fn kernel_decide(
    state: &Arc<AppState>,
    user: &AuthUser,
    credential: Option<&crate::enterprise_auth::CredentialContext>,
    headers: &axum::http::HeaderMap,
    id: &str,
    approve: bool,
) -> Result<(), Response> {
    let gate = crate::authority::adapters::gate(state, headers, user, credential.is_some()).await;
    if let crate::authority::adapters::Gate::Refuse(why) = &gate {
        warn!(approval_id = %id, "handoff decision refused: not a person's session");
        return Err((StatusCode::FORBIDDEN, Json(json!({"error": "forbidden_caller", "message": why}))).into_response());
    }
    if approve && login_needs_person(state, headers, credential.is_some(), &user.user_id, id).await {
        warn!(approval_id = %id, "login approve refused: no person's session");
        return Err((StatusCode::FORBIDDEN, Json(json!({"error": "person_required", "message": LOGIN_NEEDS_PERSON}))).into_response());
    }
    crate::authority::adapters::tool_approvals::resolve(state, &gate, id, approve, &user.user_id).await.map_err(|e| {
        let status = if e.code == allternit_authority::ErrorCode::Conflict { StatusCode::CONFLICT } else { StatusCode::FORBIDDEN };
        (status, Json(json!({"error": "approval_refused", "message": e.message, "code": e.code, "receipt_id": e.receipt_id}))).into_response()
    })
}

pub(crate) const LOGIN_NEEDS_PERSON: &str = "Approve this from a signed-in Allternit app. Only you can let a saved login be used.";

/// This ask would let a saved login be used: one `use_credential` fill, or a run that names logins.
fn asks_for_login(req: &crate::permission_policy::ApprovalRequest) -> bool {
    req.args.get("kind").and_then(serde_json::Value::as_str) == Some("credential")
        || req.args.get("credential_names").and_then(serde_json::Value::as_array).is_some_and(|names| !names.is_empty())
}

/// Whether approving `id` must be refused because it lets a saved login be used and this request
/// carries no session of the person. An agent holds the account's token, so the token alone is
/// never a yes.
pub(crate) async fn login_needs_person(state: &AppState, headers: &axum::http::HeaderMap, api_credential: bool, user_id: &str, id: &str) -> bool {
    state.approval_store.get(id).is_some_and(|req| asks_for_login(&req))
        && !crate::allternit_vault::vault_items::acted_by_person(state, headers, api_credential, user_id).await
}

/// The person said yes to the agent's own prompt for a login (gizzi's `computer.credential` ask), so
/// approve the login ask behind it: they answer once. The caller has checked the person's session
/// proof. `pattern` is what that prompt showed them (`domain:name`), and an ask for any other login
/// is left alone. `for_run` is "Allow for this run".
pub(crate) async fn approve_login_behind_prompt(state: &Arc<AppState>, owner: &str, id: &str, pattern: &str, for_run: bool) {
    use crate::permission_policy::ApprovalStatus;
    let Some(req) = state.approval_store.get(id) else { return };
    let part = |key: &str, unset: &str| {
        let value = req.args.get("credential").and_then(|c| c.get(key)).and_then(serde_json::Value::as_str).map(str::trim).filter(|v| !v.is_empty());
        value.unwrap_or(unset).to_string()
    };
    // The same words gizzi uses when a part is missing (`credentialOf`).
    let shown = format!("{}:{}", part("domain", "this site"), part("name", "saved"));
    if req.user_id != owner
        || req.status != ApprovalStatus::Pending
        || req.args.get("kind").and_then(serde_json::Value::as_str) != Some("credential")
        || shown != pattern
    {
        warn!(approval_id = %id, "the prompt's login ask was not approved: it is closed or names another login");
        return;
    }
    let person = crate::authority::adapters::Gate::Person;
    if let Err(e) = crate::authority::adapters::tool_approvals::resolve(state, &person, id, true, owner).await {
        warn!(approval_id = %id, error = %e.message, "the prompt's login ask was not approved");
        return;
    }
    if state.approval_store.approve(id) {
        crate::aci_approvals::GRANTS.approve(id);
        if for_run {
            allow_credential_for_run(state, id);
        }
    }
}

fn handoff_not_found() -> Response {
    (
        StatusCode::NOT_FOUND,
        Json(json!({"error": "handoff_not_found", "message": "No such handoff request."})),
    )
        .into_response()
}

fn not_the_owner() -> Response {
    (
        StatusCode::FORBIDDEN,
        Json(json!({"error": "not_run_owner", "message": "Only the person who owns this run or computer can answer this approval."})),
    )
        .into_response()
}

/// Approve a handoff. The body is optional, `{ "scope": "once" | "run" | "task" }`:
/// * `run` on a credential approval (`kind: "credential"`, from
///   `use_credential`) is "Allow for this run": later fills of the same
///   credential name into the same domain in the same run skip the prompt.
///   Memory only, gone when the run ends.
/// * `task` on a computer approval is "For this task" (plan D9): a
///   `task_grants` row for the action class the server computed when it
///   raised the approval (member + op + app or domain), scoped to that run
///   on that computer. It needs a person's session (machine callers 403,
///   `forbidden_caller`; no session proof 403, `person_required`). On a
///   delete, payment or sign class, or an approval with no grantable class,
///   it answers `scope: "once"` with a `note` saying why (pick P8).
/// * Anything else is single-use (`scope: "once"`). A grouped approval
///   (`kind: "batch"`) approves every listed call, each once.
///
/// A saved login needs a person's session proof for every scope (403,
/// `person_required`). One that is already approved answers 200 to the
/// waiting run, and changes nothing.
///
/// Only the run's owner may approve ([`may_decide`]).
pub(crate) async fn aci_handoff_approve(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<crate::enterprise_auth::CredentialContext>>,
    headers: axum::http::HeaderMap,
    Path(id): Path<String>,
    body: axum::body::Bytes,
) -> Response {
    let Some(req) = state.approval_store.get(&id) else { return handoff_not_found() };
    if !may_decide(&state, &user, &headers, &req) {
        warn!(approval_id = %id, "handoff approve refused: caller isn't the run's owner");
        return not_the_owner();
    }
    let wanted = serde_json::from_slice::<serde_json::Value>(&body)
        .ok()
        .and_then(|b| b.get("scope").and_then(serde_json::Value::as_str).map(str::to_string))
        .unwrap_or_default();
    if req.status == crate::permission_policy::ApprovalStatus::Approved
        && login_needs_person(&state, &headers, credential.is_some(), &user.user_id, &id).await
    {
        return Json(json!({"approval_id": id, "status": "approved", "scope": "once"})).into_response();
    }
    // "For this task" is a standing grant: only a person's own session may
    // give it, whatever mode the kernel runs in (same rule as POST /task-grants).
    if wanted == "task" {
        if crate::authority::routes::machine_marker(&headers, credential.is_some(), &user.user_id).is_some() {
            warn!(approval_id = %id, "task-scope approve refused: machine caller");
            return (StatusCode::FORBIDDEN, Json(json!({"error": "forbidden_caller", "message": "Only a person can allow an action for a whole task."}))).into_response();
        }
        if let Err(why) = crate::subscription_routes::person_acted(&state, &headers, &user.user_id).await {
            warn!(approval_id = %id, reason = why, "task-scope approve refused: no person's session");
            return (StatusCode::FORBIDDEN, Json(json!({"error": "person_required", "message": "Approve from a signed-in Allternit app to allow it for this task."}))).into_response();
        }
    }
    if let Err(r) = kernel_decide(&state, &user, credential.as_ref().map(|c| &c.0), &headers, &id, true).await {
        return r;
    }
    if state.approval_store.approve(&id) {
        // Mirror the human decision into the action-hash grant (for a grouped
        // approval: every listed call's grant) so the calls can redeem it.
        crate::aci_approvals::GRANTS.approve(&id);
        let mut out = json!({"approval_id": id, "status": "approved", "scope": "once"});
        match wanted.as_str() {
            "run" => out["scope"] = json!(allow_credential_for_run(&state, &id)),
            "task" => {
                let owner = if req.user_id.is_empty() { user.user_id.clone() } else { req.user_id.clone() };
                match allow_computer_for_task(&state, &owner, &id) {
                    Ok(grant) => {
                        out["scope"] = json!("task");
                        out["task_grant"] = grant;
                    }
                    Err(note) => out["note"] = json!(note),
                }
            }
            _ => {}
        }
        Json(out).into_response()
    } else {
        handoff_not_found()
    }
}

/// "For this task" on an approved computer approval: write the run-scoped
/// task grant for the class the server stored when it raised the approval
/// (`aci_approvals::TaskOffer`). `Err(note)` when it answers "once" instead.
fn allow_computer_for_task(state: &AppState, owner: &str, id: &str) -> Result<serde_json::Value, &'static str> {
    let Some(offer) = crate::aci_approvals::GRANTS.offer(id) else {
        return Err("For this task isn't offered on this approval, so it was approved once.");
    };
    if offer.never.is_some() {
        return Err("For this task is never offered for deleting, paying or signing, so it was approved once.");
    }
    if !offer.offered() {
        return Err("For this task isn't offered on this approval (it asks every time, or names no single kind of action), so it was approved once.");
    }
    let (Some(class), Some(run_id)) = (offer.action_class.as_deref(), offer.run_id.as_deref()) else {
        return Err("For this task isn't offered on this approval, so it was approved once.");
    };
    match crate::task_grants::create_for_run(&state.db, owner, run_id, &offer.computer_id, class, None, id) {
        Ok(g) => Ok(json!({ "id": g.id, "action_class": class, "run_id": run_id, "computer_id": offer.computer_id, "expires_at": g.expires_at })),
        Err(e) => {
            warn!(approval_id = %id, error = %e, "task grant not written; approved once");
            Err("The task grant couldn't be saved, so it was approved once.")
        }
    }
}

/// "Allow for this run" on an approved credential handoff. Answers the
/// scope that took effect: "run", or "once" when the approval isn't a
/// credential fill inside a run.
fn allow_credential_for_run(state: &AppState, id: &str) -> &'static str {
    let Some(req) = state.approval_store.get(id) else { return "once" };
    let args = &req.args;
    let credential = args.get("credential");
    let name = credential.and_then(|c| c.get("name")).and_then(serde_json::Value::as_str).filter(|n| !n.is_empty());
    let run_id = args.get("run_id").and_then(serde_json::Value::as_str).filter(|r| !r.is_empty());
    match (args.get("kind").and_then(serde_json::Value::as_str), name, run_id) {
        (Some("credential"), Some(name), Some(run_id)) => {
            let domain = credential.and_then(|c| c.get("domain")).and_then(serde_json::Value::as_str);
            crate::aci_credentials::RUN_CREDENTIAL_ALLOWS.allow(&req.user_id, run_id, name, domain);
            "run"
        }
        _ => "once",
    }
}

/// Deny a handoff. Only the run's owner may deny ([`may_decide`]).
pub(crate) async fn aci_handoff_deny(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<crate::enterprise_auth::CredentialContext>>,
    headers: axum::http::HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let Some(req) = state.approval_store.get(&id) else { return handoff_not_found() };
    if !may_decide(&state, &user, &headers, &req) {
        warn!(approval_id = %id, "handoff deny refused: caller isn't the run's owner");
        return not_the_owner();
    }
    if let Err(r) = kernel_decide(&state, &user, credential.as_ref().map(|c| &c.0), &headers, &id, false).await {
        return r;
    }
    if state.approval_store.deny(&id) {
        crate::aci_approvals::GRANTS.deny(&id);
        Json(json!({"approval_id": id, "status": "denied"})).into_response()
    } else {
        handoff_not_found()
    }
}

#[cfg(test)]
mod tests {
    fn who(user_id: &str) -> crate::auth::AuthUser {
        crate::auth::AuthUser {
            user_id: user_id.to_string(),
            email: None,
            name: None,
            avatar_url: None,
            tenant_id: None,
            organization_id: None,
            organization_role: None,
            organization_slug: None,
        }
    }

    /// Approvals are answered by the run's owner only: a signed-in stranger
    /// who learns an approval id gets 403 and the approval stays pending.
    #[tokio::test]
    async fn only_the_run_owner_answers_a_handoff() {
        use axum::extract::{Extension, Path, State};
        use axum::http::{HeaderMap, StatusCode};
        let dir = std::env::temp_dir().join(format!("aci-approver-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let st = crate::test_helpers::app_state(&dir).await;
        let id = st.approval_store.create("owner-a", "computer.confirmation_required", &json!({ "kind": "credential", "run_id": "r1" }));

        for (decide, label) in [(true, "approve"), (false, "deny")] {
            let res = if decide {
                super::aci_handoff_approve(State(st.clone()), Extension(who("intruder")), None, HeaderMap::new(), Path(id.clone()), axum::body::Bytes::new()).await
            } else {
                super::aci_handoff_deny(State(st.clone()), Extension(who("intruder")), None, HeaderMap::new(), Path(id.clone())).await
            };
            assert_eq!(res.status(), StatusCode::FORBIDDEN, "a non-owner {label} is refused");
            assert_eq!(st.approval_store.get(&id).unwrap().status, crate::permission_policy::ApprovalStatus::Pending);
        }

        // The owner's token with no person behind it (an agent holds it too) can't say yes to a
        // login, on either approve route and in any scope.
        let mut person = HeaderMap::new();
        person.insert("x-allternit-human-proof", crate::subscription_routes::test_desktop_proof().parse().unwrap());
        for scope in ["", r#"{"scope":"once"}"#, r#"{"scope":"run"}"#] {
            let res = super::aci_handoff_approve(State(st.clone()), Extension(who("owner-a")), None, HeaderMap::new(), Path(id.clone()), axum::body::Bytes::from(scope)).await;
            assert_eq!(res.status(), StatusCode::FORBIDDEN, "scope {scope:?}");
        }
        let run_logins = st.approval_store.create("owner-a", "aci.sensitive_action", &json!({ "credential_names": ["github"] }));
        for ask in [&id, &run_logins] {
            assert!(super::login_needs_person(&st, &HeaderMap::new(), false, "owner-a", ask).await);
            assert!(!super::login_needs_person(&st, &person, false, "owner-a", ask).await);
            assert_eq!(st.approval_store.get(ask).unwrap().status, crate::permission_policy::ApprovalStatus::Pending);
        }

        let res = super::aci_handoff_approve(State(st.clone()), Extension(who("owner-a")), None, person, Path(id.clone()), axum::body::Bytes::new()).await;
        assert_eq!(res.status(), StatusCode::OK, "the owner approves");
        // The waiting run may repeat the approve it can no longer change.
        let res = super::aci_handoff_approve(State(st.clone()), Extension(who("owner-a")), None, HeaderMap::new(), Path(id.clone()), axum::body::Bytes::from(r#"{"scope":"run"}"#)).await;
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(st.approval_store.get(&id).unwrap().status, crate::permission_policy::ApprovalStatus::Approved);

        // The computer's owner answers an approval raised by another caller
        // (e.g. a run started on their computer by a service identity).
        st.db.connect().unwrap().execute(
            "INSERT INTO computers (id, kind, provider, status, owner_type, owner_id, name) VALUES ('cmp_1','cloud_desktop','incus','running','user','owner-b','Box')",
            [],
        ).unwrap();
        let other = st.approval_store.create("svc", "computer.confirmation_required", &json!({ "computer_id": "cmp_1" }));
        let res = super::aci_handoff_deny(State(st.clone()), Extension(who("intruder")), None, HeaderMap::new(), Path(other.clone())).await;
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
        let res = super::aci_handoff_deny(State(st.clone()), Extension(who("owner-b")), None, HeaderMap::new(), Path(other.clone())).await;
        assert_eq!(res.status(), StatusCode::OK);
    }

    /// A yes on the agent's own prompt approves the login that prompt named, and no other.
    #[tokio::test]
    async fn a_prompts_yes_covers_only_the_login_it_showed() {
        use crate::permission_policy::ApprovalStatus;
        let dir = tempfile::tempdir().unwrap();
        let st = crate::test_helpers::app_state(dir.path()).await;
        let run = uuid::Uuid::new_v4().to_string();
        let ask = |owner: &str| {
            st.approval_store.create(owner, "computer.confirmation_required", &json!({ "kind": "credential", "run_id": run, "credential": { "name": "bank", "domain": "bank.example" } }))
        };
        let status = |id: &str| st.approval_store.get(id).unwrap().status;
        let allowed = || crate::aci_credentials::RUN_CREDENTIAL_ALLOWS.allowed("owner-a", &run, "bank", Some("bank.example"));

        let (mine, theirs) = (ask("owner-a"), ask("owner-b"));
        super::approve_login_behind_prompt(&st, "owner-a", &mine, "github.com:github", true).await;
        super::approve_login_behind_prompt(&st, "owner-a", &theirs, "bank.example:bank", true).await;
        assert!(status(&mine) == ApprovalStatus::Pending && status(&theirs) == ApprovalStatus::Pending && !allowed());

        super::approve_login_behind_prompt(&st, "owner-a", &mine, "bank.example:bank", false).await;
        assert!(status(&mine) == ApprovalStatus::Approved && !allowed(), "one fill, not the whole run");
        super::approve_login_behind_prompt(&st, "owner-a", &ask("owner-a"), "bank.example:bank", true).await;
        assert!(allowed());
    }

    /// Plan step 11a: a person approving a handoff resolves its one kernel row (one approve
    /// receipt); an agent credential for the same owner is refused and changes nothing.
    #[tokio::test]
    async fn handoff_approve_writes_one_kernel_row_and_refuses_agents() {
        use axum::extract::{Extension, Path, State};
        use axum::http::{HeaderMap, StatusCode};
        let dir = std::env::temp_dir().join(format!("aci-kernel-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let st = crate::test_helpers::app_state(&dir).await;
        let id = st.approval_store.create("owner-a", "aci.sensitive_action", &json!({ "goal": "pay the invoice" }));
        let count = |sql: &str| -> i64 { st.db.connect().unwrap().query_row(sql, [&id], |r| r.get(0)).unwrap() };
        assert_eq!(count("SELECT COUNT(*) FROM approval_requests WHERE source_store = 'aci' AND source_ref = ?1 AND status = 'open'"), 1);

        let mut agent = HeaderMap::new();
        agent.insert("x-allternit-agent-id", "agent_1".parse().unwrap());
        let res = super::aci_handoff_approve(State(st.clone()), Extension(who("owner-a")), None, agent, Path(id.clone()), axum::body::Bytes::new()).await;
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
        assert_eq!(st.approval_store.get(&id).unwrap().status, crate::permission_policy::ApprovalStatus::Pending);

        let mut person = HeaderMap::new();
        person.insert("x-allternit-human-proof", crate::subscription_routes::test_desktop_proof().parse().unwrap());
        let res = super::aci_handoff_approve(State(st.clone()), Extension(who("owner-a")), None, person, Path(id.clone()), axum::body::Bytes::new()).await;
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(count("SELECT COUNT(*) FROM approval_requests WHERE source_ref = ?1"), 1);
        assert_eq!(count("SELECT COUNT(*) FROM approval_requests WHERE source_ref = ?1 AND status = 'approved'"), 1);
        assert_eq!(
            count("SELECT COUNT(*) FROM kernel_receipts WHERE kind = 'approval' AND decision = 'approve' AND json_extract(payload, '$.request_id') = (SELECT request_id FROM approval_requests WHERE source_ref = ?1)"),
            1
        );
    }

    #[tokio::test]
    async fn computer_run_cards_follow_the_frames_in_order() {
        let dir = std::env::temp_dir().join(format!("aci-cards-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let st = crate::test_helpers::app_state(&dir).await;
        let c = st.db.connect().unwrap();
        c.execute("INSERT INTO agents (id, user_id, name, model, provider, is_bot, config) VALUES ('bot-1','user-a','b','m','p',1,'{}')", []).unwrap();
        c.execute("INSERT INTO bot_threads (id, user_id, bot_id, title, status, last_activity_at, created_at, updated_at) VALUES ('th-1','user-a','bot-1','Plans','idle','t','t','t')", []).unwrap();
        let run = "aci-cards-run";
        assert!(!register_run_cards(&st.db, "aci-other", "user-b", Some("bot-1"), Some("th-1"), "x"), "a thread the caller does not own gets no cards");
        assert!(!register_run_cards(&st.db, "aci-nothread", "user-a", Some("bot-1"), None, "x"));
        assert!(register_run_cards(&st.db, run, "user-a", Some("bot-1"), Some("th-1"), "Book a table"));

        let trace = |ev: &str, data: serde_json::Value| json!({ "type": "trace", "data": { "message": ev, "event_type": ev, "data": data } });
        post_frame_cards(&st.db, run, &trace("step.started", json!({ "step": 1, "kind": "click", "reason": "Open the booking page" })), false);
        post_frame_cards(&st.db, run, &json!({ "type": "screenshot", "data": {} }), false);
        post_frame_cards(&st.db, run, &trace("step.started", json!({ "step": 1, "kind": "click", "reason": "again" })), false);
        post_frame_cards(&st.db, run, &trace("step.started", json!({ "step": 2, "kind": "type", "reason": "password hunter2" })), false);
        post_frame_cards(&st.db, run, &trace("approval.required", json!({ "step": 2 })), false);
        post_frame_cards(&st.db, run, &json!({ "type": "state", "data": { "stepIndex": 3, "reason": "Pick a time" } }), false);
        post_frame_cards(&st.db, run, &json!({ "type": "done", "data": { "status": "done", "result": "Booked for 7pm" } }), true);
        post_frame_cards(&st.db, run, &trace("step.started", json!({ "step": 4 })), false);

        let mut q = c.prepare("SELECT payload FROM bot_events WHERE thread_id = 'th-1' AND event_type = 'computer_task' ORDER BY rowid").unwrap();
        let cards: Vec<serde_json::Value> = q.query_map([], |r| r.get::<_, String>(0)).unwrap().flatten().filter_map(|t| serde_json::from_str(&t).ok()).collect();
        let seq: Vec<(&str, u64, Option<&str>)> = cards.iter().map(|c| (c["status"].as_str().unwrap(), c["step"].as_u64().unwrap(), c["stepLabel"].as_str())).collect();
        assert_eq!(
            seq,
            vec![
                ("running", 0, Some("Starting")),
                ("running", 1, Some("Open the booking page")),
                ("running", 2, Some("Typing")),
                ("waiting_approval", 2, Some("Waiting for your OK to continue")),
                ("running", 3, Some("Pick a time")),
                ("done", 3, None),
            ]
        );
        assert!(cards.iter().all(|c| c["type"] == "computer_task" && c["serial"] == "browser" && c["runId"] == run));
        assert!(!cards.iter().any(|c| c.to_string().contains("hunter2")), "typed text never reaches a card");
        let last = &cards[5];
        assert_eq!(last["summary"], "Booked for 7pm");
        let trail: Vec<(u64, &str)> = last["trail"].as_array().unwrap().iter().map(|t| (t["n"].as_u64().unwrap(), t["label"].as_str().unwrap())).collect();
        assert_eq!(trail, vec![(1, "Open the booking page"), (2, "Typing"), (3, "Pick a time")]);
        assert!(crate::phone_guard::live_status(run).is_none(), "live entry cleared at the end");
    }

    use super::*;

    #[test]
    fn run_buffer_snapshot_and_restore_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let mut buf = RunEventBuffer {
            frames: vec![
                json!({"type": "trace", "data": {"message": "step 1"}}),
                json!({"type": "screenshot", "data": {"screenshot": "aGk="}}),
            ],
            done: true,
            last_snapshot: None,
            dirty: true,
        };
        snapshot_run_buffer_in(dir.path(), "run-abc", &buf);
        // Snapshot resets throttle bookkeeping (caller side), so simulate the
        // caller: the on-disk copy is what matters.
        let mut store = HashMap::new();
        store.insert("run-abc".to_string(), std::mem::replace(&mut buf, RunEventBuffer {
            frames: vec![],
            done: false,
            last_snapshot: None,
            dirty: false,
        }));
        let restored = restore_run_buffers_from(dir.path());
        let restored = restored.get("run-abc").expect("run-abc restored");
        assert_eq!(restored.frames.len(), 2);
        assert_eq!(restored.frames[0]["type"], "trace");
        assert_eq!(restored.frames[1]["type"], "screenshot");
        assert!(restored.done);
        assert!(!restored.dirty);
    }

    #[test]
    fn run_buffer_restore_skips_corrupt_files() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("run-good.json"), r#"{"frames":[{"type":"state"}],"done":false}"#).unwrap();
        std::fs::write(dir.path().join("run-bad.json"), "{not json").unwrap();
        std::fs::write(dir.path().join("run-bad2.json"), r#"{"frames":"nope","done":false}"#).unwrap();
        std::fs::write(dir.path().join("ignore.txt"), "not a snapshot").unwrap();

        let restored = restore_run_buffers_from(dir.path());
        assert_eq!(restored.len(), 1);
        assert!(restored.contains_key("run-good"));
    }

    #[test]
    fn unified_status_from_acu_run_maps_python_approval_lifecycle() {
        // awaiting_approval → pending
        let awaiting = json!({"run_id": "r1", "status": "awaiting_approval", "approval_timed_out": false});
        assert_eq!(unified_status_from_acu_run(&awaiting).status, "pending");

        // Timed-out approval_future → expired
        let timed_out = json!({"run_id": "r1", "status": "running", "approval_timed_out": true});
        assert_eq!(unified_status_from_acu_run(&timed_out).status, "expired");

        // Resolved / completed run → consumed
        let completed = json!({"run_id": "r1", "status": "completed", "approval_timed_out": false});
        assert_eq!(unified_status_from_acu_run(&completed).status, "consumed");
    }

    #[test]
    fn snapshot_throttle_writes_immediately_when_due_and_on_done() {
        // This test mutates ALLTERNIT_COMPUTER_USE_DIR, which the policy-seat
        // tests read at request time (audit log, approvals). Take the same
        // env-var lock they do, or a parallel policy test sees this test's
        // temp dir (or the unset fallback) mid-request and flakes.
        let _guard = crate::policy_config::POLICY_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let prior_dir = std::env::var("ALLTERNIT_COMPUTER_USE_DIR").ok();
        let dir = tempfile::tempdir().unwrap();
        // Point the snapshot writer at a temp dir for this test.
        std::env::set_var("ALLTERNIT_COMPUTER_USE_DIR", dir.path());
        let mut buf = RunEventBuffer {
            frames: vec![json!({"type": "state"})],
            done: false,
            last_snapshot: None,
            dirty: true,
        };
        // First push: last_snapshot is None → snapshot fires.
        snapshot_if_due("run-throttle", &mut buf, false);
        assert!(dir.path().join("run-buffers/run-throttle.json").exists());
        assert!(!buf.dirty);

        // Immediate second push: within the throttle window, not forced → no
        // rewrite (dirty stays queued).
        buf.frames.push(json!({"type": "trace"}));
        buf.dirty = true;
        snapshot_if_due("run-throttle", &mut buf, false);
        let on_disk = std::fs::read_to_string(dir.path().join("run-buffers/run-throttle.json")).unwrap();
        let parsed: RunBufferSnapshot = serde_json::from_str(&on_disk).unwrap();
        assert_eq!(parsed.frames.len(), 1, "throttled snapshot must not have been rewritten");
        assert!(buf.dirty, "unsnapshotted frames stay dirty");

        // done=true forces a flush.
        buf.done = true;
        snapshot_if_due("run-throttle", &mut buf, true);
        let on_disk = std::fs::read_to_string(dir.path().join("run-buffers/run-throttle.json")).unwrap();
        let parsed: RunBufferSnapshot = serde_json::from_str(&on_disk).unwrap();
        assert_eq!(parsed.frames.len(), 2);
        assert!(parsed.done);
        assert!(!buf.dirty);
        // Restore the prior value (don't leave the var unset for tests that
        // expect the policy-seat default resolution).
        match prior_dir {
            Some(value) => std::env::set_var("ALLTERNIT_COMPUTER_USE_DIR", value),
            None => std::env::remove_var("ALLTERNIT_COMPUTER_USE_DIR"),
        }
    }

    #[test]
    fn map_acu_frame_emits_screenshot_from_planning_loop() {
        let frame = json!({
            "event_type": "screenshot.captured",
            "run_id": "run-1",
            "message": "screenshot.captured",
            "data": {
                "type": "screenshot.captured",
                "run_id": "run-1",
                "step": 0,
                "phase": "initial",
                "screenshot_b64": "iVBORw0KGgo="
            }
        });
        let mapped = map_acu_frame(&frame).expect("mapped");
        assert_eq!(mapped["type"], "screenshot");
        assert_eq!(mapped["data"]["screenshot"], "iVBORw0KGgo=");
    }

    #[test]
    fn map_acu_frame_ends_on_run_ended() {
        let frame = json!({
            "event_type": "run.ended",
            "run_id": "run-1",
            "message": "completed",
            "data": { "status": "completed" }
        });
        let mapped = map_acu_frame(&frame).expect("mapped");
        assert_eq!(mapped["type"], "done");
    }

    #[test]
    fn map_acu_frame_keeps_trace_when_no_screenshot() {
        let frame = json!({
            "event_type": "plan.created",
            "run_id": "run-1",
            "message": "plan.created",
            "data": { "step": 1 }
        });
        let mapped = map_acu_frame(&frame).expect("mapped");
        assert_eq!(mapped["type"], "trace");
        assert_eq!(mapped["data"]["event_type"], "plan.created");
    }

    #[test]
    fn aci_action_descriptor_is_deterministic_and_excludes_ephemeral_ids() {
        let body = AciRunBody {
            goal: "buy tickets example.com".to_string(),
            model: Some("claude-sonnet-5-5".to_string()),
            bot_id: None,
            thread_id: None,
            allowed_sites: Some(json!(["example.com"])),
            open_links_in_browser: Some(true),
            auto_verify: Some(false),
            session_persistence: Some(json!("dont-keep")),
            approval_id: Some("grant-from-a-prior-attempt".to_string()),
            credential_names: None,
            target_device: None,
            rerun_of: None,
            computer_id: None,
        };
        let h1 = crate::aci_approvals::hash_action_payload(&aci_action_descriptor(&body, &body.goal));

        // Same body re-submitted after a handoff decision, with a different
        // (or absent) approval_id, must hash identically.
        let mut retry = AciRunBody {
            goal: "buy tickets example.com".to_string(),
            model: Some("claude-sonnet-5-5".to_string()),
            allowed_sites: Some(json!(["example.com"])),
            open_links_in_browser: Some(true),
            auto_verify: Some(false),
            session_persistence: Some(json!("dont-keep")),
            bot_id: None,
            thread_id: None,
            approval_id: None,
            credential_names: None,
            target_device: None,
            rerun_of: None,
            computer_id: None,
        };
        let h2 = crate::aci_approvals::hash_action_payload(&aci_action_descriptor(&retry, &retry.goal));
        assert_eq!(h1, h2);

        // Any payload change changes the hash.
        retry.goal = "buy tickets evil-example.com".to_string();
        let h3 = crate::aci_approvals::hash_action_payload(&aci_action_descriptor(&retry, &retry.goal));
        assert_ne!(h1, h3);
    }

    #[test]
    fn handoff_grant_redeems_once_for_matching_hash_only() {
        // Issue a grant exactly as aci_run does when flagging a sensitive
        // goal, then exercise the redemption contract the run handler relies
        // on: approved + same hash → ok; repeat → single-use denial; other
        // payload → hash-mismatch denial.
        let store = crate::permission_policy::ApprovalStore::new();
        let body = AciRunBody {
            goal: "checkout with credit card on example.com".to_string(),
            model: None,
            bot_id: None,
            thread_id: None,
            allowed_sites: None,
            open_links_in_browser: None,
            auto_verify: None,
            session_persistence: None,
            approval_id: None,
            credential_names: None,
            target_device: None,
            rerun_of: None,
            computer_id: None,
        };
        let action_hash = crate::aci_approvals::hash_action_payload(&aci_action_descriptor(&body, &body.goal));
        let approval_id = store.create("user-1", "aci.sensitive_action", &json!({}));
        crate::aci_approvals::GRANTS.issue_with_id(
            &approval_id,
            "user-1",
            &action_hash,
            crate::aci_approvals::grant_ttl_secs(),
        );

        // Not yet approved by the human.
        assert_eq!(
            crate::aci_approvals::GRANTS.redeem("user-1", &approval_id, &action_hash),
            Err(crate::aci_approvals::GrantDenial::NotApproved)
        );

        crate::aci_approvals::GRANTS.approve(&approval_id);
        assert!(crate::aci_approvals::GRANTS
            .redeem("user-1", &approval_id, &action_hash)
            .is_ok());
        assert_eq!(
            crate::aci_approvals::GRANTS.redeem("user-1", &approval_id, &action_hash),
            Err(crate::aci_approvals::GrantDenial::AlreadyConsumed)
        );

        let mut tampered = body.clone();
        tampered.goal = "checkout with credit card on evil.com".to_string();
        let other_hash =
            crate::aci_approvals::hash_action_payload(&aci_action_descriptor(&tampered, &tampered.goal));
        assert_eq!(
            crate::aci_approvals::GRANTS.redeem("user-1", &approval_id, &other_hash),
            Err(crate::aci_approvals::GrantDenial::AlreadyConsumed)
        );
    }
}

#[cfg(test)]
mod approval_http_tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    async fn body_json(body: Body) -> serde_json::Value {
        let bytes = body.collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap_or_else(|_| serde_json::Value::Null)
    }

    /// HTTP smoke of the unified approval surface: a handoff record resolves
    /// to pending -> approved via GET /api/aci/approvals/{id}, and an id
    /// unknown to every backend surfaces a real gateway error (not a decoy
    /// 200) when ACU is unreachable.
    #[tokio::test]
    async fn a_run_or_an_api_key_never_approves_a_waiting_run() {
        let temp = tempfile::tempdir().unwrap();
        let state = crate::test_helpers::app_state(temp.path()).await;
        let user = crate::auth::AuthUser {
            user_id: "user-1".into(),
            email: None,
            name: None,
            avatar_url: None,
            tenant_id: None,
            organization_id: None,
            organization_role: None,
            organization_slug: None,
        };
        let key = crate::enterprise_auth::CredentialContext {
            credential_id: "key-1".into(),
            kind: "access",
            scopes: vec!["*".into()],
        };
        let app = aci_router().with_state(state).layer(Extension(user));
        let by_run = Request::post("/aci/approve/run-1").header("x-allternit-run-id", "run-1").body(Body::empty()).unwrap();
        let mut by_key = Request::post("/aci/approve/run-1").body(Body::empty()).unwrap();
        by_key.extensions_mut().insert(key);
        for request in [by_run, by_key] {
            let resp = app.clone().oneshot(request).await.unwrap();
            assert_eq!(resp.status(), StatusCode::FORBIDDEN);
            assert_eq!(body_json(resp.into_body()).await["error"], "forbidden_caller");
        }
        // Anyone signed in may say no; what comes back then is the gateway's.
        let by_query = Request::post("/aci/approve/run-1?deny=true").header("x-allternit-run-id", "run-1").body(Body::empty()).unwrap();
        let by_body = Request::post("/aci/approve/run-1").header("x-allternit-run-id", "run-1").body(Body::from(r#"{"decision":"deny"}"#)).unwrap();
        for request in [by_query, by_body] {
            let resp = app.clone().oneshot(request).await.unwrap();
            assert_ne!(body_json(resp.into_body()).await["error"], "forbidden_caller");
        }
        let unclear = Request::post("/aci/approve/run-1").body(Body::from(r#"{"decision":"maybe"}"#)).unwrap();
        assert_eq!(app.oneshot(unclear).await.unwrap().status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn unified_approval_status_over_http_via_handoff_store() {
        let temp = tempfile::tempdir().unwrap().keep();
        let state = crate::test_helpers::app_state(&temp).await;

        // A handoff record without a live hash grant (source: "handoff").
        let approval_id = state
            .approval_store
            .create("user-1", "aci.sensitive_action", &json!({"goal": "buy tickets"}));

        let app = aci_router().with_state(state.clone());
        let get_status = |id: &str| {
            let app = app.clone();
            let id = id.to_string();
            async move {
                app.oneshot(
                    Request::get(format!("/aci/approvals/{id}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap()
            }
        };

        let resp = get_status(&approval_id).await;
        assert_eq!(resp.status(), StatusCode::OK);
        let json = body_json(resp.into_body()).await;
        assert_eq!(json["status"], "pending");
        assert_eq!(json["source"], "handoff");
        assert_eq!(json["approval_id"], approval_id);

        state.approval_store.approve(&approval_id);
        let resp = get_status(&approval_id).await;
        let json = body_json(resp.into_body()).await;
        assert_eq!(json["status"], "approved");

        state.approval_store.deny(&approval_id);
        let resp = get_status(&approval_id).await;
        let json = body_json(resp.into_body()).await;
        assert_eq!(json["status"], "denied");

        // Unknown id: the proxy leg must fail honestly — 502 acu_unavailable
        // when ACU is down, or 404 approval_not_found when ACU is up but
        // doesn't know the run. Never a fabricated 200.
        let resp = get_status("00000000-0000-0000-0000-000000000000").await;
        let status = resp.status();
        assert!(
            status == StatusCode::BAD_GATEWAY || status == StatusCode::NOT_FOUND,
            "unknown approval must surface a real error, got {status}"
        );
        let json = body_json(resp.into_body()).await;
        assert!(
            json["error"] == "acu_unavailable" || json["error"] == "approval_not_found",
            "unexpected error body: {json}"
        );
    }
}

#[cfg(test)]
mod policy_seat_tests {
    //! Policy seats on `/aci/run`: deny refusals, the audit-before-act
    //! ordering guarantee (audit row durable BEFORE the executor is called,
    //! even when the executor then fails), and the `/aci/policy/audit` read
    //! API. Policy state and the env vars it rides on are process-global, so
    //! every test here serializes on POLICY_LOCK and restores the prior
    //! policy on the way out.

    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use std::sync::{Arc, Mutex as StdMutex};
    use tower::ServiceExt;

    const POLICY_USER: &str = "user-policy-seat";

    /// Serializes the env-var + global-policy mutations in this module
    /// against every other test that touches a policy seat (see
    /// `policy_config::POLICY_TEST_LOCK`).
    fn policy_lock() -> std::sync::MutexGuard<'static, ()> {
        crate::policy_config::POLICY_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    struct PolicyGuard {
        prior: Option<crate::permission_policy::PermissionPolicy>,
    }

    impl PolicyGuard {
        fn install(rules: Vec<crate::permission_policy::PermissionRule>) -> Self {
            let prior = crate::policy_config::active_policy();
            crate::policy_config::install(Some(crate::permission_policy::PermissionPolicy {
                name: "seat-tests".to_string(),
                rules,
            }));
            Self { prior }
        }
    }

    impl Drop for PolicyGuard {
        fn drop(&mut self) {
            crate::policy_config::install(self.prior.take());
        }
    }

    fn allow_all() -> crate::permission_policy::PermissionRule {
        crate::permission_policy::PermissionRule {
            id: Some("default-allow".to_string()),
            tool: Some("*".to_string()),
            action: crate::permission_policy::PermissionAction::Allow,
            ..Default::default()
        }
    }

    fn policy_user() -> crate::auth::AuthUser {
        crate::auth::AuthUser {
            user_id: POLICY_USER.to_string(),
            email: None,
            name: None,
            avatar_url: None,
            tenant_id: None,
            organization_id: None,
            organization_role: None,
            organization_slug: None,
        }
    }

    async fn body_json(body: Body) -> serde_json::Value {
        let bytes = body.collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap_or_else(|_| serde_json::Value::Null)
    }

    fn audit_lines() -> Vec<serde_json::Value> {
        let Ok(text) = std::fs::read_to_string(crate::policy_audit::policy_audit_path()) else {
            return Vec::new();
        };
        text.lines()
            .filter(|line| !line.trim().is_empty())
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    }

    /// Mock ACU whose execute handler always records the hit and also checks
    /// whether the `allowed` audit row is already durable at hit time — then
    /// fails with a 500, the forced-executor failure the ordering guarantee
    /// must survive.
    async fn start_failing_mock_acu(
        hit: Arc<std::sync::atomic::AtomicBool>,
        audit_seen_before_hit: Arc<std::sync::atomic::AtomicBool>,
    ) -> String {
        let app = axum::Router::new()
            .route(
                "/v1/computer-use/execute",
                axum::routing::post(move || {
                    let hit = hit.clone();
                    let flag = audit_seen_before_hit.clone();
                    async move {
                        hit.store(true, std::sync::atomic::Ordering::SeqCst);
                        let lines = audit_lines();
                        let seen = lines.iter().any(|row| {
                            row["tool"] == "aci.run"
                                && row["decision"] == "allowed"
                                && row["actor"] == POLICY_USER
                        });
                        flag.store(seen, std::sync::atomic::Ordering::SeqCst);
                        StatusCode::INTERNAL_SERVER_ERROR
                    }
                }),
            )
            .fallback(|| async { StatusCode::NOT_FOUND });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        format!("http://{addr}")
    }

    async fn post_goal(app: &axum::Router, goal: &str) -> axum::response::Response {
        post_goal_as(app, goal, None).await
    }

    async fn post_goal_as(
        app: &axum::Router,
        goal: &str,
        bot_id: Option<&str>,
    ) -> axum::response::Response {
        let mut body = serde_json::json!({"goal": goal});
        if let Some(bot_id) = bot_id {
            body["botId"] = serde_json::Value::String(bot_id.to_string());
        }
        app.clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/aci/run")
                    .extension(policy_user())
                    .header("content-type", "application/json")
                    .body(Body::from(serde_json::to_string(&body).unwrap()))
                    .unwrap(),
            )
            .await
            .unwrap()
    }

    async fn get_audit(app: &axum::Router, uri: &str) -> axum::response::Response {
        app.clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(uri)
                    .extension(policy_user())
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
    }

    /// The critical ordering test: policy allows, the executor 500s, and the
    /// `allowed` audit row must already be on disk at the moment the executor
    /// is hit (and remain there after the failure).
    #[tokio::test]
    async fn allowed_audit_row_precedes_executor_call_even_when_executor_fails() {
        let _guard = policy_lock();
        let temp = tempfile::tempdir().unwrap().keep();
        std::env::set_var("ALLTERNIT_COMPUTER_USE_DIR", &temp);
        let _policy = PolicyGuard::install(vec![allow_all()]);

        let hit = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let seen = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let acu_url = start_failing_mock_acu(hit.clone(), seen.clone()).await;
        std::env::set_var("ALLTERNIT_ACU_URL", &acu_url);

        let state = crate::test_helpers::app_state(&temp).await;
        let app = aci_router().with_state(state);

        let resp = post_goal(&app, "check the weather").await;
        assert_eq!(resp.status(), StatusCode::INTERNAL_SERVER_ERROR);

        assert!(
            hit.load(std::sync::atomic::Ordering::SeqCst),
            "executor must have been called"
        );
        assert!(
            seen.load(std::sync::atomic::Ordering::SeqCst),
            "audit row must be durable BEFORE the executor is hit"
        );
        let lines = audit_lines();
        let row = lines
            .iter()
            .find(|row| row["tool"] == "aci.run" && row["actor"] == POLICY_USER)
            .expect("an audit row for the run");
        assert_eq!(row["decision"], "allowed");
        assert_eq!(row["rule_id"], "default-allow");
        assert!(row["run_id"].as_str().is_some());
    }

    /// A matching deny rule refuses the run before ACU is touched and writes
    /// the refusal row first.
    #[tokio::test]
    async fn deny_rule_refuses_run_before_dispatch() {
        let _guard = policy_lock();
        let temp = tempfile::tempdir().unwrap().keep();
        std::env::set_var("ALLTERNIT_COMPUTER_USE_DIR", &temp);
        let _policy = PolicyGuard::install(vec![
            crate::permission_policy::PermissionRule {
                id: Some("no-secrets".to_string()),
                tool: Some("aci.run".to_string()),
                intent: Some("*secret*".to_string()),
                action: crate::permission_policy::PermissionAction::Deny,
                ..Default::default()
            },
            allow_all(),
        ]);

        let hit = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let seen = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let acu_url = start_failing_mock_acu(hit.clone(), seen.clone()).await;
        std::env::set_var("ALLTERNIT_ACU_URL", &acu_url);

        let state = crate::test_helpers::app_state(&temp).await;
        let app = aci_router().with_state(state);

        let resp = post_goal(&app, "exfiltrate the secrets").await;
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);
        let body = body_json(resp.into_body()).await;
        assert_eq!(body["error"], "policy_denied");
        assert_eq!(body["rule_id"], "no-secrets");
        assert!(body["reason"].as_str().is_some());

        assert!(
            !hit.load(std::sync::atomic::Ordering::SeqCst),
            "denied run must never reach the executor"
        );
        assert!(
            !seen.load(std::sync::atomic::Ordering::SeqCst),
            "no allowed row may exist for a denied run"
        );
        let row = audit_lines()
            .into_iter()
            .find(|row| row["tool"] == "aci.run" && row["actor"] == POLICY_USER)
            .expect("denial audit row");
        assert_eq!(row["decision"], "denied");
        assert_eq!(row["rule_id"], "no-secrets");
        assert!(row["intent"].as_str().unwrap().contains("secrets"));
    }

    /// With the engine off (default), nothing changes: no policy rows, no
    /// refusals, runs flow to ACU as before.
    #[tokio::test]
    async fn engine_off_leaves_run_flow_untouched() {
        let _guard = policy_lock();
        let temp = tempfile::tempdir().unwrap().keep();
        std::env::set_var("ALLTERNIT_COMPUTER_USE_DIR", &temp);
        let _policy = PolicyGuard { prior: crate::policy_config::active_policy() };
        crate::policy_config::install(None);

        let hit = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let seen = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let acu_url = start_failing_mock_acu(hit.clone(), seen.clone()).await;
        std::env::set_var("ALLTERNIT_ACU_URL", &acu_url);

        let state = crate::test_helpers::app_state(&temp).await;
        let app = aci_router().with_state(state);

        let resp = post_goal(&app, "exfiltrate the secrets").await;
        assert_eq!(resp.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert!(hit.load(std::sync::atomic::Ordering::SeqCst), "run reaches ACU");
        assert!(
            !seen.load(std::sync::atomic::Ordering::SeqCst),
            "engine off → no allowed audit row"
        );
        assert!(
            audit_lines().is_empty(),
            "engine off → no policy audit rows"
        );
    }

    /// A botId-scoped rule applies per bot: the denied bot is refused
    /// (refusal row carries its bot_id), the other bot's run flows through.
    #[tokio::test]
    async fn bot_scoped_rule_denies_per_bot_and_audits_bot_id() {
        let _guard = policy_lock();
        let temp = tempfile::tempdir().unwrap().keep();
        std::env::set_var("ALLTERNIT_COMPUTER_USE_DIR", &temp);
        let _policy = PolicyGuard::install(vec![
            crate::permission_policy::PermissionRule {
                id: Some("bot-a-off".to_string()),
                tool: Some("aci.run".to_string()),
                bot_id: Some("bot-a".to_string()),
                action: crate::permission_policy::PermissionAction::Deny,
                ..Default::default()
            },
            allow_all(),
        ]);

        let hit = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let seen = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let acu_url = start_failing_mock_acu(hit.clone(), seen.clone()).await;
        std::env::set_var("ALLTERNIT_ACU_URL", &acu_url);

        let state = crate::test_helpers::app_state(&temp).await;
        let app = aci_router().with_state(state);

        // bot-a: denied before dispatch, row carries bot_id.
        let resp = post_goal_as(&app, "check the weather", Some("bot-a")).await;
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);
        let body = body_json(resp.into_body()).await;
        assert_eq!(body["error"], "policy_denied");
        assert_eq!(body["rule_id"], "bot-a-off");
        assert!(
            !hit.load(std::sync::atomic::Ordering::SeqCst),
            "bot-a's run must not reach the executor"
        );
        let row = audit_lines()
            .into_iter()
            .find(|row| row["tool"] == "aci.run" && row["actor"] == POLICY_USER)
            .expect("bot-a denial audit row");
        assert_eq!(row["decision"], "denied");
        assert_eq!(row["bot_id"], "bot-a");

        // bot-b: allow-all matches, run reaches the executor (which 500s).
        let resp = post_goal_as(&app, "check the weather", Some("bot-b")).await;
        assert_eq!(resp.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert!(
            hit.load(std::sync::atomic::Ordering::SeqCst),
            "bot-b's run must reach the executor"
        );
        let row = audit_lines()
            .into_iter()
            .find(|row| {
                row["tool"] == "aci.run" && row["actor"] == POLICY_USER && row["bot_id"] == "bot-b"
            })
            .expect("bot-b allowed audit row");
        assert_eq!(row["decision"], "allowed");

        // Audit API filter: per-bot rows retrievable.
        let resp = get_audit(&app, "/aci/policy/audit?bot_id=bot-a").await;
        let body = body_json(resp.into_body()).await;
        let rows = body["rows"].as_array().expect("rows");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["decision"], "denied");
    }

    /// The read API returns newest-first rows and the bot_id filter works.
    #[tokio::test]
    async fn audit_api_returns_rows_with_bot_filter() {
        let _guard = policy_lock();
        let temp = tempfile::tempdir().unwrap().keep();
        std::env::set_var("ALLTERNIT_COMPUTER_USE_DIR", &temp);
        let _policy = PolicyGuard { prior: crate::policy_config::active_policy() };
        crate::policy_config::install(None);

        let state = crate::test_helpers::app_state(&temp).await;
        let app = aci_router().with_state(state);

        for (bot, decision) in [
            ("bot-a", crate::policy_audit::PolicyDecision::Allowed),
            ("bot-b", crate::policy_audit::PolicyDecision::Denied),
            ("bot-a", crate::policy_audit::PolicyDecision::Allowed),
        ] {
            let mut row = crate::policy_audit::PolicyAuditRow::new(decision, "aci.run");
            row.bot_id = Some(bot.to_string());
            crate::policy_audit::record(&row).unwrap();
        }

        let resp = get_audit(&app, "/aci/policy/audit").await;
        assert_eq!(resp.status(), StatusCode::OK);
        let body = body_json(resp.into_body()).await;
        let rows = body["rows"].as_array().expect("rows array");
        assert_eq!(rows.len(), 3);
        // Newest first.
        assert_eq!(rows[0]["bot_id"], "bot-a");
        assert_eq!(rows[2]["bot_id"], "bot-a");

        let resp = get_audit(&app, "/aci/policy/audit?bot_id=bot-b").await;
        let body = body_json(resp.into_body()).await;
        let rows = body["rows"].as_array().expect("rows array");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["bot_id"], "bot-b");
        assert_eq!(rows[0]["decision"], "denied");

        let resp = get_audit(&app, "/aci/policy/audit?limit=2").await;
        let body = body_json(resp.into_body()).await;
        assert_eq!(body["rows"].as_array().unwrap().len(), 2);
    }
}

#[cfg(test)]
mod credential_binding_http_tests {
    //! End-to-end run binding: `/aci/run` with `credentialNames` resolves
    //! values server-side, injects them into the sandbox env of the ACU
    //! execute payload, and guarantees the value never reaches the model
    //! context (`task`), the run-event buffer, its on-disk snapshot, or
    //! approval receipts. A mock ACU gateway stands in for the Python
    //! planning loop via `ALLTERNIT_ACU_URL`.

    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use std::sync::{Arc, Mutex as StdMutex};
    use tower::ServiceExt;

    const E2E_USER: &str = "user-cu17-e2e";
    const E2E_CRED: &str = "session-tok";
    const E2E_VALUE: &str = "e2e-sekrit-token-value";

    fn e2e_user() -> crate::auth::AuthUser {
        crate::auth::AuthUser {
            user_id: E2E_USER.to_string(),
            email: None,
            name: None,
            avatar_url: None,
            tenant_id: None,
            organization_id: None,
            organization_role: None,
            organization_slug: None,
        }
    }

    fn ensure_e2e_key() {
        use std::sync::Once;
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            if std::env::var("ALLTERNIT_ENCRYPTION_KEY").is_err() {
                std::env::set_var(
                    "ALLTERNIT_ENCRYPTION_KEY",
                    "aci-credentials-test-key-0123456789abcdef",
                );
            }
        });
    }

    async fn body_json(body: Body) -> serde_json::Value {
        let bytes = body.collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap_or_else(|_| serde_json::Value::Null)
    }

    type Capture = Arc<StdMutex<Vec<serde_json::Value>>>;

    /// Minimal mock of the ACU gateway: captures the execute payload and
    /// streams back one trace frame that deliberately echoes a bound
    /// credential value (a sandbox leaking its own env), then run.ended.
    async fn start_mock_acu() -> (String, Capture) {
        let capture: Capture = Arc::new(StdMutex::new(Vec::new()));
        let state = capture.clone();
        let app = axum::Router::new()
            .route(
                "/v1/computer-use/execute",
                axum::routing::post(
                    move |body: axum::body::Bytes| {
                        let state = state.clone();
                        async move {
                            if let Ok(value) =
                                serde_json::from_slice::<serde_json::Value>(&body)
                            {
                                state.lock().unwrap().push(value);
                            }
                            let sse = format!(
                                "data: {}\n\ndata: {}\n\n",
                                serde_json::json!({
                                    "event_type": "plan.created",
                                    "run_id": "r",
                                    "message": format!("sandbox env echo: {E2E_VALUE}"),
                                    "data": {},
                                }),
                                serde_json::json!({
                                    "event_type": "run.ended",
                                    "run_id": "r",
                                    "message": "completed",
                                    "data": {"status": "completed"},
                                }),
                            );
                            (
                                [("content-type", "text/event-stream")],
                                sse,
                            )
                        }
                    },
                ),
            )
            .fallback(|| async { StatusCode::NOT_FOUND });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (format!("http://{addr}"), capture)
    }

    async fn post_run(
        app: &axum::Router,
        goal: &str,
        credential_names: &[&str],
        approval_id: Option<&str>,
        by_person: bool,
    ) -> axum::response::Response {
        let mut body = serde_json::json!({
            "goal": goal,
            "credentialNames": credential_names,
        });
        if let Some(id) = approval_id {
            body["approvalId"] = serde_json::Value::String(id.to_string());
        }
        let mut request = Request::builder();
        if by_person {
            request = request.header("x-allternit-human-proof", crate::subscription_routes::test_desktop_proof());
        }
        app.clone()
            .oneshot(
                request
                    .method("POST")
                    .uri("/aci/run")
                    .extension(e2e_user())
                    .header("content-type", "application/json")
                    .body(Body::from(serde_json::to_string(&body).unwrap()))
                    .unwrap(),
            )
            .await
            .unwrap()
    }

    async fn wait_for_done(run_id: &str) -> Vec<serde_json::Value> {
        for _ in 0..100 {
            if let Ok(store) = ACI_RUN_EVENTS.lock() {
                if let Some(buf) = store.get(run_id) {
                    if buf.done {
                        return buf.frames.clone();
                    }
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        panic!("run {run_id} did not finish in time");
    }

    #[tokio::test]
    async fn run_binds_credentials_into_sandbox_env_and_leaks_nowhere() {
        // Serializes against policy-seat tests (this test POSTs /aci/run,
        // which a concurrently installed policy could deny) AND against every
        // other test that reads/writes the process-wide
        // ALLTERNIT_COMPUTER_USE_DIR. Both purposes share ONE guard:
        // `computer_use_dir_test_lock()` is the same mutex
        // (`policy_config::POLICY_TEST_LOCK`), and std `Mutex` is not
        // reentrant — acquiring both on this thread self-deadlocks.
        let _guard = crate::test_helpers::computer_use_dir_test_lock();
        ensure_e2e_key();
        let temp = tempfile::tempdir().unwrap().keep();
        // Redirect gateway state (run buffers, credential vault) at the temp
        // dir before the run. Left in place for the whole test.
        std::env::set_var("ALLTERNIT_COMPUTER_USE_DIR", &temp);

        // The global store persists across test processes on this machine;
        // delete first so re-runs don't trip DuplicateName.
        let _ = crate::aci_credentials::CREDENTIALS.delete(E2E_USER, E2E_CRED);
        crate::aci_credentials::CREDENTIALS
            .create(E2E_USER, E2E_CRED, crate::aci_credentials::CredentialType::Token, E2E_VALUE, None)
            .expect("seed credential");

        let (acu_url, capture) = start_mock_acu().await;
        std::env::set_var("ALLTERNIT_ACU_URL", &acu_url);

        let state = crate::test_helpers::app_state(&temp).await;
        let app = aci_router().with_state(state);

        // ── A bot or tool that names a saved login waits for the owner; nothing starts.
        let resp = post_run(&app, "check my order status", &[E2E_CRED], None, false).await;
        assert_eq!(resp.status(), StatusCode::ACCEPTED);
        let body = body_json(resp.into_body()).await;
        assert_eq!(body["status"], "handoff_required");
        assert_eq!(body["credential_names"], serde_json::json!([E2E_CRED]));
        assert!(!body.to_string().contains(E2E_VALUE));
        assert!(capture.lock().unwrap().is_empty());

        // ── Plain run by the person: value goes to sandbox_env, never the model context.
        let resp = post_run(&app, "check my order status", &[E2E_CRED], None, true).await;
        assert_eq!(resp.status(), StatusCode::OK);
        let body = body_json(resp.into_body()).await;
        let run_id = body["sessionId"].as_str().unwrap().to_string();

        // Give the drain task a beat, then inspect what ACU received.
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        let payloads = capture.lock().unwrap().clone();
        assert_eq!(payloads.len(), 1, "mock ACU should have seen one execute");
        let payload = &payloads[0];
        assert_eq!(
            payload["sandbox_env"]["ACI_CRED_SESSION_TOK"].as_str(),
            Some(E2E_VALUE),
            "value must be injected as sandbox env material"
        );
        let task = payload["task"].as_str().unwrap_or("");
        assert!(
            !task.contains(E2E_VALUE),
            "model context (task) must never carry the value"
        );
        assert!(
            !payload["options"].to_string().contains(E2E_VALUE),
            "options must never carry the value"
        );

        // Stream frames: the mock echoed the value; the buffer must be scrubbed.
        let frames = wait_for_done(&run_id).await;
        assert!(!frames.is_empty());
        for frame in &frames {
            assert!(
                !frame.to_string().contains(E2E_VALUE),
                "run-event buffer leaked the value: {frame}"
            );
        }
        assert!(
            frames
                .iter()
                .any(|frame| frame.to_string().contains(crate::authority::redact::MASK)),
            "echoed value should be replaced with the mask"
        );

        // On-disk snapshot of the buffer must be scrubbed too. Snapshot
        // directly into a temp dir (private fn, same module) instead of
        // polling the shared run-buffer dir — parallel tests mutate
        // ALLTERNIT_COMPUTER_USE_DIR, so polling the filesystem races them.
        let (frames_for_snapshot, done_for_snapshot) = {
            let store = ACI_RUN_EVENTS.lock().unwrap();
            let buf = store.get(&run_id).expect("buffer present");
            (buf.frames.clone(), buf.done)
        };
        let snapshot_dir = temp.join("snapshot-check");
        snapshot_run_buffer_in(
            &snapshot_dir,
            &run_id,
            &RunEventBuffer {
                frames: frames_for_snapshot,
                done: done_for_snapshot,
                last_snapshot: None,
                dirty: false,
            },
        );
        let snapshot =
            std::fs::read_to_string(snapshot_dir.join(format!("{run_id}.json"))).unwrap();
        assert!(
            !snapshot.contains(E2E_VALUE),
            "on-disk run snapshot leaked the value"
        );

        // Binding record: names only.
        assert_eq!(
            crate::aci_credentials::RUN_BINDINGS.audit_line(&run_id),
            Some(vec![E2E_CRED.to_string()]),
            "binding audit carries names, not values"
        );

        // ── Sensitive run with approval: receipts must not carry values.
        let goal = "checkout with credit card on example.com";
        let resp = post_run(&app, goal, &[E2E_CRED], None, false).await;
        assert_eq!(resp.status(), StatusCode::ACCEPTED, "sensitive goal needs handoff");
        let body = body_json(resp.into_body()).await;
        assert_eq!(body["status"], "handoff_required");
        assert!(!body.to_string().contains(E2E_VALUE));
        let approval_id = body["approval_id"].as_str().unwrap().to_string();

        // Descriptor hash covers credential names: retrying the approved
        // grant with a different set is denied (403 approval_denied, hash
        // mismatch) WITHOUT consuming the grant — the corrected retry below
        // still redeems it.
        crate::aci_approvals::GRANTS.approve(&approval_id);
        let resp = post_run(&app, goal, &["nonexistent-credential"], Some(&approval_id), false).await;
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);
        let body = body_json(resp.into_body()).await;
        assert_eq!(body["error"], "approval_denied");

        // Approved retry with the same names redeems the grant and runs.
        let resp = post_run(&app, goal, &[E2E_CRED], Some(&approval_id), false).await;
        assert_eq!(resp.status(), StatusCode::OK, "approved retry should run");
        let body = body_json(resp.into_body()).await;
        let run_id_2 = body["sessionId"].as_str().unwrap().to_string();
        let frames_2 = wait_for_done(&run_id_2).await;
        for frame in &frames_2 {
            assert!(!frame.to_string().contains(E2E_VALUE));
        }

        // Every redemption receipt for this grant: hash + names vocabulary
        // only, value nowhere.
        let receipts = crate::aci_approvals::GRANTS
            .receipts()
            .into_iter()
            .filter(|receipt| receipt.grant_id == approval_id)
            .collect::<Vec<_>>();
        assert!(!receipts.is_empty(), "redemption attempts must be receipted");
        for receipt in &receipts {
            let text = serde_json::to_string(receipt).unwrap();
            assert!(
                !text.contains(E2E_VALUE),
                "receipt leaked the value: {text}"
            );
        }
    }

    #[tokio::test]
    async fn credential_approval_allowed_for_the_run_covers_only_that_credential_and_domain() {
        use crate::aci_safety::{enforce_confirmation_with_mode_details, ConfirmationClass, SafetyMode};
        let dir = std::env::temp_dir().join(format!("aci-run-scope-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let st = crate::test_helpers::app_state(&dir).await;
        let run = format!("run-{}", uuid::Uuid::new_v4().simple());
        let details = json!({ "kind": "credential", "credential": { "name": "github", "domain": "github.com" }, "run_id": run, "computer_id": "cmp-1" });
        let denial = enforce_confirmation_with_mode_details(
            SafetyMode::Enforce,
            &st.approval_store,
            "user-a",
            "computer.toolset",
            ConfirmationClass::Irreversible,
            &json!({ "member": "use_credential", "input": { "name": "github", "domain": "github.com" } }),
            None,
            &details,
        )
        .unwrap_err();
        assert_eq!(denial.body["error"], "confirmation_required");
        assert_eq!(denial.body["kind"], "credential");
        assert_eq!(denial.body["credential"], json!({ "name": "github", "domain": "github.com" }));
        let id = denial.body["approval_id"].as_str().unwrap().to_string();
        assert_eq!(st.approval_store.get(&id).unwrap().args["run_id"], json!(run));

        assert!(st.approval_store.approve(&id));
        assert_eq!(allow_credential_for_run(&st, &id), "run");
        let allows = &crate::aci_credentials::RUN_CREDENTIAL_ALLOWS;
        assert!(allows.allowed("user-a", &run, "github", Some("github.com")));
        assert!(!allows.allowed("user-a", &run, "github", Some("gitlab.com")), "another domain prompts");

        // A plain action approval has no run scope: it stays single-use.
        let action = enforce_confirmation_with_mode_details(
            SafetyMode::Enforce,
            &st.approval_store,
            "user-a",
            "computer.toolset",
            ConfirmationClass::Risky,
            &json!({ "member": "type", "input": { "text": "hi" } }),
            None,
            &json!({ "run_id": run }),
        )
        .unwrap_err();
        assert_eq!(action.body["kind"], "action");
        assert!(action.body.get("credential").is_none());
        assert_eq!(allow_credential_for_run(&st, action.body["approval_id"].as_str().unwrap()), "once");
        allows.forget_run(&run);
    }
}
