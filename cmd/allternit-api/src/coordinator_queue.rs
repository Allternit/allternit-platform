//! Per-project coordinator queue (G3). Every coordinator request for a
//! project goes through one lock, so two requests never plan at once.
//!
//! * A plain request (`coordinate_serialized`) waits for the lock, then runs
//!   as before and answers in the same call.
//! * A `batch: true` request (`enqueue`) stores the user message at once with
//!   `payload.batch = "pending"` and joins the project's open batch. The batch
//!   closes after `quiet` of silence (at most `max` after its first message,
//!   at most `max_messages` messages); then ONE planner call plans all of it.
//! * While a batch waits for the lock and plans, a `working` coordinator
//!   message is written and updated in place; the reply replaces it.
//!
//! The queue lives in this process. After a restart, a message still marked
//! `pending` gets a note asking the user to send it again; nothing starts on
//! its own (`note_stranded_pending`).

use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::time::Instant;
use tracing::warn;

use crate::coordinator_routes::{
    add_message, coordinate_batch, coordinate_in_folder, start_threads, CoordinatorRuntime, Outcome,
};
use crate::db::DbHandle;
use crate::order_source::{self, OrderedBy};
use rusqlite::params;

/// When a batch closes.
#[derive(Debug, Clone, Copy)]
pub struct Window {
    pub quiet: Duration,
    pub max: Duration,
    pub max_messages: usize,
}

impl Window {
    pub const DEFAULT: Window = Window {
        quiet: Duration::from_millis(2500),
        max: Duration::from_secs(10),
        max_messages: 8,
    };
}

pub const RESTART_NOTE: &str = "I restarted before planning this. Send it again.";

struct Open {
    id: String,
    user_id: String,
    workdir: Option<String>,
    /// Who sent the messages; not recorded once two different senders share a batch.
    ordered_by: OrderedBy,
    /// (stored message id, text), in arrival order.
    messages: Vec<(String, String)>,
    first: Instant,
    last: Instant,
}

struct Slot {
    lock: Arc<tokio::sync::Mutex<()>>,
    open: Mutex<Option<Open>>,
    wake: tokio::sync::Notify,
}

fn slot(user_id: &str, project_id: &str) -> Arc<Slot> {
    static SLOTS: OnceLock<Mutex<HashMap<String, Arc<Slot>>>> = OnceLock::new();
    let mut map = SLOTS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    map.entry(format!("{user_id}/{project_id}"))
        .or_insert_with(|| {
            Arc::new(Slot {
                lock: Arc::new(tokio::sync::Mutex::new(())),
                open: Mutex::new(None),
                wake: tokio::sync::Notify::new(),
            })
        })
        .clone()
}

/// Once per process, before the first request is queued: messages left
/// `pending` by the previous process can never be planned.
fn sweep_once(db: &DbHandle) {
    static SWEPT: std::sync::Once = std::sync::Once::new();
    SWEPT.call_once(|| {
        let n = note_stranded_pending(db);
        if n > 0 {
            warn!(projects = n, "pending batched messages were left by the last process; asked the users to send them again");
        }
    });
}

/// Boot: every project with leftover `pending` user messages gets one note
/// ([`RESTART_NOTE`]); the messages are marked `interrupted`. Returns how many
/// projects got a note. Nothing is planned or started.
pub fn note_stranded_pending(db: &DbHandle) -> usize {
    let Ok(conn) = db.connect() else { return 0 };
    let rows: Vec<(String, String, String)> = match conn.prepare("SELECT id, project_id, user_id FROM project_messages WHERE role = 'user' AND json_extract(payload, '$.batch') = 'pending'") {
        Ok(mut stmt) => stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map(|it| it.filter_map(Result::ok).collect()).unwrap_or_default(),
        Err(_) => return 0,
    };
    let mut noted = std::collections::HashSet::new();
    for (id, project, user) in rows {
        let _ = conn.execute("UPDATE project_messages SET payload = json_set(payload, '$.batch', 'interrupted') WHERE id = ?1", params![id]);
        if noted.insert((project.clone(), user.clone())) {
            let _ = add_message(
                db,
                &project,
                &user,
                "coordinator",
                RESTART_NOTE,
                json!({ "kind": "restart_note" }),
            );
        }
    }
    noted.len()
}

/// A plain (non-batched) request: wait behind the project's lock, then plan.
pub async fn coordinate_serialized<R: CoordinatorRuntime>(
    db: &DbHandle,
    rt: &R,
    user_id: &str,
    project_id: &str,
    message: &str,
    workdir: Option<&str>,
    attachments: Option<&Value>,
) -> Result<Outcome, String> {
    sweep_once(db);
    let lock = slot(user_id, project_id).lock.clone();
    let _held = lock.lock_owned().await;
    coordinate_in_folder(db, rt, user_id, project_id, message, workdir, attachments).await
}

/// A batched request: store the user message now, join the open batch.
/// Returns (the stored user message, the batch id).
pub async fn enqueue<R: CoordinatorRuntime + 'static>(
    db: &DbHandle,
    rt: Arc<R>,
    user_id: &str,
    project_id: &str,
    text: &str,
    workdir: Option<String>,
    window: Window,
) -> Result<(Value, String), String> {
    sweep_once(db);
    let owned: Option<String> = db
        .connect()
        .map_err(|e| e.to_string())?
        .query_row(
            "SELECT title FROM cowork_projects WHERE id = ?1 AND user_id = ?2",
            params![project_id, user_id],
            |r| r.get(0),
        )
        .ok();
    if owned.is_none() {
        return Err("project not found".into());
    }
    let slot = slot(user_id, project_id);
    let now = Instant::now();
    let order = order_source::current();
    let (user_msg, batch_id, full, new_batch) = {
        let mut open = slot.open.lock().unwrap_or_else(|e| e.into_inner());
        let batch_id = open
            .as_ref()
            .map(|o| o.id.clone())
            .unwrap_or_else(|| format!("batch-{}", uuid::Uuid::new_v4().simple()));
        let msg = add_message(
            db,
            project_id,
            user_id,
            "user",
            text,
            json!({ "batch": "pending", "batchId": batch_id }),
        )
        .map_err(|e| e.to_string())?;
        let id = msg["id"].as_str().unwrap_or_default().to_string();
        let new_batch = open.is_none();
        let o = open.get_or_insert_with(|| Open {
            id: batch_id.clone(),
            user_id: user_id.to_string(),
            workdir: workdir.clone(),
            ordered_by: order.clone(),
            messages: vec![],
            first: now,
            last: now,
        });
        if o.ordered_by != order {
            o.ordered_by = OrderedBy::default();
        }
        o.messages.push((id, text.to_string()));
        o.last = now;
        let full = if o.messages.len() >= window.max_messages {
            open.take()
        } else {
            None
        };
        (msg, batch_id, full, new_batch)
    };
    if let Some(batch) = full {
        spawn_run(db.clone(), rt, slot.clone(), project_id.to_string(), batch);
    } else if new_batch {
        tokio::spawn(close_when_quiet(
            db.clone(),
            rt,
            slot,
            project_id.to_string(),
            batch_id.clone(),
            window,
        ));
    } else {
        slot.wake.notify_one();
    }
    Ok((user_msg, batch_id))
}

async fn close_when_quiet<R: CoordinatorRuntime + 'static>(
    db: DbHandle,
    rt: Arc<R>,
    slot: Arc<Slot>,
    project_id: String,
    batch_id: String,
    window: Window,
) {
    loop {
        let deadline = {
            let open = slot.open.lock().unwrap_or_else(|e| e.into_inner());
            match open.as_ref() {
                Some(o) if o.id == batch_id => {
                    std::cmp::min(o.last + window.quiet, o.first + window.max)
                }
                _ => return, // already taken (it filled up)
            }
        };
        if Instant::now() >= deadline {
            break;
        }
        tokio::select! {
            _ = tokio::time::sleep_until(deadline) => {}
            _ = slot.wake.notified() => {}
        }
    }
    let batch = {
        let mut open = slot.open.lock().unwrap_or_else(|e| e.into_inner());
        if open.as_ref().map(|o| o.id == batch_id).unwrap_or(false) {
            open.take()
        } else {
            None
        }
    };
    if let Some(batch) = batch {
        spawn_run(db, rt, slot, project_id, batch);
    }
}

fn spawn_run<R: CoordinatorRuntime + 'static>(
    db: DbHandle,
    rt: Arc<R>,
    slot: Arc<Slot>,
    project_id: String,
    batch: Open,
) {
    tokio::spawn(async move { run_batch(&db, rt, &slot, &project_id, batch).await });
}

/// Initial `working` payload (phase "reading").
fn working_payload(batch_id: &str, phase: &str, count: usize, tasks: Value) -> Value {
    json!({ "kind": "working", "batchId": batch_id, "phase": phase, "messageCount": count, "tasks": tasks })
}

/// Update a `working` message in place.
pub fn set_working(
    db: &DbHandle,
    working_id: &str,
    batch_id: &str,
    phase: &str,
    count: usize,
    tasks: Value,
) {
    let payload = working_payload(batch_id, phase, count, tasks);
    let text = match phase {
        "reading" => format!(
            "Reading {count} message{}…",
            if count == 1 { "" } else { "s" }
        ),
        "planned" => "Planned. Setting up threads…".to_string(),
        _ => "Starting threads…".to_string(),
    };
    if let Ok(conn) = db.connect() {
        let _ = conn.execute(
            "UPDATE project_messages SET text = ?2, payload = ?3 WHERE id = ?1",
            params![working_id, text, payload.to_string()],
        );
    }
}

async fn run_batch<R: CoordinatorRuntime + 'static>(
    db: &DbHandle,
    rt: Arc<R>,
    slot: &Arc<Slot>,
    project_id: &str,
    batch: Open,
) {
    let count = batch.messages.len();
    let working = add_message(
        db,
        project_id,
        &batch.user_id,
        "coordinator",
        &format!(
            "Reading {count} message{}…",
            if count == 1 { "" } else { "s" }
        ),
        working_payload(&batch.id, "reading", count, json!([])),
    )
    .ok();
    let working_id = working
        .as_ref()
        .and_then(|w| w["id"].as_str().map(str::to_string));
    // One plan at a time per project: held across planning and thread creation.
    let held = slot.lock.clone().lock_owned().await;
    let texts: Vec<String> = batch.messages.iter().map(|(_, t)| t.clone()).collect();
    let plan = coordinate_batch(
        db,
        &*rt,
        &batch.user_id,
        project_id,
        &texts,
        batch.workdir.as_deref(),
        working_id.as_deref().map(|w| (w, batch.id.as_str())),
    );
    let result = order_source::scope(batch.ordered_by.clone(), plan).await;
    drop(held);
    if let Ok(conn) = db.connect() {
        for (id, _) in &batch.messages {
            let _ = conn.execute("UPDATE project_messages SET payload = json_set(payload, '$.batch', 'planned') WHERE id = ?1", params![id]);
        }
        if let Some(w) = &working_id {
            let _ = conn.execute("DELETE FROM project_messages WHERE id = ?1", params![w]);
        }
    }
    match result {
        Ok(outcome) => {
            if !outcome.start.is_empty() {
                let (db, user, project, start) = (
                    db.clone(),
                    batch.user_id.clone(),
                    project_id.to_string(),
                    outcome.start,
                );
                tokio::spawn(async move { start_threads(&db, &*rt, &user, &project, start).await });
            }
        }
        Err(e) => {
            warn!(project = %project_id, error = %e, "batched plan failed");
            let _ = add_message(
                db,
                project_id,
                &batch.user_id,
                "coordinator",
                "I couldn't plan this. Send it again.",
                json!({ "kind": "error" }),
            );
        }
    }
}
