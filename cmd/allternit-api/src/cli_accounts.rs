//! The store behind extra coding-CLI accounts (`cli_accounts`, V279 + V357):
//! sign-in checks, in-place adoption of existing sign-in folders, and the
//! files gizzi reads.
//!
//! - An **added** account's home is `~/.allternit/cli-homes/<id>`; we made it
//!   and we delete it.
//! - An **adopted** account's home is a folder the person already signed in
//!   with, `~/.allternit/<bin>-profiles/<name>`, used at that exact path.
//!   Claude's macOS Keychain item is named after the path, so the folder is
//!   never moved, copied, linked, written in or deleted.
//!
//! gizzi has no database. It reads `accounts.json` (every account's home) and
//! `defaults.json` (`{tool: account}`) in the homes root. A gizzi without
//! `GET /v1/accounts` doesn't know `accounts.json` and would run an adopted id
//! on the default login without saying so, so nothing is adopted, listed or
//! made a default until gizzi answers that route ([`support`]).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::http::HeaderMap;
use futures::StreamExt;
use once_cell::sync::Lazy;
use rusqlite::{params, Connection};
use serde_json::{json, Map, Value};
use tracing::warn;

use crate::cli_catalog::CliTool;
use crate::db::DbHandle;

/// How long a scan for new sign-in folders stays good (cards poll).
const SCAN_EVERY: Duration = Duration::from_secs(30);
const CLI_TIMEOUT: Duration = Duration::from_secs(10);

pub(crate) fn homes_root() -> PathBuf {
    crate::provider_routes::home_file(&[".allternit", "cli-homes"])
}

/// A folder the person made, not one of ours.
pub(crate) fn is_adopted(home: &str) -> bool {
    adopted_from(&homes_root(), home)
}

fn adopted_from(homes_root: &Path, home: &str) -> bool {
    !Path::new(home).starts_with(homes_root)
}

// ─── Does this gizzi know accounts? ──────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Support {
    Yes,
    /// gizzi answered and has no accounts route.
    No,
    /// gizzi could not be asked right now.
    Unknown,
}

impl Support {
    fn known(self) -> Option<bool> {
        match self {
            Support::Yes => Some(true),
            Support::No => Some(false),
            Support::Unknown => None,
        }
    }
}

/// gizzi's last definite answer, for writes that can't wait to ask.
static LAST: Mutex<Support> = Mutex::new(Support::Unknown);

/// `GET /v1/accounts` on gizzi: `Err(No)` when it has no such route,
/// `Err(Unknown)` when it didn't answer properly.
async fn get_accounts(headers: &HeaderMap, query: &str, wait: Duration) -> Result<Value, Support> {
    let url = format!("{}/v1/accounts{query}", crate::agent_session_routes::gizzi_base());
    let response = crate::agent_session_routes::gizzi_client(headers)
        .get(url)
        .timeout(wait)
        .send()
        .await
        .map_err(|_| Support::Unknown)?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Err(Support::No);
    }
    if !response.status().is_success() {
        return Err(Support::Unknown);
    }
    // An old gizzi with its cloud proxy on can answer 200 with something else.
    let body = response.text().await.map_err(|_| Support::Unknown)?;
    serde_json::from_str::<Value>(&body)
        .ok()
        .filter(|v| v.get("v") == Some(&json!(1)) && v.get("groups").is_some_and(Value::is_array))
        .ok_or(Support::No)
}

/// Every provider's accounts with usage (`{v:1, groups:[…]}`). It runs each
/// CLI's status command and reads usage: about 10 s when nothing is cached.
pub(crate) async fn overview(headers: &HeaderMap) -> Result<Value, Support> {
    get_accounts(headers, "", Duration::from_secs(45)).await
}

/// Whether the running gizzi resolves account ids itself. It answers the probe
/// at once, so it is asked every time: gizzi can be replaced under us.
pub(crate) async fn support(headers: &HeaderMap) -> Support {
    let answer = match get_accounts(headers, "?probe=1", Duration::from_secs(5)).await {
        Ok(_) => Support::Yes,
        Err(answer) => answer,
    };
    if answer != Support::Unknown {
        *LAST.lock().unwrap() = answer;
    }
    answer
}

/// `(plan, usage)` gizzi's overview gives for one CLI account.
pub(crate) fn plan_and_usage(overview: &Value, tool: &str, bin: &str, account: &str) -> Option<(Value, Value)> {
    let is = |group: &Value, key: &str, want: &str| group.get(key).and_then(Value::as_str) == Some(want);
    let found = overview
        .get("groups")?
        .as_array()?
        .iter()
        .filter(|g| is(g, "kind", "cli") && (is(g, "provider", tool) || is(g, "tool", tool) || is(g, "tool", bin)))
        .filter_map(|g| g.get("accounts")?.as_array())
        .flatten()
        .find(|a| is(a, "id", account))?;
    Some((found.get("plan").cloned().unwrap_or(Value::Null), found.get("usage").cloned().unwrap_or(Value::Null)))
}

/// No reading: never a made-up number.
pub(crate) fn no_usage(state: &str) -> Value {
    json!({ "state": state, "windows": [], "observedAt": null, "source": "live" })
}

// ─── Sign-in checks ──────────────────────────────────────────────────────────

#[derive(Debug, Default, PartialEq)]
pub(crate) struct SignIn {
    pub signed_in: bool,
    pub identity: Option<String>,
    pub plan: Option<String>,
}

/// Run a CLI's own status command on an account's home (`None` = the stock one).
async fn run_cli(tool: &CliTool, home: Option<&Path>, args: &[&str]) -> Option<std::process::Output> {
    let mut cmd = tokio::process::Command::new(crate::cli_tools::resolve_binary(&tool.bin)?);
    cmd.args(args).stdin(std::process::Stdio::null()).kill_on_drop(true);
    for key in tool.clear_env() {
        cmd.env_remove(key);
    }
    match home {
        Some(home) => cmd.env(tool.account_env()?, home),
        None => cmd.env_remove(tool.account_env()?),
    };
    tokio::time::timeout(CLI_TIMEOUT, cmd.output()).await.ok()?.ok()
}

fn parse_claude_status(stdout: &str, home: Option<&Path>) -> SignIn {
    let Ok(value) = serde_json::from_str::<Value>(stdout) else {
        return SignIn::default();
    };
    let text = |key: &str| value.get(key).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
    // An account is a subscription sign-in in its own folder: an answer about
    // another folder, or an API key, says nothing about it.
    let elsewhere = home.is_some_and(|home| text("configDirectory").is_some_and(|dir| Path::new(&dir) != home));
    if elsewhere || text("authMethod").as_deref() != Some("claude.ai") || value.get("loggedIn").and_then(Value::as_bool) != Some(true) {
        return SignIn::default();
    }
    SignIn {
        signed_in: true,
        identity: text("email"),
        plan: text("subscriptionType"),
    }
}

/// Whether an account's home is signed in with a subscription, by the same
/// rules as gizzi's `signInStatus` (drivers/subscriptions.ts). Claude and
/// Codex are asked; the rest leave the catalog's `loginFile` in the home. That
/// file is never opened.
pub(crate) async fn sign_in(tool: &CliTool, home: Option<&Path>) -> SignIn {
    let signed_in = match tool.id.as_str() {
        "claude-cli" => {
            return match run_cli(tool, home, &["auth", "status"]).await {
                Some(out) if out.status.success() => parse_claude_status(&String::from_utf8_lossy(&out.stdout), home),
                _ => SignIn::default(),
            };
        }
        "codex-cli" => run_cli(tool, home, &["login", "status"]).await.is_some_and(|out| {
            [out.stdout, out.stderr]
                .iter()
                .any(|text| String::from_utf8_lossy(text).lines().any(|line| line.trim() == "Logged in using ChatGPT"))
        }),
        _ => {
            crate::cli_tools::resolve_binary(&tool.bin).is_some()
                && home.is_some_and(|home| {
                    tool.login_files()
                        .iter()
                        .any(|file| std::fs::metadata(home.join(file)).is_ok_and(|m| m.is_file() && m.len() > 0))
                })
        }
    };
    SignIn { signed_in, ..SignIn::default() }
}

// ─── Adoption ────────────────────────────────────────────────────────────────

/// A real directory (not a link) that only this user can open. gizzi fails a
/// turn on any other account folder.
pub(crate) fn private_dir(path: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: geteuid takes no arguments and cannot fail.
        let me = unsafe { libc::geteuid() };
        meta.is_dir() && meta.uid() == me && meta.mode() & 0o077 == 0
    }
    #[cfg(not(unix))]
    {
        meta.is_dir()
    }
}

fn valid_profile_name(name: &str) -> bool {
    name.len() <= 31
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-'))
}

/// The private `<name>` folders in a `<bin>-profiles` folder, by name. "main"
/// always meant the stock login, so a folder with that name is not an account.
fn profiles(root: &Path) -> Vec<(String, PathBuf)> {
    if !root.is_absolute() || !private_dir(root) {
        return Vec::new();
    }
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut found: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|name| name != "main" && valid_profile_name(name))
        .map(|name| (name.clone(), root.join(name)))
        .filter(|(_, path)| path.to_str().is_some() && private_dir(path))
        .collect();
    found.sort();
    found
}

pub(crate) fn new_id() -> String {
    format!("ca_{}", &uuid::Uuid::new_v4().simple().to_string()[..12])
}

/// Add a row for a sign-in folder where it is, keeping its old name as the
/// label. `false` when the user already has the folder, hidden rows included.
fn adopt_profile(conn: &Connection, user_id: &str, tool_id: &str, name: &str, home: &str) -> rusqlite::Result<bool> {
    let now = chrono::Utc::now().to_rfc3339();
    for n in 1..100 {
        let label = if n == 1 { name.to_string() } else { format!("{name} {n}") };
        if label == "default" {
            continue; // the stock login's name
        }
        let added = conn.execute(
            "INSERT INTO cli_accounts (id, user_id, tool_id, label, home_dir, is_default, created_at, updated_at)
             SELECT ?1, ?2, ?3, ?4, ?5, 0, ?6, ?6
             WHERE NOT EXISTS (SELECT 1 FROM cli_accounts WHERE user_id = ?2 AND tool_id = ?3 AND home_dir = ?5)",
            params![new_id(), user_id, tool_id, label, home, now],
        );
        match added {
            Ok(rows) => return Ok(rows > 0),
            // Another account already has this label.
            Err(rusqlite::Error::SqliteFailure(f, _)) if f.code == rusqlite::ErrorCode::ConstraintViolation => {}
            Err(e) => return Err(e),
        }
    }
    Ok(false)
}

/// Make an account folder of ours: private, and marked with its CLI so gizzi
/// never starts another CLI on it (a bot's `cli_account_id` survives a switch
/// from Claude to Codex). Never call it on an adopted folder.
pub(crate) fn make_home(home: &Path, tool_id: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(home)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(home, std::fs::Permissions::from_mode(0o700))?;
    }
    std::fs::write(home.join(".allternit-cli-tool"), tool_id)
}

/// Remove an account and clear it from the user's bots, all or nothing: gizzi
/// fails a turn whose account is gone. `keep_folder` (an adopted account)
/// hides the row instead, so its folder isn't adopted again, and frees its
/// label. Follow with [`rows_changed`]; no folder is touched here.
fn remove_row(conn: &Connection, user_id: &str, account: &str, keep_folder: bool) -> rusqlite::Result<bool> {
    let tx = conn.unchecked_transaction()?;
    let now = chrono::Utc::now().to_rfc3339();
    let removed = if keep_folder {
        tx.execute(
            "UPDATE cli_accounts SET hidden = 1, is_default = 0, label = id, updated_at = ?3 WHERE id = ?1 AND user_id = ?2",
            params![account, user_id, now],
        )?
    } else {
        tx.execute("DELETE FROM cli_accounts WHERE id = ?1 AND user_id = ?2", params![account, user_id])?
    };
    if removed > 0 {
        tx.execute(
            "UPDATE agents SET config = json_remove(config, '$.cli_account_id'), updated_at = CURRENT_TIMESTAMP
             WHERE user_id = ?2
               AND CASE WHEN json_valid(config) THEN json_extract(config, '$.cli_account_id') END = ?1",
            params![account, user_id],
        )?;
    }
    tx.commit()?;
    Ok(removed > 0)
}

/// Remove an account everywhere it is used: its row, the user's bots, gizzi's
/// two files, then the folder if we made it. An adopted folder stays.
pub(crate) fn remove(conn: &Connection, user_id: &str, account: &str, home: &str) -> rusqlite::Result<()> {
    let adopted = is_adopted(home);
    if !remove_row(conn, user_id, account, adopted)? {
        return Ok(());
    }
    rows_changed(conn);
    // Only ever delete directly inside the homes root, whatever the row says.
    if !adopted && Path::new(home).parent() == Some(homes_root().as_path()) {
        let _ = std::fs::remove_dir_all(home);
    }
    Ok(())
}

struct Profile {
    tool: &'static CliTool,
    name: String,
    home: String,
}

/// Sign-in folders on disk the user has no row for.
fn new_profiles(conn: &Connection, user_id: &str) -> rusqlite::Result<Vec<Profile>> {
    let mut stmt = conn.prepare("SELECT tool_id, home_dir FROM cli_accounts WHERE user_id = ?1")?;
    let known = stmt
        .query_map([user_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .collect::<rusqlite::Result<HashSet<_>>>()?;
    let mut found = Vec::new();
    for tool in crate::cli_catalog::tools().iter().filter(|t| t.account_env().is_some()) {
        let root = crate::provider_routes::home_file(&[".allternit", &format!("{}-profiles", tool.bin)]);
        for (name, path) in profiles(&root) {
            let home = path.to_string_lossy().into_owned();
            if !known.contains(&(tool.id.clone(), home.clone())) {
                found.push(Profile { tool, name, home });
            }
        }
    }
    Ok(found)
}

static SCANS: Lazy<tokio::sync::Mutex<HashMap<String, Instant>>> = Lazy::new(Default::default);

/// Adopt the signed-in folders `user_id` has no row for. Call it only for the
/// person who owns this computer (`agent_session_routes::personal_runtime`):
/// the folders are theirs.
pub(crate) async fn adopt(db: &DbHandle, user_id: &str, headers: &HeaderMap) -> Support {
    let support = support(headers).await;
    sync_files(db, support).await;
    if support != Support::Yes {
        return support;
    }
    // Held through the scan, so a second request waits for its result.
    let mut scans = SCANS.lock().await;
    if scans.get(user_id).is_some_and(|at| at.elapsed() < SCAN_EVERY) {
        return support;
    }
    match adopt_new(db, user_id).await {
        Ok(0) => {}
        Ok(_) => sync_files(db, support).await,
        Err(e) => warn!("sign-in folders not adopted: {e}"),
    }
    scans.insert(user_id.to_string(), Instant::now());
    support
}

async fn adopt_new(db: &DbHandle, user_id: &str) -> Result<usize, String> {
    let (db2, user) = (db.clone(), user_id.to_string());
    let found = tokio::task::spawn_blocking(move || new_profiles(&db2.connect()?, &user))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    let ready: Vec<Option<Profile>> = futures::stream::iter(found)
        .map(|p| async move {
            let state = sign_in(p.tool, Some(Path::new(&p.home))).await;
            state.signed_in.then_some(p)
        })
        .buffered(4)
        .collect()
        .await;
    let (db2, user) = (db.clone(), user_id.to_string());
    tokio::task::spawn_blocking(move || -> rusqlite::Result<usize> {
        let conn = db2.connect()?;
        let mut added = 0;
        for p in ready.into_iter().flatten() {
            added += usize::from(adopt_profile(&conn, &user, &p.tool.id, &p.name, &p.home)?);
        }
        Ok(added)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

/// The added and adopted account ids `user_id` can see.
pub(crate) async fn own_ids(db: &DbHandle, user_id: &str) -> Result<HashSet<String>, String> {
    let (db, user) = (db.clone(), user_id.to_string());
    tokio::task::spawn_blocking(move || -> rusqlite::Result<HashSet<String>> {
        let conn = db.connect()?;
        let mut stmt = conn.prepare("SELECT id FROM cli_accounts WHERE user_id = ?1 AND hidden = 0")?;
        let ids = stmt.query_map([user], |r| r.get(0))?.collect();
        ids
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

/// Drop CLI accounts that aren't the user's from a gizzi `accounts` list
/// (`accounts.json` holds every user's rows). Other ids pass through.
pub(crate) fn keep_own(accounts: Option<&mut Value>, own: &HashSet<String>) {
    if let Some(list) = accounts.and_then(Value::as_array_mut) {
        list.retain(|a| a.get("id").and_then(Value::as_str).is_some_and(|id| !id.starts_with("ca_") || own.contains(id)));
    }
}

// ─── The files gizzi reads ───────────────────────────────────────────────────

/// `(accounts.json, defaults.json)`. `adopted_ok` = gizzi knows adopted homes;
/// `None` = not known right now, so an adopted default stays as it was in
/// `before` (dropping it would quietly move turns to the stock login).
fn account_files(
    conn: &Connection,
    homes_root: &Path,
    adopted_ok: Option<bool>,
    before: &Map<String, Value>,
) -> rusqlite::Result<(Value, Value)> {
    let mut stmt = conn.prepare(
        "SELECT id, tool_id, label, home_dir, is_default FROM cli_accounts WHERE hidden = 0 ORDER BY updated_at, rowid",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, i64>(4)? != 0,
        ))
    })?;
    let (mut accounts, mut defaults) = (Map::new(), Map::new());
    for row in rows {
        let (id, tool, label, home, is_default) = row?;
        let usable = !adopted_from(homes_root, &home)
            || adopted_ok.unwrap_or_else(|| before.get(&tool).and_then(Value::as_str) == Some(id.as_str()));
        if is_default && usable {
            defaults.insert(tool.clone(), json!(id));
        }
        accounts.insert(id, json!({ "tool": tool, "home": home, "label": label }));
    }
    Ok((json!({ "v": 1, "accounts": accounts }), Value::Object(defaults)))
}

/// Replace `path` in one step, readable by this user only.
fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    if std::fs::read_to_string(path).is_ok_and(|old| old == text) {
        return Ok(());
    }
    let dir = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".{}.tmp", uuid::Uuid::new_v4().simple()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let written = options
        .open(&tmp)
        .and_then(|mut file| file.write_all(text.as_bytes()).and_then(|_| file.sync_all()))
        .and_then(|_| std::fs::rename(&tmp, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

/// Write both files from the rows, one writer at a time so an older read never
/// lands last.
fn write_files(conn: &Connection, support: Support) {
    static WRITING: Mutex<()> = Mutex::new(());
    let _one = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    let root = homes_root();
    let before = std::fs::read_to_string(root.join("defaults.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Map<String, Value>>(&text).ok())
        .unwrap_or_default();
    let written = account_files(conn, &root, support.known(), &before)
        .map_err(|e| e.to_string())
        .and_then(|(accounts, defaults)| {
            // Accounts first: a default must never name an id gizzi can't look up.
            write_private(&root.join("accounts.json"), &accounts.to_string())
                .and_then(|_| write_private(&root.join("defaults.json"), &defaults.to_string()))
                .map_err(|e| e.to_string())
        });
    if let Err(e) = written {
        warn!("cli account files not written: {e}");
    }
}

/// Tell gizzi about a row that was just added, changed or removed.
pub(crate) fn rows_changed(conn: &Connection) {
    let support = *LAST.lock().unwrap();
    write_files(conn, support);
}

async fn sync_files(db: &DbHandle, support: Support) {
    let db = db.clone();
    let _ = tokio::task::spawn_blocking(move || match db.connect() {
        Ok(conn) => write_files(&conn, support),
        Err(e) => warn!("cli account files not written: {e}"),
    })
    .await;
}

// ─── Bots ────────────────────────────────────────────────────────────────────

/// What a bot config's new `cli_account_id` points at.
#[derive(Debug, PartialEq)]
enum BotAccount {
    /// Nothing to check: none, the default login, or what `bot` already has.
    Unchanged,
    /// Removed, or never this user's.
    Gone,
    Home(String),
}

fn bot_account(conn: &Connection, user_id: &str, bot: Option<&str>, account: &str) -> rusqlite::Result<BotAccount> {
    use rusqlite::OptionalExtension;
    if account.is_empty() || account == "default" {
        return Ok(BotAccount::Unchanged);
    }
    let saved: Option<String> = conn
        .query_row(
            "SELECT CASE WHEN json_valid(config) THEN json_extract(config, '$.cli_account_id') END
             FROM agents WHERE id = ?1 AND user_id = ?2",
            params![bot, user_id],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    if saved.as_deref() == Some(account) {
        return Ok(BotAccount::Unchanged);
    }
    let home = conn
        .query_row("SELECT home_dir FROM cli_accounts WHERE id = ?1 AND user_id = ?2 AND hidden = 0", params![account, user_id], |r| {
            r.get(0)
        })
        .optional()?;
    Ok(home.map_or(BotAccount::Gone, BotAccount::Home))
}

/// Why a bot config can't be saved with a new `cli_account_id` (`None` = fine):
/// the account is gone, or it is an adopted one on a gizzi that would run it on
/// the default login. `bot` = the bot being edited; keeping the account it
/// already has is never refused, so other edits still save.
pub(crate) async fn bot_account_refusal(
    db: &DbHandle,
    user_id: &str,
    headers: &HeaderMap,
    bot: Option<&str>,
    config: Option<&Value>,
) -> Option<Value> {
    let account = config?.get("cli_account_id")?.as_str()?.to_string();
    let (db, user, bot) = (db.clone(), user_id.to_string(), bot.map(str::to_string));
    let found = tokio::task::spawn_blocking(move || bot_account(&db.connect()?, &user, bot.as_deref(), &account)).await;
    let home = match found {
        Ok(Ok(BotAccount::Home(home))) => home,
        Ok(Ok(BotAccount::Gone)) => {
            return Some(json!({
                "error": "account_unavailable",
                "message": "This account was removed. Choose another one.",
            }))
        }
        // A database error shows up in the save itself.
        _ => return None,
    };
    if !is_adopted(&home) || support(headers).await == Support::Yes {
        return None;
    }
    Some(json!({
        "error": "gizzi_update_needed",
        "message": "Update Gizzi on this computer before a bot can use this account.",
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(include_str!("../migrations/V279__cli_accounts.sql")).unwrap();
        conn.execute_batch("CREATE TABLE agents (id TEXT, user_id TEXT, config TEXT, updated_at TEXT)").unwrap();
        conn.execute_batch(include_str!("../migrations/V357__cli_accounts_hidden.sql")).unwrap();
        conn
    }

    #[test]
    fn upgrading_clears_only_bot_accounts_this_computer_does_not_have() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(include_str!("../migrations/V279__cli_accounts.sql")).unwrap();
        conn.execute_batch(
            r#"CREATE TABLE agents (id TEXT, config TEXT);
               INSERT INTO cli_accounts (id, user_id, tool_id, label, home_dir) VALUES ('ca_here', 'u1', 'claude-cli', 'work', '/h');
               INSERT INTO agents VALUES ('gone', '{"cli_account_id":"ca_gone","isBot":true}'), ('here', '{"cli_account_id":"ca_here"}'),
                 ('default', '{"cli_account_id":"default"}'), ('broken', 'not json'), ('empty', NULL);"#,
        )
        .unwrap();
        conn.execute_batch(include_str!("../migrations/V357__cli_accounts_hidden.sql")).unwrap();
        let mut stmt = conn.prepare("SELECT config FROM agents ORDER BY rowid").unwrap();
        let configs: Vec<Option<String>> = stmt.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        let kept = |s: &str| Some(s.to_string());
        assert_eq!(
            configs,
            [
                kept(r#"{"isBot":true}"#),
                kept(r#"{"cli_account_id":"ca_here"}"#),
                kept(r#"{"cli_account_id":"default"}"#),
                kept("not json"),
                None,
            ]
        );
    }

    fn labels(conn: &Connection) -> Vec<String> {
        let mut stmt = conn.prepare("SELECT label FROM cli_accounts WHERE hidden = 0 ORDER BY rowid").unwrap();
        let rows = stmt.query_map([], |r| r.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    }

    fn id_of(conn: &Connection, home: &str) -> String {
        conn.query_row("SELECT id FROM cli_accounts WHERE home_dir = ?1", [home], |r| r.get(0)).unwrap()
    }

    #[cfg(unix)]
    #[test]
    fn only_private_real_folders_are_adopted_in_place_and_once() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("claude-profiles");
        let mkdir = |path: &Path, mode: u32| {
            std::fs::create_dir(path).unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        mkdir(&root, 0o700);
        for name in ["work", "main", "Bad Name"] {
            mkdir(&root.join(name), 0o700);
        }
        mkdir(&root.join("shared"), 0o755);
        std::os::unix::fs::symlink(root.join("work"), root.join("linked")).unwrap();

        let found = profiles(&root);
        assert_eq!(found, vec![("work".to_string(), root.join("work"))]);

        let conn = db();
        let home = root.join("work").to_str().unwrap().to_string();
        assert!(adopt_profile(&conn, "u1", "claude-cli", "work", &home).unwrap());
        assert!(!adopt_profile(&conn, "u1", "claude-cli", "work", &home).unwrap(), "second scan adds nothing");
        assert!(adopt_profile(&conn, "u2", "claude-cli", "work", &home).unwrap(), "rows are per user");
        assert_eq!(std::fs::read_dir(root.join("work")).unwrap().count(), 0, "nothing is written in the folder");

        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(profiles(&root).is_empty(), "the parent must be private too");
    }

    #[test]
    fn a_removed_profile_is_not_adopted_again_and_frees_its_name() {
        let conn = db();
        let home = "/h/.allternit/claude-profiles/work";
        adopt_profile(&conn, "u1", "claude-cli", "work", home).unwrap();
        let id = id_of(&conn, home);
        assert!(!remove_row(&conn, "someone-else", &id, true).unwrap());
        assert!(remove_row(&conn, "u1", &id, true).unwrap());
        assert!(!adopt_profile(&conn, "u1", "claude-cli", "work", home).unwrap());
        assert!(labels(&conn).is_empty());
        assert!(adopt_profile(&conn, "u1", "claude-cli", "work", "/h/other/work").unwrap());
        assert_eq!(labels(&conn), ["work"]);
    }

    #[test]
    fn removing_an_account_clears_it_from_the_users_bots_only() {
        for keep_folder in [true, false] {
            let conn = db();
            adopt_profile(&conn, "u1", "claude-cli", "work", "/h/work").unwrap();
            let id = id_of(&conn, "/h/work");
            let saved = json!({ "isBot": true, "cli_account_id": id }).to_string();
            for (bot, user, config) in [
                ("uses", "u1", Some(saved.as_str())),
                ("other-account", "u1", Some(r#"{"cli_account_id":"ca_other"}"#)),
                ("other-user", "u2", Some(saved.as_str())),
                ("broken", "u1", Some("not json")),
                ("empty", "u1", None),
            ] {
                conn.execute("INSERT INTO agents (id, user_id, config) VALUES (?1, ?2, ?3)", params![bot, user, config]).unwrap();
            }
            assert!(remove_row(&conn, "u1", &id, keep_folder).unwrap());
            let config = |bot: &str| -> Option<String> {
                conn.query_row("SELECT config FROM agents WHERE id = ?1", [bot], |r| r.get(0)).unwrap()
            };
            assert_eq!(config("uses").as_deref(), Some(r#"{"isBot":true}"#));
            assert_eq!(config("other-account").as_deref(), Some(r#"{"cli_account_id":"ca_other"}"#));
            assert_eq!(config("other-user").as_deref(), Some(saved.as_str()));
            assert_eq!(config("broken").as_deref(), Some("not json"));
            assert_eq!(config("empty"), None);

            // Picking it again is refused; a bot that still has it saves other edits.
            assert_eq!(bot_account(&conn, "u1", Some("uses"), &id).unwrap(), BotAccount::Gone);
            assert_eq!(bot_account(&conn, "u1", None, &id).unwrap(), BotAccount::Gone);
            assert_eq!(bot_account(&conn, "u2", Some("other-user"), &id).unwrap(), BotAccount::Unchanged);
            assert_eq!(bot_account(&conn, "u1", Some("uses"), "default").unwrap(), BotAccount::Unchanged);
        }
    }

    #[test]
    fn profiles_keep_their_old_names_unless_taken() {
        let conn = db();
        for (name, home) in [("work", "/a/work"), ("work", "/b/work"), ("default", "/a/default")] {
            assert!(adopt_profile(&conn, "u1", "claude-cli", name, home).unwrap());
        }
        assert_eq!(labels(&conn), ["work", "work 2", "default 2"]);
    }

    #[test]
    fn an_adopted_default_reaches_only_a_gizzi_that_knows_it() {
        let conn = db();
        let root = Path::new("/h/.allternit/cli-homes");
        let home = "/h/.allternit/claude-profiles/work";
        adopt_profile(&conn, "u1", "claude-cli", "work", home).unwrap();
        conn.execute("UPDATE cli_accounts SET is_default = 1", []).unwrap();
        let id = id_of(&conn, home);
        let set = json!({ "claude-cli": id });
        let before = set.as_object().unwrap().clone();
        let defaults = |ok, before: &Map<String, Value>| account_files(&conn, root, ok, before).unwrap().1;

        assert_eq!(defaults(Some(true), &Map::new()), set);
        assert_eq!(defaults(Some(false), &before), json!({}));
        assert_eq!(defaults(None, &before), set, "gizzi restarting must not change the default");
        assert_eq!(defaults(None, &Map::new()), json!({}));
        assert_eq!(
            account_files(&conn, root, Some(true), &before).unwrap().0,
            json!({ "v": 1, "accounts": { id.clone(): { "tool": "claude-cli", "home": home, "label": "work" } } })
        );
        remove_row(&conn, "u1", &id, true).unwrap();
        let (accounts, defaults) = account_files(&conn, root, Some(true), &before).unwrap();
        assert_eq!((accounts["accounts"].clone(), defaults), (json!({}), json!({})));
    }

    #[test]
    fn claude_status_about_another_folder_is_not_a_sign_in() {
        let out = r#"{"loggedIn":true,"authMethod":"claude.ai","email":"a@example.com","subscriptionType":"max","configDirectory":"/p/work"}"#;
        let here = parse_claude_status(out, Some(Path::new("/p/work")));
        assert!(here.signed_in);
        assert_eq!(here.plan.as_deref(), Some("max"));
        assert!(!parse_claude_status(out, Some(Path::new("/p/other"))).signed_in);
        let key = r#"{"loggedIn":true,"authMethod":"api_key","configDirectory":"/p/work"}"#;
        assert!(!parse_claude_status(key, Some(Path::new("/p/work"))).signed_in);
    }
}
