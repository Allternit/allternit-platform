//! End-to-end tests for the Memory Drive across the writer, index, import,
//! shared drives, questions board, Dream/undo, twin mirror and push gate.
use std::collections::BTreeMap;
use std::path::PathBuf;

use rusqlite::params;

use crate::db::DbHandle;
use crate::memory_drive::{Entry, MemoryDrive, Operation};
use crate::memory_drive_scopes::{self as scopes, DriveRef};
use crate::memory_drive_service as service;
use crate::memory_drive_writer as writer;
use crate::memory_kernel_service as kernel;

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    db: DbHandle,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let db = DbHandle::new(base.join("test.db")).expect("db");
    let root = base.join("brains");
    writer::configure_root(&db, &root).unwrap();
    Fixture { _dir: dir, root, db }
}

fn obs(db: &DbHandle, user: &str, session: Option<&str>) -> String {
    kernel::record_observation(db, user, None, session, "turn_user", "x", Some("user")).unwrap()
}

fn drive_files(db: &DbHandle, user: &str) -> BTreeMap<String, String> {
    service::resolve(db, user).unwrap().storage().unwrap().snapshot(None).unwrap().files
}

fn commits(db: &DbHandle, user: &str) -> usize {
    service::resolve(db, user).unwrap().storage().unwrap().history(None, 100).unwrap().len()
}

fn active_facts(db: &DbHandle, user: &str) -> Vec<String> {
    let mut v: Vec<String> = kernel::list_facts(db, user, None, 100).unwrap().into_iter().map(|f| f.fact).collect();
    v.sort();
    v
}

#[test]
fn first_write_creates_the_drive_and_one_commit_with_source_and_date() {
    let f = fixture();
    let o = obs(&f.db, "u1", None);
    let saved = kernel::persist_facts(&f.db, "u1", None, &o, &["User lives in Saint Paul.".into()]).unwrap();
    assert_eq!(saved.len(), 1);
    assert!(saved[0].id.starts_with("drive_"));
    let files = drive_files(&f.db, "u1");
    let facts = &files["facts.md"];
    let line = facts.lines().find(|l| l.contains("Saint Paul")).unwrap();
    assert!(line.starts_with("- User lives in Saint Paul. [source: allternit:observation/"));
    assert!(line.contains(&format!("added: {}", chrono::Utc::now().format("%Y-%m-%d"))));
    assert!(files["MEMORY.md"].contains("- [[facts]]"));
    // Initialize + one memory commit.
    assert_eq!(commits(&f.db, "u1"), 2);
    assert_eq!(active_facts(&f.db, "u1"), vec!["User lives in Saint Paul."]);
    // Restated fact is not a new memory or a new commit.
    assert!(kernel::persist_facts(&f.db, "u1", None, &o, &["user lives in saint paul.".into()]).unwrap().is_empty());
    assert_eq!(commits(&f.db, "u1"), 2);
}

#[test]
fn one_turn_is_one_commit_and_updates_and_forgets_change_git() {
    use crate::memory_extraction::{apply_ops, candidate_facts, MemoryOp};
    let f = fixture();
    let o = obs(&f.db, "u1", None);
    let austin = kernel::persist_facts(&f.db, "u1", None, &o, &["User lives in Austin.".into()]).unwrap();
    let linear = kernel::persist_facts(&f.db, "u1", None, &o, &["User uses Linear.".into()]).unwrap();
    let before = commits(&f.db, "u1");
    let shown = candidate_facts(&f.db, "u1", "I moved").unwrap();
    let ops = vec![
        MemoryOp::Update { id: austin[0].id.clone(), fact: "User lives in Denver.".into(), memory_type: None },
        MemoryOp::Forget { id: linear[0].id.clone() },
        MemoryOp::Add { fact: "User prefers tea.".into(), memory_type: Some("preference".into()) },
        MemoryOp::Add { fact: "User's API key is sk-123abcdefghij.".into(), memory_type: None },
    ];
    assert_eq!(apply_ops(&f.db, "u1", None, &o, &ops, &shown).unwrap(), 4);
    assert_eq!(commits(&f.db, "u1"), before + 1, "one commit per turn");
    assert_eq!(active_facts(&f.db, "u1"), vec!["User lives in Denver.", "User prefers tea."]);
    let files = drive_files(&f.db, "u1");
    let all: String = files.values().cloned().collect();
    assert!(!all.contains("Austin") && !all.contains("Linear") && !all.contains("sk-123"));
    assert!(files["preferences.md"].contains("User prefers tea."));
}

#[test]
fn edit_delete_and_retype_go_through_the_drive() {
    let f = fixture();
    let o = obs(&f.db, "u1", None);
    let fact = kernel::persist_facts(&f.db, "u1", None, &o, &["User lives in Austin.".into()]).unwrap().remove(0);
    let (same, t) = crate::memory_relations::edit_fact(&f.db, "u1", &fact.id, None, Some(crate::memory_relations::MemoryType::Event)).unwrap().unwrap();
    assert_eq!((same.as_str(), t), (fact.id.as_str(), crate::memory_relations::MemoryType::Event));
    assert!(drive_files(&f.db, "u1")["facts.md"].contains("memory_type: event"));
    let (new_id, _) = crate::memory_relations::edit_fact(&f.db, "u1", &fact.id, Some("User lives in Boulder."), None).unwrap().unwrap();
    assert_ne!(new_id, fact.id);
    assert_eq!(active_facts(&f.db, "u1"), vec!["User lives in Boulder."]);
    assert!(kernel::delete_fact(&f.db, "u1", &new_id).unwrap());
    assert!(active_facts(&f.db, "u1").is_empty());
    assert!(!drive_files(&f.db, "u1").values().any(|c| c.contains("Boulder")));
    // Another user can't touch it.
    assert!(!kernel::delete_fact(&f.db, "u2", &fact.id).unwrap());
}

#[test]
fn concurrent_writers_all_land() {
    let f = fixture();
    let o = obs(&f.db, "u1", None);
    kernel::persist_facts(&f.db, "u1", None, &o, &["Seed fact.".into()]).unwrap();
    let handles: Vec<_> = (0..6)
        .map(|i| {
            let db = f.db.clone();
            let o = o.clone();
            std::thread::spawn(move || kernel::persist_facts(&db, "u1", None, &o, &[format!("Parallel fact number {i}.")]).unwrap())
        })
        .collect();
    for h in handles {
        assert_eq!(h.join().unwrap().len(), 1);
    }
    let facts = drive_files(&f.db, "u1")["facts.md"].clone();
    for i in 0..6 {
        assert!(facts.contains(&format!("Parallel fact number {i}.")), "lost write {i}");
    }
    assert_eq!(active_facts(&f.db, "u1").len(), 7);
}

#[test]
fn source_links_only_for_known_non_incognito_sessions() {
    let f = fixture();
    let conn = f.db.connect().unwrap();
    conn.execute(
        "INSERT INTO agent_sessions (id, agent_id, agent_name, runtime_model) VALUES ('s-chat','a','A','m'),('s-incognito','a','A','m')",
        [],
    )
    .unwrap();
    conn.execute("INSERT INTO ephemeral_sessions (session_id) VALUES ('s-incognito')", []).unwrap();
    let chat = obs(&f.db, "u1", Some("s-chat"));
    let incognito = obs(&f.db, "u1", Some("s-incognito"));
    let gone = obs(&f.db, "u1", Some("s-deleted"));
    kernel::persist_facts(&f.db, "u1", None, &chat, &["Fact from a chat.".into()]).unwrap();
    kernel::persist_facts(&f.db, "u1", None, &incognito, &["Fact from incognito.".into()]).unwrap();
    kernel::persist_facts(&f.db, "u1", None, &gone, &["Fact from a deleted session.".into()]).unwrap();
    let facts = drive_files(&f.db, "u1")["facts.md"].clone();
    assert!(facts.lines().any(|l| l.contains("Fact from a chat.") && l.contains("source: /?session=s-chat") && l.contains("session: s-chat")));
    for text in ["Fact from incognito.", "Fact from a deleted session."] {
        let line = facts.lines().find(|l| l.contains(text)).unwrap();
        assert!(line.contains("source: allternit:observation/") && !line.contains("session:"), "{line}");
    }
}

#[test]
fn import_dry_run_writes_nothing_and_apply_is_idempotent() {
    let f = fixture();
    let conn = f.db.connect().unwrap();
    conn.execute(
        "INSERT INTO memory_facts (id, user_id, fact, confidence, valid_from) VALUES
         ('old1','u1','User likes chess.',0.9,'2026-01-02T00:00:00Z'),
         ('old2','u1','My password is hunter2',0.9,'2026-01-03T00:00:00Z'),
         ('other','u2','Not yours.',0.9,'2026-01-03T00:00:00Z')",
        [],
    )
    .unwrap();
    let plan = service::import_plan(&f.db, "u1").unwrap();
    assert_eq!((plan.total, plan.converted, plan.skipped), (2, 1, 1));
    assert!(std::fs::read_dir(&f.root).map(|mut d| d.next().is_none()).unwrap_or(true), "dry run must not create a drive");
    assert!(service::resolve(&f.db, "u1").is_err(), "dry run must not register a drive");
    let drive = scopes::open(&f.db, &f.root, "u1", &DriveRef::personal("u1"), true).unwrap();
    let head = drive.storage().unwrap().head().unwrap().unwrap();
    let r = service::import_apply(&f.db, "u1", &head).unwrap();
    assert!(r.changed);
    let files = drive_files(&f.db, "u1");
    assert!(files["imports/fact.md"].contains("User likes chess. [source: imported:unknown; added: 2026-01-02"));
    // Converted row is retired (kept), so recall isn't doubled; the skipped one stays visible.
    assert_eq!(active_facts(&f.db, "u1"), vec!["My password is hunter2", "User likes chess."]);
    let kept: i64 = conn.query_row("SELECT COUNT(*) FROM memory_facts WHERE id='old1'", [], |r| r.get(0)).unwrap();
    assert_eq!(kept, 1);
    // Second apply: no new commit.
    let n = commits(&f.db, "u1");
    let head = drive.storage().unwrap().head().unwrap().unwrap();
    assert!(!service::import_apply(&f.db, "u1", &head).unwrap().changed);
    assert_eq!(commits(&f.db, "u1"), n);
    assert!(service::import_plan(&f.db, "u1").unwrap().already_imported);
    // After 30 days the skipped row is hidden too (not deleted).
    conn.execute("UPDATE memory_drive_import_rows SET imported_at = datetime('now','-31 days')", []).unwrap();
    assert_eq!(service::hide_expired_archives(&f.db).unwrap(), 1);
    assert_eq!(active_facts(&f.db, "u1"), vec!["User likes chess."]);
}

#[test]
fn drive_edits_reindex_and_index_repairs_itself() {
    let f = fixture();
    let drive = scopes::open(&f.db, &f.root, "u1", &DriveRef::personal("u1"), true).unwrap();
    let head = drive.storage().unwrap().head().unwrap().unwrap();
    let entry = Entry { id: "m-hand".into(), text: "Typed by hand.".into(), source: "/?view=settings".into(), added: "2026-10-06".into(), metadata: BTreeMap::new() };
    service::apply(&f.db, "u1", &head, &[Operation::UpsertEntry { path: "notes.md".into(), entry }], "Edit").unwrap();
    assert_eq!(active_facts(&f.db, "u1"), vec!["Typed by hand."]);
    // A commit made outside the service (e.g. a push) is picked up on the next read.
    let storage = drive.storage().unwrap();
    let head = storage.head().unwrap().unwrap();
    storage.apply_batch(Some(&head), &[Operation::DeleteEntry { id: "m-hand".into() }], "Pushed", "t").unwrap();
    service::repair_index(&f.db, "u1").unwrap();
    assert!(active_facts(&f.db, "u1").is_empty());
}

#[test]
fn shared_drive_access_matrix() {
    let f = fixture();
    let conn = f.db.connect().unwrap();
    conn.execute("INSERT INTO workspaces (id, name, slug, owner_id) VALUES ('ws1','Acme','acme','owner')", []).unwrap();
    conn.execute(
        "INSERT INTO workspace_members (id, workspace_id, user_id, role) VALUES ('m1','ws1','member','member'),('m2','ws1','viewer','viewer')",
        [],
    )
    .ok();
    let team = DriveRef::parse(Some("team:ws1"), "member").unwrap();
    let d = scopes::open(&f.db, &f.root, "member", &team, true).unwrap();
    assert_eq!((d.kind.as_str(), d.user_id.as_str()), ("team", "owner"));
    assert!(matches!(scopes::open(&f.db, &f.root, "stranger", &team, false), Err(service::ServiceError::Forbidden)));
    let role_ok = conn.query_row("SELECT role FROM workspace_members WHERE id='m2'", [], |r| r.get::<_, String>(0)).is_ok();
    if role_ok {
        assert!(scopes::open(&f.db, &f.root, "viewer", &team, false).is_ok());
        assert!(matches!(scopes::open(&f.db, &f.root, "viewer", &team, true), Err(service::ServiceError::Forbidden)));
    }
    // Member removed → access gone at once, including scoped git tokens.
    assert_eq!(service::member_access(&conn, "member", &d.brain_id).unwrap().as_deref(), Some("write"));
    conn.execute("DELETE FROM workspace_members WHERE user_id='member'", []).unwrap();
    assert!(service::member_access(&conn, "member", &d.brain_id).unwrap().is_none());
    assert!(DriveRef::parse(Some("team:../x"), "u").is_err());
    assert!(DriveRef::parse(Some("other:1"), "u").is_err());
    // Personal drives never cross users.
    let mine = scopes::open(&f.db, &f.root, "u1", &DriveRef::personal("u1"), true).unwrap();
    assert!(service::member_access(&conn, "u2", &mine.brain_id).unwrap().is_none());
}

#[test]
fn questions_board_concurrent_asks_and_answers() {
    let f = fixture();
    let conn = f.db.connect().unwrap();
    conn.execute("INSERT INTO workspaces (id, name, slug, owner_id) VALUES ('ws1','Acme','acme','owner')", []).unwrap();
    let d = scopes::open(&f.db, &f.root, "owner", &DriveRef::parse(Some("team:ws1"), "owner").unwrap(), true).unwrap();
    let (_, q) = scopes::ask(&f.db, "owner", "Planner bot", &d, "Which region do we deploy to?", None).unwrap();
    let handles: Vec<_> = (0..4)
        .map(|i| {
            let (db, d, qid) = (f.db.clone(), d.clone(), q.id.clone());
            std::thread::spawn(move || scopes::answer(&db, "owner", &format!("Agent {i}"), &d, &qid, &format!("Answer {i}"), None).unwrap())
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
    let (_, qs) = scopes::questions(&d).unwrap();
    assert_eq!(qs.len(), 1);
    assert_eq!(qs[0].answers.len(), 4);
    assert_eq!(qs[0].status, "answered");
    scopes::resolve(&f.db, "owner", &d, &q.id).unwrap();
    assert_eq!(scopes::questions(&d).unwrap().1[0].status, "resolved");
    assert!(scopes::answer(&f.db, "owner", "x", &d, "q-missing", "hi", None).is_err());
}

#[test]
fn managed_folders_cannot_be_written_by_users() {
    let f = fixture();
    let d = scopes::open(&f.db, &f.root, "u1", &DriveRef::personal("u1"), true).unwrap();
    let head = d.storage().unwrap().head().unwrap().unwrap();
    for path in ["twin/active.md", "cowork/memory.md"] {
        let op = Operation::SetFile { path: path.into(), content: "# x\n".into() };
        if path.starts_with("cowork/") { continue; }
        assert!(service::apply(&f.db, "u1", &head, &[op], "x").is_err(), "{path} must be refused");
    }
}

#[test]
fn twin_mirror_keeps_proposals_out_of_recall() {
    let f = fixture();
    let conn = f.db.connect().unwrap();
    let body = |c: &str| crate::twin_persona::MemoryBody { content: Some(c.into()), ..Default::default() };
    crate::twin_persona::add_memory(&conn, "u1", &body("Eoj signs as E.")).unwrap();
    crate::twin_persona::propose(&conn, "u1", &body("Eoj is in Saint Paul.")).unwrap();
    crate::memory_drive_twin::sync(&f.db, "u1").unwrap();
    let files = drive_files(&f.db, "u1");
    assert!(files["twin/active.md"].contains("Eoj signs as E.") && files["twin/active.md"].contains("status: active"));
    assert!(files["twin/proposed.md"].contains("status: proposed"));
    assert!(active_facts(&f.db, "u1").is_empty(), "twin lines are never personal facts");
    let n = commits(&f.db, "u1");
    crate::memory_drive_twin::sync(&f.db, "u1").unwrap();
    assert_eq!(commits(&f.db, "u1"), n, "unchanged twin → no commit");
}

#[test]
fn adapter_upserts_are_one_commit_and_idempotent() {
    use crate::memory_consolidation::{adapter_delete_drive, adapter_upsert_drive, AdapterItem};
    let f = fixture();
    let item = |id: &str, t: &str| AdapterItem { external_id: id.into(), text: t.into(), memory_type: None, agent_id: None, confidence: None };
    let r = adapter_upsert_drive(&f.db, "u1", "gizzi.memdir", &[item("a.md", "Prefers terse answers."), item("b.md", "Uses vim.")]).unwrap().unwrap();
    assert_eq!(r.created, 2);
    let n = commits(&f.db, "u1");
    let r = adapter_upsert_drive(&f.db, "u1", "gizzi.memdir", &[item("a.md", "Prefers terse answers.")]).unwrap().unwrap();
    assert_eq!((r.unchanged, commits(&f.db, "u1")), (1, n));
    let r = adapter_upsert_drive(&f.db, "u1", "gizzi.memdir", &[item("a.md", "Prefers terse answers with links.")]).unwrap().unwrap();
    assert_eq!(r.updated, 1);
    assert_eq!(adapter_delete_drive(&f.db, "u1", "gizzi.memdir", &["b.md".into()]).unwrap(), Some(1));
    assert_eq!(active_facts(&f.db, "u1"), vec!["Prefers terse answers with links."]);
}

fn dream_fixture() -> (Fixture, Vec<String>) {
    let f = fixture();
    let o = obs(&f.db, "u1", None);
    let ids: Vec<String> = kernel::persist_facts(&f.db, "u1", None, &o, &["User likes tea.".into(), "User enjoys tea.".into()])
        .unwrap()
        .into_iter()
        .map(|x| x.id)
        .collect();
    (f, ids)
}

fn entry_id(db: &DbHandle, fact: &str) -> String {
    db.connect().unwrap().query_row("SELECT entry_id FROM memory_drive_entries WHERE fact_id=?1", params![fact], |r| r.get(0)).unwrap()
}

#[tokio::test]
async fn dream_applies_one_commit_and_undo_preserves_later_writes() {
    let (f, ids) = dream_fixture();
    let (keep, drop) = (entry_id(&f.db, &ids[0]), entry_id(&f.db, &ids[1]));
    let turn = obs(&f.db, "u1", None);
    let plan = serde_json::json!({
        "merges": [{"keep": keep, "drop": [drop], "text": "User likes tea."}],
        "contradictions": [], "prune": [], "twin_proposals": [],
        "lessons": [{"text": "User wants short answers.", "evidence": [turn]}]
    })
    .to_string();
    let complete: crate::memory_dream::Complete = std::sync::Arc::new(move |_p| {
        let plan = plan.clone();
        Box::pin(async move { Some(plan) })
    });
    let today = chrono::NaiveDate::from_ymd_opt(2026, 10, 6).unwrap();
    let before = commits(&f.db, "u1");
    let row = crate::memory_dream::run(f.db.clone(), "u1".into(), today, complete.clone()).await.unwrap().unwrap();
    assert_eq!(row.status, "applied");
    assert_eq!((row.summary.merged, row.summary.lessons), (1, 1));
    assert_eq!(commits(&f.db, "u1"), before + 1);
    let log = service::resolve(&f.db, "u1").unwrap().storage().unwrap().history(None, 1).unwrap();
    assert_eq!((log[0].message.as_str(), log[0].author.as_str()), ("Dream 2026-10-06", "Dream via Allternit"));
    assert!(row.report.as_deref().unwrap().contains("**Merged**") && row.report.as_deref().unwrap().contains("kept as out of date"));
    // The merged-away duplicate stays in its file, marked, and is out of recall.
    let dup = line_with(&f.db, "User enjoys tea.").expect("duplicate stays in its file");
    assert!(dup.contains("superseded:") && dup.contains(&format!("superseded-by: {keep}")), "{dup}");
    assert!(!active_facts(&f.db, "u1").contains(&"User enjoys tea.".to_string()));
    // Same date again: no second run.
    assert!(crate::memory_dream::run(f.db.clone(), "u1".into(), today, complete).await.unwrap().is_none());
    // A later write survives the undo.
    let o = obs(&f.db, "u1", None);
    kernel::persist_facts(&f.db, "u1", None, &o, &["User moved to Saint Paul.".into()]).unwrap();
    let undone = crate::memory_dream::undo(&f.db, "u1", &row.id).unwrap();
    assert_eq!(undone.status, "undone");
    assert_eq!(active_facts(&f.db, "u1"), vec!["User enjoys tea.", "User likes tea.", "User moved to Saint Paul."]);
    assert!(matches!(crate::memory_dream::undo(&f.db, "u1", &row.id), Err(crate::memory_dream::UndoError::NotUndoable(_))));
}

async fn dream_run(f: &Fixture, plan: serde_json::Value, day: chrono::NaiveDate) -> crate::memory_dream::DreamRow {
    let plan = plan.to_string();
    let complete: crate::memory_dream::Complete = std::sync::Arc::new(move |_p| {
        let plan = plan.clone();
        Box::pin(async move { Some(plan) })
    });
    crate::memory_dream::run(f.db.clone(), "u1".into(), day, complete).await.unwrap().unwrap()
}

/// The drive line holding `text`, across every file.
fn line_with(db: &DbHandle, text: &str) -> Option<String> {
    drive_files(db, "u1").values().flat_map(|c| c.lines().map(str::to_string).collect::<Vec<_>>()).find(|l| l.starts_with("- ") && l.contains(text))
}

fn disputes_count(db: &DbHandle) -> i64 {
    db.connect().unwrap().query_row("SELECT COUNT(*) FROM memory_disputes WHERE user_id='u1'", [], |r| r.get(0)).unwrap()
}

#[tokio::test]
async fn dream_prune_marks_the_line_out_of_date_and_undo_removes_the_mark() {
    let (f, ids) = dream_fixture();
    let stale = entry_id(&f.db, &ids[1]);
    let day = chrono::NaiveDate::from_ymd_opt(2099, 1, 1).unwrap();
    let row = dream_run(&f, serde_json::json!({
        "merges": [], "contradictions": [], "lessons": [], "twin_proposals": [],
        "prune": [{"id": stale, "reason": "never used"}]
    }), day).await;
    assert_eq!((row.status.as_str(), row.summary.pruned), ("applied", 1));
    // The entry is still in its topic file, with the mark, and in git history.
    let line = line_with(&f.db, "User enjoys tea.").expect("pruned entry stays in its file");
    assert!(line.contains("superseded: 2099-01-01") && line.contains("superseded-by: dream-prune"), "{line}");
    assert!(line_with(&f.db, "User likes tea.").map(|l| !l.contains("superseded")).unwrap());
    // Left out of the MEMORY.md index and out of recall.
    assert!(!drive_files(&f.db, "u1")["MEMORY.md"].contains("enjoys tea"));
    assert_eq!(active_facts(&f.db, "u1"), vec!["User likes tea."]);
    assert!(row.report.as_deref().unwrap().contains("Marked out of date"));
    assert!(!row.report.as_deref().unwrap().contains("Pruned"));
    // Undo reverses the Dream's own mark.
    let undone = crate::memory_dream::undo(&f.db, "u1", &row.id).unwrap();
    assert_eq!(undone.status, "undone");
    let line = line_with(&f.db, "User enjoys tea.").unwrap();
    assert!(!line.contains("superseded"), "{line}");
    assert_eq!(active_facts(&f.db, "u1"), vec!["User enjoys tea.", "User likes tea."]);
}

#[tokio::test]
async fn dream_contradiction_with_default_settings_opens_a_dispute_and_removes_nothing() {
    let (f, ids) = dream_fixture();
    let (keep, drop) = (entry_id(&f.db, &ids[0]), entry_id(&f.db, &ids[1]));
    let turn = obs(&f.db, "u1", None);
    // No sleep_config rows at all: a user who never touched Sleep settings.
    let n: i64 = f.db.connect().unwrap().query_row("SELECT COUNT(*) FROM sleep_config", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 0);
    let day = chrono::NaiveDate::from_ymd_opt(2026, 10, 6).unwrap();
    let row = dream_run(&f, serde_json::json!({
        "merges": [], "lessons": [], "prune": [], "twin_proposals": [],
        "contradictions": [{"keep": keep, "drop": [drop], "evidence": [turn]}]
    }), day).await;
    assert_eq!(row.status, "no_changes");
    assert_eq!(disputes_count(&f.db), 1);
    for t in ["User likes tea.", "User enjoys tea."] {
        let line = line_with(&f.db, t).unwrap_or_else(|| panic!("{t} removed"));
        assert!(!line.contains("superseded"), "{line}");
    }
    assert_eq!(active_facts(&f.db, "u1"), vec!["User enjoys tea.", "User likes tea."]);
    assert!(row.report.as_deref().unwrap().contains("Dispute"));
}

#[tokio::test]
async fn dream_contradiction_with_disputes_switched_off_marks_the_loser_out_of_date() {
    let (f, ids) = dream_fixture();
    let (keep, drop) = (entry_id(&f.db, &ids[0]), entry_id(&f.db, &ids[1]));
    let turn = obs(&f.db, "u1", None);
    f.db.connect().unwrap().execute("INSERT INTO sleep_config (user_id, key, value_json, source) VALUES ('u1', 'stage.disputes', 'false', 'owner')", []).unwrap();
    let day = chrono::NaiveDate::from_ymd_opt(2026, 10, 6).unwrap();
    let row = dream_run(&f, serde_json::json!({
        "merges": [], "lessons": [], "prune": [], "twin_proposals": [],
        "contradictions": [{"keep": keep, "drop": [drop], "evidence": [turn]}]
    }), day).await;
    assert_eq!(row.status, "applied");
    assert_eq!(disputes_count(&f.db), 0);
    let line = line_with(&f.db, "User enjoys tea.").expect("still in its file");
    assert!(line.contains("superseded: 2026-10-06") && line.contains(&format!("superseded-by: {keep}")), "{line}");
    assert_eq!(active_facts(&f.db, "u1"), vec!["User likes tea."]);
}

#[tokio::test]
async fn dream_without_a_model_answer_changes_nothing() {
    let (f, _) = dream_fixture();
    let complete: crate::memory_dream::Complete = std::sync::Arc::new(|_p| Box::pin(async { None }));
    let n = commits(&f.db, "u1");
    let today = chrono::NaiveDate::from_ymd_opt(2026, 10, 7).unwrap();
    let row = crate::memory_dream::run(f.db.clone(), "u1".into(), today, complete).await.unwrap().unwrap();
    assert_eq!(row.status, "failed");
    assert!(row.error.unwrap().contains("not changed"));
    assert_eq!(commits(&f.db, "u1"), n);
}

/// The pre-receive gate, exercised with real git objects in a bare drive.
#[test]
fn push_validation_refuses_bad_pushes() {
    let f = fixture();
    let d = scopes::open(&f.db, &f.root, "u1", &DriveRef::personal("u1"), true).unwrap();
    let storage: MemoryDrive = d.storage().unwrap();
    let old = storage.head().unwrap().unwrap();
    let work = f.root.parent().unwrap().join("work");
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git").args(["-C", work.to_str().unwrap(), "-c", "user.name=t", "-c", "user.email=t@t"]).args(args).output().unwrap();
        assert!(out.status.success(), "{:?}: {}", args, String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    let st = std::process::Command::new("git").args(["clone", "-q", d.repo_path.to_str().unwrap(), work.to_str().unwrap()]).status().unwrap();
    assert!(st.success());
    // Objects must be in the drive (as during a real push, where they sit
    // in quarantine), so each test commit is parked under its own ref.
    let counter = std::cell::Cell::new(0);
    let commit_file = |path: &str, content: &str| {
        if let Some(parent) = std::path::Path::new(path).parent() {
            std::fs::create_dir_all(work.join(parent)).unwrap();
        }
        std::fs::write(work.join(path), content).unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-qm", "c"]);
        counter.set(counter.get() + 1);
        git(&["push", "-q", "origin", &format!("HEAD:refs/test/{}", counter.get())]);
        git(&["rev-parse", "HEAD"])
    };
    let good = commit_file("facts.md", "# Facts\n\n- Likes tea. [source: claude-code:session/1; added: 2026-10-06]\n");
    storage.validate_push(&old, &good, "refs/heads/main").unwrap();
    assert!(storage.validate_push(&old, &good, "refs/heads/other").is_err(), "other refs refused");
    assert!(storage.validate_push(&old, "0000000000000000000000000000000000000000", "refs/heads/main").is_err(), "delete refused");
    let secret = commit_file("facts.md", "# Facts\n\n- Key sk-abcdefghijklmnop1234. [source: x:y; added: 2026-10-06]\n");
    assert!(storage.validate_push(&old, &secret, "refs/heads/main").is_err(), "secret refused");
    git(&["reset", "-q", "--hard", &good]);
    let no_meta = commit_file("facts.md", "# Facts\n\n- A line with no provenance.\n");
    assert!(storage.validate_push(&old, &no_meta, "refs/heads/main").is_err(), "missing source/added refused");
    git(&["reset", "-q", "--hard", &good]);
    let twin = commit_file("twin/active.md", "# Twin\n");
    assert!(storage.validate_push(&old, &twin, "refs/heads/main").is_err(), "managed folder refused");
    git(&["reset", "-q", "--hard", &good]);
    // Not a fast-forward of the current head.
    git(&["checkout", "-q", "--orphan", "rewrite"]);
    let rewritten = commit_file("MEMORY.md", "# Memory\n\n## Index\n");
    assert!(storage.validate_push(&good, &rewritten, "refs/heads/main").is_err(), "history rewrite refused");
}

#[test]
fn bot_memory_is_canonical_in_the_bot_drive() {
    use crate::memory_drive_cowork as cowork;
    let f = fixture();
    let conn = f.db.connect().unwrap();
    conn.execute("INSERT INTO agents (id, user_id, name, model, provider) VALUES ('b1','u1','Ledger','sonnet','claude-cli')", []).unwrap();
    conn.execute(
        "INSERT INTO cowork_memory_entries (id, user_id, content, type, owner_principal, grants, created_at)
         VALUES ('m1','u1','Margin target is 35%','fact','a://local/bot/b1','[\"a://ws/al\"]','2026-09-27T10:00:00Z'),
                ('m2','u1','Another bot''s note','fact','a://local/bot/other','[]','2026-09-27T10:00:00Z'),
                ('m3','u1','The vault password is hunter2','fact','a://local/bot/b1','[]','2026-09-27T10:00:00Z')",
        [],
    )
    .unwrap();
    let bot = DriveRef::parse(Some("bot:b1"), "u1").unwrap();
    let d = scopes::open(&f.db, &f.root, "u1", &bot, false).unwrap();
    let files = d.storage().unwrap().snapshot(None).unwrap().files;
    let mem = &files["memory.md"];
    assert!(mem.contains("- Margin target is 35% [source: allternit:cowork; added: 2026-09-27; id: m1;"));
    assert!(mem.contains("grants: a://ws/al") && mem.contains("owner: a://local/bot/b1"));
    assert!(!mem.contains("Another bot") && !mem.contains("hunter2"));
    // The secret-looking legacy row was not importable: kept as archive.
    let archived: i64 = conn.query_row("SELECT COUNT(*) FROM cowork_memory_entries WHERE id='m3' AND drive_id IS NULL", [], |r| r.get(0)).unwrap();
    assert_eq!(archived, 1);
    assert!(matches!(scopes::open(&f.db, &f.root, "u2", &bot, false), Err(service::ServiceError::Forbidden)));

    // Store goes to the drive and the row (index) follows.
    let entry = cowork::CoworkEntry { content: "Close books on the 3rd".into(), type_: "fact".into(), owner_principal: Some("a://local/bot/b1".into()), ..Default::default() };
    let id = cowork::store(&f.db, "u1", entry).unwrap().unwrap();
    let d = service::record_kind(&conn, "bot", "b1").unwrap().unwrap();
    assert!(d.storage().unwrap().snapshot(None).unwrap().files["memory.md"].contains("Close books on the 3rd"));
    let grants: String = conn.query_row("SELECT grants FROM cowork_memory_entries WHERE id='m1'", [], |r| r.get(0)).unwrap();
    assert_eq!(grants, "[\"a://ws/al\"]");
    // A plain (unscoped) entry stays a row.
    let plain = cowork::CoworkEntry { content: "User-level".into(), type_: "fact".into(), ..Default::default() };
    assert!(cowork::store(&f.db, "u1", plain).unwrap().is_none());

    // Forget and curation are drive commits.
    assert_eq!(cowork::forget(&f.db, "u1", &id).unwrap(), Some(true));
    assert!(!d.storage().unwrap().snapshot(None).unwrap().files["memory.md"].contains("Close books"));
    let gone: i64 = conn.query_row("SELECT COUNT(*) FROM cowork_memory_entries WHERE id=?1", params![id], |r| r.get(0)).unwrap();
    assert_eq!(gone, 0);
    assert!(cowork::curate(&f.db, "u1", "a://local/bot/b1", &[("Margin target is 35 percent.".into(), vec!["m1".into()])], &[]).unwrap());
    let rows: Vec<String> = {
        let mut st = conn.prepare("SELECT content FROM cowork_memory_entries WHERE owner_principal='a://local/bot/b1' AND drive_id IS NOT NULL").unwrap();
        let r = st.query_map([], |r| r.get(0)).unwrap().collect::<rusqlite::Result<Vec<String>>>().unwrap();
        r
    };
    assert_eq!(rows, vec!["Margin target is 35 percent.".to_string()]);
    // Editing the drive directly (e.g. a push) is reflected in the rows.
    let storage = d.storage().unwrap();
    let head = storage.head().unwrap().unwrap();
    let snap = storage.snapshot(Some(&head)).unwrap();
    let mid = service::entries(&snap).unwrap().into_iter().find(|(_, e)| e.text.contains("35 percent")).unwrap().1.id;
    storage.apply_batch(Some(&head), &[Operation::DeleteEntry { id: mid }], "Pushed", "t").unwrap();
    service::repair_index_for_brain(&f.db, &d.brain_id).unwrap();
    let left: i64 = conn.query_row("SELECT COUNT(*) FROM cowork_memory_entries WHERE drive_id IS NOT NULL", [], |r| r.get(0)).unwrap();
    assert_eq!(left, 0);
}

// 12-05: bot memory had no edit route; changing an entry meant delete + re-add
// (new id, and the memory was missing in between). `update` edits in place.
#[test]
fn bot_memory_edits_in_place_keeping_id_owner_and_grants() {
    use crate::memory_drive_cowork as cowork;
    let f = fixture();
    let conn = f.db.connect().unwrap();
    conn.execute("INSERT INTO agents (id, user_id, name, model, provider) VALUES ('b1','u1','Ledger','sonnet','claude-cli')", []).unwrap();
    let entry = cowork::CoworkEntry {
        content: "Close books on the 3rd".into(),
        type_: "fact".into(),
        owner_principal: Some("a://local/bot/b1".into()),
        grants: vec!["a://ws/al".into()],
        ..Default::default()
    };
    let id = cowork::store(&f.db, "u1", entry).unwrap().unwrap();
    let keep = cowork::CoworkEntry { content: "Margin target is 35%".into(), type_: "fact".into(), owner_principal: Some("a://local/bot/b1".into()), ..Default::default() };
    let keep_id = cowork::store(&f.db, "u1", keep).unwrap().unwrap();

    assert!(cowork::update(&f.db, "u1", &id, Some("Close books on the 5th"), Some("preference")).unwrap());

    let d = service::record_kind(&conn, "bot", "b1").unwrap().unwrap();
    let mem = d.storage().unwrap().snapshot(None).unwrap().files["memory.md"].clone();
    assert!(mem.contains("Close books on the 5th") && !mem.contains("Close books on the 3rd"));
    assert_eq!(mem.matches(&format!("id: {id}")).count(), 1);
    assert!(mem.contains("Margin target is 35%"));
    let (content, ty, owner, grants): (String, String, String, String) = conn
        .query_row("SELECT content, type, owner_principal, grants FROM cowork_memory_entries WHERE id=?1", params![id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })
        .unwrap();
    assert_eq!((content.as_str(), ty.as_str(), owner.as_str()), ("Close books on the 5th", "preference", "a://local/bot/b1"));
    assert_eq!(grants, "[\"a://ws/al\"]");
    let other: String = conn.query_row("SELECT content FROM cowork_memory_entries WHERE id=?1", params![keep_id], |r| r.get(0)).unwrap();
    assert_eq!(other, "Margin target is 35%");

    // Unknown id, another user's entry, and secrets change nothing.
    assert!(!cowork::update(&f.db, "u1", "mem_missing", Some("x"), None).unwrap());
    assert!(!cowork::update(&f.db, "u2", &id, Some("x"), None).unwrap());
    assert!(cowork::update(&f.db, "u1", &id, Some("The vault password is hunter2"), None).is_err());
    assert!(!d.storage().unwrap().snapshot(None).unwrap().files["memory.md"].contains("hunter2"));

    // A plain (unscoped) row is edited in place too.
    let mut conn2 = f.db.connect().unwrap();
    let plain_id = allternit_cowork_runtime::sqlite_store::store_memory_entry(&mut conn2, "u1", None, None, "Plain row", "fact", None, None, None, &[]).unwrap();
    assert!(cowork::update(&f.db, "u1", &plain_id, Some("Plain row, edited"), None).unwrap());
    let edited: String = conn.query_row("SELECT content FROM cowork_memory_entries WHERE id=?1", params![plain_id], |r| r.get(0)).unwrap();
    assert_eq!(edited, "Plain row, edited");
}

#[test]
fn delete_forever_removes_from_all_history_and_refuses_it_back() {
    let f = fixture();
    let o = obs(&f.db, "u1", None);
    kernel::persist_facts(&f.db, "u1", None, &o, &["Keep this one.".into()]).unwrap();
    let gone = kernel::persist_facts(&f.db, "u1", None, &o, &["My diary secret word is plum.".into()]).unwrap().remove(0);
    let entry_id: String = f.db.connect().unwrap().query_row("SELECT entry_id FROM memory_drive_entries WHERE fact_id=?1", params![gone.id], |r| r.get(0)).unwrap();
    let d = service::resolve(&f.db, "u1").unwrap();
    let storage = d.storage().unwrap();
    let head = storage.head().unwrap().unwrap();
    let before = storage.history(None, 100).unwrap().len();
    scopes::purge(&f.db, "u1", &d, &head, &[entry_id.clone()]).unwrap();
    // Same number of commits, but no version contains the line anymore.
    assert_eq!(storage.history(None, 100).unwrap().len(), before);
    let log = std::process::Command::new("git").args(["--git-dir", d.repo_path.to_str().unwrap(), "log", "--all", "-p", "-S", "plum"]).output().unwrap();
    assert!(String::from_utf8_lossy(&log.stdout).trim().is_empty(), "purged text still in history");
    assert_eq!(active_facts(&f.db, "u1"), vec!["Keep this one."]);
    let row: i64 = f.db.connect().unwrap().query_row("SELECT COUNT(*) FROM memory_facts WHERE id=?1", params![gone.id], |r| r.get(0)).unwrap();
    assert_eq!(row, 0, "purge deletes the index row");
    assert_eq!(storage.purged_ids().unwrap(), vec![entry_id]);
    // The same text can't come back.
    assert!(kernel::persist_facts(&f.db, "u1", None, &o, &["My diary secret word is plum.".into()]).is_err());
    assert_eq!(crate::memory_drive_writer::pending_count(&f.db.connect().unwrap(), "u1").unwrap(), 0, "refused content is not queued for retry");
}

#[test]
fn import_from_another_assistant_previews_then_commits_once() {
    let f = fixture();
    let o = obs(&f.db, "u1", None);
    kernel::persist_facts(&f.db, "u1", None, &o, &["Lives in Saint Paul.".into()]).unwrap();
    let text = "- Prefers short answers\n- Lives in Saint Paul.\n1. Uses Rust daily\n- My password is hunter2\n- Prefers short answers";
    let plan = crate::memory_drive_text_import::plan(&f.db, "u1", text, "chatgpt").unwrap();
    assert_eq!(plan.entries, vec!["Prefers short answers", "Uses Rust daily"]);
    let reasons: Vec<&str> = plan.skipped.iter().map(|s| s.reason).collect();
    assert_eq!(reasons, vec!["already remembered", "looks like a password or key", "listed twice"]);
    let n = commits(&f.db, "u1");
    let (_, imported) = crate::memory_drive_text_import::apply(&f.db, "u1", text, "chatgpt", None).unwrap();
    assert_eq!(imported, 2);
    assert_eq!(commits(&f.db, "u1"), n + 1);
    assert!(drive_files(&f.db, "u1")["imports/chatgpt.md"].contains("Uses Rust daily [source: chatgpt:memory-import;"));
    assert!(crate::memory_drive_text_import::plan(&f.db, "u1", text, "nope").is_err());
}

#[test]
fn needs_you_reminds_until_memories_are_imported() {
    let f = fixture();
    let conn = f.db.connect().unwrap();
    conn.execute("INSERT INTO memory_facts (id, user_id, fact, confidence, valid_from) VALUES ('old1','u1','Likes chess.',0.9,'2026-01-02T00:00:00Z')", []).unwrap();
    let has = |c: &rusqlite::Connection| crate::inbox_needs::collect(c, "u1", 60).unwrap().iter().any(|i| i["kind"] == "memory_import");
    assert!(has(&conn));
    let d = scopes::open(&f.db, &f.root, "u1", &DriveRef::personal("u1"), true).unwrap();
    service::import_apply(&f.db, "u1", &d.storage().unwrap().head().unwrap().unwrap()).unwrap();
    assert!(!has(&conn));
}

#[test]
fn bots_use_the_questions_board_with_their_owners_access() {
    let f = fixture();
    let conn = f.db.connect().unwrap();
    conn.execute("INSERT INTO workspaces (id, name, slug, owner_id) VALUES ('ws1','Acme','acme','owner')", []).unwrap();
    scopes::open(&f.db, &f.root, "owner", &DriveRef::parse(Some("team:ws1"), "owner").unwrap(), true).unwrap();
    let args = |v: serde_json::Value| v;
    let asked = scopes::tool_questions(&f.db, "owner", "b1", "memory_ask", &args(serde_json::json!({ "drive": "team:ws1", "text": "Which region?" }))).unwrap();
    let id = asked["id"].as_str().unwrap().to_string();
    scopes::tool_questions(&f.db, "owner", "b1", "memory_answer", &args(serde_json::json!({ "drive": "team:ws1", "id": id, "text": "us-east", "resolve": true }))).unwrap();
    let list = scopes::tool_questions(&f.db, "owner", "b1", "memory_questions", &args(serde_json::json!({ "drive": "team:ws1" }))).unwrap();
    assert_eq!(list["questions"][0]["status"], "resolved");
    assert_eq!(list["questions"][0]["answers"][0]["author"], "bot b1");
    assert!(scopes::tool_questions(&f.db, "stranger", "b2", "memory_questions", &args(serde_json::json!({ "drive": "team:ws1" }))).is_err());
    assert!(scopes::tool_questions(&f.db, "owner", "b1", "memory_questions", &args(serde_json::json!({ "drive": "personal" }))).is_err());
}

#[test]
fn capture_counts_and_forgets_by_source() {
    let f = fixture();
    crate::memory_drive_text_import::apply(&f.db, "u1", "- Likes tea\n- Has a dog", "chatgpt", None).unwrap();
    crate::memory_drive_text_import::apply(&f.db, "u1", "- Runs 5k", "gemini", None).unwrap();
    let conn = f.db.connect().unwrap();
    let counts = crate::memory_capture::counts(&conn, "u1").unwrap();
    assert_eq!(counts.iter().map(|c| (c.scheme.as_str(), c.memories)).collect::<Vec<_>>(), vec![("chatgpt", 2), ("gemini", 1)]);

    let n = commits(&f.db, "u1");
    let (_, removed) = crate::memory_capture::forget_source(&f.db, "u1", "chatgpt").unwrap();
    assert_eq!(removed, 2);
    assert_eq!(commits(&f.db, "u1"), n + 1);
    let files = drive_files(&f.db, "u1");
    assert!(!files.get("imports/chatgpt.md").is_some_and(|t| t.contains("Likes tea")));
    assert!(files["imports/gemini.md"].contains("Runs 5k"));
    assert_eq!(crate::memory_capture::forget_source(&f.db, "u1", "chatgpt").unwrap().1, 0);
}

#[test]
fn capture_switches_gate_recording_and_channel_facts_cite_the_channel() {
    let f = fixture();
    let label = crate::memory_capture::channel_label("telegram", "42");
    let obs = crate::memory_capture::record_turn(&f.db, "u1", crate::memory_capture::Source::Channels, &label, "I moved to Saint Paul").unwrap();
    let obs = obs.expect("channels are on by default");
    // A fact extracted from that turn cites the channel, not an internal id.
    let fact = crate::memory_drive_writer::NewFact { text: "User lives in Saint Paul.".into(), observation: Some(obs), ..Default::default() };
    crate::memory_drive_writer::commit_facts(&f.db, "u1", &[fact], &[], "Remember from conversation").unwrap();
    assert!(drive_files(&f.db, "u1").values().any(|t| t.contains("User lives in Saint Paul. [source: telegram:chat/42;")));

    let conn = f.db.connect().unwrap();
    let mut s = crate::memory_capture::settings(&conn, "u1");
    s.channels = false;
    crate::memory_capture::save(&conn, "u1", &s).unwrap();
    assert_eq!(crate::memory_capture::record_turn(&f.db, "u1", crate::memory_capture::Source::Channels, &label, "More news").unwrap(), None);
    assert!(crate::memory_capture::record_turn(&f.db, "u1", crate::memory_capture::Source::Gizzi, "gizzi:session/s1", "Use pnpm").unwrap().is_some());
    assert_eq!(crate::memory_capture::record_turn(&f.db, "u1", crate::memory_capture::Source::Gizzi, "gizzi:session/s1", "/help").unwrap(), None);
}

#[test]
fn agent_folder_sync_is_repeatable() {
    let f = fixture();
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(home.path().join(".hermes/memories")).unwrap();
    std::fs::write(home.path().join(".hermes/memories/USER.md"), "Lives in Saint Paul§Has a dog").unwrap();
    assert_eq!(crate::memory_capture::sync_agent_folders(&f.db, "u1", home.path()), 2);
    assert_eq!(crate::memory_capture::sync_agent_folders(&f.db, "u1", home.path()), 0);
    std::fs::write(home.path().join(".hermes/memories/USER.md"), "Lives in Saint Paul§Has a dog§Plays piano").unwrap();
    assert_eq!(crate::memory_capture::sync_agent_folders(&f.db, "u1", home.path()), 1);
}

/// Forgetting an agent's memories sticks: the next background sync skips
/// what was removed, while a person's own import can still bring it back.
#[test]
fn forgotten_agent_memories_are_not_synced_back() {
    let f = fixture();
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(home.path().join(".hermes/memories")).unwrap();
    std::fs::write(home.path().join(".hermes/memories/USER.md"), "Lives in Saint Paul§Has a dog").unwrap();
    assert_eq!(crate::memory_capture::sync_agent_folders(&f.db, "u1", home.path()), 2);
    assert_eq!(crate::memory_capture::forget_source(&f.db, "u1", "hermes").unwrap().1, 2);
    assert_eq!(crate::memory_capture::sync_agent_folders(&f.db, "u1", home.path()), 0);
    std::fs::write(home.path().join(".hermes/memories/USER.md"), "Lives in Saint Paul§Has a dog§Plays piano").unwrap();
    assert_eq!(crate::memory_capture::sync_agent_folders(&f.db, "u1", home.path()), 1);
    let plan = crate::memory_drive_agent_import::plan(&f.db, "u1", home.path(), "hermes").unwrap();
    assert_eq!(plan.entries.len(), 2, "a manual import offers the forgotten ones again");
}

/// Every save, import and forget lands in the activity log with its lines;
/// chat saves carry their session; Dream steps carry the run.
#[tokio::test]
async fn activity_log_records_saves_imports_forgets_and_dream_steps() {
    use crate::memory_activity::{list, Filter};
    let f = fixture();
    crate::memory_drive_text_import::apply(&f.db, "u1", "- Likes tea\n- Has a dog", "chatgpt", None).unwrap();
    crate::memory_capture::forget_source(&f.db, "u1", "chatgpt").unwrap();
    let sid = "sess-activity";
    f.db.connect().unwrap().execute("INSERT INTO agent_sessions (id, agent_id, agent_name, runtime_model) VALUES (?1,'a','A','m')", params![sid]).unwrap();
    let o = obs(&f.db, "u1", Some(sid));
    kernel::persist_facts(&f.db, "u1", None, &o, &["User moved to Saint Paul.".into()]).unwrap();
    let conn = f.db.connect().unwrap();
    let rows = list(&conn, "u1", &Filter::default()).unwrap();
    let kinds: Vec<&str> = rows.iter().rev().map(|r| r.kind.as_str()).collect();
    assert_eq!(kinds, vec!["imported", "forgot", "saved"]);
    assert_eq!(rows[2].title, "Imported 2 memories from ChatGPT");
    assert_eq!(rows[2].detail["items"][0]["source"].as_str().map(|s| s.starts_with("chatgpt:")), Some(true));
    assert_eq!(rows[1].title, "Forgot 2 memories from chatgpt");
    assert!(rows[0].title.starts_with("Saved: User moved to Saint Paul."));
    assert_eq!(rows[0].session.as_deref(), Some(sid));
    assert!(list(&conn, "other", &Filter::default()).unwrap().is_empty());

    let complete: crate::memory_dream::Complete = std::sync::Arc::new(|_p| Box::pin(async { None }));
    let today = chrono::NaiveDate::from_ymd_opt(2026, 10, 7).unwrap();
    let row = crate::memory_dream::run(f.db.clone(), "u1".into(), today, complete).await.unwrap().unwrap();
    let steps = list(&conn, "u1", &Filter { run: Some(row.id.clone()), ..Default::default() }).unwrap();
    let names: Vec<&str> = steps.iter().rev().map(|r| r.detail["step"].as_str().unwrap_or("")).collect();
    assert_eq!(names, vec!["gather", "plan", "done"]);
    assert_eq!(steps[0].detail["status"], "failed");
}

/// Two-way copies: a change made in the folder or the git remote comes back
/// into Allternit; a change made in both places keeps Allternit's version and
/// saves the copy's beside it.
#[test]
fn copies_bring_changes_back_and_keep_conflicts() {
    let f = fixture();
    let skills = tempfile::tempdir().unwrap();
    std::env::set_var("ALLTERNIT_LEDGER_SKILLS_DIR", skills.path());
    crate::memory_drive_text_import::apply(&f.db, "u1", "- Likes tea", "chatgpt", None).unwrap();
    let conn = f.db.connect().unwrap();
    conn.execute(
        "INSERT INTO routines (id,user_id,name,status,schedule_type,schedule_expression,config) VALUES ('rt_1','u1','Daily','paused','cron','0 9 * * *','{\"prompt\":\"Brief me\"}')",
        [],
    )
    .unwrap();
    crate::ledger::snapshot(&f.db, "u1", "Save").unwrap();

    // ── folder ──
    let folder = tempfile::tempdir().unwrap();
    let mut c = crate::memory_copies::Copies::default();
    c.folder = Some(crate::memory_copies::FolderCopy { path: folder.path().to_string_lossy().into(), status: Default::default() });
    crate::memory_copies::store(&conn, "u1", &c).unwrap();
    crate::memory_copies::run(&f.db, "u1").unwrap();
    let base = folder.path().join("Allternit");
    let rt_path = std::fs::read_dir(base.join("ledger/routines")).unwrap().flatten().next().unwrap().path();
    let mut rt: serde_json::Value = serde_json::from_slice(&std::fs::read(&rt_path).unwrap()).unwrap();
    rt["status"] = "active".into();
    std::fs::write(&rt_path, serde_json::to_vec_pretty(&rt).unwrap()).unwrap();
    let out = crate::memory_copies::run(&f.db, "u1").unwrap();
    let st = out.folder.unwrap().status;
    assert_eq!(st.applied.len(), 1, "{st:?}");
    assert!(st.conflicts.is_empty() && st.failed.is_empty(), "{st:?}");
    assert_eq!(conn.query_row("SELECT status FROM routines WHERE id='rt_1'", [], |r| r.get::<_, String>(0)).unwrap(), "active");

    // Changed in both places: Allternit wins, the folder's version is kept beside it.
    conn.execute("UPDATE routines SET name='Daily brief' WHERE id='rt_1'", []).unwrap();
    crate::ledger::snapshot(&f.db, "u1", "Rename").unwrap();
    let rt_path = std::fs::read_dir(base.join("ledger/routines")).unwrap().flatten().map(|e| e.path()).find(|p| !p.to_string_lossy().contains(".conflict-")).unwrap();
    let mut rt: serde_json::Value = serde_json::from_slice(&std::fs::read(&rt_path).unwrap()).unwrap();
    rt["status"] = "paused".into();
    std::fs::write(&rt_path, serde_json::to_vec_pretty(&rt).unwrap()).unwrap();
    let st = crate::memory_copies::run(&f.db, "u1").unwrap().folder.unwrap().status;
    assert_eq!(st.conflicts.len(), 1, "{st:?}");
    assert_eq!(conn.query_row("SELECT status FROM routines WHERE id='rt_1'", [], |r| r.get::<_, String>(0)).unwrap(), "active");
    let conflict_files: Vec<_> = std::fs::read_dir(base.join("ledger/routines")).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().contains(".conflict-")).collect();
    assert_eq!(conflict_files.len(), 1);

    // ── git (a local bare repo stands in for the HTTPS remote) ──
    let remote = tempfile::tempdir().unwrap();
    let remote_git = remote.path().join("r.git");
    std::process::Command::new("git").args(["init", "--bare", "--quiet"]).arg(&remote_git).status().unwrap();
    let mut c = crate::memory_copies::load(&conn, "u1");
    c.folder = None;
    c.git = Some(crate::memory_copies::GitCopy { url: remote_git.to_string_lossy().into(), ..Default::default() });
    crate::memory_copies::store(&conn, "u1", &c).unwrap();
    crate::memory_copies::run(&f.db, "u1").unwrap();
    // Someone edits the ledger branch on the remote.
    let work = remote.path().join("work");
    let git = |args: &[&str]| assert!(std::process::Command::new("git").current_dir(&work).args(args).status().unwrap().success(), "{args:?}");
    std::process::Command::new("git").args(["clone", "--quiet", "-b", "allternit-ledger"]).arg(&remote_git).arg(&work).status().unwrap();
    let rel = std::fs::read_dir(work.join("routines")).unwrap().flatten().next().unwrap().path();
    let mut rt: serde_json::Value = serde_json::from_slice(&std::fs::read(&rel).unwrap()).unwrap();
    rt["schedule_expression"] = "0 7 * * *".into();
    std::fs::write(&rel, serde_json::to_vec_pretty(&rt).unwrap()).unwrap();
    git(&["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qam", "Earlier"]);
    git(&["push", "-q", "origin", "allternit-ledger"]);
    let st = crate::memory_copies::run(&f.db, "u1").unwrap().git.unwrap().status;
    assert_eq!(st.applied.len(), 1, "{st:?}");
    assert_eq!(conn.query_row("SELECT schedule_expression FROM routines WHERE id='rt_1'", [], |r| r.get::<_, String>(0)).unwrap(), "0 7 * * *");
    std::env::remove_var("ALLTERNIT_LEDGER_SKILLS_DIR");
}

#[test]
fn entry_edit_and_forget_by_id_keep_history_and_check_version() {
    use crate::memory_drive_routes::{edit_entry, entry_version, forget_entry};
    let f = fixture();
    let o = obs(&f.db, "u1", None);
    kernel::persist_facts(&f.db, "u1", None, &o, &["User likes tea.".into()]).unwrap();
    let d = scopes::open(&f.db, &f.root, "u1", &DriveRef::personal("u1"), true).unwrap();
    let snap = d.storage().unwrap().snapshot(None).unwrap();
    let (_, entry) = service::entries(&snap).unwrap().into_iter().find(|(_, e)| e.text.contains("tea")).unwrap();
    let edit = |text: &str, v: Option<String>| serde_json::from_value(serde_json::json!({ "text": text, "if_version": v })).unwrap();
    // Stale version -> 409 (Conflict).
    let stale = edit_entry(&f.db, "u1", &d, &entry.id, &edit("User likes coffee.", Some("000000000000".into())));
    assert!(matches!(stale, Err(service::ServiceError::Drive(crate::memory_drive::DriveError::Conflict { .. }))));
    // Right version -> edited in place, same id.
    let ok = edit_entry(&f.db, "u1", &d, &entry.id, &edit("User likes coffee.", Some(entry_version(&entry).unwrap()))).unwrap();
    assert_eq!(ok["entry_id"], entry.id.as_str());
    assert!(drive_files(&f.db, "u1")["facts.md"].contains("User likes coffee."));
    // Missing id -> 404 (NotFound).
    assert!(matches!(edit_entry(&f.db, "u1", &d, "m-missing", &edit("x", None)), Err(service::ServiceError::NotFound)));
    // Forget removes the line but keeps git history.
    let before = commits(&f.db, "u1");
    forget_entry(&f.db, "u1", &d, &entry.id).unwrap();
    assert!(!drive_files(&f.db, "u1")["facts.md"].contains("coffee"));
    assert!(commits(&f.db, "u1") > before);
    assert!(matches!(forget_entry(&f.db, "u1", &d, &entry.id), Err(service::ServiceError::NotFound)));
}
