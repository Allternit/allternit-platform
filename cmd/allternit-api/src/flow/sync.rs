//! Copies between this computer and the account (contract sections 3 and 6.5).
//!
//! What still has to go up is read from the database, never remembered in a queue: a task whose
//! `version` is not its `account_version`, a run or approval that is not in the state the account
//! was last told. So a save, a run or a restart needs nothing from this file, and being offline
//! only means that the same rows are found again later.
//!
//! Answers given while this computer was off come first. Until they were fetched, the engine
//! keeps questions open that would otherwise run out (`Engine::hold_questions`).

use super::approvals::{self, Answer, Applied, Decision, Queued};
use super::engine::Engine;
use super::errors::FlowError;
use super::store::{self, Result};
use super::{canon, consents, events, routes, starts, validate};
use crate::account_sync::{AccountCloud, SignedAccountCloud};
use crate::db::DbHandle;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use chrono::{DateTime, Utc};
use ed25519_dalek::{Signature, VerifyingKey};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const BASE: &str = "/api/v1/account-automations";
const JWKS: &str = "/api/v1/auth/dp-jwks";
const EVERY: Duration = Duration::from_secs(60);
const LOOK: Duration = Duration::from_secs(2);
/// The first wait after a failed pass; it doubles up to `LONGEST_WAIT`.
const FIRST_WAIT: Duration = Duration::from_secs(5);
const LONGEST_WAIT: Duration = Duration::from_secs(300);
/// Longer than the longest wait plus a slow request, so questions stay open between two tries.
const HOLD: Duration = Duration::from_secs(420);
/// A task the account refused is offered again after this, or as soon as it is changed.
const REFUSED_FOR_SECS: i64 = 3600;
const PER_REPORT: usize = 100;
const REPORT_BYTES: usize = 3 * 1024 * 1024;
const ONE_REPORT_BYTES: usize = 2 * 1024 * 1024 - 1024;
/// The account counts versions one save at a time; a long time offline needs several saves.
const SAVES_AT_ONCE: usize = 25;
const COMPUTERS: &str = "sync.computers";

const DECISION_HEADER: &str = "allternit-decision+jwt";
const DECISION_CLAIM: &str = "allternit.automation.decision.v1";
const DECISION_SECS: i64 = 24 * 60 * 60;
/// How far ahead the account's clock may be.
const CLOCK_SECS: i64 = 300;

// Notices about a task.
const TWO_EDITS: &str = "automation_two_edits";
const NOT_SAVED: &str = "automation_not_synced";

/// `Err`: the account could not be reached, or something here failed. The pass is tried again.
type Pass<T> = std::result::Result<T, String>;

fn failed(e: FlowError) -> String {
    format!("{} ({})", e.message, e.code)
}

/// Who this computer belongs to, and its own id in the account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Me {
    pub owner: String,
    pub computer: String,
}

fn me() -> Option<Me> {
    let secret = crate::relay_auth::process_secret();
    secret.device_token()?;
    Some(Me {
        owner: secret.paired_owner()?,
        computer: secret.runtime_id()?,
    })
}

/// Keep both sides the same for as long as the program runs. Call once, right after
/// `Engine::start`.
pub fn spawn(engine: Engine) {
    let sync = Arc::new(Copier::new(Arc::new(SignedAccountCloud)));
    // Every save and every step of a run is announced; that is the sign to look for changes.
    let mut changes = events::subscribe();
    tokio::spawn(async move {
        let mut wait = FIRST_WAIT;
        let mut full_at = Utc::now();
        let mut offline = true;
        let mut last = Utc::now();
        loop {
            let Some(me) = me() else {
                // Nobody can have answered through an account.
                engine.release_questions();
                tokio::time::sleep(LOOK).await;
                (full_at, last, offline) = (Utc::now(), Utc::now(), true);
                continue;
            };
            let now = Utc::now();
            if (now - last).num_seconds().abs() > 30 {
                // The computer slept, or its clock was set.
                (full_at, offline) = (now, true);
            }
            last = now;
            let full = now >= full_at;
            if full && offline {
                engine.hold_questions(HOLD);
            }
            let changed = !offline && drain(&mut changes);
            if full || changed {
                let (sync, engine) = (sync.clone(), engine.clone());
                // A task of its own: a panic in one pass must not end the copying for good.
                let done = tokio::spawn(async move {
                    if full {
                        sync.everything(&engine, &me).await
                    } else {
                        sync.send(&engine, &me).await
                    }
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()));
                last = Utc::now();
                match done {
                    Ok(()) => {
                        (offline, wait) = (false, FIRST_WAIT);
                        if full {
                            full_at = last + chrono::Duration::seconds(EVERY.as_secs() as i64);
                        }
                    }
                    Err(e) => {
                        tracing::debug!(error = %e, "automations were not copied to the account");
                        offline = true;
                        full_at = last + chrono::Duration::seconds(wait.as_secs() as i64);
                        wait = (wait * 2).min(LONGEST_WAIT);
                    }
                }
            }
            tokio::time::sleep(LOOK).await;
        }
    });
}

fn drain(changes: &mut tokio::sync::broadcast::Receiver<events::FlowEvent>) -> bool {
    use tokio::sync::broadcast::error::TryRecvError;
    let mut any = false;
    loop {
        match changes.try_recv() {
            Ok(_) | Err(TryRecvError::Lagged(_)) => any = true,
            Err(_) => return any,
        }
    }
}

pub struct Copier {
    cloud: Arc<dyn AccountCloud>,
    /// What one side refused, by task and version, and when.
    refused: Mutex<HashMap<String, DateTime<Utc>>>,
    /// Edits only the person can save in the account, by task and version. Asking again gives the
    /// same answer, so they wait here until the task is changed.
    persons: Mutex<HashSet<String>>,
}

impl Copier {
    pub fn new(cloud: Arc<dyn AccountCloud>) -> Self {
        Self {
            cloud,
            refused: Mutex::default(),
            persons: Mutex::default(),
        }
    }

    /// One whole pass: answers, then what changed in the account, then what changed here.
    pub async fn everything(&self, engine: &Engine, me: &Me) -> Pass<()> {
        self.decisions(engine, me).await?;
        engine.release_questions();
        // Not worth stopping for: the copy from before stays.
        if let Err(e) = consents::refresh(engine.db(), self.cloud.as_ref(), &me.owner).await {
            tracing::debug!(error = %e, "plan consents were not read");
        }
        self.fetch(engine, me).await?;
        self.send(engine, me).await
    }

    /// `Err` also for answers that say nothing about the request itself (not signed in, too many
    /// requests, a broken server). `needs_person` is about the request: this computer is known, and
    /// the task is another one's.
    async fn ask(&self, method: &str, path: &str, body: Option<&Value>) -> Pass<(u16, Value)> {
        let bytes = body.map(|b| b.to_string().into_bytes()).unwrap_or_default();
        let (status, answer) = self.cloud.send(method, path, bytes).await?;
        if status == 403 {
            let answer: Value = serde_json::from_slice(&answer).unwrap_or(Value::Null);
            if answer["error"]["code"] == "needs_person" {
                return Ok((status, answer));
            }
        }
        if matches!(status, 401 | 403 | 408 | 429) || !(200..500).contains(&status) {
            return Err(format!("{method} {path}: {status}"));
        }
        if answer.is_empty() {
            return Ok((status, Value::Null));
        }
        match serde_json::from_slice(&answer) {
            Ok(value) => Ok((status, value)),
            // An error page of something in between is not an answer of the account.
            Err(e) => Err(format!("{method} {path}: {status}, unreadable: {e}")),
        }
    }

    async fn fetched(&self, path: &str) -> Pass<Value> {
        match self.ask("GET", path, None).await? {
            (200, value) => Ok(value),
            (status, _) => Err(format!("GET {path}: {status}")),
        }
    }

    // ── Answers given while this computer was off ──

    /// Fetch, verify and use them, then say what became of each.
    pub async fn decisions(&self, engine: &Engine, me: &Me) -> Pass<()> {
        let waiting = self.fetched(&format!("{BASE}/decisions")).await?;
        let tokens: Vec<&str> = waiting["decisions"]
            .as_array()
            .ok_or("the account's answers can't be read")?
            .iter()
            .filter_map(|d| d["token"].as_str())
            .collect();
        if tokens.is_empty() {
            return Ok(());
        }
        // Fetched each time there is something to check, so a key that was taken back is of no use.
        let keys = read_keys(&self.fetched(JWKS).await?);
        for token in tokens {
            let (queued, shown) = match read_decision(token, &keys, me, Utc::now()) {
                Ok(read) => read,
                Err(why) => {
                    tracing::warn!(why, "a queued answer was refused; nothing was done");
                    continue;
                }
            };
            let result = if shown_as_asked(engine.db(), me, &queued, &shown).map_err(failed)? {
                approvals::decide_queued(engine.db(), engine, &me.owner, &queued).map_err(failed)?
            } else {
                tracing::warn!(approval = %queued.approval_id, "a queued answer was given to something else than was asked here; nothing was done");
                Applied::RefusedHash
            };
            let said = self
                .ask(
                    "POST",
                    &format!("{BASE}/decisions/{}/result", queued.jti),
                    Some(&json!({ "result": result.as_str() })),
                )
                .await;
            // Used is used: the next pass gets the same token and says the same result again.
            if let Err(e) = said {
                tracing::debug!(error = %e, "the result of a queued answer was not reported");
            }
        }
        Ok(())
    }

    // ── Tasks: down ──

    /// Bring this computer's copies in line with what changed in the account.
    async fn fetch(&self, engine: &Engine, me: &Me) -> Pass<()> {
        // Before the request: a task sent while it runs is not in its answer.
        let known = on_account(engine.db(), &me.owner).map_err(failed)?;
        let answer = self.fetched(BASE).await?;
        let all = answer["automations"]
            .as_array()
            .ok_or("the account's tasks can't be read")?;
        let mut there = HashSet::new();
        for entry in all {
            let remote = &entry["definition"];
            if let Some(id) = remote["id"].as_str() {
                there.insert(id.to_string());
            }
            let saved = entry["updatedAt"].as_str().and_then(store::read_stamp);
            self.take(engine, me, remote, saved);
        }
        for id in known.into_iter().filter(|id| !there.contains(id)) {
            // Asked for by name before anything is deleted here.
            let (status, answer) = self.ask("GET", &format!("{BASE}/{id}"), None).await?;
            if status == 404 && answer["error"]["code"] == "not_found" {
                gone(engine, me, &id).map_err(failed)?;
            }
        }
        remember_computer(engine.db(), me).map_err(failed)
    }

    /// `settle`, with a notice when this computer can't use the account's version. One bad task
    /// must not stop the others.
    fn take(&self, engine: &Engine, me: &Me, remote: &Value, saved: Option<DateTime<Utc>>) {
        let Err(e) = settle(engine.db(), me, remote, saved) else {
            return;
        };
        let id = remote["id"].as_str().unwrap_or("");
        tracing::warn!(
            automation = id,
            code = e.code,
            "an account edit was not taken over"
        );
        if e.code == "internal" || !self.first_time(&format!("down {id} {}", remote["version"])) {
            return;
        }
        let name = remote["name"].as_str().unwrap_or("A task");
        let line = format!("A change to \"{name}\" from your account can't be used on this computer: {} The version from before stays.", e.message);
        tell(engine.db(), &me.owner, NOT_SAVED, id, &line);
    }

    /// Whether this was not refused already in the last hour.
    fn first_time(&self, what: &str) -> bool {
        let now = Utc::now();
        let mut refused = self.refused.lock().unwrap_or_else(|e| e.into_inner());
        refused.retain(|_, at| (now - *at).num_seconds().abs() < REFUSED_FOR_SECS);
        if refused.contains_key(what) {
            return false;
        }
        refused.insert(what.to_string(), now);
        true
    }

    fn was_refused(&self, what: &str) -> bool {
        let refused = self.refused.lock().unwrap_or_else(|e| e.into_inner());
        refused
            .get(what)
            .is_some_and(|at| (Utc::now() - *at).num_seconds().abs() < REFUSED_FOR_SECS)
    }

    fn wait_for_person(&self, what: &str) {
        let mut persons = self.persons.lock().unwrap_or_else(|e| e.into_inner());
        persons.insert(what.to_string());
    }

    fn waits_for_person(&self, what: &str) -> bool {
        let persons = self.persons.lock().unwrap_or_else(|e| e.into_inner());
        persons.contains(what)
    }

    // ── Tasks, runs and questions: up ──

    /// Send what changed here. Tasks first: the account ignores runs of a task it doesn't know.
    pub async fn send(&self, engine: &Engine, me: &Me) -> Pass<()> {
        let db = engine.db();
        settle_in(db, me).map_err(failed)?;
        for id in to_send(db, &me.owner).map_err(failed)? {
            self.send_one(engine, me, &id).await?;
        }
        let runs = runs_to_send(db, &me.owner).map_err(failed)?;
        self.report(db, "runs", runs).await?;
        let approvals = approvals_to_send(db, &me.owner).map_err(failed)?;
        self.report(db, "approvals", approvals).await
    }

    async fn send_one(&self, engine: &Engine, me: &Me, id: &str) -> Pass<()> {
        let db = engine.db();
        for _ in 0..SAVES_AT_ONCE {
            let Some(row) = read_row(&db.connect().map_err(|e| e.to_string())?, &me.owner, id)
                .map_err(failed)?
            else {
                return Ok(());
            };
            if row.deleted {
                let Some(version) = row.account_version else {
                    return Ok(());
                };
                let path = format!("{BASE}/{id}?version={version}");
                return match self.ask("DELETE", &path, None).await? {
                    (204 | 404, _) => forget(db, &me.owner, id).map_err(failed),
                    (409, answer) => {
                        self.take(engine, me, &answer["error"]["details"]["current"], None);
                        Ok(())
                    }
                    (status, _) => Err(format!("DELETE {id}: {status}")),
                };
            }
            if row.account_version == Some(row.version) {
                return Ok(());
            }
            let what = format!("up {id} {}", row.version);
            if self.was_refused(&what) || self.waits_for_person(&what) {
                return Ok(());
            }
            if !sending(db, &me.owner, id, &row).map_err(failed)? {
                // Saved again in this moment.
                continue;
            }
            let mut definition = row.definition.clone();
            let (method, path) = match row.account_version {
                Some(version) => {
                    definition["version"] = json!(version);
                    ("PUT", format!("{BASE}/{id}"))
                }
                None => ("POST", BASE.to_string()),
            };
            let body = json!({ "definition": definition });
            let (status, answer) = self.ask(method, &path, Some(&body)).await?;
            if status == 201 || (method == "PUT" && status == 200) {
                sent(db, &me.owner, id, &answer["definition"]).map_err(failed)?;
                continue;
            }
            // It has not taken this edit, so nothing below may take the edit for a copy.
            not_taken(db, &me.owner, id).map_err(failed)?;
            match status {
                // A new task that was there already.
                200 => {
                    self.take(engine, me, &answer["definition"], None);
                    return Ok(());
                }
                409 => {
                    self.take(engine, me, &answer["error"]["details"]["current"], None);
                    return Ok(());
                }
                404 => return gone(engine, me, id).map_err(failed),
                403 => {
                    self.wait_for_person(&what);
                    if row.edited() {
                        let name = row.definition["name"].as_str().unwrap_or("A task");
                        let line = format!("Your change to \"{name}\" is saved on this computer only, because the task runs on another computer. Open it in the Allternit app, signed in, and save it there.");
                        tell(db, &me.owner, NOT_SAVED, id, &line);
                    } else {
                        // Only the version number differs from the account's.
                        saved_after_all(db, &me.owner, id).map_err(failed)?;
                    }
                    return Ok(());
                }
                _ => {
                    self.first_time(&what);
                    let why = answer["error"]["message"].as_str().unwrap_or("");
                    let name = row.definition["name"].as_str().unwrap_or("A task");
                    let line = format!("\"{name}\" is saved on this computer only. Your account didn't take it: {why}");
                    tell(db, &me.owner, NOT_SAVED, id, line.trim_end());
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    /// Send reports in parts, and note each part as told only once the account has it.
    async fn report(&self, db: &DbHandle, kind: &'static str, all: Vec<Report>) -> Pass<()> {
        let mut parts: Vec<Vec<Report>> = Vec::new();
        let mut size = 0;
        for one in all {
            let bytes = one.body.to_string().len();
            if bytes > ONE_REPORT_BYTES {
                // It can only be read and answered on this computer.
                tracing::warn!(kind, id = %one.id, "too big for the account");
                told(db, kind, &[one]).map_err(failed)?;
                continue;
            }
            match parts.last_mut() {
                Some(part) if part.len() < PER_REPORT && size + bytes <= REPORT_BYTES => {
                    size += bytes;
                    part.push(one);
                }
                _ => {
                    size = bytes;
                    parts.push(vec![one]);
                }
            }
        }
        let path = format!("{BASE}/{kind}/report");
        for part in parts {
            if kind == "approvals" {
                on_its_way(db, &part).map_err(failed)?;
            }
            let bodies: Vec<&Value> = part.iter().map(|r| &r.body).collect();
            let (status, _) = self
                .ask("POST", &path, Some(&json!({ kind: bodies })))
                .await?;
            if status < 300 {
                told(db, kind, &part).map_err(failed)?;
                continue;
            }
            // Something in it is refused; find it, so it doesn't hold up the rest.
            for one in part {
                let body = json!({ kind: [&one.body] });
                let (status, _) = self.ask("POST", &path, Some(&body)).await?;
                if status >= 300 {
                    tracing::warn!(kind, id = %one.id, status, "the account refused a report");
                }
                told(db, kind, &[one]).map_err(failed)?;
            }
        }
        Ok(())
    }
}

// ─── The signed answer ─────────────────────────────────────────────────────

#[derive(Deserialize)]
struct Header {
    alg: String,
    typ: String,
    kid: String,
}

/// Every field of the contract and no other: a token for something else doesn't fit.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Claims {
    iss: String,
    sub: String,
    aud: String,
    typ: String,
    jti: String,
    approval_id: String,
    run_id: String,
    hash: String,
    shown: String,
    decision: String,
    #[serde(default)]
    note: Option<String>,
    iat: i64,
    exp: i64,
}

fn issuer() -> String {
    std::env::var("ALLTERNIT_DP_JWT_ISSUER")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "allternit-cloud-api".into())
}

/// The account's signing keys by `kid`. A `kid` that is not its key's own digest is left out.
fn read_keys(jwks: &Value) -> HashMap<String, VerifyingKey> {
    let mut keys = HashMap::new();
    for key in jwks["keys"].as_array().into_iter().flatten() {
        if key["kty"] != "OKP" || key["crv"] != "Ed25519" {
            continue;
        }
        let read = key["x"]
            .as_str()
            .and_then(|x| URL_SAFE_NO_PAD.decode(x).ok())
            .and_then(|x| <[u8; 32]>::try_from(x).ok());
        let (Some(bytes), Some(kid)) = (read, key["kid"].as_str()) else {
            continue;
        };
        if kid != URL_SAFE_NO_PAD.encode(Sha256::digest(bytes)) {
            continue;
        }
        if let Ok(key) = VerifyingKey::from_bytes(&bytes) {
            keys.insert(kid.to_string(), key);
        }
    }
    keys
}

/// The hash of everything a person reads in an approval that its own `hash` does not cover: names,
/// the title, the notices, whether it is only a test. cloud-api signs the same one for what it
/// showed (`account_automations/canon.rs`: change both or neither). Left out is what changes with
/// the answer, what the account sets, and `expiresAt`, which is checked here anyway.
pub(super) fn shown_hash(approval: &Value) -> String {
    let mut shown = approval.clone();
    if let Some(fields) = shown.as_object_mut() {
        for key in [
            "state",
            "decidedAt",
            "validUntil",
            "note",
            "runtimeId",
            "expiresAt",
        ] {
            fields.remove(key);
        }
    }
    canon::sha256(&canon::canonical(&shown))
}

/// Whether the person was shown the approval as it was made here. The account only has what was
/// reported to it, and anything holding this computer's token can report first. An approval that
/// isn't here is for `decide_queued` to refuse.
fn shown_as_asked(db: &DbHandle, me: &Me, queued: &Queued, shown: &str) -> Result<bool> {
    match approvals::full(db, &me.owner, &queued.approval_id) {
        Ok(asked) => Ok(shown_hash(&asked) == shown),
        Err(e) if e.code == "not_found" => Ok(true),
        Err(e) => Err(e),
    }
}

/// Check a decision token completely: who signed it, what it is, for whom, about whom and from
/// when. Only then does it become something `decide_queued` may use, with the hash of what the
/// person was shown. One that is too old passes here and is answered with `expired` there, so the
/// account hears of it.
fn read_decision(
    token: &str,
    keys: &HashMap<String, VerifyingKey>,
    me: &Me,
    now: DateTime<Utc>,
) -> std::result::Result<(Queued, String), &'static str> {
    let (signed, signature) = token.rsplit_once('.').ok_or("not a token")?;
    let (header, claims) = signed.split_once('.').ok_or("not a token")?;
    let decode = |part: &str| URL_SAFE_NO_PAD.decode(part).map_err(|_| "not a token");
    let header: Header =
        serde_json::from_slice(&decode(header)?).map_err(|_| "the header can't be read")?;
    if header.alg != "EdDSA" || header.typ != DECISION_HEADER {
        return Err("not a decision");
    }
    let key = keys.get(&header.kid).ok_or("signed with an unknown key")?;
    let signature =
        Signature::from_slice(&decode(signature)?).map_err(|_| "the signature can't be read")?;
    key.verify_strict(signed.as_bytes(), &signature)
        .map_err(|_| "the signature is wrong")?;
    // Nothing in the claims is looked at before this line.
    let claims: Claims =
        serde_json::from_slice(&decode(claims)?).map_err(|_| "the claims can't be read")?;
    if claims.iss != issuer() || claims.typ != DECISION_CLAIM {
        return Err("not a decision");
    }
    if claims.aud != me.computer {
        return Err("for another computer");
    }
    if claims.sub != me.owner {
        return Err("from another person");
    }
    if !claims.jti.starts_with("dec_") || claims.jti.len() > 128 {
        return Err("the id is wrong");
    }
    if !claims
        .jti
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err("the id is wrong");
    }
    if claims.exp.checked_sub(claims.iat) != Some(DECISION_SECS) {
        return Err("the time it lasts is wrong");
    }
    if claims.iat > now.timestamp() + CLOCK_SECS {
        return Err("from the future");
    }
    let decision = match claims.decision.as_str() {
        "approve" => Decision::Approve,
        "reject" => Decision::Reject,
        "send_back" => Decision::SendBack,
        _ => return Err("the answer isn't known"),
    };
    let queued = Queued {
        jti: claims.jti,
        approval_id: claims.approval_id,
        run_id: claims.run_id,
        answer: Answer {
            decision,
            hash: claims.hash,
            note: claims.note,
        },
        iat: DateTime::from_timestamp(claims.iat, 0).ok_or("the time is wrong")?,
    };
    Ok((queued, claims.shown))
}

// ─── Tasks in the store ────────────────────────────────────────────────────

struct Row {
    definition: Value,
    version: i64,
    deleted: bool,
    paused: Option<String>,
    account_version: Option<i64>,
    account_copy: Option<Value>,
    sending: Option<Value>,
}

impl Row {
    /// Whether a person's edit here has not reached the account. Turned off after three failures
    /// is not an edit.
    fn edited(&self) -> bool {
        let known = self
            .account_copy
            .as_ref()
            .is_some_and(|c| same(c, &self.definition) || self.turned_off_since(c));
        self.account_version != Some(self.version) && !known
    }

    fn turned_off_since(&self, before: &Value) -> bool {
        let mut before = before.clone();
        before["enabled"] = json!(false);
        self.paused.is_some() && same(&before, &self.definition)
    }
}

/// The same task apart from its version.
fn same(a: &Value, b: &Value) -> bool {
    let bare = |v: &Value| {
        let mut fields = v.as_object().cloned().unwrap_or_default();
        fields.remove("version");
        fields
    };
    bare(a) == bare(b)
}

fn read_row(conn: &Connection, owner: &str, id: &str) -> Result<Option<Row>> {
    let read = |text: Option<String>| text.and_then(|t| serde_json::from_str(&t).ok());
    Ok(conn
        .query_row(
            "SELECT definition, version, deleted_at IS NOT NULL, paused_reason, account_version,
                    account_copy, account_sending
             FROM flow_definitions WHERE id = ?1 AND owner = ?2",
            params![id, owner],
            |r| {
                Ok(Row {
                    definition: read(r.get(0)?).unwrap_or(Value::Null),
                    version: r.get(1)?,
                    deleted: r.get(2)?,
                    paused: r.get(3)?,
                    account_version: r.get(4)?,
                    account_copy: read(r.get(5)?),
                    sending: read(r.get(6)?),
                })
            },
        )
        .optional()?)
}

fn ids(conn: &Connection, sql: &str, owner: &str) -> Result<Vec<String>> {
    let mut query = conn.prepare(sql)?;
    let rows = query
        .query_map([owner], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Tasks the account has, or may have when an answer got lost.
fn on_account(db: &DbHandle, owner: &str) -> Result<Vec<String>> {
    ids(
        &db.connect()?,
        "SELECT id FROM flow_definitions
         WHERE owner = ?1 AND (account_version IS NOT NULL
                               OR (deleted_at IS NOT NULL AND account_sending IS NOT NULL))",
        owner,
    )
}

fn to_send(db: &DbHandle, owner: &str) -> Result<Vec<String>> {
    ids(
        &db.connect()?,
        "SELECT id FROM flow_definitions
         WHERE owner = ?1 AND CASE WHEN deleted_at IS NULL THEN account_version IS NOT version
                                   ELSE account_version IS NOT NULL END
         ORDER BY updated_at",
        owner,
    )
}

/// Note what is about to be sent. `false`: it was saved again in the meantime.
fn sending(db: &DbHandle, owner: &str, id: &str, row: &Row) -> Result<bool> {
    let rows = db.connect()?.execute(
        "UPDATE flow_definitions SET account_sending = ?4
         WHERE id = ?1 AND owner = ?2 AND version = ?3 AND deleted_at IS NULL",
        params![id, owner, row.version, row.definition.to_string()],
    )?;
    Ok(rows == 1)
}

fn not_taken(db: &DbHandle, owner: &str, id: &str) -> Result<()> {
    db.connect()?.execute(
        "UPDATE flow_definitions SET account_sending = NULL WHERE id = ?1 AND owner = ?2",
        params![id, owner],
    )?;
    Ok(())
}

/// The account has taken it as this version. The one here may be further already.
fn sent(db: &DbHandle, owner: &str, id: &str, stored: &Value) -> Result<()> {
    let version = stored["version"]
        .as_i64()
        .ok_or_else(|| FlowError::new("internal"))?;
    let conn = db.connect()?;
    conn.execute(
        "UPDATE flow_definitions
         SET account_version = ?3, account_copy = ?4, account_sending = NULL
         WHERE id = ?1 AND owner = ?2",
        params![id, owner, version, stored.to_string()],
    )?;
    crate::netops::alerts::resolve_source(&conn, owner, NOT_SAVED, id, "fixed");
    Ok(())
}

/// The account has what is here, so a notice that it doesn't is over.
fn saved_after_all(db: &DbHandle, owner: &str, id: &str) -> Result<()> {
    crate::netops::alerts::resolve_source(&db.connect()?, owner, NOT_SAVED, id, "fixed");
    Ok(())
}

/// The account no longer has it, and it is deleted here.
fn forget(db: &DbHandle, owner: &str, id: &str) -> Result<()> {
    db.connect()?.execute(
        "UPDATE flow_definitions SET account_version = NULL, account_copy = NULL,
                                     account_sending = NULL
         WHERE id = ?1 AND owner = ?2 AND deleted_at IS NOT NULL",
        params![id, owner],
    )?;
    Ok(())
}

/// A task made here before this computer was paired belongs to this computer.
fn settle_in(db: &DbHandle, me: &Me) -> Result<()> {
    let homeless = ids(
        &db.connect()?,
        "SELECT id FROM flow_definitions
         WHERE owner = ?1 AND deleted_at IS NULL AND runs_on IS NULL
           AND account_version IS NULL AND account_sending IS NULL",
        &me.owner,
    )?;
    for id in homeless {
        let mut definition = store::get(db, &me.owner, &id)?.definition;
        definition["runsOn"] = json!(me.computer);
        match store::update(db, &me.owner, &id, &definition) {
            Err(e) if e.code == "internal" => return Err(e),
            // Saved in the same moment, or no longer valid: it stays as it is.
            Err(e) => tracing::warn!(automation = %id, code = e.code, "not taken in"),
            Ok(_) => {}
        }
    }
    Ok(())
}

/// Take over the account's version of a task (contract section 3). The account's version wins
/// whole; an edit made here that never reached it is kept as a separate task that is turned off.
fn settle(db: &DbHandle, me: &Me, remote: &Value, saved: Option<DateTime<Utc>>) -> Result<()> {
    let (Some(id), Some(version)) = (remote["id"].as_str(), remote["version"].as_i64()) else {
        return Err(FlowError::new("internal"));
    };
    let owner = me.owner.as_str();
    let unchanged = |row: &Row| {
        row.account_version == Some(version)
            // Deleted on both sides; the list is older than that.
            || (row.deleted && row.account_version.is_none() && row.sending.is_none())
    };
    if read_row(&db.connect()?, owner, id)?.is_some_and(|r| unchanged(&r)) {
        return Ok(());
    }
    // Before the transaction: this looks up bots and brains with a connection of its own.
    let fields: Map<String, Value> = remote.as_object().cloned().unwrap_or_default();
    let usable = if remote["runsOn"] == me.computer.as_str() {
        routes::ready(db, &db.connect()?, owner, fields).map(|_| ())
    } else {
        validate::check(remote).map(|_| ())
    };

    let mut conn = db.connect()?;
    let tx = store::begin(&mut conn)?;
    let current = read_row(&tx, owner, id)?;
    let ours = |row: &Row| {
        version <= row.version
            && (same(&row.definition, remote)
                || row.sending.as_ref().is_some_and(|s| same(s, remote)))
    };
    match &current {
        Some(row) if unchanged(row) => return Ok(()),
        // Our own save, whose answer got lost.
        Some(row) if ours(row) => {
            tx.execute(
                "UPDATE flow_definitions
                 SET account_version = ?3, account_copy = ?4, account_sending = NULL
                 WHERE id = ?1 AND owner = ?2",
                params![id, owner, version, remote.to_string()],
            )?;
            // The person may have saved in the app what this computer was not allowed to send.
            crate::netops::alerts::resolve_source(&tx, owner, NOT_SAVED, id, "fixed");
            tx.commit()?;
            return Ok(());
        }
        _ => {}
    }
    usable?;
    let name = remote["name"].as_str().unwrap_or("A task");
    let mut kept = None;
    if let Some(row) = &current {
        if row.deleted {
            let line = format!("You deleted \"{name}\" here, but it was changed on another device after that, so it is back. Delete it again if you don't need it.");
            starts::notice(&tx, owner, TWO_EDITS, id, "warn", &line);
        } else if row.edited() {
            kept = Some(keep_edit(&tx, owner, id, row, "changed")?);
        }
    }
    // Three failures here turned it off, and the account did not know when it was changed there.
    let stay_off = current
        .as_ref()
        .is_some_and(|r| !r.deleted && r.account_version != Some(r.version) && r.paused.is_some())
        && kept.is_none();
    let mut definition = remote.clone();
    // A version number never means two different contents here, or a client that still shows the
    // old one could save over the new one unseen.
    let mine = match &current {
        Some(row) if stay_off => row.version.max(version) + 1,
        Some(row) if row.version >= version => row.version + 1,
        _ => version,
    };
    definition["version"] = json!(mine);
    if stay_off {
        definition["enabled"] = json!(false);
    }
    let enabled = definition["enabled"] == true;
    let now = Utc::now();
    // When the person saved it: a time that passed since then was missed, and is caught up once.
    let saved = store::stamp(saved.unwrap_or(now).min(now));
    if current.is_some() {
        let same_times = store::get_in(&tx, owner, id)
            .is_ok_and(|stored| store::same_times(&stored, &definition));
        tx.execute(
            "UPDATE flow_definitions
             SET version = ?3, definition = ?4, runs_on = ?5,
                 next_run_at = CASE WHEN ?6 THEN next_run_at END,
                 consecutive_failures =
                     CASE WHEN ?7 AND NOT enabled THEN 0 ELSE consecutive_failures END,
                 paused_reason = CASE WHEN ?7 THEN NULL ELSE paused_reason END,
                 enabled = ?7, updated_at = ?8, deleted_at = NULL,
                 account_version = ?9, account_copy = ?10, account_sending = NULL
             WHERE id = ?1 AND owner = ?2",
            params![
                id,
                owner,
                mine,
                definition.to_string(),
                definition["runsOn"].as_str(),
                same_times,
                enabled,
                saved,
                version,
                remote.to_string()
            ],
        )?;
        if enabled {
            starts::good_again(&tx, owner, id);
        }
    } else {
        tx.execute(
            "INSERT INTO flow_definitions
                 (id, owner, version, definition, enabled, runs_on, updated_at,
                  account_version, account_copy)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?3, ?8)",
            params![
                id,
                owner,
                version,
                definition.to_string(),
                enabled,
                definition["runsOn"].as_str(),
                saved,
                remote.to_string()
            ],
        )?;
    }
    crate::netops::alerts::resolve_source(&tx, owner, NOT_SAVED, id, "fixed");
    tx.commit()?;
    store::changed(owner, &definition, false);
    if let Some(copy) = kept {
        store::changed(owner, &copy, false);
    }
    Ok(())
}

/// Keep an edit the account's version takes the place of: a new task, turned off, and a notice.
fn keep_edit(conn: &Connection, owner: &str, id: &str, row: &Row, what: &str) -> Result<Value> {
    let name = row.definition["name"].as_str().unwrap_or("A task");
    let mut copy = row.definition.clone();
    let short: String = name.chars().take(60).collect();
    copy["name"] = json!(format!("{short} (your edit)"));
    copy["enabled"] = json!(false);
    let copy = store::create_in(conn, owner, &copy, None)?;
    let line = format!("\"{name}\" was {what} on another device while you edited it here. The other device's version counts. Your edit is kept as \"{short} (your edit)\", turned off.");
    starts::notice(conn, owner, TWO_EDITS, id, "warn", &line);
    Ok(copy)
}

/// The task was deleted in the account.
fn gone(engine: &Engine, me: &Me, id: &str) -> Result<()> {
    let (db, owner) = (engine.db(), me.owner.as_str());
    let version = {
        let mut conn = db.connect()?;
        let tx = store::begin(&mut conn)?;
        let Some(row) = read_row(&tx, owner, id)? else {
            return Ok(());
        };
        if row.deleted {
            None
        } else {
            let copy = if row.edited() {
                Some(keep_edit(&tx, owner, id, &row, "deleted")?)
            } else {
                None
            };
            // The edit is safe now: if the next lines are cut off, it is not kept twice.
            tx.execute(
                "UPDATE flow_definitions SET account_version = version WHERE id = ?1 AND owner = ?2",
                params![id, owner],
            )?;
            tx.commit()?;
            if let Some(copy) = copy {
                store::changed(owner, &copy, false);
            }
            Some(row.version)
        }
    };
    if let Some(version) = version {
        engine.delete(owner, id, version)?;
    }
    forget(db, owner, id)
}

/// This computer got a new id by pairing again. Tasks that name an old one don't start any more:
/// the old id may be another computer by now, or a copy of this one. The person says where they
/// run (contract section 3).
fn remember_computer(db: &DbHandle, me: &Me) -> Result<()> {
    let mut conn = db.connect()?;
    let tx = store::begin(&mut conn)?;
    let known: Option<String> = tx
        .query_row(
            "SELECT value FROM flow_cache WHERE owner = ?1 AND key = ?2",
            params![me.owner, COMPUTERS],
            |r| r.get(0),
        )
        .optional()?;
    let mut known: Vec<String> = known
        .and_then(|v| serde_json::from_str(&v).ok())
        .unwrap_or_default();
    if known.last() == Some(&me.computer) {
        return Ok(());
    }
    known.retain(|id| *id != me.computer);
    let left = {
        let mut query = tx.prepare(
            "SELECT id, runs_on, json_extract(definition, '$.name') FROM flow_definitions
             WHERE owner = ?1 AND enabled AND deleted_at IS NULL AND runs_on IS NOT NULL",
        )?;
        let rows = query
            .query_map([&me.owner], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows
    };
    for (id, _, name) in left.iter().filter(|(_, on, _)| known.contains(on)) {
        let line = format!("\"{name}\" doesn't start any more: this computer was connected to your account again and counts as a new one. Open the task and choose this computer.");
        starts::notice(&tx, &me.owner, starts::MOVED, id, "warn", &line);
    }
    known.push(me.computer.clone());
    tx.execute(
        "INSERT INTO flow_cache (owner, key, value, updated_at) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(owner, key) DO UPDATE SET value = excluded.value,
                                               updated_at = excluded.updated_at",
        params![
            me.owner,
            COMPUTERS,
            json!(known).to_string(),
            store::stamp(Utc::now())
        ],
    )?;
    tx.commit()?;
    Ok(())
}

fn tell(db: &DbHandle, owner: &str, kind: &str, id: &str, line: &str) {
    if let Ok(conn) = db.connect() {
        starts::notice(&conn, owner, kind, id, "warn", line);
    }
}

// ─── Runs and questions in the store ───────────────────────────────────────

struct Report {
    id: String,
    /// What `account_sent` becomes once the account has it.
    mark: String,
    body: Value,
}

/// Runs of tasks the account has, when their summary is not the one it was told. `run_summary`
/// has no inputs, results or texts in it.
fn runs_to_send(db: &DbHandle, owner: &str) -> Result<Vec<Report>> {
    let conn = db.connect()?;
    let maybe = {
        let mut query = conn.prepare(
            "SELECT r.id, r.account_sent FROM flow_runs r
             JOIN flow_definitions d ON d.id = r.automation_id AND d.owner = r.owner
             WHERE r.owner = ?1 AND d.deleted_at IS NULL AND d.account_version IS NOT NULL
               AND (r.account_sent IS NULL OR r.account_sent NOT LIKE 'end:%')
             ORDER BY r.created_at",
        )?;
        let rows = query
            .query_map([owner], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows
    };
    let mut out = Vec::new();
    for (id, before) in maybe {
        let run = match store::load(&conn, owner, &id) {
            Ok(work) => work.run,
            Err(e) if e.code == "internal" => return Err(e),
            // A copy this version can't read any more.
            Err(_) => continue,
        };
        let body = store::run_summary(&run);
        let ended = if run.state.is_final() { "end:" } else { "" };
        let digest = hex::encode(Sha256::digest(body.to_string().as_bytes()));
        let mark = format!("{ended}{digest}");
        if before.as_deref() != Some(mark.as_str()) {
            out.push(Report { id, mark, body });
        }
    }
    Ok(out)
}

/// Open questions, and what became of those the account was told about.
fn approvals_to_send(db: &DbHandle, owner: &str) -> Result<Vec<Report>> {
    let waiting = {
        let conn = db.connect()?;
        ids(
            &conn,
            "SELECT a.id FROM flow_approvals a
             JOIN flow_runs r ON r.id = a.run_id
             JOIN flow_definitions d ON d.id = r.automation_id AND d.owner = r.owner
             WHERE a.owner = ?1 AND d.deleted_at IS NULL AND d.account_version IS NOT NULL
               AND a.account_sent IS NOT a.state
               AND (a.account_sent IS NOT NULL OR a.state = 'pending')
             ORDER BY a.created_at",
            owner,
        )?
    };
    let mut out = Vec::new();
    for id in waiting {
        let body = approvals::full(db, owner, &id)?;
        let mark = body["state"].as_str().unwrap_or("").to_string();
        out.push(Report { id, mark, body });
    }
    Ok(out)
}

/// The account may have it from here on, even if its answer gets lost.
fn on_its_way(db: &DbHandle, part: &[Report]) -> Result<()> {
    let conn = db.connect()?;
    for one in part {
        conn.execute(
            "UPDATE flow_approvals SET account_sent = '?' WHERE id = ?1 AND account_sent IS NULL",
            [&one.id],
        )?;
    }
    Ok(())
}

fn told(db: &DbHandle, kind: &str, part: &[Report]) -> Result<()> {
    let sql = match kind {
        "runs" => "UPDATE flow_runs SET account_sent = ?2 WHERE id = ?1",
        _ => "UPDATE flow_approvals SET account_sent = ?2 WHERE id = ?1",
    };
    let conn = db.connect()?;
    for one in part {
        conn.execute(sql, params![one.id, one.mark])?;
    }
    Ok(())
}
