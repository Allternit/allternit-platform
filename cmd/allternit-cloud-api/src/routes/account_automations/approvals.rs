//! Approvals a computer reported, and the signed yes that waits for it
//! (contract sections 6.1 to 6.5).
//!
//! The computer is the authority: it froze the actions, made the hash and
//! checks both again before anything goes out. This side keeps the first
//! report of an approval as it is, if its hashes fit its actions, checks the
//! person, the hash they saw and the one-decision rule, then signs.
//!
//! A text to a chat holds only the chat's id: its name is on the phone, and the
//! computer never sends it here. So nobody can say yes to one on this side.

use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, Method, StatusCode, Uri},
    response::IntoResponse,
};
use chrono::{DateTime, Duration, Utc};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use sqlx::PgConnection;

use super::{
    answer, bytes, canon, device, has_nul, new_id, parse, path_id, person, rfc3339, time, valid_id,
    Answer, Body, Refusal,
};
use crate::auth::dataplane_jwt::DataPlaneKeyPair;
use crate::auth::decision_jwt::{self, Decision};
use crate::ApiState;

const MAX_REPORT: usize = 100;
/// One approval, all of its texts included.
const MAX_DETAIL_BYTES: usize = 2 * 1024 * 1024;
const MAX_NOTE_CHARS: usize = 2000;
const LIST_LIMIT: i64 = 200;
const KEEP_DAYS: i64 = 30;
const STATES: [&str; 6] = [
    "pending",
    "approved",
    "rejected",
    "sent_back",
    "expired",
    "cancelled",
];
const RESULTS: [&str; 4] = ["applied", "expired", "refused_hash", "refused_state"];

/// Joins and conditions every read of a snapshot `s` goes through: its computer
/// is still this person's and not revoked, and its task was not deleted. A yes
/// to a text to a chat that was stored before those were refused counts as not
/// given, unless the computer has said already what it did with it.
const LIVE: &str = "JOIN runtime_devices r ON r.id = s.runtime_id AND r.user_id = s.user_id AND r.revoked_at IS NULL \
     LEFT JOIN automation_queued_decisions d ON d.approval_id = s.approval_id AND d.user_id = s.user_id AND d.runtime_id = s.runtime_id \
       AND NOT (d.result IS NULL AND d.approval->>'state' = 'approved' \
         AND jsonb_path_exists(d.approval, '$.items[*].action.chatId ? (@ != null)')) \
     WHERE s.user_id = $1 AND NOT EXISTS (SELECT 1 FROM account_automations a \
       WHERE a.id = s.automation_id AND a.user_id = s.user_id AND a.deleted_at IS NOT NULL)";

/// Tests sign with a fixed key, so they never race on the environment.
#[cfg(test)]
fn signing_key() -> Result<DataPlaneKeyPair, Refusal> {
    Ok(DataPlaneKeyPair::from_seed_bytes(&[7u8; 32]))
}

#[cfg(not(test))]
fn signing_key() -> Result<DataPlaneKeyPair, Refusal> {
    crate::auth::dataplane_jwt::key_pair_from_env().map_err(|error| {
        tracing::error!(%error, "account automations: no key to sign a decision with");
        Refusal::new("internal")
    })
}

#[derive(sqlx::FromRow)]
struct Row {
    detail: Value,
    counts: Value,
    state: String,
    runtime_id: String,
    jti: Option<String>,
    approval: Option<Value>,
    exp: Option<DateTime<Utc>>,
    result: Option<String>,
}

impl Row {
    /// The approval as the person should see it now. A waiting or used yes
    /// shows until the computer reports the new state itself; a yes that ran
    /// out or was refused does not count, so the approval can be reviewed again.
    fn now(&self, now: DateTime<Utc>) -> Value {
        if self.state == "pending" {
            let counts = match self.result.as_deref() {
                // A yes given for other content is no yes for this one.
                None => {
                    self.exp.is_some_and(|exp| exp > now)
                        && self
                            .approval
                            .as_ref()
                            .is_some_and(|a| a["hash"] == self.detail["hash"])
                }
                Some(result) => result == "applied",
            };
            if let Some(approval) = self.approval.as_ref().filter(|_| counts) {
                return approval.clone();
            }
        }
        let mut detail = self.detail.clone();
        let ended =
            self.state == "pending" && time(&detail["expiresAt"]).is_some_and(|end| end <= now);
        detail["state"] = json!(if ended {
            "expired"
        } else {
            self.state.as_str()
        });
        detail
    }

    /// `queued` of the decision that is showing, if there is one.
    fn queued(&self) -> Value {
        match (&self.jti, self.exp) {
            (Some(jti), Some(exp)) => json!({ "jti": jti, "validUntil": rfc3339(exp) }),
            _ => Value::Null,
        }
    }
}

async fn load(db: &mut PgConnection, user: &str, id: &str) -> Result<Option<Row>, Refusal> {
    let sql = format!(
        "SELECT s.detail, s.counts, s.state, s.runtime_id, d.jti, d.approval, d.exp, d.result \
         FROM automation_approval_snapshots s {LIVE} AND s.approval_id = $2"
    );
    let row = sqlx::query_as::<_, Row>(&sql)
        .bind(user)
        .bind(id)
        .fetch_optional(db)
        .await?;
    Ok(row)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Report {
    approvals: Vec<Value>,
}

struct Snapshot {
    id: String,
    automation_id: String,
    state: String,
    counts: Value,
    detail: Value,
}

/// Whether every hash is the one of what the report itself holds.
fn hashes_fit(raw: &Value, items: &[Value]) -> bool {
    let mut hashed = Vec::with_capacity(items.len());
    for item in items {
        let hash = canon::action_hash(&item["action"]);
        if item["actionHash"] != json!(hash) {
            return false;
        }
        hashed.push(json!({
            "effectId": item["effectId"], "stepId": item["stepId"], "actionHash": hash,
        }));
    }
    raw["hash"] == json!(canon::approval_hash(&raw["id"], &raw["runId"], &hashed))
}

fn holds(value: &Value, text: &str) -> bool {
    match value {
        Value::String(s) => s.contains(text),
        Value::Array(all) => all.iter().any(|one| holds(one, text)),
        Value::Object(fields) => fields.values().any(|one| holds(one, text)),
        _ => false,
    }
}

/// Whether one of its texts goes to a chat, which only the phone can name.
fn texts_a_chat(approval: &Value) -> bool {
    let items = approval["items"].as_array();
    items.is_some_and(|all| all.iter().any(|i| !i["action"]["chatId"].is_null()))
}

/// Whether an item is what it says it is, for the address in its action.
fn shows_its_action(item: &Value) -> bool {
    let action = &item["action"];
    if item["kind"] != action["type"] {
        return false;
    }
    let shown: Option<Vec<&str>> = item["display"]["recipients"]
        .as_array()
        .and_then(|all| all.iter().map(|r| r["address"].as_str()).collect());
    let Some(shown) = shown else {
        return false;
    };
    if action["type"] == "app" {
        return shown.iter().all(|one| holds(&action["args"], one));
    }
    let to = action["to"].as_str().or(action["chatId"].as_str());
    to.is_some_and(|to| shown == [to])
}

/// Check one reported approval. Nothing in it is cut short: what can't be kept
/// whole is refused. `runtimeId` becomes the runtime that signed the report.
fn snapshot(raw: Value, runtime: &str) -> Option<Snapshot> {
    if !raw.is_object() || has_nul(&raw) || raw.to_string().len() > MAX_DETAIL_BYTES {
        return None;
    }
    let id = raw["id"].as_str().filter(|id| valid_id(id, "apv_"))?;
    let automation_id = raw["automationId"]
        .as_str()
        .filter(|id| valid_id(id, "atm_"))?;
    raw["runId"].as_str().filter(|id| valid_id(id, "run_"))?;
    let state = raw["state"].as_str().filter(|s| STATES.contains(s))?;
    let title = raw["title"].as_str()?;
    if title.is_empty() || title.chars().count() > 200 {
        return None;
    }
    time(&raw["createdAt"])?;
    if !raw["expiresAt"].is_null() {
        time(&raw["expiresAt"])?;
    }
    let items = raw["items"].as_array().filter(|items| !items.is_empty())?;
    if !hashes_fit(&raw, items) || !items.iter().all(shows_its_action) {
        return None;
    }
    let (mut texts, mut calls, mut apps) = (0, 0, 0);
    for item in items {
        match item["kind"].as_str()? {
            "text" => texts += 1,
            "call" => calls += 1,
            "app" => apps += 1,
            _ => return None,
        }
    }
    let mut counts = Map::new();
    for (kind, n) in [("text", texts), ("call", calls), ("app", apps)] {
        if n > 0 {
            counts.insert(kind.to_string(), json!(n));
        }
    }
    let (id, automation_id, state) = (id.to_string(), automation_id.to_string(), state.to_string());
    let mut detail = raw;
    detail["runtimeId"] = json!(runtime);
    if state == "pending" {
        for key in ["decidedAt", "validUntil", "note"] {
            detail[key] = Value::Null;
        }
    }
    Some(Snapshot {
        id,
        automation_id,
        state,
        counts: Value::Object(counts),
        detail,
    })
}

pub(super) async fn report(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    method: Method,
    uri: Uri,
    body: Body,
) -> Answer {
    let body = bytes(body)?;
    let from = device(&state, &headers, &method, &uri, &body).await?;
    let report: Report = parse(&body)?;
    if report.approvals.len() > MAX_REPORT {
        return Err(Refusal::usage("at most 100 approvals in one report"));
    }
    let mut snapshots = Vec::with_capacity(report.approvals.len());
    for (index, raw) in report.approvals.into_iter().enumerate() {
        snapshots
            .push(snapshot(raw, &from.runtime).ok_or_else(|| {
                Refusal::usage(&format!("approvals[{index}] is not an approval"))
            })?);
    }
    let mut tx = state.db.begin().await?;
    for s in &snapshots {
        // What an approval shows is kept from its first report: the hash the
        // person says yes to must stay the hash of what they read. Later only
        // the state changes, with the time and note of the answer. Another
        // computer's approval is left alone, and a late report never reopens an
        // answered one.
        sqlx::query(
            "INSERT INTO automation_approval_snapshots AS s \
               (approval_id, user_id, runtime_id, automation_id, detail, counts, state) \
             VALUES ($1, $2, $3, $4, $5, $6, $7) \
             ON CONFLICT (approval_id) DO UPDATE SET \
               detail = CASE WHEN EXCLUDED.state = 'pending' THEN s.detail \
                 ELSE s.detail || jsonb_build_object('decidedAt', EXCLUDED.detail->'decidedAt', \
                   'validUntil', EXCLUDED.detail->'validUntil', 'note', EXCLUDED.detail->'note') END, \
               state = EXCLUDED.state, updated_at = now() \
             WHERE s.user_id = EXCLUDED.user_id AND s.runtime_id = EXCLUDED.runtime_id \
               AND s.automation_id = EXCLUDED.automation_id \
               AND (s.state = 'pending' OR EXCLUDED.state <> 'pending')",
        )
        .bind(&s.id)
        .bind(&from.user)
        .bind(&from.runtime)
        .bind(&s.automation_id)
        .bind(&s.detail)
        .bind(&s.counts)
        .bind(&s.state)
        .execute(&mut *tx)
        .await?;
    }
    // The texts of answered approvals don't stay on the account for good.
    let old = Utc::now() - Duration::days(KEEP_DAYS);
    sqlx::query(
        "DELETE FROM automation_approval_snapshots WHERE user_id = $1 AND state <> 'pending' AND updated_at < $2",
    )
    .bind(&from.user)
    .bind(old)
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM automation_queued_decisions WHERE user_id = $1 AND exp < $2")
        .bind(&from.user)
        .bind(old)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

#[derive(Deserialize)]
pub(super) struct ListQuery {
    state: Option<String>,
}

/// Rows without texts and without the hash, so a list can't approve anything.
pub(super) async fn list(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Query(query): Query<ListQuery>,
) -> Answer {
    let user = person(&state, &headers).await?;
    let sql = format!(
        "SELECT s.detail - 'items' AS detail, s.counts, s.state, s.runtime_id, \
           d.jti, d.approval - 'items' AS approval, d.exp, d.result \
         FROM automation_approval_snapshots s {LIVE} \
         ORDER BY (s.state = 'pending') DESC, s.updated_at DESC, s.approval_id LIMIT $2"
    );
    let rows: Vec<Row> = sqlx::query_as(&sql)
        .bind(&user)
        .bind(LIST_LIMIT)
        .fetch_all(&state.db)
        .await?;
    let now = Utc::now();
    let approvals: Vec<Value> = rows
        .iter()
        .map(|row| (row, row.now(now)))
        .filter(|(_, a)| query.state.is_none() || a["state"].as_str() == query.state.as_deref())
        .map(|(row, a)| {
            json!({
                "id": a["id"],
                "runId": a["runId"],
                "automationId": a["automationId"],
                "automationName": a["automationName"],
                "title": a["title"],
                "counts": row.counts,
                "createdAt": a["createdAt"],
                "expiresAt": a["expiresAt"],
                "state": a["state"],
            })
        })
        .collect();
    Ok(answer(StatusCode::OK, json!({ "approvals": approvals })))
}

pub(super) async fn fetch(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Answer {
    let user = person(&state, &headers).await?;
    path_id(&id, "apv_")?;
    let mut db = state.db.acquire().await?;
    let Some(row) = load(&mut db, &user, &id).await? else {
        return Err(Refusal::new("not_found"));
    };
    Ok(answer(
        StatusCode::OK,
        json!({ "approval": row.now(Utc::now()) }),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ask {
    decision: String,
    hash: String,
    note: Option<String>,
}

/// The only way to answer an approval while the computer is off: a person's
/// own session, with the hash of exactly what they were shown.
pub(super) async fn decide(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Body,
) -> Answer {
    let user = person(&state, &headers).await?;
    path_id(&id, "apv_")?;
    let ask: Ask = parse(&bytes(body)?)?;
    let decided = match ask.decision.as_str() {
        "approve" => "approved",
        "reject" => "rejected",
        "send_back" => "sent_back",
        _ => {
            return Err(Refusal::usage(
                "decision must be approve, reject or send_back",
            ))
        }
    };
    let note = ask
        .note
        .as_deref()
        .map(str::trim)
        .filter(|note| !note.is_empty());
    if note.is_some_and(|n| n.chars().count() > MAX_NOTE_CHARS || n.contains('\0')) {
        return Err(Refusal::usage("note holds at most 2000 characters"));
    }
    if decided == "sent_back" && note.is_none() {
        return Err(Refusal::usage("send_back needs a note"));
    }

    let mut tx = state.db.begin().await?;
    // Lock first, read second: the read must see a decision another request
    // stored while this one waited.
    let locked: Option<(String,)> = sqlx::query_as(
        "SELECT approval_id FROM automation_approval_snapshots WHERE approval_id = $1 AND user_id = $2 FOR UPDATE",
    )
    .bind(&id)
    .bind(&user)
    .fetch_optional(&mut *tx)
    .await?;
    if locked.is_none() {
        return Err(Refusal::new("not_found"));
    }
    let Some(row) = load(&mut tx, &user, &id).await? else {
        return Err(Refusal::new("not_found"));
    };
    if row.detail["hash"].as_str() != Some(ask.hash.as_str()) {
        return Err(Refusal::new("approval_changed"));
    }
    let now = Utc::now();
    let mut approval = row.now(now);
    match approval["state"].as_str().unwrap_or_default() {
        "pending" => {}
        "expired" => return Err(Refusal::new("approval_expired")),
        same if same == decided => {
            return Ok(answer(
                StatusCode::OK,
                json!({ "approval": approval, "queued": row.queued() }),
            ));
        }
        _ => return Err(Refusal::new("already_resolved")),
    }
    if decided == "sent_back" && approval["canSendBack"] != json!(true) {
        return Err(Refusal::usage("this approval can't be sent back"));
    }
    if decided == "approved" && texts_a_chat(&row.detail) {
        return Err(Refusal {
            status: StatusCode::CONFLICT,
            code: "recipient_unnamed",
            message: "Only your phone can say who this chat is with. Turn on your computer and open Allternit on your phone, then review this again.",
            details: None,
        });
    }

    // Whole seconds, so the token, the row and the answer name the same moment.
    let at = now.timestamp();
    let decided_at = DateTime::<Utc>::from_timestamp(at, 0).unwrap_or(now);
    let exp = decided_at + Duration::seconds(decision_jwt::TTL_SECS);
    let jti = new_id("dec_");
    approval["state"] = json!(decided);
    approval["decidedAt"] = json!(rfc3339(decided_at));
    approval["validUntil"] = json!(rfc3339(exp));
    approval["note"] = json!(note);
    let token = decision_jwt::sign(
        &signing_key()?,
        &Decision {
            user_id: &user,
            runtime_id: &row.runtime_id,
            jti: &jti,
            approval_id: &id,
            run_id: approval["runId"].as_str().unwrap_or_default(),
            hash: &ask.hash,
            shown: &canon::shown_hash(&row.detail),
            decision: &ask.decision,
            note,
            at,
        },
    );
    // Only a yes that ran out, was refused or was for other content can still be here (`Row::now`).
    sqlx::query("DELETE FROM automation_queued_decisions WHERE approval_id = $1 AND user_id = $2")
        .bind(&id)
        .bind(&user)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO automation_queued_decisions (jti, approval_id, user_id, runtime_id, token, approval, exp) \
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(&jti)
    .bind(&id)
    .bind(&user)
    .bind(&row.runtime_id)
    .bind(&token)
    .bind(&approval)
    .bind(exp)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(answer(
        StatusCode::ACCEPTED,
        json!({ "approval": approval, "queued": { "jti": jti, "validUntil": rfc3339(exp) } }),
    ))
}

/// The decisions waiting for the computer that asks, and nobody else's.
pub(super) async fn pull(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    method: Method,
    uri: Uri,
) -> Answer {
    let from = device(&state, &headers, &method, &uri, b"").await?;
    let sql = format!(
        "SELECT d.token FROM automation_approval_snapshots s {LIVE} \
         AND s.runtime_id = $2 AND d.result IS NULL AND d.exp > $3 ORDER BY d.exp, d.jti LIMIT 100"
    );
    let tokens: Vec<String> = sqlx::query_scalar(&sql)
        .bind(&from.user)
        .bind(&from.runtime)
        .bind(Utc::now())
        .fetch_all(&state.db)
        .await?;
    let decisions: Vec<Value> = tokens
        .into_iter()
        .map(|token| json!({ "token": token }))
        .collect();
    Ok(answer(StatusCode::OK, json!({ "decisions": decisions })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Outcome {
    result: String,
}

/// What the computer did with a decision. The first result stands.
pub(super) async fn result(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    method: Method,
    uri: Uri,
    Path(jti): Path<String>,
    body: Body,
) -> Answer {
    let body = bytes(body)?;
    let from = device(&state, &headers, &method, &uri, &body).await?;
    path_id(&jti, "dec_")?;
    let outcome: Outcome = parse(&body)?;
    if !RESULTS.contains(&outcome.result.as_str()) {
        return Err(Refusal::usage(
            "result must be applied, expired, refused_hash or refused_state",
        ));
    }
    let found = sqlx::query(
        "UPDATE automation_queued_decisions SET result = COALESCE(result, $4) \
         WHERE jti = $1 AND user_id = $2 AND runtime_id = $3",
    )
    .bind(&jti)
    .bind(&from.user)
    .bind(&from.runtime)
    .bind(&outcome.result)
    .execute(&state.db)
    .await?
    .rows_affected();
    if found == 0 {
        return Err(Refusal::new("not_found"));
    }
    Ok(StatusCode::NO_CONTENT.into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routes::test_support::{seed_runtime_device, test_state, MockGateway};
    use axum::{body::Body as Sent, http::Request, Router};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    /// The contract's own approval, with its first text to a chat instead of a number.
    fn to_a_chat() -> Value {
        let mut approval: Value = serde_json::from_str::<Value>(include_str!(
            "../../../../../docs/contracts/automation-tasks/fixtures/approval-text-3.json"
        ))
        .unwrap()["approval"]
            .take();
        let first = &mut approval["items"][0];
        first["action"] = json!({
            "type": "text", "from": "my_iphone", "phoneId": "p1", "chatId": "c1", "body": "Hi",
        });
        // The task's own list has a name for it. That is not the phone's.
        first["display"]["recipients"] = json!([{ "name": "Mom", "address": "c1" }]);
        first["actionHash"] = json!(canon::action_hash(&first["action"]));
        let hashed: Vec<Value> = approval["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| {
                json!({ "effectId": i["effectId"], "stepId": i["stepId"],
                        "actionHash": i["actionHash"] })
            })
            .collect();
        let hash = canon::approval_hash(&approval["id"], &approval["runId"], &hashed);
        approval["hash"] = json!(hash);
        approval
    }

    async fn call(
        app: &Router,
        request: axum::http::request::Builder,
        body: &Value,
    ) -> (u16, Value) {
        let body = match body {
            Value::Null => Sent::empty(),
            body => Sent::from(body.to_string()),
        };
        let answer = app
            .clone()
            .oneshot(request.body(body).unwrap())
            .await
            .unwrap();
        let status = answer.status().as_u16();
        let bytes = answer.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    #[tokio::test]
    async fn nobody_says_yes_here_to_a_chat_and_a_yes_from_before_is_not_handed_out() {
        let state = test_state(Arc::new(MockGateway::new(None, vec![]))).await;
        let sql = include_str!("../../../migrations_pg/209_account_automations.sql");
        sqlx::raw_sql(sql).execute(&state.db).await.unwrap();
        seed_runtime_device(&state.db, "rt_a", "user_a").await;
        let asked = snapshot(to_a_chat(), "rt_a").unwrap();
        sqlx::query(
            "INSERT INTO automation_approval_snapshots \
               (approval_id, user_id, runtime_id, automation_id, detail, counts, state) \
             VALUES ($1, 'user_a', 'rt_a', $2, $3, $4, 'pending')",
        )
        .bind(&asked.id)
        .bind(&asked.automation_id)
        .bind(&asked.detail)
        .bind(&asked.counts)
        .execute(&state.db)
        .await
        .unwrap();
        // Given before such a yes was refused.
        let mut yes = asked.detail.clone();
        yes["state"] = json!("approved");
        sqlx::query(
            "INSERT INTO automation_queued_decisions \
               (jti, approval_id, user_id, runtime_id, token, approval, exp) \
             VALUES ('dec_old', $1, 'user_a', 'rt_a', 'old', $2, now() + interval '1 hour')",
        )
        .bind(&asked.id)
        .bind(&yes)
        .execute(&state.db)
        .await
        .unwrap();

        let app = super::super::routes().with_state(state);
        let base = "/api/v1/account-automations";
        let pulled = || {
            let key = crate::routes::runtime_pairing::sha256_hex(b"token-of-rt_a");
            let (path, ts) = (format!("{base}/decisions"), Utc::now().timestamp());
            let sign = crate::routes::runtime_relay::sign_runtime_request;
            Request::get(&path)
                .header("x-allternit-runtime-id", "rt_a")
                .header("x-allternit-runtime-ts", ts.to_string())
                .header("x-allternit-runtime-sig", sign(&key, ts, "GET", &path, b""))
        };
        let (status, waiting) = call(&app, pulled(), &Value::Null).await;
        assert_eq!((status, &waiting["decisions"]), (200, &json!([])));

        let decide = |decision: &str| {
            let path = format!("{base}/approvals/{}/decision", asked.id);
            let request = Request::post(path).header("x-test-session-user", "user_a");
            let body = json!({ "decision": decision, "hash": asked.detail["hash"] });
            (request, body)
        };
        let (request, body) = decide("approve");
        let (status, answer) = call(&app, request, &body).await;
        assert_eq!(
            (status, &answer["error"]["code"]),
            (409, &json!("recipient_unnamed")),
            "{answer}"
        );
        // Don't send needs no name, and it reaches the computer.
        let (request, body) = decide("reject");
        let (status, answer) = call(&app, request, &body).await;
        assert_eq!(status, 202, "{answer}");
        let (_, waiting) = call(&app, pulled(), &Value::Null).await;
        assert_eq!(
            waiting["decisions"].as_array().unwrap().len(),
            1,
            "{waiting}"
        );
    }
}
