//! Trusted hosts (CONTRACT.md 4.2a D4, D5, D7, D9; D2-15d-scope B1).
//!
//! Hosts a person trusted from an approved network request, per account and
//! [`super::kernel_scope`], in `kernel_trusted_hosts` (migration V339). At Balanced and Hands-off
//! an https `http.get` / `http.post` to one of these hosts stops asking (the check condition is
//! wired in `check.rs`, step B2). This module is the store and the three routes.
//!
//! * **Host rules (D5).** [`normalize_trustable`]: https only, default port 443, a lowercased
//!   ASCII / punycode DNS name (the `url` crate) with any trailing dot removed. Never IP literals,
//!   `localhost`, `*.localhost`, `*.local`, `*.internal`, single-label names, or names over 253
//!   characters. Matching is exact, no wildcards. At most [`MAX_TRUSTED_HOSTS`] per scope.
//! * **Where a host comes from (D4).** Only `POST /api/v1/kernel/trusted-hosts { request_id }`
//!   adds one, and the host is read from the stored `approval_requests.action_payload`, never
//!   from the body. The request must be the caller's, tool `http.get` or `http.post` (class
//!   `network`), and already approved.
//! * **Who may change it (D7).** POST and DELETE take a person's session only, the same gates as
//!   the autonomy PUT ([`super::routes::caller_and_proof`] with `CallerKind::Human`), else 403
//!   `person_required`. GET answers any session of the account.
//! * **Consent receipt first (D7).** A change is one `BEGIN IMMEDIATE` transaction: append the
//!   consent receipt (kind `approval`, `event: "consent"`, `subject: "trusted_host"`, `op`), then
//!   insert or delete the row, then commit. No receipt, no change. A DELETE that finds no row
//!   writes no receipt.
//! * **Presence (D7).** Recorded `verified` / `absent`; a proof that does not verify is 403
//!   `presence_invalid`. Not required. The proof uses the autonomy presence format
//!   ([`presence::verify_autonomy`]): HMAC data
//!   `allternit.presence.autonomy.v1\n<METHOD>\n<path>\n<subject>\n<expires>`, where for POST the
//!   path is [`ROUTE_PATH`] and the subject is the `request_id`; for DELETE the path is
//!   `ROUTE_PATH/<host>` and the subject is the host. The path differs from the autonomy route, so
//!   an autonomy proof never verifies here and the other way round.
//! * **The kernel object's `trustHost` (D9).** [`trust_candidate`] gives the host a card may offer
//!   to trust: an eligible request whose host is not already trusted.

use std::sync::Arc;

use allternit_authority::{AuthorityError, CallerKind, ReceiptKind};
use allternit_factory_engine::receipts::sign::ReceiptSigner;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::Serialize;
use serde_json::{json, Value};

use super::audit::{append_in_tx, ReceiptInput};
use super::autonomy::Presence;
use super::{presence, tokens};
use crate::auth::AuthUser;
use crate::db::DbHandle;
use crate::enterprise_auth::CredentialContext;
use crate::subscription_routes::PersonProof;
use crate::AppState;

/// `schema_id` of the consent receipt an add or remove writes.
pub const CONSENT_SCHEMA_ID: &str = "allternit.os.TrustedHostConsentV1";
/// `kernel_receipts.run_id` of a consent receipt (a column, not the chain key).
const CONSENT_RUN_ID: &str = "kernel:trusted_hosts";
/// The most hosts one (account, tenant) may trust (D5).
pub const MAX_TRUSTED_HOSTS: i64 = 200;
/// The route; a presence proof is bound to it (DELETE: `ROUTE_PATH/<host>`).
pub const ROUTE_PATH: &str = "/api/v1/kernel/trusted-hosts";
/// The longest DNS name (D5).
const MAX_HOST_LEN: usize = 253;
/// The only tools whose host may be trusted (D4).
const TRUSTABLE_TOOLS: [&str; 2] = ["http.get", "http.post"];

/// Why a URL's host cannot be trusted (D5). The wire `reason` of 422 `host_not_trustable`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotTrustable {
    /// Not https.
    Http,
    /// An IPv4 or IPv6 literal.
    IpLiteral,
    /// `localhost`, `*.localhost`, `*.local`, `*.internal`, or a single-label name.
    PrivateName,
    /// A port other than 443.
    Port,
    /// Not a URL, no host, or a name over 253 characters.
    Unparseable,
}

impl NotTrustable {
    pub fn as_str(self) -> &'static str {
        match self {
            NotTrustable::Http => "http",
            NotTrustable::IpLiteral => "ip_literal",
            NotTrustable::PrivateName => "private_name",
            NotTrustable::Port => "port",
            NotTrustable::Unparseable => "unparseable",
        }
    }
}

/// The trustable host of `url` (D5), lowercased ASCII with no trailing dot, or why not.
pub fn normalize_trustable(url: &str) -> Result<String, NotTrustable> {
    let parsed = url::Url::parse(url.trim()).map_err(|_| NotTrustable::Unparseable)?;
    if parsed.scheme() != "https" {
        return Err(NotTrustable::Http);
    }
    // The url crate drops the scheme's default port, so `:443` reads as `None` here.
    if parsed.port().is_some() {
        return Err(NotTrustable::Port);
    }
    let domain = match parsed.host() {
        Some(url::Host::Domain(d)) => d,
        Some(url::Host::Ipv4(_)) | Some(url::Host::Ipv6(_)) => return Err(NotTrustable::IpLiteral),
        None => return Err(NotTrustable::Unparseable),
    };
    // Already lowercased and IDNA-mapped to punycode by the parser; lowercase again to be sure.
    let host = domain.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() || host.len() > MAX_HOST_LEN || !host.is_ascii() {
        return Err(NotTrustable::Unparseable);
    }
    let private = host == "localhost"
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host.ends_with(".internal")
        || !host.contains('.');
    if private {
        return Err(NotTrustable::PrivateName);
    }
    Ok(host)
}

/// A host as typed in a DELETE path: trimmed, lowercased, trailing dot removed. Not validated, so
/// any stored row can be removed.
fn path_host(raw: &str) -> String {
    raw.trim().trim_end_matches('.').to_ascii_lowercase()
}

/// True when `host` (already normalized) is trusted for `(owner, tenant)`. A store error is
/// `false` (the call asks, the safe side).
pub fn contains(conn: &Connection, owner: &str, tenant: &str, host: &str) -> bool {
    conn.query_row(
        "SELECT 1 FROM kernel_trusted_hosts WHERE owner_user_id = ?1 AND tenant = ?2 AND host = ?3",
        params![owner, tenant, host],
        |_| Ok(()),
    )
    .optional()
    .map(|r| r.is_some())
    .unwrap_or_else(|e| {
        tracing::warn!(error = %e, "kernel trusted hosts: store read failed, treating as not trusted");
        false
    })
}

/// The tool and URL of a `{tool, args}` action payload when the tool may have its host trusted.
fn trustable_url(action_payload: &Value) -> Option<(&str, Option<&str>)> {
    let tool = action_payload.get("tool").and_then(Value::as_str)?;
    TRUSTABLE_TOOLS.contains(&tool).then(|| (tool, action_payload.get("args").and_then(|a| a.get("url")).and_then(Value::as_str)))
}

/// D9: the host an approval card may offer to trust for this `{tool, args}` action payload:
/// `http.get` / `http.post` to a trustable https URL whose host is not trusted yet. `None`
/// otherwise.
pub fn trust_candidate(conn: &Connection, owner: &str, tenant: &str, action_payload: &Value) -> Option<String> {
    let (_, url) = trustable_url(action_payload)?;
    let host = normalize_trustable(url?).ok()?;
    (!contains(conn, owner, tenant, &host)).then_some(host)
}

/// One trusted host, as GET lists it and POST answers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TrustedHost {
    pub host: String,
    pub added_at: String,
    pub from_request_id: String,
    pub consent_receipt_id: String,
}

/// The caller's trusted hosts, sorted by host.
pub fn list(conn: &Connection, owner: &str, tenant: &str) -> rusqlite::Result<Vec<TrustedHost>> {
    let mut stmt = conn.prepare(
        "SELECT host, added_at, from_request_id, consent_receipt_id FROM kernel_trusted_hosts
         WHERE owner_user_id = ?1 AND tenant = ?2 ORDER BY host",
    )?;
    let rows = stmt.query_map(params![owner, tenant], |r| {
        Ok(TrustedHost { host: r.get(0)?, added_at: r.get(1)?, from_request_id: r.get(2)?, consent_receipt_id: r.get(3)? })
    })?;
    rows.collect()
}

/// Why an add was refused. Each maps to one wire status and code.
#[derive(Debug)]
pub enum AddError {
    RequestNotFound,
    NotNetwork,
    HostNotTrustable(NotTrustable),
    NotApproved,
    AlreadyTrusted,
    ListFull,
    Kernel(AuthorityError),
}

impl AddError {
    fn into_response(self) -> Response {
        match self {
            AddError::RequestNotFound => refuse(StatusCode::NOT_FOUND, "request_not_found"),
            AddError::NotNetwork => refuse(StatusCode::UNPROCESSABLE_ENTITY, "not_network"),
            AddError::HostNotTrustable(why) => (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({ "ok": false, "error": "host_not_trustable", "reason": why.as_str() })),
            )
                .into_response(),
            AddError::NotApproved => refuse(StatusCode::CONFLICT, "not_approved"),
            AddError::AlreadyTrusted => refuse(StatusCode::CONFLICT, "already_trusted"),
            AddError::ListFull => refuse(StatusCode::CONFLICT, "list_full"),
            AddError::Kernel(e) => super::routes::error_response(e),
        }
    }
}

fn fail(what: &str, e: &dyn std::fmt::Display) -> AuthorityError {
    AuthorityError::kernel_unavailable(format!("kernel trusted hosts {what}: {e}"))
}

/// The host request `request_id` asks to reach, when the caller may trust it (D4, D5).
fn host_from_request(conn: &Connection, owner: &str, request_id: &str) -> Result<String, AddError> {
    let row: Option<(String, String, String)> = conn
        .query_row(
            "SELECT action_class, action_payload, status FROM approval_requests WHERE request_id = ?1 AND owner_user_id = ?2",
            params![request_id, owner],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(|e| AddError::Kernel(fail("read request", &e)))?;
    // Another account's request reads as not found: no way to probe for other people's ids.
    let (class, payload, status) = row.ok_or(AddError::RequestNotFound)?;
    let payload: Value = serde_json::from_str(&payload).unwrap_or(Value::Null);
    let Some((_, url)) = trustable_url(&payload).filter(|_| class == "network") else {
        return Err(AddError::NotNetwork);
    };
    let host = normalize_trustable(url.unwrap_or("")).map_err(AddError::HostNotTrustable)?;
    if status != "approved" {
        return Err(AddError::NotApproved);
    }
    Ok(host)
}

/// A person's add. The caller has already proven a person's session.
pub struct Add<'a> {
    pub user_id: &'a str,
    pub tenant: &'a str,
    pub request_id: &'a str,
    /// `desktop`, `session` or `dev_bypass`: which person proof passed.
    pub person_proof: &'a str,
    /// Verified or absent; an invalid proof never reaches here (the route refuses it).
    pub presence: Presence,
}

/// A person's remove. The caller has already proven a person's session.
pub struct Remove<'a> {
    pub user_id: &'a str,
    pub tenant: &'a str,
    pub host: &'a str,
    pub person_proof: &'a str,
    pub presence: Presence,
}

fn consent_receipt(
    tx: &Connection,
    signer: &ReceiptSigner,
    user_id: &str,
    tenant: &str,
    payload: Value,
    now: DateTime<Utc>,
) -> Result<String, AuthorityError> {
    append_in_tx(
        tx,
        signer,
        ReceiptInput {
            run_id: CONSENT_RUN_ID,
            principal: user_id,
            tenant,
            kind: ReceiptKind::Approval,
            schema_id: CONSENT_SCHEMA_ID,
            decision: "consent",
            payload,
            idempotency_key: None,
        },
        now,
    )
}

/// Trust the host of an approved network request: in one transaction, check the request, the
/// duplicate and the cap, write the consent receipt, then the row. Any refusal or receipt failure
/// stores nothing.
pub fn add_with_consent(db: &DbHandle, signer: &ReceiptSigner, add: Add<'_>, now: DateTime<Utc>) -> Result<TrustedHost, AddError> {
    let mut conn = db.connect().map_err(|e| AddError::Kernel(fail("store", &e)))?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| AddError::Kernel(fail("begin", &e)))?;
    let host = host_from_request(&tx, add.user_id, add.request_id)?;
    if contains(&tx, add.user_id, add.tenant, &host) {
        return Err(AddError::AlreadyTrusted);
    }
    let count: i64 = tx
        .query_row(
            "SELECT COUNT(*) FROM kernel_trusted_hosts WHERE owner_user_id = ?1 AND tenant = ?2",
            params![add.user_id, add.tenant],
            |r| r.get(0),
        )
        .map_err(|e| AddError::Kernel(fail("count", &e)))?;
    if count >= MAX_TRUSTED_HOSTS {
        return Err(AddError::ListFull);
    }
    let receipt_id = consent_receipt(
        &tx,
        signer,
        add.user_id,
        add.tenant,
        json!({
            "event": "consent", "subject": "trusted_host", "op": "add", "host": host,
            "from_request_id": add.request_id, "caller_kind": "human", "person_proof": add.person_proof,
            "presence_proof": add.presence == Presence::Verified, "presence": add.presence.as_str(),
        }),
        now,
    )
    .map_err(AddError::Kernel)?;
    let added_at = tokens::ts(now);
    tx.execute(
        "INSERT INTO kernel_trusted_hosts (owner_user_id, tenant, host, from_request_id, consent_receipt_id, presence_proof, added_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![add.user_id, add.tenant, host, add.request_id, receipt_id, add.presence.as_str(), added_at],
    )
    .map_err(|e| AddError::Kernel(fail("write", &e)))?;
    tx.commit().map_err(|e| AddError::Kernel(fail("commit", &e)))?;
    Ok(TrustedHost { host, added_at, from_request_id: add.request_id.to_string(), consent_receipt_id: receipt_id })
}

/// Stop trusting a host. `Ok(false)` when there was no row (no receipt is written); otherwise the
/// consent receipt is written first, then the row is deleted, in one transaction.
pub fn remove_with_consent(db: &DbHandle, signer: &ReceiptSigner, rm: Remove<'_>, now: DateTime<Utc>) -> Result<bool, AuthorityError> {
    let mut conn = db.connect().map_err(|e| fail("store", &e))?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| fail("begin", &e))?;
    let from: Option<String> = tx
        .query_row(
            "SELECT from_request_id FROM kernel_trusted_hosts WHERE owner_user_id = ?1 AND tenant = ?2 AND host = ?3",
            params![rm.user_id, rm.tenant, rm.host],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| fail("read", &e))?;
    let Some(from_request_id) = from else {
        return Ok(false);
    };
    consent_receipt(
        &tx,
        signer,
        rm.user_id,
        rm.tenant,
        json!({
            "event": "consent", "subject": "trusted_host", "op": "remove", "host": rm.host,
            "from_request_id": from_request_id, "caller_kind": "human", "person_proof": rm.person_proof,
            "presence_proof": rm.presence == Presence::Verified, "presence": rm.presence.as_str(),
        }),
        now,
    )?;
    tx.execute(
        "DELETE FROM kernel_trusted_hosts WHERE owner_user_id = ?1 AND tenant = ?2 AND host = ?3",
        params![rm.user_id, rm.tenant, rm.host],
    )
    .map_err(|e| fail("delete", &e))?;
    tx.commit().map_err(|e| fail("commit", &e))?;
    Ok(true)
}

/// Read a write's presence header (see the module doc for what the proof is bound to).
pub fn presence_for(headers: &HeaderMap, method: &str, path: &str, subject: &str, secret: Option<&str>, now: i64) -> Presence {
    let Some(raw) = headers.get(presence::PRESENCE_PROOF_HEADER) else {
        return Presence::Absent;
    };
    let Ok(proof) = raw.to_str().map(str::trim) else {
        return Presence::Invalid;
    };
    match secret {
        _ if proof.is_empty() => Presence::Absent,
        Some(secret) if presence::verify_autonomy(secret, proof, method, path, subject, now) => Presence::Verified,
        _ => Presence::Invalid,
    }
}

fn proof_str(p: PersonProof) -> &'static str {
    match p {
        PersonProof::Desktop => "desktop",
        PersonProof::Session => "session",
        PersonProof::DevBypass => "dev_bypass",
    }
}

fn refuse(code: StatusCode, why: &str) -> Response {
    (code, Json(json!({ "ok": false, "error": why }))).into_response()
}

fn signer_for(state: &AppState) -> Result<Arc<ReceiptSigner>, AuthorityError> {
    let data_dir = state.db.path().parent().map(|p| p.to_path_buf()).unwrap_or_else(|| std::path::PathBuf::from("."));
    tokens::kernel_signer(&data_dir)
}

/// The two write gates: a person's session (else 403 `person_required`), then a presence proof
/// that is absent or verifies (else 403 `presence_invalid`).
async fn person_gate(
    state: &AppState,
    headers: &HeaderMap,
    user: &AuthUser,
    api_credential: bool,
    method: &str,
    path: &str,
    subject: &str,
) -> Result<(&'static str, Presence), Response> {
    let (caller, proof) = super::routes::caller_and_proof(state, headers, user, api_credential).await;
    let Some(proof) = proof.filter(|_| caller.kind == CallerKind::Human) else {
        tracing::warn!(kind = ?caller.kind, method, "kernel trusted hosts: refused a change without a person's session");
        return Err(refuse(StatusCode::FORBIDDEN, "person_required"));
    };
    let seen = presence_for(headers, method, path, subject, crate::subscription_routes::desktop_proof_secret(), Utc::now().timestamp());
    if seen == Presence::Invalid {
        tracing::warn!(method, "kernel trusted hosts: refused a change with a presence proof that does not verify");
        return Err(refuse(StatusCode::FORBIDDEN, "presence_invalid"));
    }
    Ok((proof_str(proof), seen))
}

/// `GET /api/v1/kernel/trusted-hosts`: `{ ok, hosts: [{ host, added_at, from_request_id,
/// consent_receipt_id }] }` for any session of the account.
pub async fn list_handler(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>) -> Response {
    let (db, uid, tenant) = (state.db.clone(), user.user_id.clone(), super::kernel_scope(&user));
    let out = tokio::task::spawn_blocking(move || -> rusqlite::Result<Vec<TrustedHost>> { list(&db.connect()?, &uid, &tenant) }).await;
    match out {
        Ok(Ok(hosts)) => (StatusCode::OK, Json(json!({ "ok": true, "hosts": hosts }))).into_response(),
        _ => refuse(StatusCode::SERVICE_UNAVAILABLE, "store_unavailable"),
    }
}

/// `POST /api/v1/kernel/trusted-hosts { request_id }`: trust the host of the caller's approved
/// `http.get` / `http.post` request. Person only; consent receipt first.
pub async fn add_handler(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<CredentialContext>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    // Gate the person before reading the body, so a machine caller learns nothing from it.
    let request_id = body.get("request_id").and_then(Value::as_str).map(str::trim).unwrap_or("").to_string();
    let (person_proof, presence) = match person_gate(&state, &headers, &user, credential.is_some(), "POST", ROUTE_PATH, &request_id).await {
        Ok(g) => g,
        Err(r) => return r,
    };
    if request_id.is_empty() {
        return refuse(StatusCode::BAD_REQUEST, "invalid_body");
    }
    let signer = match signer_for(&state) {
        Ok(s) => s,
        Err(e) => return super::routes::error_response(e),
    };
    let (db, uid, tenant) = (state.db.clone(), user.user_id.clone(), super::kernel_scope(&user));
    let out = tokio::task::spawn_blocking(move || {
        let add = Add { user_id: &uid, tenant: &tenant, request_id: &request_id, person_proof, presence };
        add_with_consent(&db, &signer, add, Utc::now())
    })
    .await;
    match out {
        Ok(Ok(h)) => (
            StatusCode::OK,
            Json(json!({ "ok": true, "host": h.host, "added_at": h.added_at, "consent_receipt_id": h.consent_receipt_id })),
        )
            .into_response(),
        Ok(Err(e)) => e.into_response(),
        Err(e) => super::routes::error_response(AuthorityError::kernel_unavailable(format!("kernel task: {e}"))),
    }
}

/// `DELETE /api/v1/kernel/trusted-hosts/:host`: `{ ok, removed }`. Person only; a receipt only
/// when a row was removed.
pub async fn remove_handler(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<CredentialContext>>,
    headers: HeaderMap,
    Path(raw_host): Path<String>,
) -> Response {
    let host = path_host(&raw_host);
    let path = format!("{ROUTE_PATH}/{host}");
    let (person_proof, presence) = match person_gate(&state, &headers, &user, credential.is_some(), "DELETE", &path, &host).await {
        Ok(g) => g,
        Err(r) => return r,
    };
    let signer = match signer_for(&state) {
        Ok(s) => s,
        Err(e) => return super::routes::error_response(e),
    };
    let (db, uid, tenant) = (state.db.clone(), user.user_id.clone(), super::kernel_scope(&user));
    let out = tokio::task::spawn_blocking(move || {
        let rm = Remove { user_id: &uid, tenant: &tenant, host: &host, person_proof, presence };
        remove_with_consent(&db, &signer, rm, Utc::now())
    })
    .await;
    match out {
        Ok(Ok(removed)) => (StatusCode::OK, Json(json!({ "ok": true, "removed": removed }))).into_response(),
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
        ReceiptSigner::from_seed([9u8; 32])
    }

    fn t0() -> DateTime<Utc> {
        tokens::parse_ts("2026-12-07T12:00:00Z").unwrap()
    }

    // ---- D5 host rules ----

    #[test]
    fn https_dns_names_on_443_are_trustable_and_normalized() {
        assert_eq!(normalize_trustable("https://api.example.com/v1?q=1"), Ok("api.example.com".into()));
        assert_eq!(normalize_trustable("https://API.Example.COM./x"), Ok("api.example.com".into()));
        assert_eq!(normalize_trustable("https://api.example.com:443/"), Ok("api.example.com".into()));
        assert_eq!(normalize_trustable("https://bücher.example/"), Ok("xn--bcher-kva.example".into()));
    }

    #[test]
    fn untrustable_hosts_say_why() {
        use NotTrustable::*;
        let cases = [
            ("http://api.example.com/", Http),
            ("ftp://api.example.com/", Http),
            ("https://api.example.com:8443/", Port),
            ("https://127.0.0.1/", IpLiteral),
            ("https://[::1]/", IpLiteral),
            ("https://0x7f.1/", IpLiteral),
            ("https://localhost/", PrivateName),
            ("https://app.localhost/", PrivateName),
            ("https://printer.local/", PrivateName),
            ("https://db.corp.internal/", PrivateName),
            ("https://intranet/", PrivateName),
            ("https://localhost./", PrivateName),
            ("not a url", Unparseable),
            ("", Unparseable),
        ];
        for (url, why) in cases {
            assert_eq!(normalize_trustable(url), Err(why), "{url}");
        }
        // Five 60-character labels + ".com" = 308 characters.
        let long = format!("https://{}.com/", ["a", "b", "c", "d", "e"].map(|c| c.repeat(60)).join("."));
        assert_eq!(normalize_trustable(&long), Err(Unparseable), "over 253 characters");
    }

    // ---- store ----

    /// An approval request row as `check` opens it for `{tool, args: {url}}`.
    fn insert_request(db: &DbHandle, id: &str, owner: &str, class: &str, tool: &str, url: &str, status: &str) {
        let payload = json!({ "args": { "url": url }, "tool": tool }).to_string();
        db.connect()
            .unwrap()
            .execute(
                "INSERT INTO approval_requests (request_id, owner_user_id, caller_kind, source_store, run_id, principal, assignee,
                   action_class, action_summary, action_payload, action_hash, deadline, attention_id, check_id, status, created_at)
                 VALUES (?1, ?2, 'run', 'kernel', 'run_1', 'run:run_1', 'owner', ?3, 'Run it', ?4, ?5,
                   '2026-12-07T12:05:00Z', 'att_1', 'chk_1', ?6, '2026-12-07T12:00:00Z')",
                params![id, owner, class, payload, format!("sha256:{}", "0".repeat(64)), status],
            )
            .unwrap();
    }

    fn add(db: &DbHandle, request_id: &str) -> Result<TrustedHost, AddError> {
        let a = Add { user_id: USER, tenant: TENANT, request_id, person_proof: "session", presence: Presence::Absent };
        add_with_consent(db, &signer(), a, t0())
    }

    fn consent_receipts(db: &DbHandle) -> i64 {
        db.connect()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM kernel_receipts WHERE schema_id = ?1", params![CONSENT_SCHEMA_ID], |r| r.get(0))
            .unwrap()
    }

    #[test]
    fn an_approved_network_request_adds_its_host_with_a_consent_receipt() {
        let db = DbHandle::new_memory().unwrap();
        insert_request(&db, "apr_1", USER, "network", "http.get", "https://API.example.com/data", "approved");
        let h = add(&db, "apr_1").unwrap();
        assert_eq!(h.host, "api.example.com");
        let conn = db.connect().unwrap();
        let (kind, payload): (String, String) = conn
            .query_row("SELECT kind, payload FROM kernel_receipts WHERE receipt_id = ?1", params![h.consent_receipt_id], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert_eq!(kind, "approval");
        let p: Value = serde_json::from_str(&payload).unwrap();
        assert_eq!((p["event"].as_str(), p["subject"].as_str(), p["op"].as_str()), (Some("consent"), Some("trusted_host"), Some("add")));
        assert_eq!((p["host"].as_str(), p["from_request_id"].as_str(), p["presence"].as_str()), (Some("api.example.com"), Some("apr_1"), Some("absent")));
        assert!(contains(&conn, USER, TENANT, "api.example.com"));
        assert!(!contains(&conn, USER, "org_other", "api.example.com"), "another tenant is untouched");
        assert!(!contains(&conn, "someone_else", TENANT, "api.example.com"), "another account is untouched");
        assert_eq!(list(&conn, USER, TENANT).unwrap(), vec![h]);
    }

    #[test]
    fn refusals_store_nothing_and_write_no_receipt() {
        let db = DbHandle::new_memory().unwrap();
        insert_request(&db, "apr_open", USER, "network", "http.get", "https://a.example.com/", "open");
        insert_request(&db, "apr_denied", USER, "network", "http.post", "https://b.example.com/", "denied");
        insert_request(&db, "apr_write", USER, "file_write", "file.write", "https://c.example.com/", "approved");
        insert_request(&db, "apr_md", USER, "network", "url_to_markdown", "https://d.example.com/", "approved");
        insert_request(&db, "apr_ip", USER, "network", "http.get", "https://10.0.0.1/", "approved");
        insert_request(&db, "apr_other", "someone_else", "network", "http.get", "https://e.example.com/", "approved");
        assert!(matches!(add(&db, "apr_open"), Err(AddError::NotApproved)));
        assert!(matches!(add(&db, "apr_denied"), Err(AddError::NotApproved)));
        assert!(matches!(add(&db, "apr_write"), Err(AddError::NotNetwork)));
        assert!(matches!(add(&db, "apr_md"), Err(AddError::NotNetwork)), "url_to_markdown is never trustable (D6)");
        assert!(matches!(add(&db, "apr_ip"), Err(AddError::HostNotTrustable(NotTrustable::IpLiteral))));
        assert!(matches!(add(&db, "apr_other"), Err(AddError::RequestNotFound)), "another account's request");
        assert!(matches!(add(&db, "apr_none"), Err(AddError::RequestNotFound)));
        assert_eq!(consent_receipts(&db), 0);
        assert!(list(&db.connect().unwrap(), USER, TENANT).unwrap().is_empty());
    }

    #[test]
    fn a_second_add_of_the_same_host_is_already_trusted() {
        let db = DbHandle::new_memory().unwrap();
        insert_request(&db, "apr_1", USER, "network", "http.get", "https://api.example.com/a", "approved");
        insert_request(&db, "apr_2", USER, "network", "http.post", "https://api.example.com./b", "approved");
        add(&db, "apr_1").unwrap();
        assert!(matches!(add(&db, "apr_2"), Err(AddError::AlreadyTrusted)));
        assert_eq!(consent_receipts(&db), 1);
    }

    #[test]
    fn the_list_stops_at_max_trusted_hosts() {
        let db = DbHandle::new_memory().unwrap();
        let conn = db.connect().unwrap();
        for i in 0..MAX_TRUSTED_HOSTS {
            conn.execute(
                "INSERT INTO kernel_trusted_hosts (owner_user_id, tenant, host, from_request_id, consent_receipt_id, added_at)
                 VALUES (?1, ?2, ?3, 'apr_x', 'rcpt_x', '2026-12-07T12:00:00Z')",
                params![USER, TENANT, format!("h{i}.example.com")],
            )
            .unwrap();
        }
        insert_request(&db, "apr_1", USER, "network", "http.get", "https://one-more.example.com/", "approved");
        assert!(matches!(add(&db, "apr_1"), Err(AddError::ListFull)));
        assert!(!contains(&conn, USER, TENANT, "one-more.example.com"));
        assert_eq!(consent_receipts(&db), 0);
    }

    #[test]
    fn remove_writes_a_receipt_only_when_a_row_went() {
        let db = DbHandle::new_memory().unwrap();
        insert_request(&db, "apr_1", USER, "network", "http.get", "https://api.example.com/", "approved");
        add(&db, "apr_1").unwrap();
        let rm = |host: &'static str| {
            remove_with_consent(&db, &signer(), Remove { user_id: USER, tenant: TENANT, host, person_proof: "session", presence: Presence::Absent }, t0())
        };
        assert!(!rm("nothere.example.com").unwrap());
        assert_eq!(consent_receipts(&db), 1, "no receipt for a remove that removed nothing");
        assert!(rm("api.example.com").unwrap());
        assert_eq!(consent_receipts(&db), 2);
        assert!(!contains(&db.connect().unwrap(), USER, TENANT, "api.example.com"));
    }

    #[test]
    fn trust_candidate_offers_only_new_eligible_hosts() {
        let db = DbHandle::new_memory().unwrap();
        let conn = db.connect().unwrap();
        let p = |tool: &str, url: &str| json!({ "tool": tool, "args": { "url": url } });
        assert_eq!(trust_candidate(&conn, USER, TENANT, &p("http.post", "https://api.example.com/x")), Some("api.example.com".into()));
        assert_eq!(trust_candidate(&conn, USER, TENANT, &p("http.get", "http://api.example.com/x")), None);
        assert_eq!(trust_candidate(&conn, USER, TENANT, &p("url_to_markdown", "https://api.example.com/x")), None);
        assert_eq!(trust_candidate(&conn, USER, TENANT, &json!({ "tool": "http.get", "args": {} })), None);
        insert_request(&db, "apr_1", USER, "network", "http.get", "https://api.example.com/", "approved");
        add(&db, "apr_1").unwrap();
        assert_eq!(trust_candidate(&conn, USER, TENANT, &p("http.get", "https://api.example.com/y")), None, "already trusted");
    }

    // ---- routes ----

    async fn call(
        method: &str,
        uri: &str,
        extra: &[(&'static str, &'static str)],
        body: Option<Value>,
        setup: impl FnOnce(&DbHandle),
    ) -> (StatusCode, Value, Arc<AppState>, tempfile::TempDir) {
        let d = tempfile::tempdir().unwrap();
        let st = crate::test_helpers::app_state(d.path()).await;
        setup(&st.db);
        let app = super::super::routes::router().with_state(st.clone());
        let user = AuthUser { user_id: USER.into(), email: None, name: None, avatar_url: None, tenant_id: None, organization_id: None, organization_role: None, organization_slug: None };
        let mut r = Request::builder().method(method).uri(uri).header("content-type", "application/json").extension(user);
        for (k, v) in extra {
            r = r.header(*k, *v);
        }
        let b = body.map(|b| Body::from(b.to_string())).unwrap_or_else(Body::empty);
        let resp = app.oneshot(r.body(b).unwrap()).await.unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null), st, d)
    }

    fn approved(db: &DbHandle) {
        insert_request(db, "apr_1", USER, "network", "http.get", "https://api.example.com/", "approved");
    }

    fn desktop_person() -> &'static str {
        Box::leak(crate::subscription_routes::test_desktop_proof().into_boxed_str())
    }

    #[tokio::test]
    async fn writes_from_a_run_or_machine_credential_are_person_required() {
        let machine: [&[(&'static str, &'static str)]; 4] = [
            &[("x-allternit-run-id", "run_1")],
            &[("x-allternit-agent-id", "agent_1")],
            &[("authorization", "Bearer atok_worker")],
            &[("x-allternit-run-id", "run_1"), ("x-allternit-human-proof", "desktop:guess")],
        ];
        for h in machine {
            let (s, v, st, _d) = call("POST", ROUTE_PATH, h, Some(json!({ "request_id": "apr_1" })), approved).await;
            assert_eq!((s, v["error"].as_str()), (StatusCode::FORBIDDEN, Some("person_required")), "{h:?}");
            assert!(!contains(&st.db.connect().unwrap(), USER, TENANT, "api.example.com"));
            let (s, v, _, _d) = call("DELETE", &format!("{ROUTE_PATH}/api.example.com"), h, None, |_| {}).await;
            assert_eq!((s, v["error"].as_str()), (StatusCode::FORBIDDEN, Some("person_required")), "{h:?}");
        }
    }

    #[tokio::test]
    async fn a_person_adds_lists_and_removes_a_host() {
        let person = desktop_person();
        let h = [("x-allternit-human-proof", person)];
        let (s, v, st, _d) = call("POST", ROUTE_PATH, &h, Some(json!({ "request_id": "apr_1" })), approved).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        assert_eq!(v["host"], "api.example.com");
        assert!(v["consent_receipt_id"].as_str().is_some() && v["added_at"].as_str().is_some(), "{v}");
        let app = super::super::routes::router().with_state(st.clone());
        let user = AuthUser { user_id: USER.into(), email: None, name: None, avatar_url: None, tenant_id: None, organization_id: None, organization_role: None, organization_slug: None };
        let again = Request::builder()
            .method("POST")
            .uri(ROUTE_PATH)
            .header("content-type", "application/json")
            .header("x-allternit-human-proof", person)
            .extension(user.clone())
            .body(Body::from(json!({ "request_id": "apr_1" }).to_string()))
            .unwrap();
        let resp = app.clone().oneshot(again).await.unwrap();
        assert_eq!(resp.status(), StatusCode::CONFLICT);
        let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap()["error"], "already_trusted");
        let get = Request::builder().method("GET").uri(ROUTE_PATH).extension(user.clone()).body(Body::empty()).unwrap();
        let resp = app.clone().oneshot(get).await.unwrap();
        let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
        let listed: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(listed["hosts"][0]["host"], "api.example.com");
        assert_eq!(listed["hosts"][0]["from_request_id"], "apr_1");
        let del = Request::builder()
            .method("DELETE")
            .uri(format!("{ROUTE_PATH}/API.example.com."))
            .header("x-allternit-human-proof", person)
            .extension(user)
            .body(Body::empty())
            .unwrap();
        let resp = app.oneshot(del).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(), json!({ "ok": true, "removed": true }));
        assert!(!contains(&st.db.connect().unwrap(), USER, TENANT, "api.example.com"));
    }

    #[tokio::test]
    async fn a_pending_request_is_not_approved_over_http() {
        let h = [("x-allternit-human-proof", desktop_person())];
        let (s, v, _, _d) = call("POST", ROUTE_PATH, &h, Some(json!({ "request_id": "apr_1" })), |db| {
            insert_request(db, "apr_1", USER, "network", "http.get", "https://api.example.com/", "open");
        })
        .await;
        assert_eq!((s, v["error"].as_str()), (StatusCode::CONFLICT, Some("not_approved")));
        let (s, v, _, _d) = call("POST", ROUTE_PATH, &h, Some(json!({ "request_id": "apr_1" })), |db| {
            insert_request(db, "apr_1", USER, "network", "http.get", "http://api.example.com/", "approved");
        })
        .await;
        assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(v, json!({ "ok": false, "error": "host_not_trustable", "reason": "http" }));
    }

    #[tokio::test]
    async fn a_presence_proof_that_does_not_verify_is_refused() {
        let person = desktop_person();
        let secret = crate::subscription_routes::desktop_proof_secret().expect("test_desktop_proof sets the secret");
        let later = Utc::now().timestamp() + 60;
        let wrong_subject: &'static str = Box::leak(presence::mint_autonomy(secret, "POST", ROUTE_PATH, "apr_2", later).into_boxed_str());
        let autonomy: &'static str = Box::leak(presence::mint_autonomy(secret, "PUT", super::super::autonomy::ROUTE_PATH, "full", later).into_boxed_str());
        for proof in [wrong_subject, autonomy] {
            let h = [("x-allternit-human-proof", person), (presence::PRESENCE_PROOF_HEADER, proof)];
            let (s, v, st, _d) = call("POST", ROUTE_PATH, &h, Some(json!({ "request_id": "apr_1" })), approved).await;
            assert_eq!((s, v["error"].as_str()), (StatusCode::FORBIDDEN, Some("presence_invalid")), "{proof}");
            assert_eq!(consent_receipts(&st.db), 0);
        }
        let good: &'static str = Box::leak(presence::mint_autonomy(secret, "POST", ROUTE_PATH, "apr_1", later).into_boxed_str());
        let h = [("x-allternit-human-proof", person), (presence::PRESENCE_PROOF_HEADER, good)];
        let (s, v, st, _d) = call("POST", ROUTE_PATH, &h, Some(json!({ "request_id": "apr_1" })), approved).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        let p: String = st.db.connect().unwrap().query_row("SELECT presence_proof FROM kernel_trusted_hosts", [], |r| r.get(0)).unwrap();
        assert_eq!(p, "verified");
    }
}
