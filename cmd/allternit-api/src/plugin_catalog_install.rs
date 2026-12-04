//! Catalog plugins on this computer: install, uninstall, installed, and the
//! first-run seed that turns every `defaultOn` plugin on.
//!
//! Gizzi loads plugins from marketplaces listed in its user settings, not from
//! loose folders. So the embedded catalog is written to disk as a directory
//! marketplace named `allternit`:
//!
//! - `~/.gizzi/allternit-catalog/` holds `.claude-plugin/marketplace.json` and
//!   `plugins/<id>/…`, plus a `.catalog-version` stamp (a hash of the embedded
//!   files). It is rewritten, atomically, only when this binary's catalog
//!   differs from the stamp.
//! - `~/.gizzi/settings.json` gets
//!   `extraKnownMarketplaces.allternit = { source: { source: "directory", path } }`.
//! - Install sets `enabledPlugins["<id>@allternit"] = true`, uninstall sets it
//!   to `false`. Installed = the catalog ids whose key is `true`.
//! - The seed sets `true` only where the key is absent, so a plugin the user
//!   turned off stays off across restarts and updates.
//!
//! settings.json is read, changed and written back with every other key kept.
//! A settings file that is not a JSON object is never overwritten: the call
//! fails and logs instead. `GIZZI_CONFIG_DIR` moves `~/.gizzi`, as in Gizzi.

use axum::{
    http::{HeaderMap, StatusCode},
    routing::{get, post},
    Json, Router,
};
use include_dir::Dir;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::catalog_routes::{catalog, plugin_entry, CATALOG_PLUGINS, MARKETPLACE_JSON};
use crate::AppState;

/// The marketplace name Gizzi sees; plugin keys are `<id>@allternit`.
pub const MARKETPLACE: &str = "allternit";
const CATALOG_DIR: &str = "allternit-catalog";
const VERSION_FILE: &str = ".catalog-version";

/// Serializes this process's read-modify-write of settings.json.
static SETTINGS_LOCK: Mutex<()> = Mutex::new(());

/// Gizzi's config home: `$GIZZI_CONFIG_DIR` or `~/.gizzi` (envUtils.ts).
pub fn gizzi_home() -> Option<PathBuf> {
    if let Ok(dir) = std::env::var("GIZZI_CONFIG_DIR") {
        if !dir.is_empty() {
            return Some(PathBuf::from(dir));
        }
    }
    dirs::home_dir().map(|h| h.join(".gizzi"))
}

fn plugin_key(id: &str) -> String {
    format!("{id}@{MARKETPLACE}")
}

/// Every file of the marketplace folder (relative path → bytes).
fn catalog_files() -> Vec<(PathBuf, Vec<u8>)> {
    fn walk(dir: &Dir<'_>, out: &mut Vec<(PathBuf, Vec<u8>)>) {
        for f in dir.files() {
            out.push((Path::new("plugins").join(f.path()), f.contents().to_vec()));
        }
        for d in dir.dirs() {
            walk(d, out);
        }
    }
    let mut out = vec![(PathBuf::from(".claude-plugin/marketplace.json"), MARKETPLACE_JSON.as_bytes().to_vec())];
    walk(&CATALOG_PLUGINS, &mut out);
    out
}

/// Write the embedded catalog to `<home>/allternit-catalog` unless its stamp
/// already matches. Staged in a sibling temp folder and swapped in with
/// renames, so Gizzi never reads half a catalog.
pub fn materialize_catalog(home: &Path) -> std::io::Result<PathBuf> {
    let dest = home.join(CATALOG_DIR);
    let files = catalog_files();
    let stamp = crate::skill_catalog_install::content_hash(&files);
    if std::fs::read_to_string(dest.join(VERSION_FILE)).ok().as_deref() == Some(stamp.as_str()) {
        return Ok(dest);
    }
    std::fs::create_dir_all(home)?;
    let nonce = format!("{}-{}", std::process::id(), chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default());
    let staging = home.join(format!(".{CATALOG_DIR}.tmp-{nonce}"));
    let write = || -> std::io::Result<()> {
        for (rel, bytes) in &files {
            let target = staging.join(rel);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&target, bytes)?;
        }
        std::fs::write(staging.join(VERSION_FILE), &stamp)
    };
    if let Err(e) = write() {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(e);
    }
    // A non-empty folder can't be renamed over: move the old one aside first.
    let old = home.join(format!(".{CATALOG_DIR}.old-{nonce}"));
    let had_old = dest.exists();
    if had_old {
        std::fs::rename(&dest, &old)?;
    }
    if let Err(e) = std::fs::rename(&staging, &dest) {
        if had_old {
            let _ = std::fs::rename(&old, &dest);
        }
        let _ = std::fs::remove_dir_all(&staging);
        return Err(e);
    }
    if had_old {
        let _ = std::fs::remove_dir_all(&old);
    }
    Ok(dest)
}

/// Read settings.json, let `change` edit it, and write it back (temp file +
/// rename) when something changed. A missing file starts empty; a file that
/// is not a JSON object is left alone and reported.
pub fn update_settings<T>(path: &Path, change: impl FnOnce(&mut Map<String, Value>) -> (bool, T)) -> Result<T, String> {
    let _guard = SETTINGS_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let mut map = match std::fs::read_to_string(path) {
        Ok(text) if text.trim().is_empty() => Map::new(),
        Ok(text) => match serde_json::from_str::<Value>(&text) {
            Ok(Value::Object(m)) => m,
            Ok(_) | Err(_) => {
                let msg = format!("{} is not a JSON object; leaving it unchanged", path.display());
                tracing::warn!("{msg}");
                return Err(msg);
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Map::new(),
        Err(e) => return Err(format!("can't read {}: {e}", path.display())),
    };
    let (changed, out) = change(&mut map);
    if changed {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let text = serde_json::to_string_pretty(&Value::Object(map)).map_err(|e| e.to_string())?;
        let tmp = path.with_extension(format!("json.tmp-{}", std::process::id()));
        std::fs::write(&tmp, text + "\n").map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, path).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            e.to_string()
        })?;
    }
    Ok(out)
}

/// The object at `map[key]`, made an empty object when absent or not one.
fn object_at<'a>(map: &'a mut Map<String, Value>, key: &str) -> &'a mut Map<String, Value> {
    let slot = map.entry(key.to_string()).or_insert_with(|| json!({}));
    if !slot.is_object() {
        *slot = json!({});
    }
    slot.as_object_mut().expect("just made an object")
}

/// Point `extraKnownMarketplaces.allternit` at the catalog folder.
fn register_marketplace(map: &mut Map<String, Value>, catalog_dir: &Path) -> bool {
    let want = json!({ "source": { "source": "directory", "path": catalog_dir.to_string_lossy() } });
    let known = object_at(map, "extraKnownMarketplaces");
    if known.get(MARKETPLACE) == Some(&want) {
        return false;
    }
    known.insert(MARKETPLACE.to_string(), want);
    true
}

fn default_on_ids() -> Vec<String> {
    catalog()
        .get("plugins")
        .and_then(Value::as_array)
        .map(|ps| {
            ps.iter()
                .filter(|p| p.get("defaultOn").and_then(Value::as_bool) == Some(true))
                .filter_map(|p| p.get("id").and_then(Value::as_str).map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// Catalog ids whose `<id>@allternit` key is `true`, sorted.
fn installed_ids(map: &Map<String, Value>) -> Vec<String> {
    let enabled = map.get("enabledPlugins").and_then(Value::as_object);
    let mut ids: Vec<String> = catalog()
        .get("plugins")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|p| p.get("id").and_then(Value::as_str))
        .filter(|id| enabled.and_then(|e| e.get(&plugin_key(id))) == Some(&Value::Bool(true)))
        .map(str::to_string)
        .collect();
    ids.sort();
    ids
}

/// What one call does to the settings once the catalog is on disk.
pub enum Change<'a> {
    Enable(&'a str, bool),
    /// Turn on every `defaultOn` plugin whose key is absent.
    Seed,
    None,
}

/// Write the catalog, register the marketplace and apply `change`, in one
/// settings write. Returns the installed ids afterwards.
pub fn apply(home: &Path, change: Change<'_>) -> Result<Vec<String>, String> {
    let catalog_dir = materialize_catalog(home).map_err(|e| format!("can't write the catalog: {e}"))?;
    let defaults = default_on_ids();
    update_settings(&home.join("settings.json"), |map| {
        let mut changed = register_marketplace(map, &catalog_dir);
        let enabled = object_at(map, "enabledPlugins");
        match change {
            Change::Enable(id, on) => {
                if enabled.get(&plugin_key(id)) != Some(&Value::Bool(on)) {
                    enabled.insert(plugin_key(id), Value::Bool(on));
                    changed = true;
                }
            }
            Change::Seed => {
                for id in &defaults {
                    if !enabled.contains_key(&plugin_key(id)) {
                        enabled.insert(plugin_key(id), Value::Bool(true));
                        changed = true;
                    }
                }
            }
            Change::None => {}
        }
        (changed, installed_ids(map))
    })
}

/// Startup: write the catalog, register it, and turn on every `defaultOn`
/// plugin the user has not decided about. `ALLTERNIT_CATALOG_SEED=0` skips it
/// (servers that are nobody's computer).
pub fn seed_at_startup() {
    if std::env::var("ALLTERNIT_CATALOG_SEED").is_ok_and(|v| v == "0") {
        return;
    }
    let Some(home) = gizzi_home() else { return };
    match apply(&home, Change::Seed) {
        Ok(ids) => tracing::info!("Catalog plugins on: {}", ids.len()),
        Err(e) => tracing::warn!("Catalog plugin seed skipped: {e}"),
    }
}

fn fail(status: StatusCode, message: impl Into<String>) -> (StatusCode, Json<Value>) {
    (status, Json(json!({ "error": "plugin_install_failed", "message": message.into() })))
}

#[derive(Deserialize)]
struct IdBody {
    id: String,
}

async fn set_enabled(headers: HeaderMap, id: String, on: bool) -> (StatusCode, Json<Value>) {
    if plugin_entry(&id).is_none() {
        return fail(StatusCode::NOT_FOUND, format!("no catalog plugin with id {id}"));
    }
    let Some(home) = gizzi_home() else {
        return fail(StatusCode::INTERNAL_SERVER_ERROR, "no home directory");
    };
    let id_for_task = id.clone();
    let result = tokio::task::spawn_blocking(move || apply(&home, Change::Enable(&id_for_task, on))).await;
    match result {
        Ok(Ok(installed)) => {
            // Best effort, like skill installs; Gizzi also loads it next session.
            let reloaded = crate::skill_catalog_install::reload_gizzi_skills(&headers).await;
            (
                StatusCode::OK,
                Json(json!({ "id": id, "enabled": on, "plugin": plugin_key(&id), "installed": installed, "agentReloaded": reloaded })),
            )
        }
        Ok(Err(e)) => fail(StatusCode::INTERNAL_SERVER_ERROR, e),
        Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn install(headers: HeaderMap, Json(body): Json<IdBody>) -> (StatusCode, Json<Value>) {
    set_enabled(headers, body.id, true).await
}

async fn uninstall(headers: HeaderMap, Json(body): Json<IdBody>) -> (StatusCode, Json<Value>) {
    set_enabled(headers, body.id, false).await
}

/// `GET /plugins/catalog/installed`. Read only: it never writes settings.
async fn installed() -> (StatusCode, Json<Value>) {
    let Some(home) = gizzi_home() else {
        return fail(StatusCode::INTERNAL_SERVER_ERROR, "no home directory");
    };
    let ids = tokio::task::spawn_blocking(move || {
        let map = std::fs::read_to_string(home.join("settings.json"))
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        installed_ids(&map)
    })
    .await
    .unwrap_or_default();
    (StatusCode::OK, Json(json!({ "marketplace": MARKETPLACE, "installed": ids })))
}

pub fn plugin_catalog_router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/plugins/catalog/installed", get(installed))
        .route("/plugins/catalog/install", post(install))
        .route("/plugins/catalog/uninstall", post(uninstall))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(home: &Path) -> Value {
        serde_json::from_str(&std::fs::read_to_string(home.join("settings.json")).unwrap()).unwrap()
    }

    /// The seed turns default plugins on once, keeps the user's own keys, and
    /// never turns back on a plugin the user turned off.
    #[test]
    fn seed_respects_uninstalls_and_keeps_other_settings() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        std::fs::write(home.join("settings.json"), r#"{"theme":"dark","enabledPlugins":{"x@other":true}}"#).unwrap();
        let first = default_on_ids();
        assert!(!first.is_empty());
        let id = first[0].clone();

        let on = apply(home, Change::Seed).unwrap();
        assert_eq!(on, { let mut f = first.clone(); f.sort(); f });
        let s = settings(home);
        assert_eq!(s["theme"], json!("dark"));
        assert_eq!(s["enabledPlugins"]["x@other"], json!(true));
        let dir = home.join(CATALOG_DIR);
        assert_eq!(s["extraKnownMarketplaces"][MARKETPLACE]["source"]["path"], json!(dir.to_string_lossy()));
        assert!(dir.join(".claude-plugin/marketplace.json").is_file());
        assert!(dir.join("plugins").join(&id).join(".claude-plugin/plugin.json").is_file());

        // Uninstall, then a restart seeds again: it stays off.
        apply(home, Change::Enable(&id, false)).unwrap();
        let after = apply(home, Change::Seed).unwrap();
        assert!(!after.contains(&id));
        assert_eq!(settings(home)["enabledPlugins"][plugin_key(&id)], json!(false));
    }

    #[test]
    fn refuses_to_overwrite_a_broken_settings_file() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("settings.json"), "{ not json").unwrap();
        assert!(apply(tmp.path(), Change::Seed).is_err());
        assert_eq!(std::fs::read_to_string(tmp.path().join("settings.json")).unwrap(), "{ not json");
    }

    #[test]
    fn rewrites_the_catalog_only_when_the_stamp_differs() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = materialize_catalog(tmp.path()).unwrap();
        std::fs::write(dir.join("stray.txt"), "x").unwrap();
        materialize_catalog(tmp.path()).unwrap();
        assert!(dir.join("stray.txt").exists(), "same stamp: left as is");
        std::fs::write(dir.join(VERSION_FILE), "old").unwrap();
        materialize_catalog(tmp.path()).unwrap();
        assert!(!dir.join("stray.txt").exists(), "new stamp: replaced whole");
        assert!(dir.join(VERSION_FILE).is_file());
    }
}
