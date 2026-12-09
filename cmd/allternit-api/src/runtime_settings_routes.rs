//! Runtime Settings + Driver API routes
//!
//! Backs `surfaces/ai.allternit.com/src/hooks/useRuntimeSettings.ts`.
//! Settings persist per user in the `runtime_settings` table (V142); missing
//! sections fall back to server defaults. Driver reports are honest probes:
//! availability comes from the drivers actually registered on `AppState` and,
//! for the process driver, a real reachability check against the gizzi
//! runtime. Nothing here fabricates a healthy status.

use axum::{
    extract::{Extension, Json, Path, State},
    http::StatusCode,
    response::IntoResponse,
    routing::{get, post},
    Router,
};
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Map, Value};
use std::sync::Arc;
use tracing::warn;

use crate::auth::AuthUser;
use crate::AppState;

const DRIVER_TYPES: &[&str] = &["process", "container", "microvm", "wasm"];
const ISOLATION_LEVELS: &[&str] = &["limited", "standard", "hardened", "maximum"];
const CAPTURE_LEVELS: &[&str] = &["none", "minimal", "full"];
const SETTING_KEYS: &[&str] = &["driver", "resources", "replay", "prewarm", "versioning"];

pub fn runtime_settings_router() -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/runtime/settings",
            get(get_settings).put(update_settings),
        )
        .route("/appearance/:key", get(get_appearance).put(put_appearance))
        .route("/deck-pins", get(get_deck_pins).put(put_deck_pins))
        .route("/project-pad/:scope", get(get_project_pad).put(put_project_pad))
        .route("/runtime/settings/reset", post(reset_settings))
        .route("/runtime/drivers", get(list_drivers))
        .route("/runtime/drivers/:type/status", get(driver_status))
        .route("/runtime/drivers/:type/activate", post(activate_driver))
}

// Appearance recipes are user preferences, isolated from execution settings.
// Reuse the runtime_settings key/value store; runtime reset only touches SETTING_KEYS.
fn valid_appearance_key(key: &str) -> bool {
    if key.len() > 2048 { return false; }
    let Ok(Value::Array(parts)) = serde_json::from_str::<Value>(key) else { return false; };
    parts.iter().all(|v| v.as_str().is_some_and(|s| !s.is_empty()))
        && ((parts.len() == 3 && parts[0] == "project") || (parts.len() == 4 && parts[0] == "folder"))
}

fn validate_appearance(a: &Value) -> bool {
    if a.is_null() { return true; }
    let Some(obj) = a.as_object() else { return false; };
    if a.to_string().len() > 130000 || a["version"] != 1 || !a["documents"].is_boolean() { return false; }
    for key in ["color", "paperColor", "overlayColor"] {
        if !a[key].as_str().is_some_and(|s| s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit())) { return false; }
    }
    if let Some(color) = obj.get("bannerColor") {
        if !color.as_str().is_some_and(|s| s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit())) { return false; }
    }
    if !a["overlay"].as_str().is_some_and(|s| ["none", "symbol", "text", "image"].contains(&s)) { return false; }
    if !a["symbol"].as_str().is_some_and(|s| ["sparkle", "code", "briefcase", "robot", "star", "heart", "lightning", "leaf", "globe", "music", "camera", "book", "game", "palette", "terminal", "diamond", "github", "figma", "react", "typescript", "python", "slack", "notion", "openai", "folder", "rocket", "shield", "target", "chart", "database", "cloud", "puzzle", "gear", "wrench", "bug", "flask", "graduation", "megaphone", "users", "chat", "mail", "calendar", "clock", "check", "map", "compass", "plant", "coffee", "sun", "moon", "mountains", "lightbulb", "cube", "stack", "shopping", "gift", "apple", "google", "microsoft", "amazon", "adobe", "android", "discord", "telegram", "whatsapp", "spotify", "youtube", "x", "linkedin", "instagram", "facebook", "tiktok", "twitch", "reddit", "pinterest", "zoom", "dropbox", "googledrive", "gmail", "gitlab", "bitbucket", "docker", "kubernetes", "cloudflare", "vercel", "netlify", "nodedotjs", "javascript", "rust", "go", "swift", "kotlin", "cplusplus", "postgresql", "mysql", "mongodb", "redis", "supabase", "firebase", "stripe", "shopify", "wordpress", "webflow", "framer", "canva", "linear", "trello", "asana", "jira", "confluence", "obsidian", "anthropic", "openstreetmap", "blender", "unity", "unrealengine", "godotengine", "arduino", "raspberrypi"].contains(&s)) { return false; }
    if !a["text"].as_str().is_some_and(|s| s.chars().count() <= 12) { return false; }
    for (key, min, max) in [("x", -60.0, 60.0), ("y", -50.0, 50.0), ("scale", 0.3, 1.6), ("rotation", -180.0, 180.0)] {
        if !a[key].as_f64().is_some_and(|n| n.is_finite() && n >= min && n <= max) { return false; }
    }
    if let Some(image) = obj.get("image") {
        if !image.as_str().is_some_and(|s| s.len() <= 128000 && s.starts_with("data:image/png;base64,iVBORw0KGgo") && s[22..].bytes().all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/' || b == b'=')) { return false; }
    }
    if let Some(cover) = obj.get("cover") {
        if !validate_cover(cover) { return false; }
    }
    a["overlay"] != "image" || obj.contains_key("image")
}

// Optional folder-cover fields (project folders plan). Strict: unknown keys are rejected.
fn validate_cover(c: &Value) -> bool {
    let Some(o) = c.as_object() else { return false; };
    const KEYS: &[&str] = &["v", "preset", "art", "font", "place", "pattern", "frame", "edge", "sheets", "tabColor", "tabLabel", "showMode"];
    if !o.keys().all(|k| KEYS.contains(&k.as_str())) { return false; }
    let one_of = |k: &str, set: &[&str]| c[k].as_str().is_some_and(|s| set.contains(&s));
    if c["v"] != 2 { return false; }
    if let Some(p) = o.get("preset") {
        if !p.as_str().is_some_and(|s| s.chars().count() <= 24) { return false; }
    }
    if let Some(t) = o.get("tabColor") {
        if !t.as_str().is_some_and(|s| s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit())) { return false; }
    }
    one_of("art", &["title", "symbol", "text", "image", "none"])
        && one_of("font", &["mono", "serif", "sans", "typewriter"])
        && one_of("place", &["top", "center", "bottom"])
        && one_of("pattern", &["plain", "grain", "linen", "grid", "dots", "stripes", "blueprint", "circuit"])
        && one_of("frame", &["none", "dotted", "double"])
        && one_of("edge", &["ink", "soft", "shadow"])
        && c["sheets"].as_u64().is_some_and(|n| n <= 3)
        && c["tabLabel"].as_str().is_some_and(|s| s.chars().count() <= 8)
        && c["showMode"].is_boolean()
}

async fn get_appearance(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Path(key): Path<String>) -> impl IntoResponse {
    if !valid_appearance_key(&key) { return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid appearance key" }))); }
    let db = state.db.clone();
    match tokio::task::spawn_blocking(move || -> rusqlite::Result<Option<String>> {
        db.connect()?.query_row("SELECT value FROM runtime_settings WHERE user_id = ?1 AND key = ?2", params![user.user_id, format!("appearance:{key}")], |r| r.get(0)).optional()
    }).await {
        Ok(Ok(value)) => (StatusCode::OK, Json(json!({ "appearance": value.and_then(|s| serde_json::from_str::<Value>(&s).ok()).unwrap_or(Value::Null) }))),
        _ => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": "could not load appearance" }))),
    }
}

async fn put_appearance(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Path(key): Path<String>, Json(body): Json<Value>) -> impl IntoResponse {
    let Some(appearance) = body.get("appearance") else { return (StatusCode::BAD_REQUEST, Json(json!({ "error": "appearance is required" }))); };
    if !valid_appearance_key(&key) || !validate_appearance(appearance) { return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid appearance recipe" }))); }
    let appearance = appearance.clone();
    let result = appearance.clone();
    let db = state.db.clone();
    match tokio::task::spawn_blocking(move || -> rusqlite::Result<()> {
        let conn = db.connect()?;
        let storage_key = format!("appearance:{key}");
        if appearance.is_null() {
            conn.execute("DELETE FROM runtime_settings WHERE user_id = ?1 AND key = ?2", params![user.user_id, storage_key])?;
        } else {
            conn.execute("INSERT INTO runtime_settings (user_id, key, value, updated_at) VALUES (?1, ?2, ?3, CURRENT_TIMESTAMP) ON CONFLICT(user_id, key) DO UPDATE SET value = excluded.value, updated_at = CURRENT_TIMESTAMP", params![user.user_id, storage_key, appearance.to_string()])?;
        }
        Ok(())
    }).await {
        Ok(Ok(())) => (StatusCode::OK, Json(json!({ "appearance": result }))),
        _ => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": "could not save appearance" }))),
    }
}

// ─── Deck pins ────────────────────────────────────────────────────────────────
// Artifacts the user pinned to the composer's bottom deck (Artifacts ▾). A user
// preference like appearance: same table, its own key, never touched by reset.
const DECK_PINS_KEY: &str = "deck_pins";
const DECK_PINS_MAX: usize = 8;

fn validate_deck_pins(pins: &Value) -> bool {
    let Some(list) = pins.as_array() else { return false; };
    list.len() <= DECK_PINS_MAX && list.iter().all(|p| {
        let text = |k: &str, max: usize| p[k].as_str().is_some_and(|s| !s.is_empty() && s.chars().count() <= max);
        p.is_object() && text("id", 200) && text("kind", 40) && text("title", 300)
    })
}

async fn get_deck_pins(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>) -> impl IntoResponse {
    let db = state.db.clone();
    match tokio::task::spawn_blocking(move || -> rusqlite::Result<Option<String>> {
        db.connect()?.query_row("SELECT value FROM runtime_settings WHERE user_id = ?1 AND key = ?2", params![user.user_id, DECK_PINS_KEY], |r| r.get(0)).optional()
    }).await {
        Ok(Ok(value)) => {
            let pins = value.and_then(|s| serde_json::from_str::<Value>(&s).ok()).filter(validate_deck_pins).unwrap_or_else(|| json!([]));
            (StatusCode::OK, Json(json!({ "pins": pins })))
        }
        _ => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": "could not load deck pins" }))),
    }
}

async fn put_deck_pins(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Json(body): Json<Value>) -> impl IntoResponse {
    let pins = body.get("pins").cloned().unwrap_or(Value::Null);
    if !validate_deck_pins(&pins) { return (StatusCode::BAD_REQUEST, Json(json!({ "error": "pins must be a list of up to 8 { id, kind, title }" }))); }
    let stored = pins.clone();
    let db = state.db.clone();
    match tokio::task::spawn_blocking(move || -> rusqlite::Result<()> {
        db.connect()?.execute("INSERT INTO runtime_settings (user_id, key, value, updated_at) VALUES (?1, ?2, ?3, CURRENT_TIMESTAMP) ON CONFLICT(user_id, key) DO UPDATE SET value = excluded.value, updated_at = CURRENT_TIMESTAMP", params![user.user_id, DECK_PINS_KEY, stored.to_string()])?;
        Ok(())
    }).await {
        Ok(Ok(())) => (StatusCode::OK, Json(json!({ "pins": pins }))),
        _ => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": "could not save deck pins" }))),
    }
}

// ─── Project pad ──────────────────────────────────────────────────────────────
// One pad record per project scope (`project:<mode>:<id>`). Same table, key
// `project_pad:<scope>`, never touched by runtime reset. `null` deletes.
const PROJECT_PAD_MAX_BYTES: usize = 64 * 1024;
const PAD_LAYOUTS: &[&str] = &["pulse", "bento", "mission", "score", "cover", "runway", "board", "crew", "orbit", "gallery", "custom", "pad"];
const PAD_TILES: &[&str] = &["decision", "countdown", "progress", "team", "chart", "schedule", "files", "activity", "actions", "links", "notes", "checklist", "threads"];

fn valid_pad_scope(scope: &str) -> bool {
    let Some(rest) = scope.strip_prefix("project:") else { return false; };
    let Some((mode, id)) = rest.split_once(':') else { return false; };
    (2..=16).contains(&mode.len())
        && mode.bytes().all(|b| b.is_ascii_lowercase())
        && (1..=128).contains(&id.len())
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-'))
}

fn http_url(v: &Value, max: usize) -> bool {
    v.as_str().is_some_and(|s| s.chars().count() <= max && (s.starts_with("http://") || s.starts_with("https://")) && !s.chars().any(|c| c.is_control() || c.is_whitespace()))
}

fn validate_project_pad(p: &Value) -> bool {
    if p.is_null() { return true; }
    let Some(o) = p.as_object() else { return false; };
    const KEYS: &[&str] = &["v", "view", "layout", "colors", "hidden", "template", "tiles", "data", "updatedAt"];
    if !o.keys().all(|k| KEYS.contains(&k.as_str())) || p.to_string().len() > PROJECT_PAD_MAX_BYTES { return false; }
    let text = |v: &Value, max: usize| v.as_str().is_some_and(|s| s.chars().count() <= max);
    let nonempty = |v: &Value, max: usize| v.as_str().is_some_and(|s| !s.is_empty() && s.chars().count() <= max);
    if p["v"] != 1 || !p["view"].as_str().is_some_and(|s| matches!(s, "al" | "pad" | "list")) { return false; }
    if !p["layout"].as_str().is_some_and(|s| PAD_LAYOUTS.contains(&s)) || !text(&p["colors"], 16) { return false; }
    if !p["hidden"].as_array().is_some_and(|a| a.len() <= PAD_TILES.len() && a.iter().all(|t| t.as_str().is_some_and(|s| PAD_TILES.contains(&s)))) { return false; }
    if !(p["template"].is_null() || text(&p["template"], 40)) { return false; }
    if !p["tiles"].as_array().is_some_and(|a| a.len() <= 24 && a.iter().all(|t| {
        t.as_object().is_some_and(|m| m.len() == 2)
            && t["id"].as_str().is_some_and(|s| PAD_TILES.contains(&s))
            && t["size"].as_str().is_some_and(|s| ["S", "M", "L", "W"].contains(&s))
    })) { return false; }
    if !p["updatedAt"].is_number() { return false; }
    let Some(d) = p["data"].as_object() else { return false; };
    if !d.keys().all(|k| ["notes", "links", "checklist", "actions"].contains(&k.as_str())) { return false; }
    if !text(&p["data"]["notes"], 4000) { return false; }
    let list = |k: &str, max: usize, f: &dyn Fn(&Value) -> bool| p["data"][k].as_array().is_some_and(|a| a.len() <= max && a.iter().all(f));
    list("links", 20, &|l| l.is_object() && nonempty(&l["title"], 80) && http_url(&l["url"], 2048))
        && list("checklist", 50, &|c| c.is_object() && nonempty(&c["id"], 40) && text(&c["text"], 200) && c["done"].is_boolean())
        && list("actions", 12, &|a| {
            a.is_object() && nonempty(&a["id"], 40) && nonempty(&a["label"], 40)
                && match a["kind"].as_str() {
                    Some("thread") => nonempty(&a["value"], 2048),
                    Some("link") => http_url(&a["value"], 2048),
                    _ => false,
                }
        })
}

async fn get_project_pad(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Path(scope): Path<String>) -> impl IntoResponse {
    if !valid_pad_scope(&scope) { return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid project scope" }))); }
    let db = state.db.clone();
    match tokio::task::spawn_blocking(move || -> rusqlite::Result<Option<String>> {
        db.connect()?.query_row("SELECT value FROM runtime_settings WHERE user_id = ?1 AND key = ?2", params![user.user_id, format!("project_pad:{scope}")], |r| r.get(0)).optional()
    }).await {
        Ok(Ok(value)) => {
            let pad = value.and_then(|s| serde_json::from_str::<Value>(&s).ok()).filter(validate_project_pad).unwrap_or(Value::Null);
            (StatusCode::OK, Json(json!({ "pad": pad, "supported_views": ["pad", "list", "al"] })))
        }
        _ => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": "could not load project pad" }))),
    }
}

async fn put_project_pad(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Path(scope): Path<String>, Json(body): Json<Value>) -> impl IntoResponse {
    let Some(pad) = body.get("pad") else { return (StatusCode::BAD_REQUEST, Json(json!({ "error": "pad is required" }))); };
    if !valid_pad_scope(&scope) || !validate_project_pad(pad) { return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid project pad" }))); }
    let pad = pad.clone();
    let result = pad.clone();
    let db = state.db.clone();
    match tokio::task::spawn_blocking(move || -> rusqlite::Result<()> {
        let conn = db.connect()?;
        let storage_key = format!("project_pad:{scope}");
        if pad.is_null() {
            conn.execute("DELETE FROM runtime_settings WHERE user_id = ?1 AND key = ?2", params![user.user_id, storage_key])?;
        } else {
            conn.execute("INSERT INTO runtime_settings (user_id, key, value, updated_at) VALUES (?1, ?2, ?3, CURRENT_TIMESTAMP) ON CONFLICT(user_id, key) DO UPDATE SET value = excluded.value, updated_at = CURRENT_TIMESTAMP", params![user.user_id, storage_key, pad.to_string()])?;
        }
        Ok(())
    }).await {
        Ok(Ok(())) => (StatusCode::OK, Json(json!({ "pad": result, "supported_views": ["pad", "list", "al"] }))),
        _ => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": "could not save project pad" }))),
    }
}

// ─── Settings document ────────────────────────────────────────────────────────

fn default_settings() -> Value {
    json!({
        "driver": {
            "driver_type": "process",
            "isolation_level": "limited",
            "enabled": true,
        },
        "resources": {
            "cpu_millicores": 1000,
            "memory_mib": 2048,
            "budget_credits_per_hour": null,
        },
        "replay": {
            "capture_level": "minimal",
            "deterministic_mode": true,
            "snapshot_interval_seconds": 60,
        },
        "prewarm": {
            "enabled": true,
            "pool_size": 2,
            "warmup_commands": [],
        },
        "versioning": {
            "auto_commit": false,
            "commit_message_template": "[allternit] {description}",
            "branch_prefix": "allternit-session-",
        },
    })
}

/// Deep-merge `patch` onto `base` (objects merge recursively, everything else
/// replaces). Only `SETTING_KEYS` top-level sections survive.
fn merge_settings(base: &Value, patch: &Value) -> Value {
    let mut out = base.clone();
    let Some(out_map) = out.as_object_mut() else {
        return patch.clone();
    };
    if let Some(patch_map) = patch.as_object() {
        for (key, value) in patch_map {
            if !SETTING_KEYS.contains(&key.as_str()) {
                continue;
            }
            let merged = match (out_map.get(key), value) {
                (Some(Value::Object(existing)), Value::Object(incoming)) => {
                    let mut m = existing.clone();
                    for (k, v) in incoming {
                        m.insert(k.clone(), v.clone());
                    }
                    Value::Object(m)
                }
                _ => value.clone(),
            };
            out_map.insert(key.clone(), merged);
        }
    }
    out
}

/// Validate one settings section. Returns Err(message) naming the bad field.
fn validate_section(key: &str, section: &Value) -> Result<(), String> {
    let obj = section
        .as_object()
        .ok_or_else(|| format!("{key} must be an object"))?;
    let str_field = |name: &str| -> Option<String> {
        obj.get(name).and_then(|v| v.as_str()).map(String::from)
    };
    match key {
        "driver" => {
            if let Some(t) = str_field("driver_type") {
                if !DRIVER_TYPES.contains(&t.as_str()) {
                    return Err(format!(
                        "driver.driver_type must be one of: {}",
                        DRIVER_TYPES.join(", ")
                    ));
                }
            }
            if let Some(l) = str_field("isolation_level") {
                if !ISOLATION_LEVELS.contains(&l.as_str()) {
                    return Err(format!(
                        "driver.isolation_level must be one of: {}",
                        ISOLATION_LEVELS.join(", ")
                    ));
                }
            }
        }
        "resources" => {
            for name in ["cpu_millicores", "memory_mib"] {
                if let Some(v) = obj.get(name) {
                    let n = v
                        .as_u64()
                        .ok_or_else(|| format!("resources.{name} must be a positive integer"))?;
                    if n == 0 {
                        return Err(format!("resources.{name} must be at least 1"));
                    }
                }
            }
            if let Some(v) = obj.get("budget_credits_per_hour") {
                if !v.is_null() && v.as_f64().is_none() {
                    return Err("resources.budget_credits_per_hour must be a number or null".to_string());
                }
            }
        }
        "replay" => {
            if let Some(l) = str_field("capture_level") {
                if !CAPTURE_LEVELS.contains(&l.as_str()) {
                    return Err(format!(
                        "replay.capture_level must be one of: {}",
                        CAPTURE_LEVELS.join(", ")
                    ));
                }
            }
            if let Some(v) = obj.get("snapshot_interval_seconds") {
                let n = v
                    .as_u64()
                    .ok_or_else(|| "replay.snapshot_interval_seconds must be a positive integer".to_string())?;
                if n < 10 {
                    return Err("replay.snapshot_interval_seconds must be at least 10".to_string());
                }
            }
        }
        "prewarm" => {
            if let Some(v) = obj.get("pool_size") {
                let n = v
                    .as_u64()
                    .ok_or_else(|| "prewarm.pool_size must be a positive integer".to_string())?;
                if !(1..=64).contains(&n) {
                    return Err("prewarm.pool_size must be between 1 and 64".to_string());
                }
            }
            if let Some(v) = obj.get("warmup_commands") {
                let arr = v
                    .as_array()
                    .ok_or_else(|| "prewarm.warmup_commands must be an array of strings".to_string())?;
                if arr.iter().any(|c| !c.is_string()) {
                    return Err("prewarm.warmup_commands must be an array of strings".to_string());
                }
            }
        }
        "versioning" => {
            for name in ["commit_message_template", "branch_prefix"] {
                if let Some(v) = obj.get(name) {
                    if !v.is_string() {
                        return Err(format!("versioning.{name} must be a string"));
                    }
                }
            }
        }
        _ => {}
    }
    Ok(())
}

fn load_settings(conn: &rusqlite::Connection, user_id: &str) -> rusqlite::Result<Value> {
    let mut stmt = conn.prepare(
        "SELECT key, value FROM runtime_settings WHERE user_id = ?1 AND key IN ('driver', 'resources', 'replay', 'prewarm', 'versioning')",
    )?;
    let rows = stmt.query_map(params![user_id], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut stored = Map::new();
    for row in rows {
        let (key, value) = row?;
        if let Ok(parsed) = serde_json::from_str::<Value>(&value) {
            stored.insert(key, parsed);
        }
    }
    Ok(merge_settings(&default_settings(), &Value::Object(stored)))
}

fn store_settings(
    conn: &rusqlite::Connection,
    user_id: &str,
    settings: &Value,
) -> rusqlite::Result<()> {
    let Some(map) = settings.as_object() else {
        return Ok(());
    };
    for key in SETTING_KEYS {
        if let Some(section) = map.get(*key) {
            conn.execute(
                "INSERT INTO runtime_settings (user_id, key, value, updated_at)
                 VALUES (?1, ?2, ?3, CURRENT_TIMESTAMP)
                 ON CONFLICT(user_id, key) DO UPDATE SET
                    value = excluded.value,
                    updated_at = CURRENT_TIMESTAMP",
                params![user_id, key, section.to_string()],
            )?;
        }
    }
    Ok(())
}

/// `ready_scan_enabled` (the effective switch, host default applied) and the read-only
/// `ready_scan_available` (false on a host that never scans) beside the sections.
fn with_ready_scan(
    conn: &rusqlite::Connection,
    user_id: &str,
    host: crate::ready_scan::Host,
    mut settings: Value,
) -> Value {
    let (on, available) = crate::ready_scan::settings_fields(conn, user_id, host);
    if let Some(map) = settings.as_object_mut() {
        map.insert(crate::ready_scan::SETTING_KEY.into(), json!(on));
        map.insert(crate::ready_scan::AVAILABLE_KEY.into(), json!(available));
    }
    settings
}

// ─── Settings handlers ────────────────────────────────────────────────────────

async fn get_settings(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
) -> impl IntoResponse {
    let db = state.db.clone();
    let user_id = user.user_id;
    let host = crate::ready_scan::Host::of(&state);
    match tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        let settings = load_settings(&conn, &user_id)?;
        Ok::<_, rusqlite::Error>(with_ready_scan(&conn, &user_id, host, settings))
    })
    .await
    {
        Ok(Ok(settings)) => Json(settings).into_response(),
        Ok(Err(e)) => db_error("loading runtime settings", e),
        Err(e) => panic_error(e),
    }
}

async fn update_settings(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Json(patch): Json<Value>,
) -> impl IntoResponse {
    // "Prepare things for me" (ready scan): a boolean beside the sections. The read-only
    // `ready_scan_available` a client echoes back is ignored.
    let ready_scan = match patch.get(crate::ready_scan::SETTING_KEY) {
        None => None,
        Some(Value::Bool(on)) => Some(*on),
        Some(_) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": format!("{} must be true or false", crate::ready_scan::SETTING_KEY)})),
            )
                .into_response()
        }
    };
    if let Some(obj) = patch.as_object() {
        for key in obj.keys() {
            if key == crate::ready_scan::SETTING_KEY || key == crate::ready_scan::AVAILABLE_KEY {
                continue;
            }
            if !SETTING_KEYS.contains(&key.as_str()) {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({"error": format!("unknown settings section '{key}'")})),
                )
                    .into_response();
            }
        }
        for key in SETTING_KEYS {
            if let Some(section) = obj.get(*key) {
                if let Err(msg) = validate_section(key, section) {
                    return (StatusCode::BAD_REQUEST, Json(json!({"error": msg})))
                        .into_response();
                }
            }
        }
    }

    let db = state.db.clone();
    let user_id = user.user_id;
    let host = crate::ready_scan::Host::of(&state);
    match tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        let current = load_settings(&conn, &user_id)?;
        let merged = merge_settings(&current, &patch);
        store_settings(&conn, &user_id, &merged)?;
        if let Some(on) = ready_scan {
            crate::ready_scan::set_enabled(&conn, &user_id, on)?;
        }
        Ok(with_ready_scan(&conn, &user_id, host, merged))
    })
    .await
    {
        Ok(Ok(settings)) => Json(settings).into_response(),
        Ok(Err(e)) => db_error("updating runtime settings", e),
        Err(e) => panic_error(e),
    }
}

async fn reset_settings(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
) -> impl IntoResponse {
    let db = state.db.clone();
    let user_id = user.user_id;
    let host = crate::ready_scan::Host::of(&state);
    match tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        conn.execute(
            "DELETE FROM runtime_settings WHERE user_id = ?1 AND key IN ('driver', 'resources', 'replay', 'prewarm', 'versioning')",
            params![user_id],
        )?;
        // Reset covers the execution sections only; the ready scan switch keeps its value.
        Ok::<_, rusqlite::Error>(with_ready_scan(&conn, &user_id, host, default_settings()))
    })
    .await
    {
        Ok(Ok(settings)) => Json(settings).into_response(),
        Ok(Err(e)) => db_error("resetting runtime settings", e),
        Err(e) => panic_error(e),
    }
}

// ─── Driver registry ──────────────────────────────────────────────────────────

fn driver_available(state: &AppState, driver_type: &str) -> bool {
    match driver_type {
        // The process driver is always selectable: the gateway itself spawns
        // OS processes, and reachability of the gizzi runtime is reported
        // separately in the status probe.
        "process" => true,
        "container" => state.incus_driver.is_some(),
        "microvm" => state.vm_driver.is_some(),
        _ => false,
    }
}

fn driver_unavailable_reason(_state: &AppState, driver_type: &str) -> String {
    match driver_type {
        "container" => "no container (Incus) driver registered on this gateway".to_string(),
        "microvm" => "no MicroVM driver registered on this gateway".to_string(),
        other => format!("no '{other}' runtime available on this gateway"),
    }
}

fn driver_info(state: &AppState, driver_type: &str) -> Value {
    let (name, description, isolation, recommended) = match driver_type {
        "process" => (
            "Process Driver",
            "OS process execution via the local gizzi runtime",
            "limited",
            false,
        ),
        "container" => (
            "Container Driver",
            "Incus/LXD container execution",
            "standard",
            false,
        ),
        "microvm" => (
            "MicroVM Driver",
            "MicroVM execution (cloud-hypervisor / tart)",
            "maximum",
            true,
        ),
        _ => (
            "Wasm Driver",
            "Wasm sandbox execution (no wasm runtime configured)",
            "maximum",
            false,
        ),
    };
    json!({
        "driver_type": driver_type,
        "name": name,
        "description": description,
        "isolation": isolation,
        "available": driver_available(state, driver_type),
        "recommended": recommended,
        "max_resources": {
            "cpu_millicores": 8000,
            "memory_mib": 32768,
            "budget_credits_per_hour": null,
        },
    })
}

/// Live probe of the gizzi runtime used by the process driver. Any HTTP
/// response counts as reachable — the runtime is up even if its /health path
/// moves; only a transport error means down.
async fn probe_process_runtime(state: &AppState) -> Result<(), String> {
    let url = state.config.terminal_server_url();
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(2))
        .build()
        .map_err(|e| e.to_string())?;
    client
        .get(format!("{}/health", url.trim_end_matches('/')))
        .send()
        .await
        .map(|_| ())
        .map_err(|e| format!("gizzi runtime not reachable at {url}: {e}"))
}

async fn list_drivers(
    State(state): State<Arc<AppState>>,
) -> impl IntoResponse {
    Json(json!(DRIVER_TYPES
        .iter()
        .map(|t| driver_info(&state, t))
        .collect::<Vec<_>>()))
    .into_response()
}

async fn driver_status(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(driver_type): Path<String>,
) -> impl IntoResponse {
    if !DRIVER_TYPES.contains(&driver_type.as_str()) {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"error": format!("unknown driver type '{driver_type}'")})),
        )
            .into_response();
    }

    let db = state.db.clone();
    let user_id = user.user_id.clone();
    let settings = match tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        load_settings(&conn, &user_id)
    })
    .await
    {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => return db_error("loading runtime settings", e),
        Err(e) => return panic_error(e),
    };

    let active_driver = settings["driver"]["driver_type"]
        .as_str()
        .unwrap_or("process")
        .to_string();
    let is_active = active_driver == driver_type;
    let pool_size = if is_active && settings["prewarm"]["enabled"].as_bool().unwrap_or(false) {
        settings["prewarm"]["pool_size"].as_i64().unwrap_or(0)
    } else {
        0
    };
    let (status, healthy, message) = match driver_type.as_str() {
        "process" => match probe_process_runtime(&state).await {
            Ok(()) => ("healthy".to_string(), true, None),
            Err(msg) => ("unavailable".to_string(), false, Some(msg)),
        },
        t if driver_available(&state, t) => ("healthy".to_string(), true, None),
        t => (
            "unavailable".to_string(),
            false,
            Some(driver_unavailable_reason(&state, t)),
        ),
    };

    // Active sessions on this user's agents are the honest instance count for
    // the process driver; VM/container instance tracking lives outside this
    // gateway's tables.
    let active_instances = if driver_type == "process" {
        let db = state.db.clone();
        let user_id = user.user_id;
        match tokio::task::spawn_blocking(move || {
            let conn = db.connect()?;
            conn.query_row(
                "SELECT COUNT(*) FROM beta_sessions WHERE user_id = ?1 AND status = 'active'",
                params![user_id],
                |row| row.get::<_, i64>(0),
            )
        })
        .await
        {
            Ok(Ok(n)) => n,
            Ok(Err(e)) => {
                warn!("DB error counting active sessions: {e}");
                0
            }
            Err(e) => {
                warn!("DB task panicked: {e}");
                0
            }
        }
    } else {
        0
    };

    Json(json!({
        "driver_type": driver_type,
        "status": status,
        "active_instances": active_instances,
        "pool_size": pool_size,
        "healthy": healthy,
        "message": message,
    }))
    .into_response()
}

async fn activate_driver(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(driver_type): Path<String>,
) -> impl IntoResponse {
    if !DRIVER_TYPES.contains(&driver_type.as_str()) {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"error": format!("unknown driver type '{driver_type}'")})),
        )
            .into_response();
    }
    if !driver_available(&state, &driver_type) {
        // No server-side spawn path exists for this driver — say so instead
        // of pretending activation happened.
        return (
            StatusCode::CONFLICT,
            Json(json!({
                "error": format!(
                    "driver '{driver_type}' cannot be activated: {}",
                    driver_unavailable_reason(&state, &driver_type)
                ),
            })),
        )
            .into_response();
    }

    let isolation = driver_info(&state, &driver_type)["isolation"]
        .as_str()
        .unwrap_or("limited")
        .to_string();
    let patch = json!({
        "driver": {
            "driver_type": driver_type,
            "isolation_level": isolation,
            "enabled": true,
        }
    });

    let db = state.db.clone();
    let user_id = user.user_id;
    match tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        let current = load_settings(&conn, &user_id)?;
        let merged = merge_settings(&current, &patch);
        store_settings(&conn, &user_id, &merged)?;
        Ok(merged)
    })
    .await
    {
        Ok(Ok(_)) => Json(json!({
            "status": "activated",
            "driver": driver_type,
            "isolation": isolation,
        }))
        .into_response(),
        Ok(Err(e)) => db_error("activating driver", e),
        Err(e) => panic_error(e),
    }
}

// ─── Shared error shapes (match neighboring v1 routes) ───────────────────────

fn db_error(context: &str, e: rusqlite::Error) -> axum::response::Response {
    warn!("DB error {context}: {e}");
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({"error": e.to_string()})),
    )
        .into_response()
}

fn panic_error(e: tokio::task::JoinError) -> axum::response::Response {
    warn!("DB task panicked: {e}");
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({"error": "internal error"})),
    )
        .into_response()
}


#[cfg(test)]
mod tests {
    #[test]
    fn deck_pins_validation() {
        assert!(super::validate_deck_pins(&serde_json::json!([])));
        assert!(super::validate_deck_pins(&serde_json::json!([{ "id": "a1", "kind": "dashboard", "title": "AI2SQL funnel" }])));
        assert!(!super::validate_deck_pins(&serde_json::json!({ "id": "a1" })));
        assert!(!super::validate_deck_pins(&serde_json::json!([{ "id": "", "kind": "doc", "title": "x" }])));
        let nine: Vec<_> = (0..9).map(|i| serde_json::json!({ "id": format!("a{i}"), "kind": "doc", "title": "t" })).collect();
        assert!(!super::validate_deck_pins(&serde_json::Value::Array(nine)));
    }

    #[test]
    fn appearance_accepts_cover() {
        let mut a = appearance_recipe();
        assert!(validate_appearance(&a));
        a["cover"] = json!({ "v": 2, "preset": "classic", "art": "title", "font": "mono", "place": "center", "pattern": "grain", "frame": "dotted", "edge": "ink", "sheets": 2, "tabColor": "#a1b2c3", "tabLabel": "Build", "showMode": true });
        assert!(validate_appearance(&a));
        a["cover"] = json!({ "v": 2, "art": "none", "font": "sans", "place": "top", "pattern": "circuit", "frame": "none", "edge": "shadow", "sheets": 0, "tabLabel": "", "showMode": false });
        assert!(validate_appearance(&a));
    }

    #[test]
    fn appearance_rejects_bad_cover() {
        let good = json!({ "v": 2, "art": "title", "font": "mono", "place": "center", "pattern": "grain", "frame": "dotted", "edge": "ink", "sheets": 2, "tabLabel": "Build", "showMode": true });
        for patch in [json!({"art": "neon"}), json!({"sheets": 4}), json!({"tabLabel": "123456789"}), json!({"extra": 1}), json!({"v": 1}), json!({"tabColor": "red"}), json!({"showMode": "yes"})] {
            let mut c = good.clone();
            for (k, v) in patch.as_object().unwrap() { c[k] = v.clone(); }
            let mut a = appearance_recipe();
            a["cover"] = c;
            assert!(!validate_appearance(&a), "accepted {patch}");
        }
        let mut a = appearance_recipe();
        a["cover"] = json!("x");
        assert!(!validate_appearance(&a));
    }

    fn pad() -> Value {
        json!({ "v": 1, "view": "pad", "layout": "pad", "colors": "default", "hidden": ["chart"], "template": null,
            "tiles": [{ "id": "notes", "size": "M" }, { "id": "progress", "size": "S" }],
            "data": { "notes": "hi", "links": [{ "title": "Docs", "url": "https://example.com" }],
                "checklist": [{ "id": "c1", "text": "ship", "done": false }],
                "actions": [{ "id": "a1", "kind": "link", "label": "Open", "value": "https://example.com" }, { "id": "a2", "kind": "thread", "label": "Ask", "value": "thread-1" }] },
            "updatedAt": 1 })
    }

    #[test]
    fn project_pad_validation() {
        assert!(validate_project_pad(&pad()));
        for view in ["al", "pad", "list"] {
            let mut p = pad();
            p["view"] = json!(view);
            assert!(validate_project_pad(&p), "view={view} remains valid");
        }
        let mut unknown = pad();
        unknown["view"] = json!("unknown");
        assert!(!validate_project_pad(&unknown));
        assert!(validate_project_pad(&Value::Null));
        assert!(valid_pad_scope("project:code:abc"));
        assert!(valid_pad_scope("project:task:abc"));
        assert!(valid_pad_scope("project:bot:a.b_c:d-1"));
        for bad in ["project:Code:abc", "project:c:abc", "project:code:", "project:code:a b", "folder:code:x", "project:code"] {
            assert!(!valid_pad_scope(bad), "accepted {bad}");
        }
        let patched = |f: &dyn Fn(&mut Value)| { let mut p = pad(); f(&mut p); p };
        assert!(!validate_project_pad(&patched(&|p| p["tiles"][0]["id"] = json!("nope"))));
        assert!(!validate_project_pad(&patched(&|p| p["data"]["links"][0]["url"] = json!("javascript:alert(1)"))));
        assert!(!validate_project_pad(&patched(&|p| p["data"]["actions"][0]["value"] = json!("javascript:alert(1)"))));
        assert!(!validate_project_pad(&patched(&|p| p["data"]["notes"] = json!("x".repeat(4001)))));
        assert!(!validate_project_pad(&patched(&|p| p["extra"] = json!(1))));
        assert!(!validate_project_pad(&patched(&|p| p["layout"] = json!("grid"))));
        assert!(!validate_project_pad(&patched(&|p| p["tiles"][0]["size"] = json!("XL"))));
        assert!(!validate_project_pad(&patched(&|p| p["v"] = json!(2))));
    }

    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    use crate::beta_session_routes::tests as beta_test;

    fn request(
        path: &str,
        method: &str,
        body: Option<&serde_json::Value>,
        user: &str,
    ) -> Request<Body> {
        let builder = Request::builder()
            .method(method)
            .uri(path)
            .extension(beta_test::test_user(user));
        match body {
            Some(v) => builder
                .header("content-type", "application/json")
                .body(Body::from(v.to_string())),
            None => builder.body(Body::empty()),
        }
        .unwrap()
    }

    async fn call(
        router: &Router,
        path: &str,
        method: &str,
        body: Option<&serde_json::Value>,
        user: &str,
    ) -> (StatusCode, serde_json::Value) {
        let response = router
            .clone()
            .oneshot(request(path, method, body, user))
            .await
            .unwrap();
        let status = response.status();
        let payload: serde_json::Value = serde_json::from_slice(
            &response.into_body().collect().await.unwrap().to_bytes(),
        )
        .unwrap_or_else(|_| json!({}));
        (status, payload)
    }

    fn appearance_recipe() -> Value {
        json!({ "version": 1, "color": "#397ad5", "paperColor": "#ffffff", "documents": true,
            "overlay": "text", "symbol": "sparkle", "text": "AI", "overlayColor": "#ffffff",
            "x": 0, "y": 0, "scale": 1, "rotation": 0 })
    }

    #[test]
    fn appearance_accepts_expanded_catalog() {
        for symbol in ["sparkle", "code", "briefcase", "robot", "star", "heart", "lightning", "leaf", "globe", "music", "camera", "book", "game", "palette", "terminal", "diamond", "github", "figma", "react", "typescript", "python", "slack", "notion", "openai", "folder", "rocket", "shield", "target", "chart", "database", "cloud", "puzzle", "gear", "wrench", "bug", "flask", "graduation", "megaphone", "users", "chat", "mail", "calendar", "clock", "check", "map", "compass", "plant", "coffee", "sun", "moon", "mountains", "lightbulb", "cube", "stack", "shopping", "gift", "apple", "google", "microsoft", "amazon", "adobe", "android", "discord", "telegram", "whatsapp", "spotify", "youtube", "x", "linkedin", "instagram", "facebook", "tiktok", "twitch", "reddit", "pinterest", "zoom", "dropbox", "googledrive", "gmail", "gitlab", "bitbucket", "docker", "kubernetes", "cloudflare", "vercel", "netlify", "nodedotjs", "javascript", "rust", "go", "swift", "kotlin", "cplusplus", "postgresql", "mysql", "mongodb", "redis", "supabase", "firebase", "stripe", "shopify", "wordpress", "webflow", "framer", "canva", "linear", "trello", "asana", "jira", "confluence", "obsidian", "anthropic", "openstreetmap", "blender", "unity", "unrealengine", "godotengine", "arduino", "raspberrypi"] {
            let mut recipe = appearance_recipe();
            recipe["symbol"] = json!(symbol);
            assert!(validate_appearance(&recipe), "rejected {symbol}");
        }
    }

    #[test]
    fn appearance_rejects_invalid_recipes_and_keys() {
        assert!(validate_appearance(&appearance_recipe()));
        assert!(validate_appearance(&Value::Null));
        for patch in [json!({"x": 61}), json!({"scale": 0}), json!({"symbol": "unknown"}), json!({"color": "red"}), json!({"text": "1234567890123"}), json!({"overlay": "image"}), json!({"image": "data:image/svg+xml,<svg/>"})] {
            let mut a = appearance_recipe();
            for (key, value) in patch.as_object().unwrap() { a[key] = value.clone(); }
            assert!(!validate_appearance(&a), "accepted {patch}");
        }
        assert!(valid_appearance_key(r#"["project","chat","p1"]"#));
        assert!(valid_appearance_key(r#"["folder","code","p1","/src"]"#));
        assert!(!valid_appearance_key("not-json"));
        assert!(!valid_appearance_key(r#"["project","chat",""]"#));
    }

    #[tokio::test]
    async fn appearance_roundtrip_is_user_scoped_and_survives_runtime_reset() {
        let temp = beta_test::temp_dir("appearance");
        let state = beta_test::test_app_state(&temp).await;
        let router = runtime_settings_router().with_state(state);
        let path = "/appearance/%5B%22project%22%2C%22chat%22%2C%22p1%22%5D";
        let body = json!({ "appearance": appearance_recipe() });
        let (status, _) = call(&router, path, "PUT", Some(&body), "user-a").await;
        assert_eq!(status, StatusCode::OK);
        let (_, stored) = call(&router, path, "GET", None, "user-a").await;
        assert_eq!(stored["appearance"], body["appearance"]);
        let (_, other) = call(&router, path, "GET", None, "user-b").await;
        assert!(other["appearance"].is_null());
        let (status, _) = call(&router, "/runtime/settings/reset", "POST", None, "user-a").await;
        assert_eq!(status, StatusCode::OK);
        let (_, stored) = call(&router, path, "GET", None, "user-a").await;
        assert_eq!(stored["appearance"], body["appearance"]);
        let bad = json!({"appearance": {"version": 999}});
        let (status, _) = call(&router, path, "PUT", Some(&bad), "user-a").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let (status, _) = call(&router, path, "PUT", Some(&json!({"appearance": null})), "user-a").await;
        assert_eq!(status, StatusCode::OK);
        let (_, stored) = call(&router, path, "GET", None, "user-a").await;
        assert!(stored["appearance"].is_null());
    }

    #[tokio::test]
    async fn settings_roundtrip_defaults_patch_reset() {
        let temp = beta_test::temp_dir("rt-settings");
        let state = beta_test::test_app_state(&temp).await;
        let router = runtime_settings_router().with_state(state);

        // Defaults with no stored rows.
        let (status, payload) = call(&router, "/runtime/settings", "GET", None, "user-a").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(payload["driver"]["driver_type"], "process");
        assert_eq!(payload["prewarm"]["pool_size"], 2);

        // PATCH a section.
        let patch = json!({
            "resources": { "cpu_millicores": 4000, "memory_mib": 8192 },
            "prewarm": { "pool_size": 4, "warmup_commands": ["echo hi"] },
        });
        let (status, payload) =
            call(&router, "/runtime/settings", "PUT", Some(&patch), "user-a").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(payload["resources"]["cpu_millicores"], 4000);
        assert_eq!(payload["resources"]["budget_credits_per_hour"], serde_json::Value::Null);
        assert_eq!(payload["prewarm"]["pool_size"], 4);
        // Untouched sections stay at defaults.
        assert_eq!(payload["driver"]["driver_type"], "process");

        // Persistence across requests.
        let (status, payload) = call(&router, "/runtime/settings", "GET", None, "user-a").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(payload["resources"]["memory_mib"], 8192);

        // Other users are isolated.
        let (_, payload) = call(&router, "/runtime/settings", "GET", None, "user-b").await;
        assert_eq!(payload["resources"]["cpu_millicores"], 1000);

        // Reset restores defaults.
        let (status, payload) =
            call(&router, "/runtime/settings/reset", "POST", None, "user-a").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(payload["resources"]["cpu_millicores"], 1000);
        assert_eq!(payload["prewarm"]["pool_size"], 2);
    }

    #[tokio::test]
    async fn settings_patch_validates_sections() {
        let temp = beta_test::temp_dir("rt-validate");
        let state = beta_test::test_app_state(&temp).await;
        let router = runtime_settings_router().with_state(state);

        let bad = json!({ "driver": { "driver_type": "quantum" } });
        let (status, payload) =
            call(&router, "/runtime/settings", "PUT", Some(&bad), "user-a").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(payload["error"].as_str().unwrap().contains("driver_type"));

        let bad = json!({ "nonsense": {} });
        let (status, _) = call(&router, "/runtime/settings", "PUT", Some(&bad), "user-a").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        let bad = json!({ "prewarm": { "pool_size": 0 } });
        let (status, _) = call(&router, "/runtime/settings", "PUT", Some(&bad), "user-a").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn drivers_list_is_honest_about_availability() {
        let temp = beta_test::temp_dir("rt-drivers");
        let state = beta_test::test_app_state(&temp).await;
        let router = runtime_settings_router().with_state(state);

        let (status, payload) = call(&router, "/runtime/drivers", "GET", None, "user-a").await;
        assert_eq!(status, StatusCode::OK);
        let drivers = payload.as_array().unwrap();
        assert_eq!(drivers.len(), 4);

        let find = |t: &str| drivers.iter().find(|d| d["driver_type"] == t).unwrap();
        // Test state registers no VM/Incus drivers — say so.
        assert_eq!(find("process")["available"], true);
        assert_eq!(find("container")["available"], false);
        assert_eq!(find("microvm")["available"], false);
        assert_eq!(find("wasm")["available"], false);
        assert_eq!(find("microvm")["isolation"], "maximum");
    }

    #[tokio::test]
    async fn driver_status_probes_honestly() {
        let temp = beta_test::temp_dir("rt-status");
        let state = beta_test::test_app_state(&temp).await;
        let router = runtime_settings_router().with_state(state);

        // Point the process-driver probe at a port that is guaranteed closed
        // (grab an ephemeral port, then drop the listener). The dev machine
        // often has a real gizzi runtime on :4096, which would make this
        // assertion environment-dependent.
        let port = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            drop(listener);
            port
        };
        // Env mutation is process-global, and other tests point this var at
        // their own fake gizzi: hold the shared lock while it is set.
        let _env_lock = crate::test_helpers::terminal_url_env_lock();
        std::env::set_var("TERMINAL_SERVER_URL", format!("http://127.0.0.1:{port}"));

        // No gizzi runtime is running in tests: the process driver must report
        // unavailable with a real reason, not a fabricated healthy status.
        let (status, payload) =
            call(&router, "/runtime/drivers/process/status", "GET", None, "user-a").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(payload["driver_type"], "process");
        assert_eq!(payload["healthy"], false);
        assert!(payload["message"].as_str().unwrap().contains("not reachable"));

        let (_, payload) =
            call(&router, "/runtime/drivers/microvm/status", "GET", None, "user-a").await;
        assert_eq!(payload["healthy"], false);
        assert!(payload["message"].as_str().unwrap().contains("MicroVM"));

        let (status, _) =
            call(&router, "/runtime/drivers/nope/status", "GET", None, "user-a").await;
        assert_eq!(status, StatusCode::NOT_FOUND);

        std::env::remove_var("TERMINAL_SERVER_URL");
    }

    #[tokio::test]
    async fn activate_selects_available_driver_and_rejects_missing_ones() {
        let temp = beta_test::temp_dir("rt-activate");
        let state = beta_test::test_app_state(&temp).await;
        let router = runtime_settings_router().with_state(state);

        // Activation of an unavailable driver is a clear 409, not a fake 200.
        let (status, payload) =
            call(&router, "/runtime/drivers/microvm/activate", "POST", None, "user-a").await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(payload["error"].as_str().unwrap().contains("microvm"));

        // The process driver activation is the real settings transition.
        let (status, payload) =
            call(&router, "/runtime/drivers/process/activate", "POST", None, "user-a").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(payload["status"], "activated");
        assert_eq!(payload["driver"], "process");
        assert_eq!(payload["isolation"], "limited");

        let (_, settings) = call(&router, "/runtime/settings", "GET", None, "user-a").await;
        assert_eq!(settings["driver"]["driver_type"], "process");
        assert_eq!(settings["driver"]["enabled"], true);

        let (status, _) =
            call(&router, "/runtime/drivers/wasm/activate", "POST", None, "user-a").await;
        assert_eq!(status, StatusCode::CONFLICT);
    }
}
