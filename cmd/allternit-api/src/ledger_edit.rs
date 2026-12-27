//! Edit a ledger file and the real thing changes: ledger program phase 4,
//! step 3 (files as the source of truth for edits).
//!
//! - A record file (`bots/<x>/bot.json`, `routines/<x>.json`, …) updates that
//!   bot, routine or other record: only columns it already has, never its id,
//!   owner or runtime state (the ledger's own drop list).
//! - `[left out: …]` values keep what's stored; credentials typed into a
//!   record are refused (set them in the app, never in the ledger).
//! - A bot workspace file or a file in an installed skill is written where
//!   the bot or skill reads it.
//! - An edit that would loosen a bot's envelope or spend limit needs the
//!   person's own session (`autonomy::by_person`); [`edit`] never has one, so
//!   a change synced in from a copy can't loosen them. A new bot file that no
//!   person saved makes a bot that starts limited (`new_bot_limits`).
//! - `README.md` and `connected-apps.json` are written by Allternit and
//!   can't be edited.
//!
//! Creating new things and deleting things through the ledger aren't
//! supported yet; edits only.
use std::path::{Path, PathBuf};

use rusqlite::{params_from_iter, types::Value as SqlValue, Connection, Transaction, TransactionBehavior};
use serde_json::{Map, Value};

use crate::ledger::{Kind, KINDS, LEFT_OUT};
use crate::ledger_repo::LedgerRepo;
use crate::memory_drive_service::{Result, ServiceError};

pub const MAX_EDIT_BYTES: usize = 1024 * 1024;
const LEFT_OUT_PREFIX: &str = "[left out";

fn say(msg: impl Into<String>) -> ServiceError {
    ServiceError::Provenance(msg.into())
}

/// The kind a record file belongs to.
pub fn kind_for(path: &str) -> Option<&'static Kind> {
    let parts: Vec<&str> = path.split('/').collect();
    match parts.as_slice() {
        ["bots", _, "bot.json"] => return KINDS.iter().find(|k| k.dir == "bots"),
        ["agents", _, "agent.json"] => return KINDS.iter().find(|k| k.dir == "agents"),
        _ => {}
    }
    if !path.ends_with(".json") {
        return None;
    }
    KINDS
        .iter()
        .filter(|k| k.dir != "bots" && k.dir != "agents")
        .filter(|k| path.strip_prefix(k.dir).and_then(|r| r.strip_prefix('/')).is_some_and(|r| !r.contains('/')))
        .max_by_key(|k| k.dir.len())
}

fn is_left_out(v: &Value) -> bool {
    v.as_str().is_some_and(|s| s.starts_with(LEFT_OUT_PREFIX))
}

/// Put back stored values wherever the edit still says "[left out…]".
fn keep_left_out(edited: &mut Value, stored: Option<&Value>) {
    match edited {
        Value::Object(o) => {
            let keys: Vec<String> = o.keys().cloned().collect();
            for k in keys {
                let old = stored.and_then(|s| s.get(&k));
                if is_left_out(&o[&k]) {
                    match old {
                        Some(v) => {
                            o.insert(k, v.clone());
                        }
                        None => {
                            o.remove(&k);
                        }
                    }
                } else if let Some(child) = o.get_mut(&k) {
                    keep_left_out(child, old);
                }
            }
        }
        Value::Array(a) => {
            for (i, x) in a.iter_mut().enumerate() {
                keep_left_out(x, stored.and_then(|s| s.get(i)));
            }
        }
        _ => {}
    }
}

/// A credential typed into the ledger (not the left-out marker).
fn typed_credential(v: &Value) -> Option<String> {
    match v {
        Value::Object(o) => o.iter().find_map(|(k, x)| {
            if crate::ledger::credential_key(k) && x.as_str().is_some_and(|s| !s.is_empty() && !s.starts_with(LEFT_OUT_PREFIX)) {
                Some(k.clone())
            } else {
                typed_credential(x)
            }
        }),
        Value::Array(a) => a.iter().find_map(typed_credential),
        _ => None,
    }
}

fn to_sql(v: &Value) -> SqlValue {
    match v {
        Value::Null => SqlValue::Null,
        Value::Bool(b) => SqlValue::Integer(*b as i64),
        Value::Number(n) => n.as_i64().map(SqlValue::Integer).or_else(|| n.as_f64().map(SqlValue::Real)).unwrap_or(SqlValue::Null),
        Value::String(s) => SqlValue::Text(s.clone()),
        other => SqlValue::Text(other.to_string()),
    }
}

fn stored_row(conn: &Connection, kind: &Kind, owner: &str, id: &str) -> Result<Option<Map<String, Value>>> {
    let mut stmt = conn.prepare(&format!("SELECT * FROM {} WHERE {} = ?1 AND user_id = ?2", kind.table, kind.id))?;
    let cols: Vec<String> = stmt.column_names().iter().map(|c| c.to_string()).collect();
    let mut rows = stmt.query(rusqlite::params![id, owner])?;
    let Some(r) = rows.next()? else { return Ok(None) };
    let mut m = Map::new();
    for (i, c) in cols.iter().enumerate() {
        m.insert(c.clone(), crate::ledger::cell(r.get_ref(i)?));
    }
    Ok(Some(m))
}

/// Columns an edit may never change.
fn fixed(kind: &Kind, col: &str) -> bool {
    matches!(col, "id" | "user_id" | "created_at" | "updated_at") || col == kind.id || kind.drop.contains(&col)
}

fn id_prefix(table: &str) -> &'static str {
    match table {
        "agents" => "ag",
        "bot_templates" => "tpl",
        "routines" => "rt",
        "cowork_routines" => "msg",
        "workflows" => "wf",
        "tasks" => "task",
        "skills" => "sk",
        "cowork_projects" => "proj",
        "cowork_scheduled_tasks" => "sched",
        "loops" => "loop",
        "beta_deployments" => "dep",
        _ => "item",
    }
}

/// A friendlier NOT NULL message: which field the new thing still needs.
fn insert_error(e: rusqlite::Error) -> ServiceError {
    let msg = e.to_string();
    match msg.split("NOT NULL constraint failed: ").nth(1).and_then(|r| r.split('.').nth(1)) {
        Some(col) => say(format!("Add \"{}\": a new one needs it.", col.trim())),
        None => say(format!("Couldn't create it: {msg}")),
    }
}

/// A new record file creates the thing. Scheduled kinds start paused.
/// Returns (summary, the file's path in the ledger from now on).
fn create_record(conn: &Connection, owner: &str, kind: &Kind, path: &str, content: &str, by_person: bool) -> Result<(String, String)> {
    let mut row: Value = serde_json::from_str(content).map_err(|e| say(format!("That isn't valid JSON: {e}.")))?;
    if let Some(key) = typed_credential(&row) {
        return Err(say(format!("Keep keys and passwords out of the ledger ({key}). Set them in Allternit after creating it.")));
    }
    let mut ignored = vec![];
    crate::ledger_restore::strip_left_out(&mut row, "", &mut ignored);
    let Value::Object(mut row) = row else { return Err(say("A record file must be one JSON object.")) };
    if let Some(col) = kind.name.filter(|c| *c != kind.id) {
        if row.get(col).and_then(|v| v.as_str()).map_or(true, |v| v.trim().is_empty()) {
            return Err(say(format!("Add \"{col}\": a new one needs it.")));
        }
    }
    for col in ["user_id", "created_at", "updated_at"].iter().chain(kind.drop.iter()) {
        row.remove(*col);
    }
    let wanted = row.get(kind.id).and_then(|v| v.as_str()).map(str::to_string);
    let id = match wanted {
        Some(id) if !id.is_empty() && crate::ledger_repo::valid_path(&id) && !id.contains('/') => {
            let taken: bool = conn
                .query_row(&format!("SELECT EXISTS(SELECT 1 FROM {} WHERE {} = ?1)", kind.table, kind.id), [&id], |r| r.get(0))
                .map_err(|e| say(e.to_string()))?;
            if taken {
                return Err(say("That id is already used. Leave \"id\" out and Allternit picks a new one."));
            }
            id
        }
        _ => format!("{}_{}", id_prefix(kind.table), uuid::Uuid::new_v4().simple()),
    };
    row.insert(kind.id.into(), Value::String(id.clone()));
    if kind.table == "agents" {
        row.insert("is_bot".into(), Value::from(i64::from(kind.dir == "bots")));
    }
    crate::ledger_restore::insert_new(conn, owner, kind.table, &row, by_person).map_err(insert_error)?;
    let name = ["name", "title"].iter().find_map(|k| row.get(*k).and_then(|v| v.as_str())).unwrap_or("untitled").to_string();
    let stem = crate::ledger::file_name(&name, &id);
    let new_path = match kind.dir {
        "bots" => format!("bots/{stem}/bot.json"),
        "agents" => format!("agents/{stem}/agent.json"),
        dir => format!("{dir}/{stem}.json"),
    };
    let paused = matches!(kind.table, "routines" | "cowork_routines" | "cowork_scheduled_tasks" | "loops" | "beta_deployments");
    let _ = path;
    Ok((format!("Created {name}{}.", if paused { " (paused; set it running when you're ready)" } else { "" }), new_path))
}

fn edit_record(conn: &Connection, owner: &str, repo: &LedgerRepo, kind: &Kind, path: &str, content: &str, by_person: bool) -> Result<String> {
    let current = repo.read(path, None).map_err(|e| say(e.to_string()))?.ok_or_else(|| say("That file isn't in your ledger."))?;
    let current: Value = serde_json::from_slice(&current).map_err(|_| say("The saved file isn't readable; save the ledger again first."))?;
    let mut edited: Value = serde_json::from_str(content).map_err(|e| say(format!("That isn't valid JSON: {e}.")))?;
    if !edited.is_object() {
        return Err(say("A record file must be one JSON object."));
    }
    let id = current.get(kind.id).and_then(|v| v.as_str()).ok_or_else(|| say("This file has no id."))?.to_string();
    if edited.get(kind.id).and_then(|v| v.as_str()) != Some(id.as_str()) {
        return Err(say("The id can't change."));
    }
    if let Some(key) = typed_credential(&edited) {
        return Err(say(format!("Keep keys and passwords out of the ledger ({key}). Set them in Allternit's settings for this {}.", kind.dir.trim_end_matches('s'))));
    }
    // One transaction, so the row that is compared is the row that changes.
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    let stored = stored_row(&tx, kind, owner, &id)?.ok_or_else(|| say("That isn't in this account any more."))?;
    keep_left_out(&mut edited, Some(&Value::Object(stored.clone())));
    let Value::Object(mut edited) = edited else { unreachable!() };
    if kind.table == "agents" {
        // A config sent as JSON text is stored as the object it holds, so what is compared
        // below is what the limits are read from (text could name one key twice).
        if let Some(config) = edited.get_mut("config") {
            if let Some(parsed) = config.as_str().map(|s| serde_json::from_str(s).unwrap_or(Value::Null)) {
                *config = parsed;
            }
        }
    }
    if kind.table == "agents" && !by_person {
        if let Some(config) = edited.get("config") {
            if crate::autonomy::config_loosens(stored.get("config").unwrap_or(&Value::Null), config) {
                return Err(ServiceError::PersonRequired);
            }
        }
    }

    let mut sets = Vec::new();
    let mut params: Vec<SqlValue> = Vec::new();
    let mut changed = Vec::new();
    for (col, val) in &edited {
        if fixed(kind, col) || !stored.contains_key(col) {
            continue;
        }
        if stored.get(col) != Some(val) {
            sets.push(format!("{col} = ?"));
            params.push(to_sql(val));
            changed.push(col.clone());
        }
    }
    if sets.is_empty() {
        return Ok("No changes.".into());
    }
    if stored.contains_key("updated_at") {
        sets.push("updated_at = CURRENT_TIMESTAMP".into());
    }
    params.push(SqlValue::Text(id));
    params.push(SqlValue::Text(owner.into()));
    tx.execute(&format!("UPDATE {} SET {} WHERE {} = ? AND user_id = ?", kind.table, sets.join(", "), kind.id), params_from_iter(params))?;
    tx.commit()?;
    Ok(format!("Changed {}.", changed.join(", ")))
}

fn check_text(content: &str) -> Result<()> {
    if crate::ledger::token_like(content) || crate::ledger::assigns_secret(content) {
        return Err(say("That looks like it contains a key or password. Keep those out of the ledger."));
    }
    Ok(())
}

fn write_file(target: &Path, content: &str) -> Result<()> {
    if std::fs::symlink_metadata(target).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(say("That file is a link; edit it where it points."));
    }
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|e| say(format!("Couldn't save: {e}")))?;
    }
    std::fs::write(target, content).map_err(|e| say(format!("Couldn't save: {e}")))
}

/// Apply an edit of `path` to the real thing. Returns a short summary.
pub fn edit(
    conn: &Connection,
    owner: &str,
    repo: &LedgerRepo,
    path: &str,
    content: &str,
    skills_root: Option<&Path>,
    bot_workspace: impl Fn(&str) -> PathBuf,
) -> Result<String> {
    edit_as(conn, owner, repo, path, content, skills_root, bot_workspace, false)
}

/// Could an edit of `path` touch a bot's limits? Only then is `by_person` worth looking up.
pub fn edits_a_bot(path: &str) -> bool {
    kind_for(path).is_some_and(|k| k.table == "agents")
}

/// [`edit`], saying whether a signed-in person made it.
#[allow(clippy::too_many_arguments)]
pub fn edit_as(
    conn: &Connection,
    owner: &str,
    repo: &LedgerRepo,
    path: &str,
    content: &str,
    skills_root: Option<&Path>,
    bot_workspace: impl Fn(&str) -> PathBuf,
    by_person: bool,
) -> Result<String> {
    if !crate::ledger_repo::valid_path(path) {
        return Err(say("That isn't a ledger path."));
    }
    if content.len() > MAX_EDIT_BYTES {
        return Err(say("That file is too large to edit here (1 MB)."));
    }
    if path == "README.md" {
        return Err(say("Allternit writes this file; it lists what's in your ledger."));
    }
    if path == "connected-apps.json" {
        return Err(say("Allternit writes this file. Change connected apps in Settings → Connected apps."));
    }
    if let Some(kind) = kind_for(path) {
        let exists = repo.read(path, None).map_err(|e| say(e.to_string()))?.is_some();
        return if exists {
            edit_record(conn, owner, repo, kind, path, content, by_person)
        } else {
            create_record(conn, owner, kind, path, content, by_person).map(|(summary, _)| summary)
        };
    }
    let parts: Vec<&str> = path.splitn(4, '/').collect();
    match parts.as_slice() {
        [dir @ ("bots" | "agents"), stem, "workspace", rel] => {
            check_text(content)?;
            let record = format!("{dir}/{stem}/{}.json", if *dir == "bots" { "bot" } else { "agent" });
            let id = repo
                .read(&record, None)
                .map_err(|e| say(e.to_string()))?
                .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                .and_then(|v| v.get("id").and_then(|x| x.as_str()).map(str::to_string))
                .ok_or_else(|| say("That bot isn't in your ledger."))?;
            let kind = KINDS.iter().find(|k| k.dir == *dir).expect("bots and agents kinds");
            if stored_row(conn, kind, owner, &id)?.is_none() || !crate::ledger_repo::valid_path(&id) {
                return Err(say("That bot isn't in this account any more."));
            }
            write_file(&bot_workspace(&id).join(rel), content)?;
            Ok(format!("Saved {rel} for this bot."))
        }
        ["skills", name, ..] if *name != "recipes" && parts.len() >= 3 => {
            check_text(content)?;
            let root = skills_root.ok_or_else(|| say("This computer has no skills folder."))?;
            let folder = root.join(crate::ledger::slug(name));
            if !folder.join("SKILL.md").is_file() {
                return Err(say("Edit files of skills you've installed. Install new skills in Customize → Skills."));
            }
            let rel = path.splitn(3, '/').nth(2).unwrap_or_default();
            write_file(&folder.join(rel), content)?;
            Ok(format!("Saved {rel} in the {name} skill."))
        }
        _ => Err(say("Only bots, routines, workflows, templates, tasks, projects, schedules, skills and bot files can be edited.")),
    }
}

/// Delete what a ledger file describes. Bots and agents are archived (they
/// can come back); other records are removed; files are deleted. The ledger's
/// history keeps every earlier version either way.
pub fn delete(
    conn: &Connection,
    owner: &str,
    repo: &LedgerRepo,
    path: &str,
    skills_root: Option<&Path>,
    bot_workspace: impl Fn(&str) -> PathBuf,
) -> Result<String> {
    if !crate::ledger_repo::valid_path(path) {
        return Err(say("That isn't a ledger path."));
    }
    if matches!(path, "README.md" | "connected-apps.json") {
        return Err(say("Allternit writes this file; it can't be deleted."));
    }
    let record_id = |p: &str| -> Result<String> {
        repo.read(p, None)
            .map_err(|e| say(e.to_string()))?
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .and_then(|v| v.get("id").and_then(|x| x.as_str()).map(str::to_string))
            .ok_or_else(|| say("That isn't in your ledger."))
    };
    if let Some(kind) = kind_for(path) {
        let id = record_id(path)?;
        let row = stored_row(conn, kind, owner, &id)?.ok_or_else(|| say("That isn't in this account any more."))?;
        let name = ["name", "title"].iter().find_map(|k| row.get(*k).and_then(|v| v.as_str())).unwrap_or("it").to_string();
        if kind.table == "agents" {
            conn.execute("UPDATE agents SET archived_at = CURRENT_TIMESTAMP WHERE id = ?1 AND user_id = ?2", rusqlite::params![id, owner])?;
            return Ok(format!("Archived {name}. It's still in the ledger's history."));
        }
        conn.execute(&format!("DELETE FROM {} WHERE {} = ?1 AND user_id = ?2", kind.table, kind.id), rusqlite::params![id, owner])?;
        return Ok(format!("Deleted {name}. It's still in the ledger's history."));
    }
    let parts: Vec<&str> = path.splitn(4, '/').collect();
    let target = match parts.as_slice() {
        [dir @ ("bots" | "agents"), stem, "workspace", rel] => {
            let id = record_id(&format!("{dir}/{stem}/{}.json", if *dir == "bots" { "bot" } else { "agent" }))?;
            if !crate::ledger_repo::valid_path(&id) {
                return Err(say("That bot isn't in this account any more."));
            }
            bot_workspace(&id).join(rel)
        }
        ["skills", name, ..] if *name != "recipes" && parts.len() >= 3 => {
            if path.ends_with("/SKILL.md") {
                return Err(say("Uninstall skills in Customize → Skills."));
            }
            let root = skills_root.ok_or_else(|| say("This computer has no skills folder."))?;
            root.join(crate::ledger::slug(name)).join(path.splitn(3, '/').nth(2).unwrap_or_default())
        }
        _ => return Err(say("That can't be deleted here.")),
    };
    match std::fs::symlink_metadata(&target) {
        Ok(m) if m.is_file() => {
            std::fs::remove_file(&target).map_err(|e| say(format!("Couldn't delete: {e}")))?;
            Ok("Deleted. It's still in the ledger's history.".into())
        }
        _ => Err(say("That file isn't there any more.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (Connection, tempfile::TempDir, LedgerRepo) {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE agents (id TEXT PRIMARY KEY, user_id TEXT, name TEXT, config TEXT, system_prompt TEXT, is_bot INTEGER, archived_at TEXT, status TEXT, identity_key TEXT, updated_at TEXT);
             INSERT INTO agents VALUES ('ag_1','u1','Matt','{\"model\":\"x\",\"api_key\":\"sk-real\"}','Sell beds',1,NULL,'idle','secret-identity','2026-01-01');
             CREATE TABLE routines (id TEXT PRIMARY KEY, user_id TEXT, name TEXT, status TEXT, schedule_expression TEXT, next_run_at TEXT);
             INSERT INTO routines VALUES ('rt_1','u1','Daily','paused','0 9 * * *',NULL);
             INSERT INTO routines VALUES ('rt_2','u2','Theirs','active','0 9 * * *',NULL);",
        )
        .unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let repo = LedgerRepo::open(tmp.path().join("ledger.git")).unwrap();
        let skills = tmp.path().join("skills");
        std::fs::create_dir_all(skills.join("brand-voice")).unwrap();
        std::fs::write(skills.join("brand-voice/SKILL.md"), "old").unwrap();
        let c = crate::ledger::collect(&conn, "u1", &[skills], |id| tmp.path().join("ws").join(id));
        repo.write_snapshot(&c.files, "Save").unwrap();
        (conn, tmp, repo)
    }

    fn file(repo: &LedgerRepo, p: &str) -> Value {
        serde_json::from_slice(&repo.read(p, None).unwrap().unwrap()).unwrap()
    }

    #[test]
    fn editing_a_record_changes_the_real_thing_and_keeps_left_out_values() {
        let (conn, tmp, repo) = setup();
        let ws = |id: &str| tmp.path().join("ws").join(id);
        let skills = tmp.path().join("skills");
        let mut bot = file(&repo, "bots/matt-ag1/bot.json");
        assert_eq!(bot["config"]["api_key"], LEFT_OUT);
        bot["name"] = "Mattress Matt".into();
        bot["system_prompt"] = "Sell beds kindly".into();
        bot["config"]["model"] = "y".into();
        let out = edit(&conn, "u1", &repo, "bots/matt-ag1/bot.json", &bot.to_string(), Some(&skills), ws).unwrap();
        assert!(out.starts_with("Changed"), "{out}");
        let (name, prompt, config, identity): (String, String, String, String) = conn
            .query_row("SELECT name, system_prompt, config, identity_key FROM agents WHERE id='ag_1'", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap();
        assert_eq!((name.as_str(), prompt.as_str()), ("Mattress Matt", "Sell beds kindly"));
        let config: Value = serde_json::from_str(&config).unwrap();
        assert_eq!(config["model"], "y");
        assert_eq!(config["api_key"], "sk-real", "left-out values keep what's stored");
        assert_eq!(identity, "secret-identity");

        // Turning a routine back on through its file.
        let mut rt = file(&repo, "routines/daily-rt1.json");
        rt["status"] = "active".into();
        edit(&conn, "u1", &repo, "routines/daily-rt1.json", &rt.to_string(), None, ws).unwrap();
        assert_eq!(conn.query_row("SELECT status FROM routines WHERE id='rt_1'", [], |r| r.get::<_, String>(0)).unwrap(), "active");
        assert_eq!(edit(&conn, "u1", &repo, "routines/daily-rt1.json", &rt.to_string(), None, ws).unwrap(), "No changes.");
    }

    #[test]
    fn only_a_person_loosens_a_bots_limits_through_its_file() {
        let (conn, tmp, repo) = setup();
        let ws = |id: &str| tmp.path().join("ws").join(id);
        let path = "bots/matt-ag1/bot.json";
        let save = |config: Value, by_person: bool| {
            let mut bot = file(&repo, path);
            bot["config"] = config;
            edit_as(&conn, "u1", &repo, path, &bot.to_string(), None, ws, by_person)
        };
        let stored = || -> Value {
            serde_json::from_str(&conn.query_row("SELECT config FROM agents WHERE id='ag_1'", [], |r| r.get::<_, String>(0)).unwrap()).unwrap()
        };
        let limited = serde_json::json!({ "envelope": "draft", "spendLimit": { "monthlyUsd": 20 } });
        save(limited.clone(), false).unwrap();
        let looser = serde_json::json!({ "envelope": "draft", "spendLimit": { "monthlyUsd": 50 } });
        let twice = r#"{"envelope":"act_within_scope","envelope":"draft","spendLimit":{"monthlyUsd":20}}"#;
        save(twice.into(), false).unwrap();
        assert_eq!(stored(), limited);
        let raw: String = conn.query_row("SELECT config FROM agents WHERE id='ag_1'", [], |r| r.get(0)).unwrap();
        assert!(!raw.contains("act_within_scope"), "the text itself is not stored: {raw}");
        for config in [looser.clone(), Value::String(looser.to_string()), Value::Null, serde_json::json!({})] {
            assert!(matches!(save(config.clone(), false), Err(ServiceError::PersonRequired)), "{config}");
            assert_eq!(stored(), limited, "a refused edit writes nothing");
        }
        save(serde_json::json!({ "envelope": "read_only", "spendLimit": { "monthlyUsd": 20 } }), false).unwrap();
        save(looser.clone(), true).unwrap();
        assert_eq!(stored(), looser);
    }

    #[test]
    fn refuses_unsafe_edits() {
        let (conn, tmp, repo) = setup();
        let ws = |id: &str| tmp.path().join("ws").join(id);
        let bot = file(&repo, "bots/matt-ag1/bot.json");
        let mut changed_id = bot.clone();
        changed_id["id"] = "rt_2".into();
        assert!(edit(&conn, "u1", &repo, "bots/matt-ag1/bot.json", &changed_id.to_string(), None, ws).is_err());
        let mut typed_key = bot.clone();
        typed_key["config"]["api_key"] = "sk-typedintheledger".into();
        let err = edit(&conn, "u1", &repo, "bots/matt-ag1/bot.json", &typed_key.to_string(), None, ws).unwrap_err().to_string();
        assert!(err.contains("Keep keys and passwords out of the ledger"), "{err}");
        assert!(edit(&conn, "u1", &repo, "bots/matt-ag1/bot.json", "{not json", None, ws).is_err());
        assert!(!edit(&conn, "u1", &repo, "README.md", "x", None, ws).unwrap_err().to_string().contains("connected apps"));
        assert!(edit(&conn, "u1", &repo, "connected-apps.json", "[]", None, ws).unwrap_err().to_string().contains("Connected apps"));
        // A new routine without its required fields says which one is missing.
        let err = edit(&conn, "u1", &repo, "routines/new.json", r#"{"status":"active"}"#, None, ws).unwrap_err().to_string();
        assert!(err.contains("needs it") || err.contains("Couldn't create"), "{err}");
        assert!(edit(&conn, "u1", &repo, "../x", "x", None, ws).is_err());
        assert!(edit(&conn, "u1", &repo, "bots/matt-ag1/workspace/SOUL.md", "API_TOKEN=abcdef123456", None, ws).is_err());
    }

    #[test]
    fn edits_bot_files_and_installed_skills() {
        let (conn, tmp, repo) = setup();
        let ws = |id: &str| tmp.path().join("ws").join(id);
        let skills = tmp.path().join("skills");
        edit(&conn, "u1", &repo, "bots/matt-ag1/workspace/SOUL.md", "You sell mattresses.", Some(&skills), ws).unwrap();
        assert_eq!(std::fs::read_to_string(tmp.path().join("ws/ag_1/SOUL.md")).unwrap(), "You sell mattresses.");
        edit(&conn, "u1", &repo, "skills/brand-voice/SKILL.md", "new", Some(&skills), ws).unwrap();
        assert_eq!(std::fs::read_to_string(skills.join("brand-voice/SKILL.md")).unwrap(), "new");
        assert!(edit(&conn, "u1", &repo, "skills/not-installed/SKILL.md", "x", Some(&skills), ws).is_err());
    }

    #[test]
    fn new_files_create_things_paused_and_delete_archives_or_removes() {
        let (conn, tmp, repo) = setup();
        let ws = |id: &str| tmp.path().join("ws").join(id);
        let out = edit(&conn, "u1", &repo, "routines/weekly.json", r#"{"name":"Weekly review","status":"active","schedule_expression":"0 9 * * 1","api_key":"[left out: x]"}"#, None, ws).unwrap();
        assert!(out.starts_with("Created Weekly review (paused"), "{out}");
        let (id, status, owner): (String, String, String) =
            conn.query_row("SELECT id, status, user_id FROM routines WHERE name='Weekly review'", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
        assert!(id.starts_with("rt_"));
        assert_eq!((status.as_str(), owner.as_str()), ("paused", "u1"));
        assert!(edit(&conn, "u1", &repo, "routines/dup.json", r#"{"id":"rt_2","name":"Steal"}"#, None, ws).is_err(), "an id in use can't be taken");
        assert!(edit(&conn, "u1", &repo, "bots/new/bot.json", r#"{"name":"New bot","config":{"api_key":"sk-typed123456789"}}"#, None, ws).is_err());

        assert_eq!(delete(&conn, "u1", &repo, "bots/matt-ag1/bot.json", None, ws).unwrap(), "Archived Matt. It's still in the ledger's history.");
        assert!(conn.query_row("SELECT archived_at FROM agents WHERE id='ag_1'", [], |r| r.get::<_, Option<String>>(0)).unwrap().is_some());
        delete(&conn, "u1", &repo, "routines/daily-rt1.json", None, ws).unwrap();
        assert_eq!(conn.query_row("SELECT COUNT(*) FROM routines WHERE id='rt_1'", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
        assert_eq!(conn.query_row("SELECT COUNT(*) FROM routines WHERE id='rt_2'", [], |r| r.get::<_, i64>(0)).unwrap(), 1, "other accounts untouched");
        assert!(delete(&conn, "u1", &repo, "README.md", None, ws).is_err());
        assert!(delete(&conn, "u1", &repo, "skills/brand-voice/SKILL.md", Some(&tmp.path().join("skills")), ws).is_err());
    }
}
