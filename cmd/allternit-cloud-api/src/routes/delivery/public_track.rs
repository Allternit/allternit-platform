//! Private customer tracking and encrypted bearer-link recovery (Delivery S4).
use super::{fire, log_event, new_id, DlError, DlResult, Emit};
use crate::ApiState;
use allternit_cloud_core::CredentialCipher;
use axum::{
    extract::{ConnectInfo, Path, Request, State},
    http::{header, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use base64::Engine;
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::PgConnection;
use std::{
    net::{IpAddr, SocketAddr},
    sync::Arc,
};

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route("/api/v2/public/delivery/track/:token", get(track))
        .route(
            "/api/v2/public/delivery/track/:token/request",
            post(request_change),
        )
        .route(
            "/api/v2/public/delivery/track/:token/photo",
            get(proof_photo),
        )
        .route(
            "/api/v2/public/delivery/host/:hostname",
            get(|| async { missing() }),
        )
}

/// Only implemented/reserved customer paths bypass the legacy public bucket.
/// Do not use a prefix-only check: unrelated delivery/crew/webhook paths retain it.
pub fn is_public_path(path: &str) -> bool {
    public_token(path).is_some()
        || path
            .strip_prefix("/api/v2/public/delivery/host/")
            .is_some_and(|host| !host.is_empty() && !host.contains('/'))
}

fn public_token(path: &str) -> Option<&str> {
    let rest = path.strip_prefix("/api/v2/public/delivery/track/")?;
    let mut parts = rest.split('/');
    let token = parts.next().filter(|token| !token.is_empty())?;
    match (parts.next(), parts.next()) {
        (None, None) | (Some("request" | "photo" | "push"), None) => Some(token),
        _ => None,
    }
}

fn privacy_headers(response: &mut Response) {
    for (key, value) in [
        ("cache-control", "no-store"),
        ("x-robots-tag", "noindex"),
        ("referrer-policy", "no-referrer"),
        ("x-content-type-options", "nosniff"),
    ] {
        response.headers_mut().insert(key, value.parse().unwrap());
    }
}

/// Must wrap the root CORS layer: it handles preflights itself and strips
/// wildcard/credential headers even in development and on errors/429s.
pub async fn public_edge(
    State(state): State<Arc<ApiState>>,
    request: Request,
    next: Next,
) -> Response {
    if !is_public_path(request.uri().path()) {
        return next.run(request).await;
    }
    let ip = client_ip(&request);
    let origin = request.headers().get(header::ORIGIN).cloned();
    let allowed = origin
        .as_ref()
        .is_none_or(|v| v.to_str().ok() == Some(track_origin().as_str()));
    let preflight = request.method() == axum::http::Method::OPTIONS;
    let method_ok = request
        .headers()
        .get(header::ACCESS_CONTROL_REQUEST_METHOD)
        .is_none_or(|v| matches!(v.to_str(), Ok("GET" | "POST" | "OPTIONS")));
    let headers_ok = request
        .headers()
        .get(header::ACCESS_CONTROL_REQUEST_HEADERS)
        .is_none_or(|v| {
            v.to_str().is_ok_and(|v| {
                v.split(',').all(|h| {
                    matches!(
                        h.trim().to_ascii_lowercase().as_str(),
                        "accept" | "content-type"
                    )
                })
            })
        });
    let mut permit = check_limit(&state, &format!("dl:public:ip:{ip}"), 120).await;
    if permit.is_ok() {
        if let Some(token) = public_token(request.uri().path()) {
            let hash = token_hash(if token.len() == 43 { token } else { "invalid" });
            permit = check_limit(
                &state,
                &format!("dl:public:token:{}", hex::encode(hash)),
                120,
            )
            .await;
        }
    }
    let mut response = match permit {
        Err(response) => response,
        Ok(()) if !allowed || (preflight && (!method_ok || !headers_ok)) => {
            (StatusCode::FORBIDDEN, Json(json!({"error":"forbidden"}))).into_response()
        }
        Ok(()) if preflight => StatusCode::NO_CONTENT.into_response(),
        Ok(()) => next.run(request).await,
    };
    if response.status() == StatusCode::NOT_FOUND {
        if let Err(limited) = check_limit(&state, &format!("dl:public:miss:{ip}"), 20).await {
            response = limited;
        }
    }
    privacy_headers(&mut response);
    let headers = response.headers_mut();
    for key in [
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        header::ACCESS_CONTROL_ALLOW_CREDENTIALS,
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        header::ACCESS_CONTROL_ALLOW_METHODS,
        header::ACCESS_CONTROL_MAX_AGE,
        header::ACCESS_CONTROL_EXPOSE_HEADERS,
    ] {
        headers.remove(key);
    }
    if allowed {
        if let Some(origin) = origin {
            headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
            headers.insert(
                header::ACCESS_CONTROL_EXPOSE_HEADERS,
                "retry-after".parse().unwrap(),
            );
            if preflight && method_ok && headers_ok {
                headers.insert(
                    header::ACCESS_CONTROL_ALLOW_METHODS,
                    "GET, POST, OPTIONS".parse().unwrap(),
                );
                headers.insert(
                    header::ACCESS_CONTROL_ALLOW_HEADERS,
                    "content-type, accept".parse().unwrap(),
                );
            }
        }
    }
    headers.append(
        header::VARY,
        "Origin, Access-Control-Request-Method, Access-Control-Request-Headers"
            .parse()
            .unwrap(),
    );
    response
}

fn missing() -> Response {
    (StatusCode::NOT_FOUND, Json(json!({"error":"not_found"}))).into_response()
}

pub(super) fn limited(seconds: u64) -> Response {
    (
        StatusCode::TOO_MANY_REQUESTS,
        [(header::RETRY_AFTER, seconds.max(1).to_string())],
        Json(json!({"error":"rate_limited"})),
    )
        .into_response()
}

pub(crate) async fn check_limit(state: &ApiState, key: &str, limit: u32) -> Result<(), Response> {
    state
        .public_rate_limiter
        .check_with_limit(key, limit)
        .await
        .map(|_| ())
        .map_err(|info| limited(info.reset_after.as_secs() + 1))
}

fn token_hash(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

pub(super) fn token_cipher() -> DlResult<CredentialCipher> {
    // No plaintext fallback, including development. Never log key material.
    let key = std::env::var("DELIVERY_TOKEN_KEY")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .ok_or_else(DlError::internal)?;
    Ok(CredentialCipher::new(&key))
}

fn seal_token(cipher: &CredentialCipher, order: &str, token: &str) -> DlResult<String> {
    // Bind the encrypted bearer to its order; copying ciphertext to another row fails closed.
    cipher
        .encrypt(&format!("{order}:{token}"))
        .map_err(|_| DlError::internal())
}
fn open_token(
    cipher: &CredentialCipher,
    order: &str,
    sealed: &str,
    hash: &[u8],
) -> DlResult<String> {
    let value = cipher.decrypt(sealed).map_err(|_| DlError::internal())?;
    let token = value
        .strip_prefix(&format!("{order}:"))
        .ok_or_else(DlError::internal)?;
    if token_hash(token) != hash {
        return Err(DlError::internal());
    }
    Ok(token.to_owned())
}

/// For S8 template rendering. Old hash-only rows return None; never rotate on a read.
pub async fn current_url(conn: &mut PgConnection, order_id: &str) -> DlResult<Option<String>> {
    let row: Option<(String, Vec<u8>)> = sqlx::query_as(
        "SELECT t.token_encrypted, t.token_hash FROM dl_tokens t JOIN dl_orders o ON o.id=t.order_id \
         JOIN dl_workspaces w ON w.id=o.workspace_id WHERE t.order_id=$1 AND t.revoked_at IS NULL \
         AND t.expires_at>now() AND t.token_encrypted IS NOT NULL AND o.anonymized_at IS NULL \
         AND o.status <> 'cancelled' AND w.deleted_at IS NULL")
        .bind(order_id).fetch_optional(conn).await?;
    row.map(|(sealed, hash)| {
        open_token(&token_cipher()?, order_id, &sealed, &hash)
            .map(|token| format!("{}/{}", track_origin(), token))
    })
    .transpose()
}

/// Use TCP peer by default. A reverse proxy may forward the original client IP
/// only when its exact peer address is explicitly allowlisted; never trust arbitrary XFF.
pub(crate) fn client_ip(request: &Request) -> String {
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|v| v.0.ip());
    let trusted = peer.is_some_and(|ip| {
        std::env::var("DELIVERY_TRUSTED_PROXY_IPS")
            .unwrap_or_default()
            .split(',')
            .filter_map(|s| s.trim().parse::<IpAddr>().ok())
            .any(|p| p == ip)
    });
    if trusted {
        if let Some(ip) = request
            .headers()
            .get("x-delivery-client-ip")
            .and_then(|h| h.to_str().ok())
            .and_then(|s| s.parse::<IpAddr>().ok())
        {
            return ip.to_string();
        }
    }
    peer.map(|ip| ip.to_string())
        .unwrap_or_else(|| "unknown".into())
}

// Shared by all public tracking handlers, so guessed/expired/revoked tokens
// take the same indexed lookup and return exactly the same response.
pub(super) async fn lookup(state: &ApiState, token: &str) -> Result<Value, Response> {
    let hash = token_hash(if token.len() == 43 { token } else { "invalid" });
    let row: Option<Value> = sqlx::query_scalar(
        "SELECT jsonb_build_object('token_id',t.id,'order_id',o.id,'workspace_id',w.id,'expires_at',t.expires_at) \
         FROM dl_tokens t JOIN dl_orders o ON o.id=t.order_id JOIN dl_workspaces w ON w.id=o.workspace_id \
         WHERE t.token_hash=$1 AND t.revoked_at IS NULL AND t.expires_at>now() \
         AND o.anonymized_at IS NULL AND w.deleted_at IS NULL \
         AND (o.status <> 'cancelled' OR o.cancelled_at > now()-interval '14 days')")
        .bind(hash).fetch_optional(&state.db).await.map_err(|e| DlError::from(e).into_response())?;
    let Some(row) = row else {
        return Err(missing());
    };
    sqlx::query("UPDATE dl_tokens SET last_seen_at=now() WHERE id=$1 AND (last_seen_at IS NULL OR last_seen_at<now()-interval '1 minute')")
        .bind(row["token_id"].as_str()).execute(&state.db).await.map_err(|e| DlError::from(e).into_response())?;
    Ok(row)
}

async fn track(State(state): State<Arc<ApiState>>, Path(token): Path<String>) -> Response {
    let access = match lookup(&state, &token).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    match track_data(&state, &access, &token).await {
        Ok(v) => Json(v).into_response(),
        Err(e) if e.status == StatusCode::NOT_FOUND => missing(),
        Err(e) => e.into_response(),
    }
}

async fn track_data(state: &ApiState, access: &Value, token: &str) -> DlResult<Value> {
    // One statement/snapshot. Whitelist public fields: never serialize an order row.
    let data: Value = sqlx::query_scalar(
        r#"SELECT jsonb_build_object(
          'brand',jsonb_build_object('name',w.brand_name,'logo_url',w.logo_url,'color_primary',w.color_primary,'color_accent',w.color_accent,'reply_phone',w.reply_phone),
          'type',split_part(ot.key,'__',1),'greeting_name',split_part(trim(regexp_replace(coalesce(o.customer_name,''),'[[:space:]]+',' ','g')),' ',1),'status',o.status,
          'configured_steps',ot.steps,
          'events',coalesce((SELECT jsonb_agg(jsonb_build_object('kind',e.kind,'payload',e.payload,'at',e.at) ORDER BY e.at,e.id) FROM dl_events e WHERE e.order_id=o.id AND e.public),'[]'::jsonb),
          'window',jsonb_build_object('start',o.window_start,'end',o.window_end,'tz',w.tz),
          'eta',CASE WHEN st.status='en_route' AND r.status='started' THEN jsonb_build_object('at',st.eta) WHEN r.optimized_at IS NOT NULL THEN jsonb_build_object('at',o.window_start) ELSE NULL END,
          'items',coalesce((SELECT jsonb_agg(jsonb_build_object('description',i.description,'qty',i.qty,'is_removal',i.is_removal,'removal_text',i.removal_text) ORDER BY i.position,i.id) FROM dl_items i WHERE i.order_id=o.id),'[]'::jsonb),
          'payment',jsonb_build_object('status',o.payment_status,'url',pl.url,'amount_cents',pl.amount_cents),
          'crew',CASE WHEN o.status='en_route' AND st.status='en_route' AND r.status='started' THEN
             (SELECT jsonb_build_object('lat',p.lat,'lng',p.lng,'at',p.at) FROM dl_pings p
              WHERE p.route_id=st.route_id AND p.stop_id=st.id AND p.user_id=ANY(r.driver_ids)
              AND p.at>now()-interval '5 minutes' AND p.at<=now() AND p.at>=st.started_at
              ORDER BY p.at DESC LIMIT 1) ELSE NULL END,
          'can_reschedule',o.status IN ('received','booked','picked_up'),
          'can_call',o.status NOT IN ('delivered','cancelled'),
          'has_proof',o.status='delivered' AND EXISTS(SELECT 1 FROM dl_stops ds JOIN dl_photos p ON p.id=ANY(ds.photo_ids)
             WHERE ds.order_id=o.id AND ds.kind IN ('delivery','removal') AND ds.status='done' AND p.workspace_id=o.workspace_id AND p.kind='proof' AND (p.expires_at IS NULL OR p.expires_at>now())),
          'expires_at',t.expires_at)
         FROM dl_orders o JOIN dl_workspaces w ON w.id=o.workspace_id JOIN dl_order_types ot ON ot.id=o.type_id
         JOIN dl_tokens t ON t.id=$2 AND t.order_id=o.id AND t.revoked_at IS NULL AND t.expires_at>now()
         LEFT JOIN LATERAL (SELECT ds.* FROM dl_stops ds WHERE ds.order_id=o.id AND ds.kind IN ('delivery','removal') ORDER BY (ds.status='en_route') DESC,ds.started_at DESC NULLS LAST,ds.id LIMIT 1) st ON true
         LEFT JOIN dl_routes r ON r.id=st.route_id AND r.workspace_id=o.workspace_id
         LEFT JOIN LATERAL (SELECT l.* FROM dl_payment_links l WHERE l.order_id=o.id AND l.square_link_id=o.square_link_id ORDER BY l.created_at DESC LIMIT 1) pl ON true
         WHERE o.id=$1 AND o.anonymized_at IS NULL AND w.deleted_at IS NULL"#)
        .bind(access["order_id"].as_str()).bind(access["token_id"].as_str()).fetch_optional(&state.db).await?
        .ok_or_else(DlError::not_found)?;
    let mut data = data;
    let events = data
        .as_object_mut()
        .unwrap()
        .remove("events")
        .unwrap_or(json!([]));
    let steps = data
        .as_object_mut()
        .unwrap()
        .remove("configured_steps")
        .unwrap_or(json!([]));
    let status = data["status"].as_str().unwrap_or_default();
    data["steps"] = public_steps(&steps, &events, status);
    let proof = data
        .as_object_mut()
        .unwrap()
        .remove("has_proof")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    // Absolute cloud API URL so the Worker page can render it without rewriting paths.
    data["proof_photo_url"] = if proof {
        json!(format!(
            "{}/api/v2/public/delivery/track/{token}/photo",
            crate::routes::phone_live::public_base()
        ))
    } else {
        Value::Null
    };
    Ok(data)
}

fn public_steps(config: &Value, events: &Value, status: &str) -> Value {
    let steps = config.as_array().cloned().unwrap_or_default();
    let history: Vec<(&str, &Value)> = events
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| {
            // S3 writes public status.<state> with payload.to; never expose event payloads.
            e["payload"]["to"].as_str().map(|key| (key, &e["at"]))
        })
        .collect();
    let current = steps.iter().position(|s| s["key"].as_str() == Some(status));
    json!(steps
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let at = history
                .iter()
                .rev()
                .find(|(key, _)| Some(*key) == s["key"].as_str())
                .map(|(_, at)| (*at).clone());
            let state = if Some(i) == current {
                "current"
            } else if at.is_some() || current.is_some_and(|n| i < n) {
                "done"
            } else {
                "upcoming"
            };
            json!({"key":s["key"],"label":s["label"],"state":state,"at":at})
        })
        .collect::<Vec<_>>())
}

async fn proof_photo(State(state): State<Arc<ApiState>>, Path(token): Path<String>) -> Response {
    let access = match lookup(&state, &token).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let result = sqlx::query_as::<_, (String, Vec<u8>)>(
        "SELECT p.mime,p.bytes FROM dl_orders o JOIN dl_stops st ON st.order_id=o.id \
         JOIN dl_photos p ON p.id=ANY(st.photo_ids) JOIN dl_tokens t ON t.id=$2 AND t.order_id=o.id \
         JOIN dl_workspaces w ON w.id=o.workspace_id WHERE o.id=$1 AND o.status='delivered' \
         AND o.anonymized_at IS NULL AND w.deleted_at IS NULL AND t.revoked_at IS NULL AND t.expires_at>now() \
         AND st.kind IN ('delivery','removal') AND st.status='done' AND p.kind='proof' AND p.workspace_id=o.workspace_id \
         AND (p.expires_at IS NULL OR p.expires_at>now()) ORDER BY st.done_at DESC,p.created_at DESC,p.id LIMIT 1")
        .bind(access["order_id"].as_str()).bind(access["token_id"].as_str()).fetch_optional(&state.db).await;
    match result {
        Ok(Some((mime, bytes))) => ([(header::CONTENT_TYPE, mime)], bytes).into_response(),
        Ok(None) => missing(),
        Err(e) => DlError::from(e).into_response(),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChangeRequest {
    kind: String,
    note: Option<String>,
    preferred_start: Option<DateTime<Utc>>,
    preferred_end: Option<DateTime<Utc>>,
}

async fn request_change(
    State(state): State<Arc<ApiState>>,
    Path(token): Path<String>,
    request: Request,
) -> Response {
    // Authenticate the bearer before parsing the body, including malformed requests.
    let access = match lookup(&state, &token).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let body = match axum::body::to_bytes(request.into_body(), 4096).await {
        Ok(v) => v,
        Err(_) => return DlError::bad("Request body is too large.").into_response(),
    };
    let body: ChangeRequest = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(_) => return DlError::bad("Invalid request.").into_response(),
    };
    match save_request(&state, &access, body).await {
        Ok(r) => r,
        Err(e) => e.into_response(),
    }
}

async fn save_request(state: &ApiState, access: &Value, body: ChangeRequest) -> DlResult<Response> {
    if !matches!(body.kind.as_str(), "reschedule" | "call")
        || body.note.as_ref().is_some_and(|v| v.chars().count() > 300)
    {
        return Err(DlError::bad("Invalid request kind or note."));
    }
    if body.preferred_start.is_some() != body.preferred_end.is_some()
        || body
            .preferred_start
            .zip(body.preferred_end)
            .is_some_and(|(a, b)| a >= b)
    {
        return Err(DlError::bad("Provide a valid preferred window."));
    }
    let order = access["order_id"].as_str().ok_or_else(DlError::internal)?;
    let ws = access["workspace_id"]
        .as_str()
        .ok_or_else(DlError::internal)?;
    let mut tx = state.db.begin().await?;
    // Serialize the daily cap across every token for this order.
    let live: Option<String> = sqlx::query_scalar(
        "SELECT o.id FROM dl_orders o JOIN dl_tokens t ON t.order_id=o.id JOIN dl_workspaces w ON w.id=o.workspace_id \
         WHERE o.id=$1 AND t.id=$2 AND t.revoked_at IS NULL AND t.expires_at>now() AND o.anonymized_at IS NULL \
         AND o.status NOT IN ('delivered','cancelled') AND w.deleted_at IS NULL FOR UPDATE OF o,t")
        .bind(order).bind(access["token_id"].as_str()).fetch_optional(&mut *tx).await?;
    if live.is_none() {
        return Ok(missing());
    }
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM dl_requests q JOIN dl_orders o ON o.id=q.order_id JOIN dl_workspaces w ON w.id=o.workspace_id WHERE q.order_id=$1 AND (q.created_at AT TIME ZONE w.tz)::date=(now() AT TIME ZONE w.tz)::date")
        .bind(order).fetch_one(&mut *tx).await?;
    if count >= 3 {
        return Ok(limited(86400));
    }
    let id = new_id("dlq_");
    sqlx::query("INSERT INTO dl_requests (id,order_id,kind,note,preferred_start,preferred_end) VALUES ($1,$2,$3,$4,$5,$6)")
        .bind(&id).bind(order).bind(&body.kind).bind(body.note).bind(body.preferred_start).bind(body.preferred_end).execute(&mut *tx).await?;
    let payload = json!({"workspace_id":ws,"order_id":order,"request_id":id,"kind":body.kind});
    log_event(
        &mut tx,
        ws,
        Some(order),
        None,
        "customer",
        "customer.request",
        payload.clone(),
        true,
    )
    .await?;
    let members: Vec<String> = sqlx::query_scalar(
        "SELECT user_id FROM dl_members WHERE workspace_id=$1 AND role IN ('owner','dispatcher')",
    )
    .bind(ws)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    fire(
        &state.db,
        ws,
        vec![Emit {
            name: "delivery.customer.request",
            data: payload,
            row_id: id.clone(),
            drivers: None,
        }],
    );
    super::notify::spawn_crew_push(
        state.db.clone(),
        ws.into(),
        members,
        "Customer request".into(),
        format!("delivery:{order}"),
    );
    Ok((StatusCode::ACCEPTED, Json(json!({"ok":true}))).into_response())
}

/// A freshly issued tracking link. `tracking_url` holds the raw token and
/// is a bearer secret: the database keeps its hash and an encrypted copy.
#[derive(Clone)]
pub struct IssuedToken {
    pub tracking_url: String,
    pub expires_at: DateTime<Utc>,
}

/// Origin of the customer page, `https://track.allternitusercontent.com` by default.
pub fn track_origin() -> String {
    std::env::var("DELIVERY_TRACK_ORIGIN")
        .ok()
        .map(|v| v.trim().trim_end_matches('/').to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "https://track.allternitusercontent.com".to_string())
}

/// Revoke any live token of the order and issue a new one. Until delivery it
/// stays valid to the order's window end (or now) plus `ttl_days`;
/// [`extend_on_delivered`] resets it to `delivered_at + ttl_days`.
pub async fn issue_token(
    conn: &mut PgConnection,
    order_id: &str,
    ttl_days: i32,
) -> DlResult<IssuedToken> {
    let raw: [u8; 32] = rand::random();
    let token = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw);
    let hash = token_hash(&token);
    let sealed = seal_token(&token_cipher()?, order_id, &token)?;
    revoke_tokens(conn, order_id).await?;
    let expires_at: DateTime<Utc> = sqlx::query_scalar(
        "INSERT INTO dl_tokens (id, order_id, token_hash, token_encrypted, expires_at) \
         SELECT $1, o.id, $3, $5, GREATEST(COALESCE(o.window_end, now()), now()) + make_interval(days => $4) \
         FROM dl_orders o WHERE o.id = $2 RETURNING expires_at",
    )
    .bind(new_id("dltk_"))
    .bind(order_id)
    .bind(hash)
    .bind(ttl_days)
    .bind(sealed)
    .fetch_one(&mut *conn)
    .await?;
    Ok(IssuedToken {
        tracking_url: format!("{}/{}", track_origin(), token),
        expires_at,
    })
}

/// Revoke every live token of the order and drop its customer push rows.
pub async fn revoke_tokens(conn: &mut PgConnection, order_id: &str) -> DlResult<()> {
    sqlx::query(
        "UPDATE dl_tokens SET revoked_at = now(), token_encrypted = NULL WHERE order_id = $1 AND revoked_at IS NULL",
    )
    .bind(order_id)
    .execute(&mut *conn)
    .await?;
    sqlx::query("DELETE FROM dl_customer_push WHERE order_id = $1")
        .bind(order_id)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// The live token now expires `ttl_days` after delivery (D11).
pub async fn extend_on_delivered(
    conn: &mut PgConnection,
    order_id: &str,
    ttl_days: i32,
) -> DlResult<()> {
    sqlx::query(
        "UPDATE dl_tokens SET expires_at = o.delivered_at + make_interval(days => $2) FROM dl_orders o WHERE dl_tokens.order_id = o.id AND o.id = $1 AND o.delivered_at IS NOT NULL AND dl_tokens.revoked_at IS NULL",
    )
    .bind(order_id)
    .bind(ttl_days)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::routes::test_support::{test_state, MockGateway};
    use axum::{
        body::{to_bytes, Body},
        http::Request as HttpRequest,
    };
    use tower::ServiceExt;

    pub(in crate::routes::delivery) const TOKEN: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    // Real delivery schema; only the external gateway is stubbed. No calls are made to it.
    pub(in crate::routes::delivery) async fn fixture() -> Arc<ApiState> {
        let state = test_state(Arc::new(MockGateway::new(None, vec![]))).await;
        // test_support isolates schemas; include public for the CI-installed pg_trgm opclass.
        let mut migration = state.db.acquire().await.unwrap();
        sqlx::query("SELECT set_config('search_path',current_schema() || ',public',false)")
            .execute(&mut *migration).await.unwrap();
        sqlx::raw_sql(include_str!("../../../migrations_pg/184_delivery.sql"))
            .execute(&mut *migration).await.unwrap();
        sqlx::raw_sql(include_str!("../../../migrations_pg/185_delivery_equipment.sql"))
            .execute(&mut *migration).await.unwrap();
        sqlx::query("SELECT set_config('search_path',current_schema(),false)")
            .execute(&mut *migration).await.unwrap();
        drop(migration);
        sqlx::raw_sql(r#"
          INSERT INTO dl_workspaces (id,name,brand_name,created_by) VALUES ('w','Crew','Crew','driver');
          INSERT INTO dl_members (workspace_id,user_id,role) VALUES ('w','driver','driver');
          INSERT INTO dl_trucks (id,workspace_id,name) VALUES ('truck','w','Truck');
          INSERT INTO dl_order_types (id,workspace_id,key,label,flow,steps) VALUES
            ('type','w','delivery','Delivery','{}','[{"key":"booked","label":"Booked"},{"key":"en_route","label":"On the way"},{"key":"delivered","label":"Delivered"}]');
          INSERT INTO dl_orders (id,workspace_id,type_id,status,customer_name,customer_phone,address_text,created_by)
            VALUES ('order','w','type','en_route','Sam Lee','+16125550123','Private address','driver');
          INSERT INTO dl_routes (id,workspace_id,date,truck_id,driver_ids,status,created_by)
            VALUES ('route','w',current_date,'truck',ARRAY['driver'],'started','driver');
          INSERT INTO dl_stops (id,route_id,order_id,kind,status,started_at)
            VALUES ('stop','route','order','delivery','en_route',now()-interval '10 minutes');
          INSERT INTO dl_pings (route_id,stop_id,user_id,lat,lng,accuracy_m,at)
            VALUES ('route','stop','driver',44.97,-93.26,10,now()-interval '10 seconds');
        "#).execute(&state.db).await.unwrap();
        sqlx::query("INSERT INTO dl_tokens (id,order_id,token_hash,expires_at) VALUES ('token','order',$1,now()+interval '1 day')")
            .bind(token_hash(TOKEN)).execute(&state.db).await.unwrap();
        state
    }

    async fn get(router: Router, token: &str) -> (StatusCode, axum::http::HeaderMap, Value) {
        let response = router
            .oneshot(
                HttpRequest::builder()
                    .uri(format!("/api/v2/public/delivery/track/{token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        (status, headers, serde_json::from_slice(&bytes).unwrap())
    }

    #[tokio::test]
    async fn expired_guessed_and_revoked_tokens_have_identical_404() {
        let state = fixture().await;
        let router = crate::create_router(state.clone());
        let guessed = get(
            router.clone(),
            "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        )
        .await;
        sqlx::query("UPDATE dl_tokens SET expires_at=now()-interval '1 second'")
            .execute(&state.db)
            .await
            .unwrap();
        let expired = get(router.clone(), TOKEN).await;
        sqlx::query("UPDATE dl_tokens SET expires_at=now()+interval '1 day',revoked_at=now()")
            .execute(&state.db)
            .await
            .unwrap();
        let revoked = get(router, TOKEN).await;
        for answer in [guessed, expired, revoked] {
            assert_eq!(answer.0, StatusCode::NOT_FOUND);
            assert_eq!(answer.2, json!({"error":"not_found"}));
            assert_eq!(answer.1[header::CACHE_CONTROL], "no-store");
            assert_eq!(answer.1["x-robots-tag"], "noindex");
            assert_eq!(answer.1["referrer-policy"], "no-referrer");
        }
    }

    #[tokio::test]
    async fn public_location_requires_current_en_route_stop_and_fresh_matching_ping() {
        let state = fixture().await;
        let router = crate::create_router(state.clone());
        let shown = get(router.clone(), TOKEN).await;
        assert_eq!(shown.0, StatusCode::OK);
        assert_eq!(shown.2["crew"]["lat"], 44.97);
        assert_eq!(shown.2["greeting_name"], "Sam");
        for key in ["customer_phone", "address_text", "lat", "lng", "events"] {
            assert!(shown.2.get(key).is_none());
        }
        for status in ["pending", "arrived", "done", "skipped"] {
            sqlx::query("UPDATE dl_stops SET status=$1")
                .bind(status)
                .execute(&state.db)
                .await
                .unwrap();
            assert!(
                get(router.clone(), TOKEN).await.2["crew"].is_null(),
                "{status}"
            );
        }
        sqlx::query("UPDATE dl_stops SET status='en_route'")
            .execute(&state.db)
            .await
            .unwrap();
        sqlx::query("UPDATE dl_pings SET at=now()-interval '6 minutes'")
            .execute(&state.db)
            .await
            .unwrap();
        assert!(get(router.clone(), TOKEN).await.2["crew"].is_null());
        sqlx::query("UPDATE dl_pings SET at=now()-interval '1 second',stop_id='other'")
            .execute(&state.db)
            .await
            .unwrap();
        assert!(get(router.clone(), TOKEN).await.2["crew"].is_null());
        sqlx::query("UPDATE dl_pings SET stop_id='stop';")
            .execute(&state.db)
            .await
            .unwrap();
        sqlx::query("UPDATE dl_orders SET status='delivered',delivered_at=now()")
            .execute(&state.db)
            .await
            .unwrap();
        assert!(get(router, TOKEN).await.2["crew"].is_null());
    }

    // Regression: the root's default 30/min bucket must not override delivery's
    // 120/min IP + token limits; unrelated public routes must keep that bucket.
    #[tokio::test]
    async fn root_delivery_limits_preserve_other_public_buckets() {
        let mut state = fixture().await;
        Arc::get_mut(&mut state).unwrap().public_rate_limiter =
            crate::create_rate_limiter(crate::RateLimitConfig {
                requests_per_minute: 30,
                window: std::time::Duration::from_secs(60),
            });
        let router = crate::create_router(state);
        async fn send(router: Router, path: &str, ip: &str) -> Response {
            let mut request = HttpRequest::builder()
                .uri(path)
                .header(header::ORIGIN, track_origin())
                .body(Body::empty())
                .unwrap();
            request.extensions_mut().insert(ConnectInfo(
                format!("{ip}:43210").parse::<SocketAddr>().unwrap(),
            ));
            router.oneshot(request).await.unwrap()
        }
        let path = format!("/api/v2/public/delivery/track/{TOKEN}");
        for _ in 0..120 {
            assert_eq!(
                send(router.clone(), &path, "192.0.2.1").await.status(),
                StatusCode::OK
            );
        }
        // Same IP, another token: the IP bucket rejects it before a token miss.
        let response = send(
            router.clone(),
            "/api/v2/public/delivery/track/another-token",
            "192.0.2.1",
        )
        .await;
        assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(
            response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
            track_origin()
        );
        assert!(!response
            .headers()
            .contains_key(header::ACCESS_CONTROL_ALLOW_CREDENTIALS));
        assert!(response.headers().contains_key(header::RETRY_AFTER));
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(body, json!({"error":"rate_limited"}));
        // Another IP, same token: the token bucket independently rejects it.
        assert_eq!(
            send(router.clone(), &path, "192.0.2.2").await.status(),
            StatusCode::TOO_MANY_REQUESTS
        );
        // This separate endpoint still goes through the existing public limiter.
        for _ in 0..30 {
            let response = send(router.clone(), "/api/v1/account/pad-templates", "192.0.2.3").await;
            assert_ne!(response.status(), StatusCode::TOO_MANY_REQUESTS);
            assert_eq!(response.headers()["x-ratelimit-limit"], "30");
        }
        let response = send(router, "/api/v1/account/pad-templates", "192.0.2.3").await;
        assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(body["error"], "RATE_LIMIT_EXCEEDED");
    }

    // Exercise real tracking handlers behind the permissive development CORS
    // layer without changing process-global env shared by other tests.
    #[tokio::test]
    async fn public_cors_overrides_wildcards_and_covers_preflight_errors_and_misses() {
        let state = fixture().await;
        let router = super::routes()
            .with_state(state.clone())
            .layer(tower_http::cors::CorsLayer::permissive())
            .layer(axum::middleware::from_fn_with_state(state, public_edge));
        async fn send(router: Router, method: &str, origin: Option<&str>, extra: bool) -> Response {
            let mut request = HttpRequest::builder()
                .method(method)
                .uri(format!("/api/v2/public/delivery/track/{TOKEN}"));
            if let Some(origin) = origin {
                request = request.header(header::ORIGIN, origin);
            }
            if method == "OPTIONS" {
                request = request
                    .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
                    .header(
                        header::ACCESS_CONTROL_REQUEST_HEADERS,
                        if extra {
                            "authorization"
                        } else {
                            "content-type"
                        },
                    );
            }
            router
                .oneshot(request.body(Body::empty()).unwrap())
                .await
                .unwrap()
        }
        let origin = track_origin();
        let response = send(router.clone(), "GET", Some(&origin), false).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
            origin
        );
        assert!(!response
            .headers()
            .contains_key(header::ACCESS_CONTROL_ALLOW_CREDENTIALS));
        let response = send(router.clone(), "GET", None, false).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert!(!response
            .headers()
            .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN));
        for method in ["GET", "OPTIONS"] {
            let response = send(router.clone(), method, Some("https://evil.example"), false).await;
            assert_eq!(response.status(), StatusCode::FORBIDDEN);
            assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
            assert!(!response
                .headers()
                .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN));
        }
        let response = send(router.clone(), "OPTIONS", Some(&origin), false).await;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        assert_eq!(
            response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
            origin
        );
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(response.headers()["x-content-type-options"], "nosniff");
        assert!(!response
            .headers()
            .contains_key(header::ACCESS_CONTROL_ALLOW_CREDENTIALS));
        assert_eq!(
            send(router.clone(), "OPTIONS", Some(&origin), true)
                .await
                .status(),
            StatusCode::FORBIDDEN
        );
        // A 404 is a miss even on an otherwise valid URL with an expired token.
        // Rebuild the fixture here so rate/miss counters start from zero.
        let state = fixture().await;
        sqlx::query("UPDATE dl_tokens SET expires_at=now()-interval '1 second'")
            .execute(&state.db)
            .await
            .unwrap();
        let router = crate::create_router(state);
        for _ in 0..20 {
            assert_eq!(
                send(router.clone(), "GET", None, false).await.status(),
                StatusCode::NOT_FOUND
            );
        }
        let response = send(router, "GET", Some(&origin), false).await;
        assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(
            response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
            origin
        );
    }

    #[test]
    fn encryption_round_trip_binds_order_and_hash_and_rejects_wrong_key() {
        let cipher = CredentialCipher::new("test-only dedicated delivery key");
        let sealed = seal_token(&cipher, "order", TOKEN).unwrap();
        assert!(!sealed.contains(TOKEN));
        assert_eq!(
            open_token(&cipher, "order", &sealed, &token_hash(TOKEN)).unwrap(),
            TOKEN
        );
        assert!(open_token(&cipher, "other", &sealed, &token_hash(TOKEN)).is_err());
        assert!(open_token(&cipher, "order", &sealed, &token_hash("other")).is_err());
        assert!(open_token(
            &CredentialCipher::new("wrong test key"),
            "order",
            &sealed,
            &token_hash(TOKEN)
        )
        .is_err());
        assert_ne!(sealed, seal_token(&cipher, "order", TOKEN).unwrap());
    }
}
