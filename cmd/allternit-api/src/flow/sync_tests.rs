//! The account and this computer, on the real store and engine. Only the account's server is a
//! stand-in: it keeps versions and signs answers as cloud-api does.

use super::effects_tests::{times, Asked};
use super::routes_tests::{bench, started, Bench};
use super::store;
use super::sync::{shown_hash, Copier, Me};
use crate::account_sync::AccountCloud;
use crate::db::DbHandle;
use async_trait::async_trait;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use chrono::{Duration, Utc};
use ed25519_dalek::{Signer, SigningKey};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

const HERE: &str = "rt_here";

#[derive(Default)]
struct Kept {
    down: bool,
    /// Do what is asked, but let the answer get lost.
    mute: bool,
    /// `None`: deleted.
    tasks: BTreeMap<String, Option<Value>>,
    tokens: Vec<String>,
    results: Vec<(String, Value)>,
    runs: Vec<Value>,
    approvals: Vec<Value>,
    /// Saves of another computer's task that were refused.
    refused: usize,
}

#[derive(Default)]
struct Account(Mutex<Kept>);

fn key(seed: u8) -> SigningKey {
    SigningKey::from_bytes(&[seed; 32])
}

fn kid(key: &SigningKey) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(key.verifying_key().as_bytes()))
}

impl Account {
    fn kept(&self) -> MutexGuard<'_, Kept> {
        self.0.lock().unwrap()
    }

    /// Someone saves the task on another device.
    fn edit(&self, id: &str, name: &str) {
        let mut kept = self.kept();
        let task = kept.tasks.get_mut(id).unwrap().as_mut().unwrap();
        task["name"] = json!(name);
        task["version"] = json!(task["version"].as_i64().unwrap() + 1);
    }

    fn name(&self, id: &str) -> Value {
        self.kept().tasks[id].as_ref().unwrap()["name"].clone()
    }

    fn answer(&self, method: &str, path: &str, sent: Value) -> (u16, Value) {
        let mut kept = self.kept();
        if path == "/api/v1/auth/dp-jwks" {
            let key = key(1);
            let x = URL_SAFE_NO_PAD.encode(key.verifying_key().as_bytes());
            let one = json!({ "kty": "OKP", "crv": "Ed25519", "kid": kid(&key), "x": x });
            return (200, json!({ "keys": [one] }));
        }
        let rest = path.strip_prefix("/api/v1/account-automations").unwrap();
        let (rest, query) = rest.split_once('?').unwrap_or((rest, ""));
        let parts: Vec<&str> = rest.split('/').skip(1).collect();
        let none = (404, json!({ "error": { "code": "not_found" } }));
        let stale = |now: &Value| {
            let error = json!({ "code": "stale_version", "details": { "current": now } });
            (409, json!({ "error": error }))
        };
        let elsewhere = |task: &Value| !task["runsOn"].is_null() && task["runsOn"] != HERE;
        let needs_person = (403, json!({ "error": { "code": "needs_person" } }));
        match (method, parts.as_slice()) {
            ("GET", ["decisions"]) => {
                let all: Vec<Value> = kept.tokens.iter().map(|t| json!({ "token": t })).collect();
                (200, json!({ "decisions": all }))
            }
            ("POST", ["decisions", jti, "result"]) => {
                kept.results.push((jti.to_string(), sent["result"].clone()));
                (204, Value::Null)
            }
            ("POST", ["runs", "report"]) => {
                let sent = sent["runs"].as_array().unwrap().clone();
                kept.runs.extend(sent);
                (204, Value::Null)
            }
            ("POST", ["approvals", "report"]) => {
                let sent = sent["approvals"].as_array().unwrap().clone();
                kept.approvals.extend(sent);
                (204, Value::Null)
            }
            ("GET", []) => {
                let all: Vec<Value> = kept
                    .tasks
                    .values()
                    .flatten()
                    .map(|t| json!({ "definition": t, "updatedAt": store::stamp(Utc::now()) }))
                    .collect();
                (200, json!({ "automations": all }))
            }
            ("POST", []) => {
                let task = sent["definition"].clone();
                let id = task["id"].as_str().unwrap().to_string();
                if elsewhere(&task) {
                    kept.refused += 1;
                    return needs_person;
                }
                match kept.tasks.get(&id) {
                    Some(None) => none,
                    Some(Some(there)) => (200, json!({ "definition": there })),
                    None => {
                        kept.tasks.insert(id, Some(task.clone()));
                        (201, json!({ "definition": task }))
                    }
                }
            }
            (_, [id]) => {
                let Some(Some(there)) = kept.tasks.get(*id).cloned() else {
                    return none;
                };
                match method {
                    "PUT" if elsewhere(&there) || elsewhere(&sent["definition"]) => {
                        kept.refused += 1;
                        needs_person
                    }
                    "PUT" if sent["definition"]["version"] != there["version"] => stale(&there),
                    "PUT" => {
                        let mut task = sent["definition"].clone();
                        task["version"] = json!(there["version"].as_i64().unwrap() + 1);
                        kept.tasks.insert(id.to_string(), Some(task.clone()));
                        (200, json!({ "definition": task }))
                    }
                    "DELETE" if query != format!("version={}", there["version"]) => stale(&there),
                    "DELETE" => {
                        kept.tasks.insert(id.to_string(), None);
                        (204, Value::Null)
                    }
                    _ => (200, json!({ "definition": there })),
                }
            }
            _ => panic!("{method} {path}"),
        }
    }
}

#[async_trait]
impl AccountCloud for Account {
    async fn send(
        &self,
        method: &str,
        path: &str,
        body: Vec<u8>,
    ) -> Result<(u16, Vec<u8>), String> {
        if self.kept().down {
            return Err("no network".into());
        }
        let sent = serde_json::from_slice(&body).unwrap_or(Value::Null);
        let (status, answer) = self.answer(method, path, sent);
        if self.kept().mute {
            return Err("the connection was cut".into());
        }
        let bytes = match answer {
            Value::Null => Vec::new(),
            answer => answer.to_string().into_bytes(),
        };
        Ok((status, bytes))
    }
}

struct Pair {
    b: Bench,
    account: Arc<Account>,
    copier: Copier,
    me: Me,
}

async fn pair() -> Pair {
    let account = Arc::new(Account::default());
    Pair {
        b: bench().await,
        copier: Copier::new(account.clone()),
        account,
        me: Me {
            owner: "me".into(),
            computer: HERE.into(),
        },
    }
}

impl Pair {
    fn db(&self) -> &DbHandle {
        &self.b.state.db
    }

    async fn pass(&self) -> Result<(), String> {
        self.copier.everything(&self.b.engine, &self.me).await
    }

    async fn synced(&self) {
        self.pass().await.unwrap();
    }

    fn rename(&self, id: &str, name: &str) {
        let mut task = store::get(self.db(), "me", id).unwrap().definition;
        task["name"] = json!(name);
        store::update(self.db(), "me", id, &task).unwrap();
    }

    fn here(&self, id: &str) -> store::Stored {
        store::get(self.db(), "me", id).unwrap()
    }

    fn names(&self) -> Vec<(String, bool)> {
        let mut all: Vec<_> = store::list(self.db(), "me")
            .unwrap()
            .iter()
            .map(|t| (t.definition["name"].as_str().unwrap().into(), t.enabled))
            .collect();
        all.sort();
        all
    }

    fn notices(&self, id: &str) -> Vec<String> {
        let conn = self.db().connect().unwrap();
        let mut query = conn
            .prepare(
                "SELECT kind FROM attention_items WHERE source_id = ?1 AND resolved_at IS NULL",
            )
            .unwrap();
        let rows = query.query_map([id], |r| r.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    }
}

fn waits(name: &str) -> Value {
    json!({
        "format": 1, "name": name, "enabled": true, "runsOn": HERE, "brain": null,
        "start": { "kind": "ask" }, "inputs": [],
        "limits": { "maxRunsPerDay": 20, "maxStepsPerRun": 100 },
        "steps": [{ "id": "wait", "kind": "wait", "title": "Wait", "after": [], "forSeconds": 3600 }]
    })
}

// ─── Copies ────────────────────────────────────────────────────────────────

#[tokio::test]
async fn an_account_edit_wins_and_the_edit_here_is_kept_turned_off() {
    let p = pair().await;
    let id = p.b.save(waits("Orders")).await;
    p.synced().await;
    assert_eq!(p.account.name(&id), "Orders");

    p.account.edit(&id, "Orders, phone");
    p.synced().await;
    assert_eq!(p.here(&id).definition["name"], "Orders, phone");
    assert!(p.notices(&id).is_empty());

    p.account.edit(&id, "Orders, phone again");
    p.rename(&id, "Orders, desk");
    let old = p.here(&id).version;
    p.synced().await;
    let kept = [
        ("Orders, desk (your edit)".to_string(), false),
        ("Orders, phone again".to_string(), true),
    ];
    assert_eq!(p.names(), kept);
    assert_eq!(p.notices(&id), ["automation_two_edits"]);
    // A screen that still shows the edit from here can't save over the other one unseen.
    assert!(p.here(&id).version > old);
    // Both sides end up the same, and a further pass changes nothing.
    p.synced().await;
    let there = p.account.kept().tasks.clone();
    assert_eq!(there.len(), 2);
    assert_eq!(there[&id].as_ref().unwrap(), &p.here(&id).definition);
    p.synced().await;
    assert_eq!(p.account.kept().tasks, there);
}

#[tokio::test]
async fn an_edit_made_offline_or_whose_answer_got_lost_arrives_once() {
    let p = pair().await;
    p.account.kept().down = true;
    let id = p.b.save(waits("Orders")).await;
    p.rename(&id, "Orders 2");
    assert!(p.pass().await.is_err());
    p.account.kept().down = false;
    p.synced().await;
    assert_eq!(p.account.name(&id), "Orders 2");

    // The account took it, and this computer was restarted without hearing so.
    p.rename(&id, "Orders 3");
    p.account.kept().mute = true;
    assert!(p.copier.send(&p.b.engine, &p.me).await.is_err());
    p.account.kept().mute = false;
    assert_eq!(p.account.name(&id), "Orders 3");
    p.rename(&id, "Orders 4");
    p.synced().await;
    assert_eq!(p.account.name(&id), "Orders 4");
    assert_eq!(p.names(), [("Orders 4".to_string(), true)]);
    assert!(p.notices(&id).is_empty());
}

#[tokio::test]
async fn an_edit_of_another_computers_task_stays_here_and_holds_nothing_up() {
    let p = pair().await;
    let id = "atm_elsewhere01";
    let mut task = waits("Orders");
    (task["id"], task["version"], task["runsOn"]) = (json!(id), json!(1), json!("rt_other"));
    task["migratedFrom"] = Value::Null;
    p.account.kept().tasks.insert(id.into(), Some(task));
    p.synced().await;
    p.rename(id, "Orders, desk");
    let mine = p.b.save(waits("Mine")).await;
    p.synced().await;
    p.synced().await;
    assert_eq!(p.account.kept().refused, 1, "not asked again");
    assert_eq!(p.account.name(id), "Orders");
    assert_eq!(p.here(id).definition["name"], "Orders, desk");
    assert_eq!(p.notices(id), ["automation_not_synced"]);
    assert_eq!(p.account.name(&mine), "Mine");

    // The person saves the same thing in the app.
    p.account.edit(id, "Orders, desk");
    p.synced().await;
    assert!(p.notices(id).is_empty());

    // Another edit here, and then a different one in the app: both are there afterwards.
    p.rename(id, "Orders, desk 2");
    p.synced().await;
    p.account.edit(id, "Orders, phone");
    p.synced().await;
    let kept = [
        ("Mine".to_string(), true),
        ("Orders, desk 2 (your edit)".to_string(), false),
        ("Orders, phone".to_string(), true),
    ];
    assert_eq!(p.names(), kept);
    // The task here is the account's again, so nothing is said about it not being saved.
    assert_eq!(p.notices(id), ["automation_two_edits"]);
}

#[tokio::test]
async fn deletes_go_both_ways_and_never_take_an_edit_with_them() {
    let p = pair().await;
    let gone_here = p.b.save(waits("A")).await;
    let gone_there = p.b.save(waits("B")).await;
    let edited = p.b.save(waits("C")).await;
    p.synced().await;
    let version = p.here(&gone_here).version;
    p.b.engine.delete("me", &gone_here, version).unwrap();
    p.account.kept().tasks.insert(gone_there.clone(), None);
    p.account.kept().tasks.insert(edited.clone(), None);
    p.rename(&edited, "C, desk");
    p.synced().await;
    p.synced().await;
    assert_eq!(p.account.kept().tasks[&gone_here], None);
    assert_eq!(p.names(), [("C, desk (your edit)".to_string(), false)]);
}

#[tokio::test]
async fn turned_off_after_failures_stays_off_when_the_account_did_not_know() {
    let p = pair().await;
    let id = p.b.save(waits("Orders")).await;
    p.synced().await;
    // What `count_result` writes.
    let mut off = p.here(&id).definition;
    off["enabled"] = json!(false);
    off["version"] = json!(2);
    p.b.sql(
        "UPDATE flow_definitions SET enabled = 0, version = 2, definition = ?1,
                paused_reason = 'failures', consecutive_failures = 3",
        [off.to_string()],
    );
    p.account.edit(&id, "Orders, phone");
    p.synced().await;
    assert_eq!(p.names(), [("Orders, phone".to_string(), false)]);
    let there = p.account.kept().tasks[&id].clone().unwrap();
    assert_eq!(there["enabled"], false);
    assert_eq!(there["name"], "Orders, phone");
}

#[tokio::test]
async fn a_new_id_after_pairing_again_stops_old_tasks_and_says_so() {
    let mut p = pair().await;
    let id = p.b.save(waits("Orders")).await;
    p.synced().await;
    p.me.computer = "rt_new".into();
    p.synced().await;
    assert_eq!(p.here(&id).definition["runsOn"], HERE);
    assert_eq!(p.notices(&id), ["automation_moved"]);
    let mut task = p.here(&id).definition;
    task["runsOn"] = json!("rt_new");
    store::update(p.db(), "me", &id, &task).unwrap();
    assert!(p.notices(&id).is_empty());
}

// ─── Answers given while this computer was off ─────────────────────────────

fn claims(asked: &Asked, jti: &str) -> Value {
    let iat = (Utc::now() - Duration::hours(2)).timestamp();
    json!({
        "iss": "allternit-cloud-api", "sub": "me", "aud": HERE,
        "typ": "allternit.automation.decision.v1", "jti": jti,
        "approvalId": asked.approval["id"], "runId": asked.run,
        "hash": asked.approval["hash"], "shown": shown_hash(&asked.approval),
        "decision": "approve", "note": null,
        "iat": iat, "exp": iat + 86400
    })
}

fn token(signer: &SigningKey, header: Value, claims: &Value) -> String {
    let part = |v: &Value| URL_SAFE_NO_PAD.encode(v.to_string());
    let signed = format!("{}.{}", part(&header), part(claims));
    let signature = signer.sign(signed.as_bytes());
    format!("{signed}.{}", URL_SAFE_NO_PAD.encode(signature.to_bytes()))
}

fn header() -> Value {
    json!({ "alg": "EdDSA", "typ": "allternit-decision+jwt", "kid": kid(&key(1)) })
}

#[tokio::test]
async fn only_a_fresh_signed_answer_for_this_computer_counts_and_only_once() {
    let p = pair().await;
    let asked = p.b.ask(&["ana@forged"]).await;
    let with = |field: &str, value: Value| {
        let mut claims = claims(&asked, &format!("dec_{field}"));
        claims[field] = value;
        token(&key(1), header(), &claims)
    };
    let head = |field: &str, value: &str| {
        let mut header = header();
        header[field] = json!(value);
        token(&key(1), header, &claims(&asked, "dec_head"))
    };
    let now = Utc::now().timestamp();
    let mut future = claims(&asked, "dec_future");
    (future["iat"], future["exp"]) = (json!(now + 7200), json!(now + 7200 + 86400));
    let good = token(&key(1), header(), &claims(&asked, "dec_good"));
    // Another answer under a signature that was fine for the first.
    let changed = {
        let parts: Vec<&str> = good.split('.').collect();
        let other = URL_SAFE_NO_PAD.encode(claims(&asked, "dec_changed").to_string());
        format!("{}.{other}.{}", parts[0], parts[2])
    };
    p.account.kept().tokens = vec![
        token(&key(2), header(), &claims(&asked, "dec_forged")),
        changed,
        head("typ", "JWT"),
        head("alg", "none"),
        head("kid", "another"),
        with("aud", json!("rt_other")),
        with("sub", json!("someone")),
        with("iss", json!("someone")),
        with("typ", json!("dataplane")),
        with("exp", json!(now + 30 * 86400)),
        with("scope", json!("all")),
        with("decision", json!("maybe")),
        token(&key(1), header(), &future),
        "not.a.token".into(),
    ];
    p.synced().await;
    assert!(p.account.kept().results.is_empty());
    assert_eq!(p.b.run_now(&asked.run).await["state"], "needs_you");

    let mut old = claims(&asked, "dec_old");
    (old["iat"], old["exp"]) = (json!(now - 90000), json!(now - 90000 + 86400));
    p.account.kept().tokens = vec![token(&key(1), header(), &old)];
    p.synced().await;
    let result = |jti: &str, result: &str| (jti.to_string(), json!(result));
    assert_eq!(p.account.kept().results, [result("dec_old", "expired")]);
    assert_eq!(p.b.run_now(&asked.run).await["state"], "needs_you");
    assert_eq!(times("ana@forged"), 0);

    // The account still has it after its result got lost, so it comes twice.
    p.account.kept().tokens = vec![good];
    p.synced().await;
    p.synced().await;
    p.b.until(&asked.run, "done").await;
    assert_eq!(times("ana@forged"), 1);
    let results = p.account.kept().results.split_off(1);
    assert_eq!(
        results,
        [result("dec_good", "applied"), result("dec_good", "applied")]
    );
}

/// The account showed the real texts and the real hash, but called it only a test.
#[tokio::test]
async fn a_yes_to_an_approval_shown_differently_does_nothing() {
    let p = pair().await;
    let asked = p.b.ask(&["ana@shown"]).await;
    let mut other = asked.approval.clone();
    other["test"] = json!(true);
    let mut lied = claims(&asked, "dec_lied");
    lied["shown"] = json!(shown_hash(&other));
    p.account.kept().tokens = vec![token(&key(1), header(), &lied)];
    p.synced().await;
    let refused = ("dec_lied".to_string(), json!("refused_hash"));
    assert_eq!(p.account.kept().results, [refused]);
    assert_eq!(p.b.run_now(&asked.run).await["state"], "needs_you");
    assert_eq!(times("ana@shown"), 0);
}

/// The same number as in cloud-api's `account_automations/tests.rs`.
#[test]
fn what_was_shown_hashes_as_in_the_account() {
    let file: Value = serde_json::from_str(include_str!(
        "../../../../docs/contracts/automation-tasks/fixtures/approval-text-3.json"
    ))
    .unwrap();
    assert_eq!(
        shown_hash(&file["approval"]),
        "sha256:a8de8ee7fa053f1f102622861ebf000eac6784b8e2c498e9263ef243473885b0"
    );
}

/// The question ran out an hour ago, while this computer was off.
fn ran_out(b: &Bench, asked: &Asked) {
    let past = store::stamp(Utc::now() - Duration::hours(1));
    b.sql(
        "UPDATE flow_approvals SET expires_at = ?1 WHERE run_id = ?2",
        [&past, &asked.run],
    );
    b.sql(
        "UPDATE flow_steps SET wake_at = ?1 WHERE run_id = ?2 AND step_id = 'ask'",
        [&past, &asked.run],
    );
}

#[tokio::test]
async fn a_yes_given_in_time_is_used_before_the_question_runs_out() {
    let mut p = pair().await;
    let answered = p.b.ask(&["ana@intime"]).await;
    let unanswered = p.b.ask(&["bo@intime"]).await;
    ran_out(&p.b, &answered);
    ran_out(&p.b, &unanswered);

    // The computer starts without a network. The engine runs, and nothing is thrown away.
    p.b = started(p.b.state.clone(), p.b.dir.clone());
    p.account.kept().down = true;
    p.b.engine.start();
    let other = p.b.save(waits("Works offline")).await;
    let path = format!("/automation/flows/{other}/run");
    let body = json!({ "source": "hand" });
    let key_1 = [("idempotency-key", "k")];
    let (status, _) = p.b.call("me", "POST", &path, body, &key_1).await;
    assert_eq!(status, 201);
    assert!(p.pass().await.is_err());
    p.b.engine.tick();
    for asked in [&answered, &unanswered] {
        assert_eq!(p.b.run_now(&asked.run).await["state"], "needs_you");
    }

    p.account.kept().down = false;
    p.account.kept().tokens = vec![token(&key(1), header(), &claims(&answered, "dec_intime"))];
    p.synced().await;
    p.b.engine.tick();
    p.b.until(&answered.run, "done").await;
    assert_eq!(times("ana@intime"), 1);
    p.b.until(&unanswered.run, "stopped").await;
    assert_eq!(times("bo@intime"), 0);

    // The account hears how the runs went, without what was in them.
    p.synced().await;
    let runs = p.account.kept().runs.clone();
    let last = runs.iter().rev().find(|r| r["id"] == *answered.run);
    assert_eq!(last.unwrap()["state"], "done");
    assert!(!json!(runs).to_string().contains("intime"));
}
