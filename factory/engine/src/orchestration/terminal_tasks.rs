//! Project tasks handed to a terminal pane, followed until the pane is done.
//!
//! allternit-api starts a project thread for a terminal-bound worker with
//! `POST /api/factory/terminal-tasks` `{ threadId, projectId?, agent?, paneId?, text }`.
//! The task goes to the pane through the one send path ([`send::send`]),
//! recorded on the thread's mail thread, and a pending record is written to
//! `<root>/.allternit/terminal-tasks/<threadId>.json`.
//!
//! A watcher looks at every pending pane every few seconds. Once the pane has
//! taken the task (it left the mailbox), worked, and gone idle again (the pane
//! engine's agent status; a screen that stops changing when the status is
//! unknown), it reads the final reply off the pane, the screen first and the
//! transcript tee second, and reports it to allternit-api:
//! `POST /api/v1/threads/:id/terminal-result` `{ status, text, projectId, agent }`.
//! No harness hook is involved, so Codex, Claude Code and Gizzi panes work the
//! same way. The task asks the agent to put its report between two marker
//! lines; without them the engine reports what the pane shows after the task.
//!
//! Restarts: the record holds no secrets. The credentials allternit-api sent
//! with the task are kept in memory only; after an engine restart the watcher
//! resumes from the records and reports with the engine's own allternit-api
//! link ([`ApiLink::from_env`], the Desktop pair re-pointed at the task's
//! owner). A report allternit-api did not take (network, 5xx, 401/403) stays on
//! the record and is retried.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::send::{self, ApiLink, SendCtx, SendError, SendRequest};
use crate::agents::backend;
use crate::agents::registry::{self, Registry};
use crate::agents::view;

/// How often the watcher looks at the panes.
const EVERY: Duration = Duration::from_secs(4);
/// The first marker line's word (`BEGIN-RESULT <tag>`).
pub const BEGIN: &str = "BEGIN-RESULT";
/// The last marker line's word (`END-RESULT <tag>`).
pub const END: &str = "END-RESULT";
/// What allternit-api shows when the pane can't take the task.
pub const PANE_NOT_RUNNING: &str = "This terminal agent's pane isn't running.";
/// Looks in a row without the pane before the task counts as lost.
const GONE_AFTER: u32 = 3;
/// Unchanged screens in a row that count as idle when the status is unknown.
const STABLE_POLLS: u32 = 8;
/// An idle pane whose screen changed after the paste, and has been quiet this
/// long, finished between two looks.
const QUIET_FINISH_SECS: i64 = 90;
/// No result after this long: report the task failed.
const MAX_SECS: i64 = 24 * 3600;
/// Screen lines read for the reply.
const SCREEN_LINES: u32 = 2000;
/// Transcript bytes read for the reply.
const TRANSCRIPT_BYTES: u64 = 4 * 1024 * 1024;
/// Longest report sent to allternit-api.
const MAX_REPORT_CHARS: usize = 60_000;
/// Seconds between report retries.
const RETRY_SECS: i64 = 30;
const DIR: &str = ".allternit/terminal-tasks";

/// `POST /api/factory/terminal-tasks` body.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartBody {
    pub thread_id: String,
    #[serde(default)]
    pub project_id: Option<String>,
    /// The engine agent (id, address or slug) the binding names, when it names one.
    #[serde(default)]
    pub agent: Option<String>,
    /// The binding's engine pane id.
    #[serde(default)]
    pub pane_id: Option<String>,
    pub text: String,
}

/// Where a pending task is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    /// On the pane's mailbox: the pane was busy when it was sent.
    Queued,
    /// In the pane; the agent has not been seen working on it yet.
    Sent,
    /// The agent is working on it.
    Working,
}

/// A finished result waiting for allternit-api to take it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    /// `done` | `failed`.
    pub status: String,
    pub text: String,
}

/// One task the watcher follows (`<root>/.allternit/terminal-tasks/<threadId>.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pending {
    pub thread_id: String,
    pub project_id: Option<String>,
    /// The signed-in user allternit-api sent it for.
    pub owner: Option<String>,
    pub agent: String,
    /// Pane session (`ao-<slug>`).
    pub session: String,
    /// The code in this task's marker lines; also finds it on the mailbox.
    pub tag: String,
    pub api_base: Option<String>,
    /// The pane's transcript tee and its length when the task was sent.
    pub log: Option<String>,
    pub log_offset: u64,
    pub phase: Phase,
    pub delivered_at: i64,
    pub sent_at: Option<i64>,
    #[serde(default)]
    pub baseline: Option<u64>,
    #[serde(default)]
    pub last_hash: Option<u64>,
    #[serde(default)]
    pub stable: u32,
    #[serde(default)]
    pub misses: u32,
    #[serde(default)]
    pub report: Option<Report>,
    #[serde(default)]
    pub last_try: Option<i64>,
}

/// One look at a pane.
#[derive(Debug, Clone, Default)]
pub struct Seen {
    /// The pane engine lists the session.
    pub present: bool,
    /// Its agent status (`idle`, `working`, `blocked`, `done`), when known.
    pub status: Option<String>,
    /// The task is still on the pane's mailbox.
    pub in_mailbox: bool,
    pub screen_hash: Option<u64>,
    /// The screen already shows both marker lines.
    pub ended: bool,
    pub now: i64,
}

/// What the watcher does after a look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Next {
    Wait,
    Finish,
    Gone,
    TimedOut,
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

fn err(code: &'static str, fact: impl Into<String>, action: impl Into<String>) -> SendError {
    SendError { code, fact: fact.into(), action: action.into() }
}

fn is_idle(status: Option<&str>) -> bool {
    matches!(status, Some("idle") | Some("done"))
}

/// The task as the pane gets it: the text, then how to mark the report. The
/// marker line itself (`BEGIN-RESULT <tag>`) never appears in the task, so the
/// pasted task can't be mistaken for the agent's report.
pub fn task_text(task: &str, tag: &str) -> String {
    format!(
        "{}\n\nWhen you are done, end with your final report for the project between two marker lines. \
         The first marker line is the word {BEGIN}, then a space, then the code {tag}. \
         The last marker line is the word {END}, then a space, then the same code. \
         Write nothing else on the marker lines.",
        task.trim()
    )
}

/// Move a task along after a look at its pane.
pub fn decide(rec: &mut Pending, seen: &Seen) -> Next {
    if !seen.present {
        rec.misses += 1;
        return if rec.misses >= GONE_AFTER { Next::Gone } else { Next::Wait };
    }
    rec.misses = 0;
    if seen.now - rec.delivered_at > MAX_SECS {
        return Next::TimedOut;
    }
    if seen.ended && !seen.in_mailbox {
        return Next::Finish;
    }
    let status = seen.status.as_deref();
    let changed = rec.baseline.is_some() && seen.screen_hash.is_some() && rec.baseline != seen.screen_hash;
    let next = match rec.phase {
        Phase::Queued => {
            if !seen.in_mailbox {
                rec.phase = Phase::Sent;
                rec.sent_at = Some(seen.now);
                rec.baseline = seen.screen_hash;
            }
            Next::Wait
        }
        Phase::Sent => match status {
            Some(_) if !is_idle(status) => {
                rec.phase = Phase::Working;
                rec.stable = 0;
                Next::Wait
            }
            Some(_) => {
                // Idle again: it may have done the whole task between two looks.
                let since = seen.now - rec.sent_at.unwrap_or(rec.delivered_at);
                let quiet = rec.last_hash.is_some() && rec.last_hash == seen.screen_hash;
                if changed && quiet && since >= QUIET_FINISH_SECS {
                    Next::Finish
                } else {
                    Next::Wait
                }
            }
            None => {
                if changed {
                    rec.phase = Phase::Working;
                    rec.stable = 0;
                }
                Next::Wait
            }
        },
        Phase::Working => match status {
            Some(_) if is_idle(status) => Next::Finish,
            Some(_) => {
                rec.stable = 0;
                Next::Wait
            }
            None => {
                if seen.screen_hash.is_some() && seen.screen_hash == rec.last_hash {
                    rec.stable += 1;
                } else {
                    rec.stable = 0;
                }
                if rec.stable >= STABLE_POLLS {
                    Next::Finish
                } else {
                    Next::Wait
                }
            }
        },
    };
    rec.last_hash = seen.screen_hash;
    next
}

// ---------------------------------------------------------------- reading the reply

/// Terminal text with escape sequences removed and carriage returns as newlines.
pub fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\u{1b}' => match it.next() {
                Some('[') => {
                    while let Some(n) = it.next() {
                        if ('@'..='~').contains(&n) {
                            break;
                        }
                    }
                }
                Some(']') | Some('P') | Some('_') | Some('^') => {
                    while let Some(n) = it.next() {
                        if n == '\u{7}' {
                            break;
                        }
                        if n == '\u{1b}' && it.peek() == Some(&'\\') {
                            it.next();
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\r' => {
                if it.peek() != Some(&'\n') {
                    out.push('\n');
                }
            }
            c if c.is_control() && c != '\n' && c != '\t' => {}
            c => out.push(c),
        }
    }
    out
}

/// A line as a marker: box borders, bullets and emphasis around it removed.
fn marker(line: &str) -> &str {
    line.trim_matches(|c: char| c.is_whitespace() || "│┃║|⏺●•◆▶>`*_".contains(c))
}

/// A reply line without the TUI's box border or reply bullet.
fn unbox(line: &str) -> String {
    let t = line.trim_end();
    let t = t.strip_suffix('│').or_else(|| t.strip_suffix('┃')).unwrap_or(t).trim_end();
    let lead = t.trim_start();
    let t = match lead.chars().next() {
        Some(c @ ('│' | '┃' | '⏺')) => &lead[c.len_utf8()..],
        _ => t,
    };
    t.trim_end().to_string()
}

fn dedent(lines: &[String]) -> String {
    let indent = lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.chars().take_while(|c| *c == ' ').count())
        .min()
        .unwrap_or(0);
    lines
        .iter()
        .map(|l| l.chars().skip(indent.min(l.chars().take_while(|c| *c == ' ').count())).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The report between the last pair of marker lines for `tag`.
pub fn extract_reply(text: &str, tag: &str) -> Option<String> {
    let begin = format!("{BEGIN} {tag}");
    let end = format!("{END} {tag}");
    let lines: Vec<&str> = text.lines().collect();
    let end_at = lines.iter().rposition(|l| marker(l) == end)?;
    let begin_at = lines[..end_at].iter().rposition(|l| marker(l) == begin)?;
    let body: Vec<String> = lines[begin_at + 1..end_at].iter().map(|l| unbox(l)).collect();
    let out = dedent(&body).trim().to_string();
    (!out.is_empty()).then_some(out)
}

/// Harness chrome: an empty or box-drawing line, the input prompt, key hints.
fn chrome(line: &str) -> bool {
    let s = line.trim();
    s.is_empty()
        || s.chars().all(|c| c.is_whitespace() || "─━═╭╮╰╯│┃┌┐└┘├┤┬┴┼▔▁".contains(c))
        || s.starts_with('>')
        || s.starts_with("│ >")
        || s.contains("for shortcuts")
        || s.contains("esc to interrupt")
}

/// Without marker lines: what the pane shows after the task (the last 60
/// lines of it), with the harness's input box and hints dropped.
pub fn tail_reply(text: &str, tag: &str) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    let from = lines.iter().rposition(|l| l.contains(tag)).map(|i| i + 1).unwrap_or(0);
    let mut body: Vec<&str> = lines[from..].to_vec();
    while body.last().is_some_and(|l| chrome(l)) {
        body.pop();
    }
    while body.first().is_some_and(|l| l.trim().is_empty()) {
        body.remove(0);
    }
    let start = body.len().saturating_sub(60);
    let kept: Vec<String> = body[start..].iter().filter(|l| l.trim().is_empty() || !chrome(l)).map(|l| unbox(l)).collect();
    let out = dedent(&kept).trim().to_string();
    (!out.is_empty()).then_some(out)
}

fn cap(text: String) -> String {
    if text.chars().count() <= MAX_REPORT_CHARS {
        return text;
    }
    let cut: String = text.chars().take(MAX_REPORT_CHARS).collect();
    format!("{}…", cut.trim_end())
}

fn hash(s: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

/// The pane's transcript since the task was sent, escapes removed.
fn read_transcript(rec: &Pending) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(rec.log.as_deref()?).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(rec.log_offset.min(len))).ok()?;
    let mut buf = Vec::new();
    f.take(TRANSCRIPT_BYTES).read_to_end(&mut buf).ok()?;
    Some(strip_ansi(&String::from_utf8_lossy(&buf)))
}

/// The result of a task whose pane went idle.
fn finished(rec: &Pending, screen: Option<&str>) -> Report {
    let screen = screen.map(strip_ansi);
    let transcript = read_transcript(rec);
    let text = screen
        .as_deref()
        .and_then(|s| extract_reply(s, &rec.tag))
        .or_else(|| transcript.as_deref().and_then(|t| extract_reply(t, &rec.tag)))
        .or_else(|| screen.as_deref().and_then(|s| tail_reply(s, &rec.tag)))
        .or_else(|| transcript.as_deref().and_then(|t| tail_reply(t, &rec.tag)));
    match text {
        Some(t) => Report { status: "done".into(), text: cap(t) },
        None => Report {
            status: "failed".into(),
            text: "The terminal agent went idle, but no reply could be read from its pane.".into(),
        },
    }
}

/// The result of a task whose pane went away.
fn gone(rec: &Pending) -> Report {
    match read_transcript(rec).and_then(|t| extract_reply(&t, &rec.tag)) {
        Some(t) => Report { status: "done".into(), text: cap(t) },
        None => Report { status: "failed".into(), text: "The terminal pane closed before the task finished.".into() },
    }
}

// ---------------------------------------------------------------- records

fn dir(root: &Path) -> PathBuf {
    root.join(DIR)
}

fn file(root: &Path, thread_id: &str) -> PathBuf {
    dir(root).join(format!("{thread_id}.json"))
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn write(root: &Path, rec: &Pending) -> std::io::Result<()> {
    std::fs::create_dir_all(dir(root))?;
    let path = file(root, &rec.thread_id);
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(rec).unwrap_or_default())?;
    std::fs::rename(tmp, path)
}

fn read(root: &Path, thread_id: &str) -> Option<Pending> {
    serde_json::from_slice(&std::fs::read(file(root, thread_id)).ok()?).ok()
}

/// Save the watcher's copy unless a newer task for the thread replaced it.
fn save(root: &Path, rec: &Pending) {
    if read(root, &rec.thread_id).is_some_and(|cur| cur.tag == rec.tag) {
        if let Err(e) = write(root, rec) {
            tracing::warn!(thread = %rec.thread_id, "saving a terminal task: {e}");
        }
    }
}

fn remove(root: &Path, rec: &Pending) {
    if read(root, &rec.thread_id).is_some_and(|cur| cur.tag == rec.tag) {
        let _ = std::fs::remove_file(file(root, &rec.thread_id));
    }
    if let Ok(mut links) = links().lock() {
        links.remove(&rec.thread_id);
    }
}

/// Every task the watcher follows.
pub fn pending(root: &Path) -> Vec<Pending> {
    let Ok(entries) = std::fs::read_dir(dir(root)) else { return Vec::new() };
    entries
        .filter_map(Result::ok)
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| serde_json::from_slice::<Pending>(&std::fs::read(e.path()).ok()?).ok())
        .collect()
}

/// The credentials each task was sent with (memory only).
fn links() -> &'static Mutex<HashMap<String, ApiLink>> {
    static LINKS: OnceLock<Mutex<HashMap<String, ApiLink>>> = OnceLock::new();
    LINKS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn link_for(rec: &Pending) -> ApiLink {
    if let Some(link) = links().lock().ok().and_then(|m| m.get(&rec.thread_id).cloned()) {
        return link;
    }
    let mut link = ApiLink::from_env();
    if link.base.is_none() {
        link.base = rec.api_base.clone();
    }
    if let (Some((token, _)), Some(owner)) = (link.desktop.clone(), rec.owner.clone()) {
        link.desktop = Some((token, owner));
    }
    link
}

// ---------------------------------------------------------------- start

/// Send `body.text` to the terminal agent's pane and follow it.
pub async fn start(root: &Path, link: ApiLink, owner: Option<String>, body: StartBody) -> Result<Value, SendError> {
    let thread_id = body.thread_id.trim().to_string();
    if !valid_id(&thread_id) {
        return Err(err("usage", "threadId must be a thread id (letters, digits, '-' or '_')", "Pass the bot thread's id."));
    }
    if body.text.trim().is_empty() {
        return Err(err("usage", "text is empty", "Say what the terminal agent should do."));
    }
    let registry = Registry::open_default();
    let agents = send::local_agents(root, &registry)
        .await
        .map_err(|e| err("transport", format!("reading the agent registry: {e:#}"), "Retry; check ~/.allternit/factory."))?;
    let by_agent = body.agent.as_deref().map(str::trim).filter(|a| !a.is_empty()).and_then(|a| view::find(&agents, a));
    let by_pane = || {
        let pane = body.pane_id.as_deref().map(str::trim).filter(|p| !p.is_empty())?;
        agents.iter().find(|a| a.pane.as_ref().is_some_and(|r| r.id == pane))
    };
    let agent = by_agent
        .or_else(by_pane)
        .cloned()
        .ok_or_else(|| err("not_found", PANE_NOT_RUNNING, "Start the agent's pane, then hand the task out again."))?;
    let session = registry::session_of(&agent.slug);
    if send::remote_target(&registry, &session).is_some() {
        return Err(err(
            "conflict",
            "This terminal agent runs on another computer. Project tasks reach panes on this computer only.",
            "Hand the task to an agent whose pane runs on this computer.",
        ));
    }
    if agent.pane.is_none() {
        return Err(err("not_found", PANE_NOT_RUNNING, "Start the agent's pane, then hand the task out again."));
    }
    let tag: String = uuid::Uuid::new_v4().simple().to_string().chars().take(8).collect();
    let log = registry.load().ok().and_then(|f| f.sessions.get(&session).and_then(|e| e.log.clone()));
    let log_offset = log.as_deref().and_then(|p| std::fs::metadata(p).ok()).map(|m| m.len()).unwrap_or(0);
    let ctx = SendCtx {
        root: root.to_path_buf(),
        registry,
        api: link.clone(),
        sender: owner.as_deref().map_or_else(|| "engine".to_string(), |o| format!("user:{o}")),
    };
    let req = SendRequest { to: agent.id.clone(), text: task_text(&body.text, &tag), thread_id: Some(thread_id.clone()), ..Default::default() };
    let delivery = send::send(&ctx, &req).await?;
    if !matches!(delivery.state.as_str(), "verified" | "queued") {
        let code = if delivery.state == "held" { "conflict" } else { "transport" };
        let fact = delivery.detail.clone().unwrap_or_else(|| format!("the pane did not take the task ({})", delivery.state));
        return Err(err(code, fact, "Check the agent's pane, then hand the task out again."));
    }
    let queued = delivery.state == "queued";
    let baseline = if queued { None } else { screen_hash(&session).await };
    let at = now();
    let rec = Pending {
        thread_id: thread_id.clone(),
        project_id: body.project_id.clone().filter(|p| !p.trim().is_empty()),
        owner,
        agent: agent.id.clone(),
        session,
        tag,
        api_base: link.base.clone(),
        log,
        log_offset,
        phase: if queued { Phase::Queued } else { Phase::Sent },
        delivered_at: at,
        sent_at: (!queued).then_some(at),
        baseline,
        last_hash: baseline,
        stable: 0,
        misses: 0,
        report: None,
        last_try: None,
    };
    write(root, &rec).map_err(|e| err("internal", format!("recording the task: {e}"), "Check that the workspace's .allternit folder is writable."))?;
    if let Ok(mut links) = links().lock() {
        links.insert(thread_id, link);
    }
    // A task queued on a busy pane is pasted by the mailbox drainer when it goes idle.
    crate::agents::mailbox_drain::ensure(root.to_path_buf());
    ensure(root.to_path_buf());
    Ok(json!({
        "threadId": rec.thread_id,
        "agent": rec.agent,
        "session": rec.session,
        "tag": rec.tag,
        "state": delivery.state,
        "delivery": delivery.c1(),
    }))
}

async fn screen_hash(session: &str) -> Option<u64> {
    let pane = backend::backend().ok()?;
    let session = session.to_string();
    backend::blocking(move || pane.capture(&session, SCREEN_LINES)).await.ok().map(|s| hash(&s))
}

// ---------------------------------------------------------------- watcher

/// Start the watcher for `root` (idempotent; needs a tokio runtime).
pub fn ensure(root: PathBuf) {
    static STARTED: OnceLock<()> = OnceLock::new();
    if STARTED.set(()).is_err() {
        return;
    }
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(EVERY).await;
            tick(&root).await;
        }
    });
}

/// At engine start: pick up the tasks a restart left pending.
pub fn resume(root: PathBuf) {
    let left = pending(&root);
    if left.is_empty() {
        return;
    }
    tracing::info!(tasks = left.len(), "resuming terminal tasks");
    if left.iter().any(|r| r.phase == Phase::Queued) {
        crate::agents::mailbox_drain::ensure(root.clone());
    }
    ensure(root);
}

async fn tick(root: &Path) {
    let records = pending(root);
    if records.is_empty() {
        return;
    }
    let Ok(pane) = backend::backend() else { return };
    let live = {
        let pane = pane.clone();
        // A misread pane list must not count as panes gone.
        match backend::blocking(move || pane.list()).await {
            Ok(live) => live,
            Err(_) => return,
        }
    };
    for mut rec in records {
        if let Some(report) = rec.report.clone() {
            if rec.last_try.map_or(true, |t| now() - t >= RETRY_SECS) {
                report_result(root, &mut rec, report).await;
            }
            continue;
        }
        let found = live.iter().find(|p| p.session == rec.session);
        let mut seen = Seen { present: found.is_some(), status: found.and_then(|p| p.agent_status.clone()), now: now(), ..Default::default() };
        let mut screen = None;
        if found.is_some() {
            let (p, s) = (pane.clone(), rec.session.clone());
            screen = backend::blocking(move || p.capture(&s, SCREEN_LINES)).await.ok();
            seen.screen_hash = screen.as_deref().map(hash);
            seen.ended = screen.as_deref().is_some_and(|t| extract_reply(&strip_ansi(t), &rec.tag).is_some());
            if rec.phase == Phase::Queued {
                let (p, r, s, tag) = (pane.clone(), root.to_path_buf(), rec.session.clone(), rec.tag.clone());
                // Unreadable mailbox: assume it's still waiting there.
                seen.in_mailbox = backend::blocking(move || Ok(p.mailbox(&r, &s)?.iter().any(|m| m.text.contains(&tag)))).await.unwrap_or(true);
            }
        }
        let report = match decide(&mut rec, &seen) {
            Next::Wait => {
                save(root, &rec);
                continue;
            }
            Next::Finish => finished(&rec, screen.as_deref()),
            Next::Gone => gone(&rec),
            Next::TimedOut => Report { status: "failed".into(), text: "No result from the terminal agent after 24 hours.".into() },
        };
        rec.report = Some(report.clone());
        save(root, &rec);
        report_result(root, &mut rec, report).await;
    }
}

/// Send the result to allternit-api. Taken (2xx) or refused for good (any
/// other 4xx: the thread is gone or no longer this agent's): the record is
/// done. Otherwise it stays and is retried.
async fn report_result(root: &Path, rec: &mut Pending, report: Report) {
    let link = link_for(rec);
    let body = json!({ "status": report.status, "text": report.text, "projectId": rec.project_id, "agent": rec.agent });
    let path = format!("/api/v1/threads/{}/terminal-result", rec.thread_id);
    match send::api_call(&link, reqwest::Method::POST, &path, Some(body)).await {
        Ok((200..=299, _)) => remove(root, rec),
        Ok((status @ 400..=499, v)) if status != 401 && status != 403 && status != 408 && status != 429 => {
            tracing::warn!(thread = %rec.thread_id, status, "allternit-api refused the terminal result: {}", send::api_error(&v));
            remove(root, rec);
        }
        other => {
            let why = match other {
                Ok((status, v)) => format!("{status}: {}", send::api_error(&v)),
                Err(e) => e,
            };
            tracing::warn!(thread = %rec.thread_id, "terminal result not taken yet ({why}); retrying");
            rec.last_try = Some(now());
            save(root, rec);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(phase: Phase) -> Pending {
        Pending {
            thread_id: "t1".into(),
            project_id: Some("p1".into()),
            owner: Some("u".into()),
            agent: "a1".into(),
            session: "ao-a1".into(),
            tag: "abcd1234".into(),
            api_base: None,
            log: None,
            log_offset: 0,
            phase,
            delivered_at: 0,
            sent_at: Some(0),
            baseline: Some(1),
            last_hash: Some(1),
            stable: 0,
            misses: 0,
            report: None,
            last_try: None,
        }
    }

    fn seen(status: Option<&str>, hash: u64, now: i64) -> Seen {
        Seen { present: true, status: status.map(str::to_string), screen_hash: Some(hash), now, ..Default::default() }
    }

    #[test]
    fn the_task_text_never_contains_a_marker_line() {
        let t = task_text("Fix the build", "abcd1234");
        assert!(t.starts_with("Fix the build"));
        assert!(!t.contains("BEGIN-RESULT abcd1234"));
        assert!(!t.contains("END-RESULT abcd1234"));
        assert_eq!(extract_reply(&t, "abcd1234"), None);
    }

    #[test]
    fn the_reply_is_read_between_the_last_marker_pair() {
        let screen = "> Fix the build ... code abcd1234\n\n⏺ BEGIN-RESULT abcd1234\n  Fixed the build.\n\n  - bumped serde\n  END-RESULT abcd1234\n\n╭──────╮\n│ >    │\n╰──────╯";
        assert_eq!(extract_reply(screen, "abcd1234").as_deref(), Some("Fixed the build.\n\n- bumped serde"));
        assert_eq!(extract_reply(screen, "other"), None, "another task's markers don't count");
        assert_eq!(extract_reply("BEGIN-RESULT abcd1234\nhalf written", "abcd1234"), None, "no end line yet");
    }

    #[test]
    fn without_markers_the_tail_after_the_task_is_used_without_chrome() {
        let screen = "old stuff\n> do it, code abcd1234\n\n• Done: 3 files changed.\n\n╭────╮\n│ >  │\n╰────╯\n? for shortcuts";
        assert_eq!(tail_reply(screen, "abcd1234").as_deref(), Some("• Done: 3 files changed."));
    }

    #[test]
    fn escapes_are_stripped() {
        assert_eq!(strip_ansi("\u{1b}[1;32mok\u{1b}[0m\r\nnext\u{1b}]0;title\u{7}"), "ok\nnext");
    }

    #[test]
    fn a_pasted_task_finishes_on_the_working_to_idle_edge() {
        let mut r = rec(Phase::Sent);
        assert_eq!(decide(&mut r, &seen(Some("idle"), 1, 4)), Next::Wait);
        assert_eq!(decide(&mut r, &seen(Some("working"), 2, 8)), Next::Wait);
        assert_eq!(r.phase, Phase::Working);
        assert_eq!(decide(&mut r, &seen(Some("blocked"), 3, 12)), Next::Wait, "waiting on a person is not done");
        assert_eq!(decide(&mut r, &seen(Some("idle"), 4, 16)), Next::Finish);
    }

    #[test]
    fn a_queued_task_waits_for_the_mailbox_before_counting_idle() {
        let mut r = rec(Phase::Queued);
        let mut s = seen(Some("working"), 1, 4);
        s.in_mailbox = true;
        assert_eq!(decide(&mut r, &s), Next::Wait);
        s = seen(Some("idle"), 2, 8);
        s.in_mailbox = true;
        assert_eq!(decide(&mut r, &s), Next::Wait, "the earlier work going idle is not this task");
        assert_eq!(decide(&mut r, &seen(Some("idle"), 3, 12)), Next::Wait);
        assert_eq!(r.phase, Phase::Sent);
        assert_eq!(decide(&mut r, &seen(Some("working"), 4, 16)), Next::Wait);
        assert_eq!(decide(&mut r, &seen(Some("idle"), 5, 20)), Next::Finish);
    }

    #[test]
    fn an_unknown_status_finishes_when_the_screen_stops_changing() {
        let mut r = rec(Phase::Sent);
        assert_eq!(decide(&mut r, &seen(None, 2, 4)), Next::Wait);
        assert_eq!(r.phase, Phase::Working);
        let mut out = Next::Wait;
        for i in 0..STABLE_POLLS {
            out = decide(&mut r, &seen(None, 9, 8 + i as i64 * 4));
        }
        assert_eq!(out, Next::Wait, "the first look at a new screen resets the count");
        assert_eq!(decide(&mut r, &seen(None, 9, 100)), Next::Finish);
    }

    #[test]
    fn marker_lines_finish_at_once_and_a_lost_pane_is_reported() {
        let mut r = rec(Phase::Working);
        let mut s = seen(Some("working"), 2, 4);
        s.ended = true;
        assert_eq!(decide(&mut r, &s), Next::Finish);
        let mut r = rec(Phase::Working);
        let gone_look = Seen { present: false, now: 4, ..Default::default() };
        assert_eq!(decide(&mut r, &gone_look), Next::Wait);
        assert_eq!(decide(&mut r, &gone_look), Next::Wait);
        assert_eq!(decide(&mut r, &gone_look), Next::Gone);
        let mut r = rec(Phase::Working);
        assert_eq!(decide(&mut r, &seen(Some("working"), 2, MAX_SECS + 1)), Next::TimedOut);
    }

    #[test]
    fn records_survive_a_restart_and_a_newer_task_wins() {
        let root = std::env::temp_dir().join(format!("terminal-tasks-{}", uuid::Uuid::new_v4().simple()));
        let r = rec(Phase::Sent);
        write(&root, &r).unwrap();
        assert_eq!(pending(&root), vec![r.clone()]);
        let mut newer = r.clone();
        newer.tag = "ffff0000".into();
        write(&root, &newer).unwrap();
        let mut stale = r.clone();
        stale.phase = Phase::Working;
        save(&root, &stale);
        assert_eq!(pending(&root)[0].tag, "ffff0000", "the old watcher copy never overwrites the follow-up");
        remove(&root, &stale);
        assert_eq!(pending(&root).len(), 1);
        remove(&root, &newer);
        assert!(pending(&root).is_empty());
        let _ = std::fs::remove_dir_all(root);
    }
}
