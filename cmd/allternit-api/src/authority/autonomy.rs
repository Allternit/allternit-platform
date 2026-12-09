//! The stored kernel autonomy level (CONTRACT.md 4.2, 4.4; D2-15d).
//!
//! One level per account and [`super::kernel_scope`] (the receipt chain's scope), in
//! `kernel_autonomy` (migration V338). UI labels: Ask first / Balanced / Hands-off =
//! `ask_first` / `ask_risky` / `full`.
//!
//! * **Default.** No row, or any store error, reads as `ask_first` (the safe side). [`level_for`]
//!   is what `check` uses.
//! * **Human-only classes.** money, client_message, deploy, secret_new_host and irreversible are
//!   `HumanOnly` in `class_rule_in` before the level is looked at, so no level here can make them
//!   run without an `ApprovalTokenV1` a person approved. Deploys always ask.
//! * **Who may change it.** `PUT /api/v1/kernel/autonomy` takes a person's session only: the
//!   same two gates as `approval.resolve` ([`super::routes::machine_marker`], then the D16 person
//!   proof). A run token, agent credential, API key, MCP client, internal service token or the
//!   model's own shell (it holds only machine credentials) gets 403 and nothing changes.
//! * **Consent receipt first.** A change is one `BEGIN IMMEDIATE` transaction: append the consent
//!   receipt to the caller's chain, then upsert the row that points at it, then commit. No
//!   receipt, no change. The receipt uses the frozen `approval` kind (CONTRACT.md 11.2 has no
//!   `consent` kind) with `event: "consent"` and schema [`CONSENT_SCHEMA_ID`].
//! * **Presence (D2-15e).** Desktop's Electron main runs a Touch ID / Windows Hello prompt that
//!   names the new level, then sends `x-allternit-presence-proof` bound to `PUT`, [`ROUTE_PATH`]
//!   and the level ([`presence::verify_autonomy`]). [`presence_for`] reads it three ways:
//!   a proof that verifies for this method, path and level is `verified`; a proof that is there
//!   but does not verify (forged, expired, minted for another level, an approval proof, or no
//!   Desktop secret to check it with) is refused with 403 `presence_invalid` and nothing changes;
//!   no header is `absent` and the change goes on (Linux, or a computer without Touch ID / Hello,
//!   and web/phone sessions). The result is on the consent receipt (`presence`) and the row
//!   (`presence_proof` = 1 only when verified).
//!
//! `GET /api/v1/kernel/autonomy` answers `{ ok, level, set_at, consent_receipt_id }` for any
//! caller of the account (read-only; a run may read the level it runs under).

use std::sync::Arc;

use allternit_authority::policy::is_human_only;
use allternit_authority::{ActionClass, AuthorityError, AutonomyLevel, CallerKind, ReceiptKind};
use allternit_factory_engine::receipts::sign::ReceiptSigner;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::Serialize;
use serde_json::{json, Value};

use super::audit::{append_in_tx, ReceiptInput};
use super::{presence, tokens};
use crate::auth::AuthUser;
use crate::db::DbHandle;
use crate::enterprise_auth::CredentialContext;
use crate::subscription_routes::PersonProof;
use crate::AppState;

/// `schema_id` of the consent receipt a level change writes.
pub const CONSENT_SCHEMA_ID: &str = "allternit.os.AutonomyConsentV1";
/// `kernel_receipts.run_id` of a consent receipt (a column, not the chain key).
const CONSENT_RUN_ID: &str = "kernel:autonomy";
/// The level when nothing is stored (CONTRACT.md 4.4).
pub const DEFAULT_LEVEL: AutonomyLevel = AutonomyLevel::AskFirst;
/// The route a presence proof is bound to (Electron main signs the same path).
pub const ROUTE_PATH: &str = "/api/v1/kernel/autonomy";
/// The only method that changes the level; part of the signed presence data.
const PUT_METHOD: &str = "PUT";

/// What the PUT's presence proof said.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presence {
    /// A live proof for this method, path and level from Electron main.
    Verified,
    /// No proof header (no Touch ID / Hello on this computer, or not the Desktop window).
    Absent,
    /// A proof was sent and did not verify: the PUT is refused.
    Invalid,
}

impl Presence {
    pub fn as_str(self) -> &'static str {
        match self {
            Presence::Verified => "verified",
            Presence::Absent => "absent",
            Presence::Invalid => "invalid",
        }
    }
}

/// Read the presence header of a level change to `level`. `secret` is the per-launch Desktop
/// human-proof secret (`None` outside Desktop, where any proof sent is `Invalid`).
pub fn presence_for(headers: &HeaderMap, level: AutonomyLevel, secret: Option<&str>, now: i64) -> Presence {
    let Some(raw) = headers.get(presence::PRESENCE_PROOF_HEADER) else {
        return Presence::Absent;
    };
    // A header that is not visible ASCII is something sent, not nothing: refuse it.
    let Ok(proof) = raw.to_str().map(str::trim) else {
        return Presence::Invalid;
    };
    match secret {
        _ if proof.is_empty() => Presence::Absent,
        Some(secret) if presence::verify_autonomy(secret, proof, PUT_METHOD, ROUTE_PATH, level_str(level), now) => Presence::Verified,
        _ => Presence::Invalid,
    }
}

/// `ask_first`, `ask_risky` or `full`.
pub fn level_str(level: AutonomyLevel) -> &'static str {
    match level {
        AutonomyLevel::AskFirst => "ask_first",
        AutonomyLevel::AskRisky => "ask_risky",
        AutonomyLevel::Full => "full",
    }
}

pub fn parse_level(s: &str) -> Option<AutonomyLevel> {
    match s.trim() {
        "ask_first" => Some(AutonomyLevel::AskFirst),
        "ask_risky" => Some(AutonomyLevel::AskRisky),
        "full" => Some(AutonomyLevel::Full),
        _ => None,
    }
}

/// What GET and PUT answer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AutonomyState {
    pub level: &'static str,
    pub set_at: Option<String>,
    pub consent_receipt_id: Option<String>,
}

impl AutonomyState {
    fn default_level() -> Self {
        Self { level: level_str(DEFAULT_LEVEL), set_at: None, consent_receipt_id: None }
    }
}

/// The stored row for `(user_id, tenant)`, or `None`. A row whose level does not parse reads as
/// no row (the CHECK constraint makes that unreachable; fail toward `ask_first` anyway).
pub fn read(conn: &Connection, user_id: &str, tenant: &str) -> rusqlite::Result<Option<AutonomyState>> {
    let row: Option<(String, String, String)> = conn
        .query_row(
            "SELECT level, set_at, consent_receipt_id FROM kernel_autonomy WHERE owner_user_id = ?1 AND tenant = ?2",
            params![user_id, tenant],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    Ok(row.and_then(|(level, set_at, rid)| {
        parse_level(&level).map(|l| AutonomyState { level: level_str(l), set_at: Some(set_at), consent_receipt_id: Some(rid) })
    }))
}

/// The level `check` applies for this account and scope. Any store error is `ask_first`.
pub fn level_for(db: &DbHandle, user_id: &str, tenant: &str) -> AutonomyLevel {
    let Ok(conn) = db.connect() else { return DEFAULT_LEVEL };
    match read(&conn, user_id, tenant) {
        Ok(Some(s)) => parse_level(s.level).unwrap_or(DEFAULT_LEVEL),
        Ok(None) => DEFAULT_LEVEL,
        Err(e) => {
            tracing::warn!(error = %e, "kernel autonomy: store read failed, using ask_first");
            DEFAULT_LEVEL
        }
    }
}

/// The five classes no level touches, for the receipt (what the person consented to keep asking).
fn human_only_classes() -> Vec<&'static str> {
    use ActionClass::*;
    let all = [
        (Money, "money"),
        (ClientMessage, "client_message"),
        (Deploy, "deploy"),
        (SecretNewHost, "secret_new_host"),
        (Irreversible, "irreversible"),
    ];
    all.into_iter().filter(|(c, _)| is_human_only(*c)).map(|(_, n)| n).collect()
}

/// A person's level change. The caller has already proven a person's session.
pub struct Change<'a> {
    pub user_id: &'a str,
    pub tenant: &'a str,
    pub level: AutonomyLevel,
    /// `desktop`, `session` or `dev_bypass`: which person proof passed.
    pub person_proof: &'a str,
    /// True only when the PUT carried a presence proof that verified for this level
    /// ([`Presence::Verified`]); false = no proof came ([`Presence::Absent`]). An invalid proof
    /// never reaches here (the route refuses it).
    pub presence_proof: bool,
}

fn fail(what: &str, e: &dyn std::fmt::Display) -> AuthorityError {
    AuthorityError::kernel_unavailable(format!("kernel autonomy {what}: {e}"))
}

/// Write the consent receipt, then the level, in one transaction. Any receipt failure (no key,
/// broken chain, store down) returns the error and stores nothing.
pub fn set_with_consent(db: &DbHandle, signer: &ReceiptSigner, change: Change<'_>, now: DateTime<Utc>) -> Result<AutonomyState, AuthorityError> {
    let mut conn = db.connect().map_err(|e| fail("store", &e))?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| fail("begin", &e))?;
    let from = read(&tx, change.user_id, change.tenant).map_err(|e| fail("read", &e))?.map(|s| s.level).unwrap_or(level_str(DEFAULT_LEVEL));
    let to = level_str(change.level);
    let receipt_id = append_in_tx(
        &tx,
        signer,
        ReceiptInput {
            run_id: CONSENT_RUN_ID,
            principal: change.user_id,
            tenant: change.tenant,
            kind: ReceiptKind::Approval,
            schema_id: CONSENT_SCHEMA_ID,
            decision: "consent",
            payload: json!({
                "event": "consent", "subject": "autonomy_level", "from": from, "to": to,
                "caller_kind": "human", "person_proof": change.person_proof,
                "presence_proof": change.presence_proof,
                "presence": if change.presence_proof { Presence::Verified.as_str() } else { Presence::Absent.as_str() },
                "human_only_classes": human_only_classes(),
            }),
            idempotency_key: None,
        },
        now,
    )?;
    let set_at = tokens::ts(now);
    tx.execute(
        "INSERT INTO kernel_autonomy (owner_user_id, tenant, level, consent_receipt_id, presence_proof, set_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(owner_user_id, tenant) DO UPDATE SET
           level = excluded.level, consent_receipt_id = excluded.consent_receipt_id,
           presence_proof = excluded.presence_proof, set_at = excluded.set_at",
        params![change.user_id, change.tenant, to, receipt_id, change.presence_proof as i64, set_at],
    )
    .map_err(|e| fail("write", &e))?;
    tx.commit().map_err(|e| fail("commit", &e))?;
    Ok(AutonomyState { level: to, set_at: Some(set_at), consent_receipt_id: Some(receipt_id) })
}

fn proof_str(p: PersonProof) -> &'static str {
    match p {
        PersonProof::Desktop => "desktop",
        PersonProof::Session => "session",
        PersonProof::DevBypass => "dev_bypass",
    }
}

fn ok(s: AutonomyState) -> Response {
    (StatusCode::OK, Json(json!({ "ok": true, "level": s.level, "set_at": s.set_at, "consent_receipt_id": s.consent_receipt_id }))).into_response()
}

fn refuse(code: StatusCode, why: &str) -> Response {
    (code, Json(json!({ "ok": false, "error": why }))).into_response()
}

/// `GET /api/v1/kernel/autonomy`: `{ ok, level, set_at, consent_receipt_id }`; `ask_first` with
/// nulls when nothing is stored.
pub async fn get_handler(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>) -> Response {
    let (db, uid, tenant) = (state.db.clone(), user.user_id.clone(), super::kernel_scope(&user));
    let out = tokio::task::spawn_blocking(move || -> rusqlite::Result<Option<AutonomyState>> {
        let conn = db.connect()?;
        read(&conn, &uid, &tenant)
    })
    .await;
    match out {
        Ok(Ok(s)) => ok(s.unwrap_or_else(AutonomyState::default_level)),
        _ => refuse(StatusCode::SERVICE_UNAVAILABLE, "store_unavailable"),
    }
}

/// `PUT /api/v1/kernel/autonomy` `{ "level": "ask_first" | "ask_risky" | "full" }`. Person only; a
/// presence proof that does not verify is 403 `presence_invalid` (see [`presence_for`]);
/// consent receipt first.
pub async fn put_handler(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<CredentialContext>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let (caller, proof) = super::routes::caller_and_proof(&state, &headers, &user, credential.is_some()).await;
    let Some(proof) = proof.filter(|_| caller.kind == CallerKind::Human) else {
        tracing::warn!(kind = ?caller.kind, "kernel autonomy: refused a level change without a person's session");
        return refuse(StatusCode::FORBIDDEN, "person_required");
    };
    let Some(level) = body.get("level").and_then(Value::as_str).and_then(parse_level) else {
        return refuse(StatusCode::BAD_REQUEST, "invalid_body");
    };
    let seen = presence_for(&headers, level, crate::subscription_routes::desktop_proof_secret(), Utc::now().timestamp());
    if seen == Presence::Invalid {
        tracing::warn!(level = level_str(level), "kernel autonomy: refused a level change with a presence proof that does not verify");
        return refuse(StatusCode::FORBIDDEN, "presence_invalid");
    }
    let data_dir = state.db.path().parent().map(|p| p.to_path_buf()).unwrap_or_else(|| std::path::PathBuf::from("."));
    let signer = match tokens::kernel_signer(&data_dir) {
        Ok(s) => s,
        Err(e) => return super::routes::error_response(e),
    };
    let presence_proof = seen == Presence::Verified;
    let (db, uid, tenant) = (state.db.clone(), user.user_id.clone(), super::kernel_scope(&user));
    let out = tokio::task::spawn_blocking(move || {
        let change = Change { user_id: &uid, tenant: &tenant, level, person_proof: proof_str(proof), presence_proof };
        set_with_consent(&db, &signer, change, Utc::now())
    })
    .await;
    match out {
        Ok(Ok(s)) => ok(s),
        Ok(Err(e)) => super::routes::error_response(e),
        Err(e) => super::routes::error_response(AuthorityError::kernel_unavailable(format!("kernel task: {e}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    const USER: &str = "user_owner";
    const TENANT: &str = "default";

    fn signer() -> ReceiptSigner {
        ReceiptSigner::from_seed([7u8; 32])
    }

    fn t0() -> DateTime<Utc> {
        tokens::parse_ts("2026-12-05T12:00:00Z").unwrap()
    }

    fn change(level: AutonomyLevel) -> Change<'static> {
        Change { user_id: USER, tenant: TENANT, level, person_proof: "session", presence_proof: false }
    }

    #[test]
    fn default_is_ask_first_with_no_receipt() {
        let db = DbHandle::new_memory().unwrap();
        assert_eq!(read(&db.connect().unwrap(), USER, TENANT).unwrap(), None);
        assert_eq!(level_for(&db, USER, TENANT), AutonomyLevel::AskFirst);
    }

    #[test]
    fn a_level_change_writes_a_consent_receipt_before_the_row() {
        let db = DbHandle::new_memory().unwrap();
        let s = set_with_consent(&db, &signer(), change(AutonomyLevel::Full), t0()).unwrap();
        assert_eq!(s.level, "full");
        let rid = s.consent_receipt_id.clone().expect("the change names its consent receipt");
        let conn = db.connect().unwrap();
        let (kind, decision, schema, payload): (String, String, String, String) = conn
            .query_row(
                "SELECT kind, decision, schema_id, payload FROM kernel_receipts WHERE receipt_id = ?1",
                params![rid],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!((kind.as_str(), decision.as_str(), schema.as_str()), ("approval", "consent", CONSENT_SCHEMA_ID));
        let p: Value = serde_json::from_str(&payload).unwrap();
        assert_eq!((p["event"].as_str(), p["from"].as_str(), p["to"].as_str()), (Some("consent"), Some("ask_first"), Some("full")));
        assert!(p["human_only_classes"].as_array().unwrap().iter().any(|c| c == "deploy"));
        assert_eq!(read(&conn, USER, TENANT).unwrap(), Some(s));
        assert_eq!(level_for(&db, USER, TENANT), AutonomyLevel::Full);
        // Another account and another tenant are untouched.
        assert_eq!(level_for(&db, "someone_else", TENANT), AutonomyLevel::AskFirst);
        assert_eq!(level_for(&db, USER, "org_other"), AutonomyLevel::AskFirst);
    }

    #[test]
    fn no_receipt_no_change() {
        let db = DbHandle::new_memory().unwrap();
        let first = set_with_consent(&db, &signer(), change(AutonomyLevel::AskRisky), t0()).unwrap();
        // Break the chain head: the kernel refuses to extend it, so the level must not move.
        let c = db.connect().unwrap();
        c.execute_batch("DROP TRIGGER kernel_receipts_no_update").unwrap();
        c.execute("UPDATE kernel_receipts SET decision = 'tampered' WHERE receipt_id = ?1", params![first.consent_receipt_id]).unwrap();
        assert!(set_with_consent(&db, &signer(), change(AutonomyLevel::Full), t0()).is_err());
        assert_eq!(level_for(&db, USER, TENANT), AutonomyLevel::AskRisky);
    }

    async fn call(method: &str, extra: &[(&'static str, &'static str)], body: Option<Value>) -> (StatusCode, Value, Arc<AppState>, tempfile::TempDir) {
        let d = tempfile::tempdir().unwrap();
        let st = crate::test_helpers::app_state(d.path()).await;
        let app = super::super::routes::router().with_state(st.clone());
        let user = AuthUser { user_id: USER.into(), email: None, name: None, avatar_url: None, tenant_id: None, organization_id: None, organization_role: None, organization_slug: None };
        let mut r = Request::builder().method(method).uri(ROUTE_PATH).header("content-type", "application/json").extension(user);
        for (k, v) in extra {
            r = r.header(*k, *v);
        }
        let b = body.map(|b| Body::from(b.to_string())).unwrap_or_else(Body::empty);
        let resp = app.oneshot(r.body(b).unwrap()).await.unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null), st, d)
    }

    #[tokio::test]
    async fn get_answers_ask_first_when_nothing_is_stored() {
        let (s, v, _, _d) = call("GET", &[], None).await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(v["level"], "ask_first");
        assert!(v["set_at"].is_null() && v["consent_receipt_id"].is_null(), "{v}");
    }

    #[tokio::test]
    async fn a_put_with_a_run_or_machine_credential_is_forbidden_and_changes_nothing() {
        let machine: [&[(&'static str, &'static str)]; 4] = [
            &[("x-allternit-run-id", "run_1")],
            &[("x-allternit-agent-id", "agent_1")],
            &[("authorization", "Bearer atok_worker")],
            // A person's proof header does not rescue a run credential (the model's shell case).
            &[("x-allternit-run-id", "run_1"), ("x-allternit-human-proof", "desktop:guess")],
        ];
        for h in machine {
            let (s, v, st, _d) = call("PUT", h, Some(json!({ "level": "full" }))).await;
            assert_eq!(s, StatusCode::FORBIDDEN, "{h:?}");
            assert_eq!(v["error"], "person_required");
            assert_eq!(level_for(&st.db, USER, TENANT), AutonomyLevel::AskFirst);
            let n: i64 = st.db.connect().unwrap().query_row("SELECT COUNT(*) FROM kernel_autonomy", [], |r| r.get(0)).unwrap();
            assert_eq!(n, 0);
        }
    }

    // ---- D2-15e: presence proof verified / refused / absent ----

    const SECRET: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    /// The fixed vector from platform #3791 (Desktop main's presence.test.ts, D2-15e suite).
    const VECTOR_FULL: &str = "v1.1800000060.a233a2b1113c0f4dabd818eeba2e30bde2cb627d8e7775b33838aadef50365d6";
    const VECTOR_NOW: i64 = 1_800_000_000;

    fn with_proof(proof: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(presence::PRESENCE_PROOF_HEADER, proof.parse().unwrap());
        h
    }

    #[test]
    fn the_desktop_vector_verifies_for_its_level() {
        assert_eq!(presence_for(&with_proof(VECTOR_FULL), AutonomyLevel::Full, Some(SECRET), VECTOR_NOW), Presence::Verified);
    }

    #[test]
    fn a_proof_for_one_level_is_refused_for_another() {
        let h = with_proof(VECTOR_FULL);
        assert_eq!(presence_for(&h, AutonomyLevel::AskRisky, Some(SECRET), VECTOR_NOW), Presence::Invalid);
        assert_eq!(presence_for(&h, AutonomyLevel::AskFirst, Some(SECRET), VECTOR_NOW), Presence::Invalid);
        let risky = presence::mint_autonomy(SECRET, "PUT", ROUTE_PATH, "ask_risky", VECTOR_NOW + 60);
        assert_eq!(presence_for(&with_proof(&risky), AutonomyLevel::Full, Some(SECRET), VECTOR_NOW), Presence::Invalid);
        assert_eq!(presence_for(&with_proof(&risky), AutonomyLevel::AskRisky, Some(SECRET), VECTOR_NOW), Presence::Verified);
    }

    #[test]
    fn an_approval_proof_is_refused() {
        for id in ["full", "apr_1", ROUTE_PATH] {
            let approval = presence::mint(SECRET, id, VECTOR_NOW + 60);
            assert_eq!(presence_for(&with_proof(&approval), AutonomyLevel::Full, Some(SECRET), VECTOR_NOW), Presence::Invalid, "{id}");
        }
    }

    #[test]
    fn an_expired_proof_is_refused() {
        assert_eq!(presence_for(&with_proof(VECTOR_FULL), AutonomyLevel::Full, Some(SECRET), 1_800_000_061), Presence::Invalid);
    }

    #[test]
    fn no_proof_is_absent_and_a_proof_with_nothing_to_check_it_is_refused() {
        assert_eq!(presence_for(&HeaderMap::new(), AutonomyLevel::Full, Some(SECRET), VECTOR_NOW), Presence::Absent);
        assert_eq!(presence_for(&HeaderMap::new(), AutonomyLevel::Full, None, VECTOR_NOW), Presence::Absent);
        assert_eq!(presence_for(&with_proof("   "), AutonomyLevel::Full, Some(SECRET), VECTOR_NOW), Presence::Absent);
        // Not Desktop (no per-launch secret): a proof that cannot be checked is not trusted.
        assert_eq!(presence_for(&with_proof(VECTOR_FULL), AutonomyLevel::Full, None, VECTOR_NOW), Presence::Invalid);
        assert_eq!(presence_for(&with_proof("v1.9999999999.00"), AutonomyLevel::Full, Some(SECRET), VECTOR_NOW), Presence::Invalid);
    }

    fn receipt_payload(db: &DbHandle, rid: &str) -> Value {
        let p: String = db.connect().unwrap().query_row("SELECT payload FROM kernel_receipts WHERE receipt_id = ?1", params![rid], |r| r.get(0)).unwrap();
        serde_json::from_str(&p).unwrap()
    }

    fn row_presence(db: &DbHandle) -> i64 {
        db.connect().unwrap().query_row("SELECT presence_proof FROM kernel_autonomy WHERE owner_user_id = ?1 AND tenant = ?2", params![USER, TENANT], |r| r.get(0)).unwrap()
    }

    #[test]
    fn the_consent_receipt_says_verified_or_absent() {
        let db = DbHandle::new_memory().unwrap();
        let s = set_with_consent(&db, &signer(), change(AutonomyLevel::AskRisky), t0()).unwrap();
        let p = receipt_payload(&db, s.consent_receipt_id.as_deref().unwrap());
        assert_eq!((p["presence"].as_str(), p["presence_proof"].as_bool()), (Some("absent"), Some(false)));
        assert_eq!(row_presence(&db), 0);
        let verified = Change { presence_proof: true, ..change(AutonomyLevel::Full) };
        let s = set_with_consent(&db, &signer(), verified, t0()).unwrap();
        let p = receipt_payload(&db, s.consent_receipt_id.as_deref().unwrap());
        assert_eq!((p["presence"].as_str(), p["presence_proof"].as_bool()), (Some("verified"), Some(true)));
        assert_eq!(row_presence(&db), 1);
    }

    /// `x-allternit-human-proof` for the Desktop window, and the per-launch secret behind it.
    fn desktop_person() -> (&'static str, &'static str) {
        let header: &'static str = Box::leak(crate::subscription_routes::test_desktop_proof().into_boxed_str());
        let secret = crate::subscription_routes::desktop_proof_secret().expect("test_desktop_proof sets the secret");
        (header, secret)
    }

    fn live_proof(secret: &str, level: &str) -> &'static str {
        Box::leak(presence::mint_autonomy(secret, "PUT", ROUTE_PATH, level, Utc::now().timestamp() + 60).into_boxed_str())
    }

    #[tokio::test]
    async fn a_put_with_a_proof_that_does_not_verify_is_refused_and_changes_nothing() {
        let (person, secret) = desktop_person();
        let bad: [&'static str; 3] = [
            live_proof(secret, "ask_risky"),                                                             // minted for another level
            Box::leak(presence::mint(secret, "full", Utc::now().timestamp() + 60).into_boxed_str()),     // an approval proof
            Box::leak(presence::mint_autonomy(secret, "PUT", ROUTE_PATH, "full", Utc::now().timestamp() - 1).into_boxed_str()), // expired
        ];
        for proof in bad {
            let h = [("x-allternit-human-proof", person), (presence::PRESENCE_PROOF_HEADER, proof)];
            let (s, v, st, _d) = call("PUT", &h, Some(json!({ "level": "full" }))).await;
            assert_eq!(s, StatusCode::FORBIDDEN, "{proof}");
            assert_eq!(v, json!({ "ok": false, "error": "presence_invalid" }));
            assert_eq!(level_for(&st.db, USER, TENANT), AutonomyLevel::AskFirst);
            let conn = st.db.connect().unwrap();
            let rows: i64 = conn.query_row("SELECT COUNT(*) FROM kernel_autonomy", [], |r| r.get(0)).unwrap();
            let receipts: i64 = conn.query_row("SELECT COUNT(*) FROM kernel_receipts WHERE schema_id = ?1", params![CONSENT_SCHEMA_ID], |r| r.get(0)).unwrap();
            assert_eq!((rows, receipts), (0, 0), "no row and no consent receipt");
        }
    }

    #[tokio::test]
    async fn a_put_without_a_proof_goes_on_as_absent() {
        let (person, _) = desktop_person();
        let (s, v, st, _d) = call("PUT", &[("x-allternit-human-proof", person)], Some(json!({ "level": "ask_risky" }))).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        assert_eq!(level_for(&st.db, USER, TENANT), AutonomyLevel::AskRisky);
        let p = receipt_payload(&st.db, v["consent_receipt_id"].as_str().unwrap());
        assert_eq!(p["presence"], "absent");
        assert_eq!(row_presence(&st.db), 0);
    }

    #[tokio::test]
    async fn a_put_with_a_live_proof_for_its_level_is_recorded_as_verified() {
        let (person, secret) = desktop_person();
        let h = [("x-allternit-human-proof", person), (presence::PRESENCE_PROOF_HEADER, live_proof(secret, "full"))];
        let (s, v, st, _d) = call("PUT", &h, Some(json!({ "level": "full" }))).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        assert_eq!(level_for(&st.db, USER, TENANT), AutonomyLevel::Full);
        let p = receipt_payload(&st.db, v["consent_receipt_id"].as_str().unwrap());
        assert_eq!(p["presence"], "verified");
        assert_eq!(row_presence(&st.db), 1);
    }

    #[test]
    fn levels_round_trip_and_unknown_values_are_refused() {
        for l in [AutonomyLevel::AskFirst, AutonomyLevel::AskRisky, AutonomyLevel::Full] {
            assert_eq!(parse_level(level_str(l)), Some(l));
        }
        assert_eq!(parse_level("hands_off"), None);
        assert_eq!(parse_level("FULL"), None);
    }
}
