//! Pairing a user's own machines as remote computers (ACI P4).
//!
//! 1. In the Computers list the user asks for a pairing code
//!    (`POST /api/v1/computers/pairing-codes`, signed in). Codes are single
//!    use, expire in 10 minutes, and are stored hashed.
//! 2. On the machine, `allternit computer pair <code>` redeems it (the code
//!    response's `command` is `gizzi pair`, the one visible pairing command
//!    since step 2.10; the code itself is the screen-share step, `codeCommand`)
//!    (`POST /api/v1/computers/pair`, the code is the credential). It gets a
//!    mesh preauth key for the code's user (the same Headscale path as
//!    `/api/v1/mesh/enroll`), the computer's id, and a secret for its reports.
//! 3. Once the machine is on the mesh it reports its mesh address and whether
//!    its VNC server is up (`POST /api/v1/computers/paired/:id/report`, with
//!    the secret).
//! 4. Every one of the user's devices lists them
//!    (`GET /api/v1/computers/paired`) and mirrors them as `fabric` computers.
//!    Members of the organization that was active when the code was made see
//!    them too (`shared: true`).
//! 5. The Allternit Factory runs bots on a paired computer through its
//!    engine. `POST /api/v1/computers/paired/:id/peer-ticket` gives the owner
//!    or an organization member a short-lived data-plane JWT (`aud` = the
//!    computer id, scope `factory:peer`) that the computer's engine verifies
//!    against `GET /api/v1/auth/dp-jwks`.
//! 6. A cloud computer pairs itself: its allternit-api calls
//!    `POST /api/v1/computers/paired/self` with the runtime device token the
//!    computer was provisioned with. It gets the same credentials a code
//!    redemption gives, for a row owned by the instance's owner and linked to
//!    the instance (`provisioned_instance_id`). Calling again rotates the
//!    secret and mints a fresh mesh key for the same row. The row is deleted
//!    with the instance (`services::provisioning`).

use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use chrono::{DateTime, Duration, Utc};
use rand::Rng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::sync::Arc;

use crate::{ApiError, ApiState};

const CODE_TTL_MINUTES: i64 = 10;
/// Unambiguous characters (no 0/O, 1/I/L).
const CODE_ALPHABET: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";
pub const SECRET_HEADER: &str = "x-allternit-computer-secret";

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route("/api/v1/computers/pairing-codes", post(create_pairing_code))
        .route("/api/v1/computers/pair", post(redeem_pairing_code))
        .route("/api/v1/computers/paired", get(list_paired))
        .route("/api/v1/computers/paired/self", post(pair_self))
        // PATCH renames the whole machine (step 2.10, routes::computer_machines).
        .route(
            "/api/v1/computers/paired/:id",
            delete(remove_paired).patch(crate::routes::computer_machines::rename),
        )
        .route("/api/v1/computers/paired/:id/report", post(report))
        .route("/api/v1/computers/paired/:id/peer-ticket", post(peer_ticket))
}

/// Scope a peer ticket carries; the computer's engine accepts nothing else.
pub const PEER_SCOPE: &str = "factory:peer";
/// The port the computer's Factory engine takes peer calls on, forwarded over
/// the mesh by `allternit computers serve` beside VNC.
pub const PEER_PORT: u16 = 3019;

pub(crate) fn sha256_hex(value: &str) -> String {
    hex::encode(Sha256::digest(value.as_bytes()))
}

/// `XXXX-XXXX`: 31^8 ≈ 8.5e11 codes, single use, 10 minutes.
pub fn new_pairing_code() -> String {
    let mut rng = rand::thread_rng();
    let mut code = String::with_capacity(9);
    for i in 0..8 {
        if i == 4 {
            code.push('-');
        }
        code.push(CODE_ALPHABET[rng.gen_range(0..CODE_ALPHABET.len())] as char);
    }
    code
}

/// Codes are typed by hand: ignore case, spaces and dashes.
pub fn normalize_code(code: &str) -> String {
    let raw: String = code.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_uppercase()).collect();
    if raw.len() == 8 { format!("{}-{}", &raw[..4], &raw[4..]) } else { raw }
}

/// A mesh address is in the tailnet range 100.64.0.0/10.
pub fn is_mesh_ip(ip: &str) -> bool {
    match ip.parse::<std::net::Ipv4Addr>() {
        Ok(addr) => {
            let [a, b, ..] = addr.octets();
            a == 100 && (64..=127).contains(&b)
        }
        Err(_) => false,
    }
}

/// The signed-in user, or the owner of a paired runtime (desktop device
/// token), the same two credentials `/api/v1/mesh/enroll` accepts.
async fn signed_in_user(state: &ApiState, headers: &HeaderMap) -> Result<String, ApiError> {
    signed_in_caller(state, headers).await.map(|c| c.user_id)
}

/// Who is calling: the user, and the organization active for them (from the
/// Clerk session, or the one the paired runtime was approved under).
pub(crate) struct Caller {
    pub(crate) user_id: String,
    pub(crate) organization_id: Option<String>,
}

pub(crate) async fn signed_in_caller(state: &ApiState, headers: &HeaderMap) -> Result<Caller, ApiError> {
    Ok(signed_in_identity(state, headers).await?.0)
}

/// Return email only from the same authenticated workspace identity. A paired
/// computer token proves its owner ID but carries no verified email.
pub(crate) async fn signed_in_identity(state: &ApiState, headers: &HeaderMap) -> Result<(Caller, Option<String>), ApiError> {
    if let Some(token) = crate::routes::runtime_pairing::device_token_from_headers(headers) {
        let device = crate::routes::runtime_pairing::runtime_device_for_token(&state.db, token, None).await?;
        let organization_id: Option<String> =
            sqlx::query_scalar("SELECT organization_id FROM runtime_devices WHERE id = $1")
                .bind(&device.id)
                .fetch_optional(&state.db)
                .await?
                .flatten();
        return Ok((Caller { user_id: device.user_id, organization_id }, None));
    }
    let user = crate::auth::resolve_user_scoped(&state.db, headers, "compute").await?;
    let email = user.email.map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty());
    Ok((Caller { user_id: user.id, organization_id: user.organization_id }, email))
}

/// Whether `caller` may use a computer owned by `owner` under `org`: the
/// owner, or a member of the computer's organization.
pub(crate) fn may_use(caller: &Caller, owner: &str, org: Option<&str>) -> bool {
    caller.user_id == owner || (org.is_some() && caller.organization_id.as_deref() == org)
}

async fn create_pairing_code(State(state): State<Arc<ApiState>>, headers: HeaderMap) -> Result<Response, ApiError> {
    let caller = signed_in_caller(&state, &headers).await?;
    let code = new_pairing_code();
    let expires_at = Utc::now() + Duration::minutes(CODE_TTL_MINUTES);
    sqlx::query("INSERT INTO computer_pairing_codes (code_hash, user_id, expires_at, organization_id) VALUES ($1, $2, $3, $4)")
        .bind(sha256_hex(&code))
        .bind(&caller.user_id)
        .bind(expires_at)
        .bind(&caller.organization_id)
        .execute(&state.db)
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(serde_json::json!({
            "code": code,
            "expiresAt": expires_at.to_rfc3339(),
            // The one visible pairing command (gate G1, step 2.10): `gizzi
            // pair` makes the computer's console row by itself. The code is
            // only for the optional screen-share step (`codeCommand`).
            "command": "gizzi pair",
            "installCommand": "npm install -g @allternit/gizzi-code",
            "codeCommand": format!("allternit computer pair {code}"),
        })),
    )
        .into_response())
}

#[derive(Deserialize)]
struct RedeemBody {
    code: String,
    name: String,
    #[serde(default)]
    os: Option<String>,
    /// ~/.allternit/machine-id, hostname and `<os>-<arch>` (step 2.10): the
    /// same machine key runtime pairing sends, so the console shows this
    /// computer and its Desktop / `gizzi pair` runtime as one row. Old CLIs
    /// send none.
    #[serde(default, rename = "machineId")]
    machine_id: Option<String>,
    #[serde(default)]
    hostname: Option<String>,
    #[serde(default)]
    platform: Option<String>,
}

fn short(raw: Option<String>, max: usize) -> Option<String> {
    raw.map(|v| v.trim().chars().take(max).collect::<String>()).filter(|v| !v.is_empty())
}

async fn redeem_pairing_code(State(state): State<Arc<ApiState>>, Json(body): Json<RedeemBody>) -> Result<Response, ApiError> {
    let code_hash = sha256_hex(&normalize_code(&body.code));
    // Claim the code atomically: only an unused, unexpired code works, once.
    let claimed: Option<(String, Option<String>)> = sqlx::query_as(
        "UPDATE computer_pairing_codes SET used_at = now()
         WHERE code_hash = $1 AND used_at IS NULL AND expires_at > now()
         RETURNING user_id, organization_id",
    )
    .bind(&code_hash)
    .fetch_optional(&state.db)
    .await?;
    let Some((user_id, organization_id)) = claimed else {
        return Err(ApiError::Unauthorized("That pairing code is wrong, used, or expired. Make a new one in Computers.".into()));
    };
    let Some(mesh) = &state.mesh_service else {
        return Err(ApiError::ServiceUnavailable("The Allternit mesh isn't configured on this server.".into()));
    };
    let enrollment = mesh
        .enroll(&user_id)
        .await
        .map_err(|e| ApiError::ServiceUnavailable(format!("Couldn't get a mesh key: {e}")))?;

    let name: String = body.name.trim().chars().take(80).collect();
    let name = if name.is_empty() { "Remote computer".to_string() } else { name };
    let os = body.os.map(|o| o.trim().chars().take(32).collect::<String>()).filter(|o| !o.is_empty());
    let id = format!("pc_{}", uuid::Uuid::new_v4().simple());
    let secret = hex::encode(rand::thread_rng().gen::<[u8; 32]>());
    let machine_id = crate::routes::runtime_pairing::clean_machine_id(body.machine_id.as_deref());
    // Link the runtime device of the same machine now (Desktop or `gizzi
    // pair` already ran there); the console also groups by machine key.
    let runtime_device_id: Option<String> = match machine_id.as_deref() {
        Some(mid) => {
            sqlx::query_scalar(
                "SELECT id FROM runtime_devices
                 WHERE user_id = $1 AND machine_id = $2 AND revoked_at IS NULL
                   AND runtime_type IN ('desktop', 'vps', 'ao')
                 ORDER BY (runtime_type = 'desktop') DESC, created_at DESC LIMIT 1",
            )
            .bind(&user_id)
            .bind(mid)
            .fetch_optional(&state.db)
            .await?
        }
        None => None,
    };
    sqlx::query(
        "INSERT INTO paired_computers (id, user_id, name, os, secret_hash, organization_id, machine_id, hostname, platform, runtime_device_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
    )
    .bind(&id)
    .bind(&user_id)
    .bind(&name)
    .bind(&os)
    .bind(sha256_hex(&secret))
    .bind(&organization_id)
    .bind(&machine_id)
    .bind(short(body.hostname, 255))
    .bind(short(body.platform, 64))
    .bind(&runtime_device_id)
    .execute(&state.db)
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(serde_json::json!({
            "computerId": id,
            "secret": secret,
            "controlUrl": enrollment.control_url,
            "authKey": enrollment.auth_key,
            "authKeyExpiresAt": enrollment.expires_at.to_rfc3339(),
        })),
    )
        .into_response())
}

/// How a cloud computer is listed among paired computers.
pub const CLOUD_COMPUTER_NAME: &str = "Cloud computer";

/// A cloud computer pairs itself (see the module doc, step 6). Only the
/// runtime device of a live provisioned instance may call this; anything
/// else is refused.
async fn pair_self(State(state): State<Arc<ApiState>>, headers: HeaderMap) -> Result<Response, ApiError> {
    let Some(token) = crate::routes::runtime_pairing::device_token_from_headers(&headers) else {
        return Err(ApiError::Unauthorized("a cloud computer pairs itself with its runtime device token".into()));
    };
    let device = crate::routes::runtime_pairing::runtime_device_for_token(&state.db, token, None).await?;
    let instance: Option<(String, String, String)> = sqlx::query_as(
        "SELECT id, user_id, status FROM provisioned_instances WHERE device_id = $1 ORDER BY created_at DESC LIMIT 1",
    )
    .bind(&device.id)
    .fetch_optional(&state.db)
    .await?;
    let Some((instance_id, owner, status)) = instance else {
        return Err(ApiError::Forbidden("only an Allternit cloud computer can pair itself; pair other computers with a code".into()));
    };
    if matches!(status.as_str(), "deleted" | "error") {
        return Err(ApiError::Forbidden(format!("this cloud computer is {status}, so it can't be paired")));
    }
    let organization_id: Option<String> =
        sqlx::query_scalar("SELECT organization_id FROM runtime_devices WHERE id = $1")
            .bind(&device.id)
            .fetch_optional(&state.db)
            .await?
            .flatten();
    let Some(mesh) = &state.mesh_service else {
        return Err(ApiError::ServiceUnavailable("The Allternit mesh isn't configured on this server.".into()));
    };
    let enrollment = mesh
        .enroll(&owner)
        .await
        .map_err(|e| ApiError::ServiceUnavailable(format!("Couldn't get a mesh key: {e}")))?;

    let secret = hex::encode(rand::thread_rng().gen::<[u8; 32]>());
    // One row per instance: a second call (a reinstalled image, lost
    // credentials) keeps the row and its id and rotates the secret.
    let id: String = sqlx::query_scalar(
        "INSERT INTO paired_computers (id, user_id, name, os, secret_hash, organization_id, provisioned_instance_id)
         VALUES ($1, $2, $3, 'linux', $4, $5, $6)
         ON CONFLICT (provisioned_instance_id) DO UPDATE
           SET secret_hash = EXCLUDED.secret_hash, user_id = EXCLUDED.user_id, organization_id = EXCLUDED.organization_id
         RETURNING id",
    )
    .bind(format!("pc_{}", uuid::Uuid::new_v4().simple()))
    .bind(&owner)
    .bind(CLOUD_COMPUTER_NAME)
    .bind(sha256_hex(&secret))
    .bind(&organization_id)
    .bind(&instance_id)
    .fetch_one(&state.db)
    .await?;
    tracing::info!(computer = %id, instance = %instance_id, "cloud computer paired itself");
    Ok((
        StatusCode::CREATED,
        Json(serde_json::json!({
            "computerId": id,
            "secret": secret,
            "name": CLOUD_COMPUTER_NAME,
            "cloudUrl": public_api_url(),
            "controlUrl": enrollment.control_url,
            "authKey": enrollment.auth_key,
            "authKeyExpiresAt": enrollment.expires_at.to_rfc3339(),
        })),
    )
        .into_response())
}

/// The public address of this API, which the computer reports to.
fn public_api_url() -> String {
    std::env::var("ALLTERNIT_PUBLIC_API_URL")
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "https://api.allternit.com".to_string())
}

#[derive(Deserialize)]
struct ReportBody {
    #[serde(rename = "meshIp")]
    mesh_ip: String,
    #[serde(rename = "vncReady", default)]
    vnc_ready: bool,
    #[serde(default)]
    name: Option<String>,
    /// Optional `HostSnapshot` (computers console D4). Old computers send
    /// none; a bad one is skipped and never fails the report.
    #[serde(rename = "hostSample", default)]
    host_sample: Option<serde_json::Value>,
}

async fn report(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<String>,
    connect: Option<axum::extract::ConnectInfo<std::net::SocketAddr>>,
    headers: HeaderMap,
    Json(body): Json<ReportBody>,
) -> Result<Response, ApiError> {
    let secret = headers.get(SECRET_HEADER).and_then(|v| v.to_str().ok()).unwrap_or_default();
    if secret.is_empty() {
        return Err(ApiError::Unauthorized("missing computer secret".into()));
    }
    if !is_mesh_ip(&body.mesh_ip) {
        return Err(ApiError::BadRequest("meshIp must be an Allternit mesh address (100.64.0.0/10)".into()));
    }
    let name = body.name.map(|n| n.trim().chars().take(80).collect::<String>()).filter(|n| !n.is_empty());
    let updated = sqlx::query(
        "UPDATE paired_computers SET mesh_ip = $3, vnc_ready = $4, name = COALESCE($5, name), last_seen_at = now()
         WHERE id = $1 AND secret_hash = $2",
    )
    .bind(&id)
    .bind(sha256_hex(secret))
    .bind(&body.mesh_ip)
    .bind(body.vnc_ready)
    .bind(&name)
    .execute(&state.db)
    .await?;
    if updated.rows_affected() == 0 {
        return Err(ApiError::Unauthorized("unknown computer or wrong secret".into()));
    }
    if let Some(mut sample) = body.host_sample.filter(|v| !v.is_null()) {
        // Control (D8): the report's own address is the public IP of a LAN sample.
        crate::routes::computer_metrics::stamp_public_ip(
            &mut sample,
            None,
            crate::services::api_keys::client_ip(&headers, connect.map(|c| c.0)),
        );
        crate::routes::computer_metrics::store_sample(
            &state.db,
            crate::routes::computer_metrics::KIND_PAIRED,
            &id,
            &sample,
            Utc::now(),
        )
        .await;
    }
    Ok(Json(serde_json::json!({ "ok": true })).into_response())
}

#[derive(Serialize, sqlx::FromRow)]
struct PairedComputer {
    id: String,
    name: String,
    os: Option<String>,
    mesh_ip: Option<String>,
    vnc_ready: bool,
    created_at: DateTime<Utc>,
    last_seen_at: Option<DateTime<Utc>>,
    /// Paired by someone else in the caller's organization.
    shared: bool,
    /// One of the account's cloud computers, paired by itself. It takes
    /// Factory peer calls over the mesh; its screen is not served there.
    cloud_computer: bool,
    /// LAN facts from the newest heartbeat sample of the machine (its paired
    /// row or its runtime) that carried them: MAC, subnet and public IP
    /// (Control plan D8). Runtimes mirror them (`/computers/remote/sync`) to
    /// pick a Wake-on-LAN host. Null when never reported.
    lan_mac: Option<String>,
    lan_subnet: Option<String>,
    lan_public_ip: Option<String>,
}

async fn list_paired(State(state): State<Arc<ApiState>>, headers: HeaderMap) -> Result<Response, ApiError> {
    let caller = signed_in_caller(&state, &headers).await?;
    let computers: Vec<PairedComputer> = sqlx::query_as(
        "SELECT pc.id, pc.name, pc.os, pc.mesh_ip, pc.vnc_ready, pc.created_at, pc.last_seen_at, pc.user_id <> $1 AS shared,
                pc.provisioned_instance_id IS NOT NULL AS cloud_computer,
                lan.lan_mac, lan.lan_subnet, lan.lan_public_ip
         FROM paired_computers pc
         LEFT JOIN LATERAL (
             SELECT s.snapshot->'lan'->>'mac' AS lan_mac,
                    s.snapshot->'lan'->>'subnet' AS lan_subnet,
                    s.snapshot->'lan'->>'publicIp' AS lan_public_ip
             FROM computer_metric_samples s
             WHERE s.resolution_secs = 60 AND s.snapshot->'lan' IS NOT NULL
               AND ((s.computer_kind = 'paired' AND s.computer_id = pc.id)
                 OR (s.computer_kind = 'device' AND s.computer_id = pc.runtime_device_id))
             ORDER BY s.ts DESC LIMIT 1
         ) lan ON true
         WHERE pc.user_id = $1 OR (pc.organization_id IS NOT NULL AND pc.organization_id = $2)
         ORDER BY pc.created_at",
    )
    .bind(&caller.user_id)
    .bind(&caller.organization_id)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(serde_json::json!({ "computers": computers })).into_response())
}

/// A short-lived ticket for the computer's Factory engine (see the module
/// doc, step 5). Only the owner or a member of the computer's organization
/// gets one, and only once the computer has reported a mesh address.
async fn peer_ticket(State(state): State<Arc<ApiState>>, Path(id): Path<String>, headers: HeaderMap) -> Result<Response, ApiError> {
    let caller = signed_in_caller(&state, &headers).await?;
    let row: Option<(String, Option<String>, Option<String>)> =
        sqlx::query_as("SELECT user_id, organization_id, mesh_ip FROM paired_computers WHERE id = $1")
            .bind(&id)
            .fetch_optional(&state.db)
            .await?;
    // Someone else's computer answers like a missing one.
    let Some((_, _, mesh_ip)) = row.filter(|(owner, org, _)| may_use(&caller, owner, org.as_deref())) else {
        return Err(ApiError::NotFound("no such paired computer".into()));
    };
    let Some(mesh_ip) = mesh_ip else {
        return Err(ApiError::Conflict(
            "That computer hasn't joined the mesh yet. Check that `allternit computers serve` is running on it.".into(),
        ));
    };
    let ticket = crate::auth::dataplane_jwt::mint(&caller.user_id, &id, PEER_SCOPE)?;
    let expires_in = crate::auth::dataplane_jwt::ttl_secs_from_env();
    Ok(Json(serde_json::json!({
        "ticket": ticket,
        "computerId": id,
        "meshIp": mesh_ip,
        "peerPort": PEER_PORT,
        "expiresIn": expires_in,
    }))
    .into_response())
}

async fn remove_paired(State(state): State<Arc<ApiState>>, Path(id): Path<String>, headers: HeaderMap) -> Result<Response, ApiError> {
    let user_id = signed_in_user(&state, &headers).await?;
    let removed = sqlx::query("DELETE FROM paired_computers WHERE id = $1 AND user_id = $2")
        .bind(&id)
        .bind(&user_id)
        .execute(&state.db)
        .await?;
    if removed.rows_affected() == 0 {
        return Err(ApiError::NotFound("no such paired computer".into()));
    }
    Ok(StatusCode::NO_CONTENT.into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_readable_and_normalize() {
        let code = new_pairing_code();
        assert_eq!(code.len(), 9);
        assert_eq!(&code[4..5], "-");
        assert!(code.chars().filter(|c| *c != '-').all(|c| CODE_ALPHABET.contains(&(c as u8))));
        assert_eq!(normalize_code(" abcd efgh "), "ABCD-EFGH");
        assert_eq!(normalize_code("abcd-efgh"), "ABCD-EFGH");
    }

    #[test]
    fn owner_and_organization_members_may_use_a_computer() {
        let me = |org: Option<&str>| Caller { user_id: "u1".into(), organization_id: org.map(str::to_string) };
        assert!(may_use(&me(None), "u1", None));
        assert!(may_use(&me(Some("o1")), "u2", Some("o1")));
        assert!(!may_use(&me(Some("o2")), "u2", Some("o1")));
        assert!(!may_use(&me(None), "u2", Some("o1")));
        // A computer with no organization is the owner's alone.
        assert!(!may_use(&me(Some("o1")), "u2", None));
    }

    #[test]
    fn only_mesh_addresses() {
        assert!(is_mesh_ip("100.64.3.9"));
        assert!(!is_mesh_ip("100.128.0.1"));
        assert!(!is_mesh_ip("192.168.1.10"));
        assert!(!is_mesh_ip("not-an-ip"));
    }
}
