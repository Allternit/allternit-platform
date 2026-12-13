//! Crew API besides orders (contract 7.1, 7.2 photos, 7.5, 7.6 requests).
//!
//! - Workspaces: `POST/GET /workspaces` (any signed-in), `GET/PATCH /workspace`
//! - People: `GET/POST /members`, `PATCH/DELETE /members/:user_id`, `POST /invites/:code/accept`
//! - Master data: `/trucks`, `/stores`, `/reps` (GET M; write O D), `/order-types` (POST, PATCH O),
//!   `/templates` (`PUT /templates/:kind` O D; preview and rendering are S8's `texts.rs`)
//! - Board: `GET /week` (O D), `GET /today` (M; V own routes), `GET /load/:truck_id/:date`
//! - Routes: `GET/PATCH /routes/:id`, `POST /routes/:id/publish|start|finish`
//!   (`POST /routes/optimize` is S6's `routing.rs`)
//! - `GET /requests`, `POST /requests/:id/handle` (O D) · `POST /photos`, `GET /photos/:id`

use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, patch, post, put},
    Json, Router,
};
use base64::Engine;
use chrono::{DateTime, Datelike, Duration, NaiveDate, TimeZone, Utc, Weekday};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use sqlx::PgConnection;

use super::orders::{self, approve_inline, driver_clause, set_status, ORDER_SUMMARY, STATUSES};
use super::texts::{self, HoldRequest};
use super::{
    body_object, ctx, fire, insert_row, is_e164, is_hex_color, log_event, new_id, notify, pick, s,
    session_user, update_row, Cap, Ctx, DlError, DlResult, Emit, Role,
};
use crate::ApiState;

const PHOTO_MAX_BYTES: usize = 8 * 1024 * 1024;
/// Workspace brand logo (kind `logo` in `dl_photos`), PNG or JPEG only.
const LOGO_MAX_BYTES: usize = 1024 * 1024;
const PHOTO_BODY_LIMIT: usize = 12 * 1024 * 1024;
const MAX_OWNED_WORKSPACES: i64 = 10;
const TEMPLATE_MAX_CHARS: usize = 480;

pub const TEMPLATE_KINDS: [&str; 7] = [
    "received",
    "booked",
    "picked_up",
    "on_the_way",
    "delivered",
    "rep_confirm",
    "update",
];
pub const TEMPLATE_VARS: [&str; 13] = [
    "customer_first_name",
    "brand_name",
    "order_no",
    "window_date",
    "window_time",
    "eta_time",
    "track_url",
    "pay_url",
    "reply_phone",
    "driver_first_name",
    "item_count",
    "rep_first_name",
    "store_name",
];

/// Seed template bodies (contract 11.5).
pub fn seed_templates() -> [(&'static str, &'static str); 7] {
    [
        ("received", "Hi {{customer_first_name}}, {{brand_name}} got your order {{order_no}}. We will text you a delivery window soon."),
        ("booked", "Hi {{customer_first_name}}, your delivery is booked for {{window_date}}, {{window_time}}. Track it: {{track_url}} Questions? {{reply_phone}}"),
        ("picked_up", "{{brand_name}}: your order {{order_no}} is loaded and on its way to you today."),
        ("on_the_way", "{{brand_name}}: we are on our way. Estimated arrival {{eta_time}}. Track the truck: {{track_url}}"),
        ("delivered", "{{brand_name}}: your order {{order_no}} was delivered. Thank you! {{pay_url}}"),
        ("rep_confirm", "{{brand_name}}: delivery for {{store_name}} order {{order_no}} is booked for {{window_date}}, {{window_time}}."),
        ("update", "{{brand_name}}: an update on your delivery {{order_no}}. Please call {{reply_phone}}."),
    ]
}

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route(
            "/api/v2/delivery/workspaces",
            get(list_workspaces).post(create_workspace),
        )
        .route(
            "/api/v2/delivery/workspace",
            get(get_workspace).patch(patch_workspace),
        )
        .route("/api/v2/delivery/workspace/geocode", get(geocode_search))
        .route(
            "/api/v2/public/delivery/brand/:workspace_id/logo/:photo_id",
            get(brand_logo),
        )
        .route(
            "/api/v2/delivery/members",
            get(list_members).post(invite_member),
        )
        .route(
            "/api/v2/delivery/members/:user_id",
            patch(patch_member).delete(remove_member),
        )
        .route("/api/v2/delivery/invites/:code/accept", post(accept_invite))
        .merge(master_routes(&TRUCKS))
        .merge(master_routes(&STORES))
        .merge(master_routes(&REPS))
        .route("/api/v2/delivery/order-types", get(list_order_types).post(create_order_type))
        .route("/api/v2/delivery/order-types/:id", patch(patch_order_type))
        .route("/api/v2/delivery/templates", get(list_templates))
        .route("/api/v2/delivery/templates/:kind", put(put_template))
        .route("/api/v2/delivery/week", get(week))
        .route("/api/v2/delivery/today", get(today))
        .route("/api/v2/delivery/load/:truck_id/:date", get(load))
        .route(
            "/api/v2/delivery/routes/:id",
            get(get_route).patch(patch_route),
        )
        .route("/api/v2/delivery/routes/:id/publish", post(publish_route))
        .route("/api/v2/delivery/routes/:id/start", post(start_route))
        .route("/api/v2/delivery/routes/:id/finish", post(finish_route))
        .route("/api/v2/delivery/requests", get(list_requests))
        .route("/api/v2/delivery/requests/:id/handle", post(handle_request))
        .route(
            "/api/v2/delivery/photos",
            post(upload_photo).layer(DefaultBodyLimit::max(PHOTO_BODY_LIMIT)),
        )
        .route("/api/v2/delivery/photos/:id", get(get_photo))
}

fn tz_of(name: &str) -> chrono_tz::Tz {
    name.parse::<chrono_tz::Tz>()
        .unwrap_or(chrono_tz::America::Chicago)
}

fn local_today(tz_name: &str) -> NaiveDate {
    Utc::now().with_timezone(&tz_of(tz_name)).date_naive()
}

/// Local wall time (date + minutes after midnight) to UTC.
fn local_to_utc(tz: chrono_tz::Tz, date: NaiveDate, minutes: i64) -> Option<DateTime<Utc>> {
    let naive = date.and_hms_opt(0, 0, 0)? + Duration::minutes(minutes);
    tz.from_local_datetime(&naive)
        .earliest()
        .map(|t| t.with_timezone(&Utc))
}

fn parse_date(v: &str) -> DlResult<NaiveDate> {
    NaiveDate::parse_from_str(v.trim(), "%Y-%m-%d")
        .map_err(|_| DlError::bad("Dates look like 2026-12-16."))
}

fn str_list(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Workspaces
// ---------------------------------------------------------------------------

const WS_OWNER_FIELDS: &[&str] = &[
    "name",
    "brand_name",
    "logo_url",
    "color_primary",
    "color_accent",
    "reply_phone",
    "tz",
    "day_start_min",
    "day_end_min",
    "slot_minutes",
    "warehouse_name",
    "warehouse_address",
    "warehouse_lat",
    "warehouse_lng",
    "dump_address",
    "dump_lat",
    "dump_lng",
    "quiet_start_min",
    "quiet_end_min",
    "sms_enabled",
    "max_texts_per_day",
    "token_ttl_days",
    "retention_months",
    "clerk_org_id",
];
/// Dispatcher: brand, hours, reply phone, day/slot only (contract 7.1).
const WS_DISPATCHER_FIELDS: &[&str] = &[
    "brand_name",
    "logo_url",
    "color_primary",
    "color_accent",
    "reply_phone",
    "day_start_min",
    "day_end_min",
    "slot_minutes",
    "quiet_start_min",
    "quiet_end_min",
];

fn check_workspace_fields(set: &Map<String, Value>) -> DlResult<()> {
    for (k, v) in set {
        match k.as_str() {
            "name" | "brand_name" => {
                let ok = v
                    .as_str()
                    .map(str::trim)
                    .is_some_and(|x| !x.is_empty() && x.chars().count() <= 80);
                if !ok {
                    return Err(DlError::bad(format!("{k} is 1 to 80 characters.")));
                }
            }
            "logo_url" => {
                if !(v.is_null()
                    || v.as_str()
                        .is_some_and(|u| u.starts_with("https://") && u.len() <= 2048))
                {
                    return Err(DlError::bad("logo_url must be an https URL."));
                }
            }
            "color_primary" | "color_accent" => {
                if !v.as_str().is_some_and(is_hex_color) {
                    return Err(DlError::bad(format!("{k} is a color like #2563eb.")));
                }
            }
            "reply_phone" => {
                if !(v.is_null() || v.as_str().is_some_and(is_e164)) {
                    return Err(DlError::bad("reply_phone must be an E.164 number."));
                }
            }
            "tz" => {
                if !v
                    .as_str()
                    .is_some_and(|t| t.parse::<chrono_tz::Tz>().is_ok())
                {
                    return Err(DlError::bad(
                        "tz is an IANA time zone like America/Chicago.",
                    ));
                }
            }
            _ => {}
        }
    }
    Ok(())
}

async fn display_name(conn: &mut PgConnection, user_id: &str) -> String {
    sqlx::query_scalar::<_, Option<String>>("SELECT name FROM users WHERE id = $1")
        .bind(user_id)
        .fetch_optional(&mut *conn)
        .await
        .ok()
        .flatten()
        .flatten()
        .unwrap_or_default()
}

async fn create_workspace(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    body: Bytes,
) -> DlResult<Response> {
    let user = session_user(&state, &headers).await?;
    let b = body_object(&body)?;
    let mut row = pick(&b, &["name", "brand_name", "reply_phone", "tz"]);
    if !row.contains_key("brand_name") {
        if let Some(name) = row.get("name").cloned() {
            row.insert("brand_name".into(), name);
        }
    }
    for f in ["name", "brand_name"] {
        if !row.contains_key(f) {
            return Err(DlError::missing_fields(&[f]));
        }
    }
    check_workspace_fields(&row)?;
    let mut tx = state.db.begin().await?;
    let owned: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM dl_members m JOIN dl_workspaces w ON w.id = m.workspace_id \
         WHERE m.user_id = $1 AND m.role = 'owner' AND w.deleted_at IS NULL",
    )
    .bind(&user)
    .fetch_one(&mut *tx)
    .await?;
    if owned >= MAX_OWNED_WORKSPACES {
        return Err(DlError::bad(format!(
            "You can own at most {MAX_OWNED_WORKSPACES} delivery workspaces."
        )));
    }
    let id = new_id("dlw_");
    row.insert("id".into(), json!(id));
    row.insert("created_by".into(), json!(user));
    let workspace = insert_row(&mut tx, "dl_workspaces", &row).await?;
    let name = display_name(&mut tx, &user).await;
    sqlx::query("INSERT INTO dl_members (workspace_id, user_id, role, display_name) VALUES ($1, $2, 'owner', $3)")
        .bind(&id)
        .bind(&user)
        .bind(name)
        .execute(&mut *tx)
        .await?;
    for t in orders::seed_order_types() {
        let mut r = t.as_object().cloned().unwrap_or_default();
        r.insert("id".into(), json!(new_id("dlot_")));
        r.insert("workspace_id".into(), json!(id));
        insert_row(&mut tx, "dl_order_types", &r).await?;
    }
    for (kind, text) in seed_templates() {
        sqlx::query(
            "INSERT INTO dl_templates (id, workspace_id, kind, version, body, enabled, approved_by) \
             VALUES ($1, $2, $3, 1, $4, true, $5)",
        )
        .bind(new_id("dlte_"))
        .bind(&id)
        .bind(kind)
        .bind(text)
        .bind(format!("user:{user}"))
        .execute(&mut *tx)
        .await?;
    }
    log_event(
        &mut tx,
        &id,
        None,
        None,
        &format!("user:{user}"),
        "workspace.created",
        json!({}),
        false,
    )
    .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(json!({ "workspace": workspace }))).into_response())
}

async fn list_workspaces(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
) -> DlResult<Response> {
    let user = session_user(&state, &headers).await?;
    let list: Value = sqlx::query_scalar(
        "SELECT COALESCE(jsonb_agg(jsonb_build_object('id', w.id, 'name', w.name, 'brand_name', w.brand_name, \
         'role', m.role) ORDER BY w.created_at), '[]'::jsonb) \
         FROM dl_members m JOIN dl_workspaces w ON w.id = m.workspace_id WHERE m.user_id = $1 AND w.deleted_at IS NULL",
    )
    .bind(&user)
    .fetch_one(&state.db)
    .await?;
    Ok(Json(json!({ "workspaces": list })).into_response())
}

fn workspace_view(mut w: Value, role: Role) -> Value {
    if role == Role::Driver {
        if let Some(o) = w.as_object_mut() {
            for k in [
                "square_connection_alias",
                "square_merchant_id",
                "square_location_id",
                "clerk_org_id",
            ] {
                o.remove(k);
            }
        }
    }
    w
}

async fn get_workspace(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
) -> DlResult<Response> {
    let ctx = ctx(&state, &headers).await?;
    let (w, count): (Value, i64) = sqlx::query_as(
        "SELECT to_jsonb(w.*), (SELECT count(*) FROM dl_members m WHERE m.workspace_id = w.id) \
         FROM dl_workspaces w WHERE w.id = $1",
    )
    .bind(&ctx.workspace_id)
    .fetch_one(&state.db)
    .await?;
    Ok(Json(json!({ "workspace": workspace_view(w, ctx.role), "members_count": count, "role": ctx.role.as_str() }))
        .into_response())
}

async fn patch_workspace(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    body: Bytes,
) -> DlResult<Response> {
    let ctx = ctx(&state, &headers).await?;
    ctx.need(Cap::WorkspaceBrandHours)?;
    let b = body_object(&body)?;
    let allowed = if ctx.role == Role::Owner {
        WS_OWNER_FIELDS
    } else {
        WS_DISPATCHER_FIELDS
    };
    if b.keys()
        .any(|k| WS_OWNER_FIELDS.contains(&k.as_str()) && !allowed.contains(&k.as_str()))
    {
        return Err(DlError::forbidden());
    }
    let set = pick(&b, allowed);
    check_workspace_fields(&set)?;
    let mut tx = state.db.begin().await?;
    // dl_workspaces has no workspace_id column, so not update_row.
    let w = update_workspace(&mut tx, &ctx.workspace_id, &set).await?;
    if set.contains_key("logo_url") {
        // A replaced or cleared logo is not kept: one stored logo per workspace.
        sqlx::query(
            "DELETE FROM dl_photos WHERE workspace_id = $1 AND kind = 'logo' \
             AND right(COALESCE($2, ''), length(id) + 6) IS DISTINCT FROM '/logo/' || id",
        )
        .bind(&ctx.workspace_id)
        .bind(w["logo_url"].as_str())
        .execute(&mut *tx)
        .await?;
    }
    let fields: Vec<&String> = set.keys().collect();
    log_event(
        &mut tx,
        &ctx.workspace_id,
        None,
        None,
        &ctx.actor(),
        "workspace.edited",
        json!({ "fields": fields }),
        false,
    )
    .await?;
    if let Some(v) = set.get("sms_enabled") {
        log_event(
            &mut tx,
            &ctx.workspace_id,
            None,
            None,
            &ctx.actor(),
            "workspace.sms_enabled",
            json!({ "value": v }),
            false,
        )
        .await?;
    }
    tx.commit().await?;
    Ok(Json(json!({ "workspace": workspace_view(w, ctx.role) })).into_response())
}

async fn update_workspace(
    conn: &mut PgConnection,
    id: &str,
    set: &Map<String, Value>,
) -> DlResult<Value> {
    let mut parts: Vec<String> = set.keys().map(|c| format!("{c} = r.{c}")).collect();
    parts.push("updated_at = now()".into());
    let sql = format!(
        "UPDATE dl_workspaces AS t SET {} FROM jsonb_populate_record(NULL::dl_workspaces, $2) r \
         WHERE t.id = $1 RETURNING to_jsonb(t.*)",
        parts.join(", ")
    );
    Ok(sqlx::query_scalar::<_, Value>(&sql)
        .bind(id)
        .bind(Value::Object(set.clone()))
        .fetch_one(&mut *conn)
        .await?)
}

// ---------------------------------------------------------------------------
// Members and invites
// ---------------------------------------------------------------------------

async fn list_members(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
) -> DlResult<Response> {
    let ctx = ctx(&state, &headers).await?;
    let list: Value = sqlx::query_scalar(
        "SELECT COALESCE(jsonb_agg(jsonb_build_object('user_id', user_id, 'display_name', display_name, 'role', role) \
         ORDER BY created_at), '[]'::jsonb) FROM dl_members WHERE workspace_id = $1",
    )
    .bind(&ctx.workspace_id)
    .fetch_one(&state.db)
    .await?;
    Ok(Json(json!({ "members": list })).into_response())
}

async fn invite_member(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    body: Bytes,
) -> DlResult<Response> {
    let ctx = ctx(&state, &headers).await?;
    ctx.need(Cap::OwnerOnly)?;
    let b = body_object(&body)?;
    let email = b
        .get("email")
        .and_then(Value::as_str)
        .map(|e| e.trim().to_lowercase())
        .unwrap_or_default();
    if !email.contains('@') || email.len() > 254 {
        return Err(DlError::bad("email is required."));
    }
    let role = b
        .get("role")
        .and_then(Value::as_str)
        .and_then(Role::parse)
        .ok_or_else(|| DlError::bad("role is owner, dispatcher or driver."))?;
    let raw: [u8; 24] = rand::random();
    let code = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw);
    let id = new_id("dli_");
    let mut tx = state.db.begin().await?;
    // Replace previous outstanding roles for this recipient atomically.
    sqlx::query("SELECT id FROM dl_workspaces WHERE id=$1 FOR UPDATE")
        .bind(&ctx.workspace_id).execute(&mut *tx).await?;
    sqlx::query("UPDATE dl_invites SET expires_at=now() WHERE workspace_id=$1 AND lower(email)=$2 AND accepted_at IS NULL AND expires_at>now()")
        .bind(&ctx.workspace_id).bind(&email).execute(&mut *tx).await?;
    let expires_at: DateTime<Utc> = sqlx::query_scalar(
        "INSERT INTO dl_invites (id, workspace_id, email, role, code_hash, expires_at, created_by) \
         VALUES ($1, $2, $3, $4, $5, now() + interval '7 days', $6) RETURNING expires_at",
    )
    .bind(&id)
    .bind(&ctx.workspace_id)
    .bind(&email)
    .bind(role.as_str())
    .bind(Sha256::digest(code.as_bytes()).to_vec())
    .bind(ctx.actor())
    .fetch_one(&mut *tx)
    .await?;
    log_event(
        &mut tx,
        &ctx.workspace_id,
        None,
        None,
        &ctx.actor(),
        "member.invited",
        json!({ "invite_id": id, "role": role.as_str() }),
        false,
    )
    .await?;
    tx.commit().await?;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "invite": { "id": id, "code": code, "expires_at": expires_at } })),
    )
        .into_response())
}

/// 409 when the change would leave the workspace with no owner.
async fn keep_an_owner(
    conn: &mut PgConnection,
    ws: &str,
    user_id: &str,
    new_role: Option<Role>,
) -> DlResult<()> {
    let (current, owners): (Option<String>, i64) = sqlx::query_as(
        "SELECT (SELECT role FROM dl_members WHERE workspace_id = $1 AND user_id = $2), \
         (SELECT count(*) FROM dl_members WHERE workspace_id = $1 AND role = 'owner')",
    )
    .bind(ws)
    .bind(user_id)
    .fetch_one(&mut *conn)
    .await?;
    let Some(current) = current else {
        return Err(DlError::not_found());
    };
    if current == "owner" && owners <= 1 && new_role != Some(Role::Owner) {
        return Err(DlError::new(
            StatusCode::CONFLICT,
            "invalid_transition",
            "A workspace needs at least one owner.",
        )
        .with(json!({ "allowed": [] })));
    }
    Ok(())
}

async fn patch_member(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(user_id): Path<String>,
    body: Bytes,
) -> DlResult<Response> {
    let ctx = ctx(&state, &headers).await?;
    ctx.need(Cap::OwnerOnly)?;
    let b = body_object(&body)?;
    let role = match b.get("role") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_str()
                .and_then(Role::parse)
                .ok_or_else(|| DlError::bad("role is owner, dispatcher or driver."))?,
        ),
    };
    let name = b
        .get("display_name")
        .and_then(Value::as_str)
        .map(|n| n.trim().chars().take(80).collect::<String>());
    let mut tx = state.db.begin().await?;
    texts::lock(&mut tx, &ctx.workspace_id).await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("dl_members:{}", ctx.workspace_id))
        .execute(&mut *tx)
        .await?;
    if role.is_some() {
        keep_an_owner(&mut tx, &ctx.workspace_id, &user_id, role).await?;
    }
    let member: Option<Value> = sqlx::query_scalar(
        "UPDATE dl_members SET role = COALESCE($3, role), display_name = COALESCE($4, display_name) \
         WHERE workspace_id = $1 AND user_id = $2 \
         RETURNING jsonb_build_object('user_id', user_id, 'display_name', display_name, 'role', role)",
    )
    .bind(&ctx.workspace_id)
    .bind(&user_id)
    .bind(role.map(Role::as_str))
    .bind(name)
    .fetch_optional(&mut *tx)
    .await?;
    let member = member.ok_or_else(DlError::not_found)?;
    log_event(
        &mut tx,
        &ctx.workspace_id,
        None,
        None,
        &ctx.actor(),
        "member.updated",
        json!({ "user_id": user_id, "role": member["role"] }),
        false,
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({ "member": member })).into_response())
}

async fn remove_member(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(user_id): Path<String>,
) -> DlResult<Response> {
    let ctx = ctx(&state, &headers).await?;
    ctx.need(Cap::OwnerOnly)?;
    let mut tx = state.db.begin().await?;
    texts::lock(&mut tx, &ctx.workspace_id).await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("dl_members:{}", ctx.workspace_id))
        .execute(&mut *tx)
        .await?;
    keep_an_owner(&mut tx, &ctx.workspace_id, &user_id, None).await?;
    sqlx::query("DELETE FROM dl_members WHERE workspace_id = $1 AND user_id = $2")
        .bind(&ctx.workspace_id)
        .bind(&user_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE dl_routes SET driver_ids = array_remove(driver_ids, $2) WHERE workspace_id = $1 AND $2 = ANY(driver_ids)")
        .bind(&ctx.workspace_id)
        .bind(&user_id)
        .execute(&mut *tx)
        .await?;
    log_event(
        &mut tx,
        &ctx.workspace_id,
        None,
        None,
        &ctx.actor(),
        "member.removed",
        json!({ "user_id": user_id }),
        false,
    )
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn accept_invite(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(code): Path<String>,
) -> DlResult<Response> {
    let user = session_user(&state, &headers).await?;
    let email = super::sharing::verified_email(&user).await?;
    let hash = Sha256::digest(code.trim().as_bytes()).to_vec();
    let mut tx = state.db.begin().await?;
    let invite: Option<(String, String, String)> = sqlx::query_as(
        "SELECT i.id, i.workspace_id, i.role FROM dl_invites i JOIN dl_workspaces w ON w.id = i.workspace_id \
         WHERE (i.code_hash = $1 OR i.id = $2) AND lower(i.email) = $3 AND i.accepted_at IS NULL AND i.expires_at > now() AND w.deleted_at IS NULL FOR UPDATE OF i",
    )
    .bind(hash)
    .bind(&code)
    .bind(&email)
    .fetch_optional(&mut *tx)
    .await?;
    let (invite_id, ws, role) = invite.ok_or_else(DlError::not_found)?;
    // Older outstanding invites must not restore a previous role after removal.
    sqlx::query("UPDATE dl_invites SET expires_at=now() WHERE workspace_id=$1 AND lower(email)=$2 AND id<>$3 AND accepted_at IS NULL AND expires_at>now()")
        .bind(&ws).bind(&email).bind(&invite_id).execute(&mut *tx).await?;
    let name = display_name(&mut tx, &user).await;
    sqlx::query(
        "INSERT INTO dl_members (workspace_id, user_id, role, display_name) VALUES ($1, $2, $3, $4) \
         ON CONFLICT (workspace_id, user_id) DO NOTHING",
    )
    .bind(&ws)
    .bind(&user)
    .bind(&role)
    .bind(name)
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE dl_invites SET accepted_by = $2, accepted_at = now() WHERE id = $1")
        .bind(&invite_id)
        .bind(&user)
        .execute(&mut *tx)
        .await?;
    let actual: String =
        sqlx::query_scalar("SELECT role FROM dl_members WHERE workspace_id = $1 AND user_id = $2")
            .bind(&ws)
            .bind(&user)
            .fetch_one(&mut *tx)
            .await?;
    log_event(
        &mut tx,
        &ws,
        None,
        None,
        &format!("user:{user}"),
        "member.joined",
        json!({ "invite_id": invite_id, "role": actual }),
        false,
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({ "workspace_id": ws, "role": actual })).into_response())
}

// ---------------------------------------------------------------------------
// Trucks, stores, reps (GET M; write O D)
// ---------------------------------------------------------------------------

pub struct Master {
    table: &'static str,
    prefix: &'static str,
    plural: &'static str,
    singular: &'static str,
    fields: &'static [&'static str],
    required: &'static [&'static str],
}

static TRUCKS: Master = Master {
    table: "dl_trucks",
    prefix: "dlt_",
    plural: "trucks",
    singular: "truck",
    fields: &["name", "capacity_units", "skills", "active", "rig_profile"],
    required: &["name"],
};
static STORES: Master = Master {
    table: "dl_stores",
    prefix: "dlst_",
    plural: "stores",
    singular: "store",
    fields: &["name", "address", "lat", "lng", "notes"],
    required: &["name"],
};
static REPS: Master = Master {
    table: "dl_reps",
    prefix: "dlr_",
    plural: "reps",
    singular: "rep",
    fields: &["store_id","name","phone","opted_out_at","email","branch_role","contact_notes"],
    required: &["name"],
};

fn master_routes(m: &'static Master) -> Router<Arc<ApiState>> {
    Router::new()
        .route(
            &format!("/api/v2/delivery/{}", m.plural),
            get(move |State(st): State<Arc<ApiState>>, h: HeaderMap| master_list(m, st, h)).post(
                move |State(st): State<Arc<ApiState>>, h: HeaderMap, b: Bytes| {
                    master_create(m, st, h, b)
                },
            ),
        )
        .route(
            &format!("/api/v2/delivery/{}/:id", m.plural),
            patch(
                move |State(st): State<Arc<ApiState>>,
                      h: HeaderMap,
                      Path(id): Path<String>,
                      b: Bytes| { master_patch(m, st, h, id, b) },
            )
            .delete(
                move |State(st): State<Arc<ApiState>>, h: HeaderMap, Path(id): Path<String>| {
                    master_delete(m, st, h, id)
                },
            ),
        )
}

fn keyed(key: &str, value: Value) -> Value {
    let mut o = Map::new();
    o.insert(key.to_string(), value);
    Value::Object(o)
}

async fn check_master(
    conn: &mut PgConnection,
    ws: &str,
    m: &Master,
    set: &Map<String, Value>,
) -> DlResult<()> {
    for (k, v) in set {
        if let Value::String(x) = v {
            if x.chars().count() > 500 {
                return Err(DlError::bad(format!("{k} is too long.")));
            }
        }
    }
    if let Some(name) = set.get("name") {
        if !name.as_str().is_some_and(|n| !n.trim().is_empty()) {
            return Err(DlError::bad("name can't be empty."));
        }
    }
    if m.table == "dl_trucks" {
        if let Some(profile) = set.get("rig_profile") { super::equipment::validate_profile(profile)?; }
        if let Some(c) = set.get("capacity_units") {
            if !c.as_f64().is_some_and(|c| (0.0..=999_999.0).contains(&c)) {
                return Err(DlError::bad("capacity_units is a number from 0."));
            }
        }
        if let Some(skills) = set.get("skills") {
            let ok = skills
                .as_array()
                .is_some_and(|a| a.len() <= 20 && a.iter().all(Value::is_string));
            if !ok {
                return Err(DlError::bad("skills is a list of words like liftgate."));
            }
        }
    }
    if m.table == "dl_reps" {
        for key in ["email", "branch_role", "contact_notes"] {
            if let Some(v) = set.get(key) {
                if !v.is_null() && !v.as_str().is_some_and(|x| x.len() <= 1000 && (key != "email" || (x.contains('@') && !x.contains(char::is_whitespace)))) {
                    return Err(DlError::bad("Check the contact details."));
                }
            }
        }
        if let Some(p) = set.get("phone") {
            if !(p.is_null() || p.as_str().is_some_and(is_e164)) {
                return Err(DlError::bad("phone must be an E.164 number."));
            }
        }
        if let Some(store) = set.get("store_id").and_then(Value::as_str) {
            let ok: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM dl_stores WHERE id = $1 AND workspace_id = $2)",
            )
            .bind(store)
            .bind(ws)
            .fetch_one(&mut *conn)
            .await?;
            if !ok {
                return Err(DlError::bad("store_id is not in this workspace."));
            }
        }
    }
    Ok(())
}

async fn master_list(
    m: &'static Master,
    state: Arc<ApiState>,
    headers: HeaderMap,
) -> DlResult<Response> {
    let ctx = ctx(&state, &headers).await?;
    let sql = format!(
        "SELECT COALESCE(jsonb_agg(to_jsonb(t.*) ORDER BY t.name), '[]'::jsonb) FROM {} t WHERE t.workspace_id = $1",
        m.table
    );
    let list: Value = sqlx::query_scalar(&sql)
        .bind(&ctx.workspace_id)
        .fetch_one(&state.db)
        .await?;
    Ok(Json(keyed(m.plural, list)).into_response())
}

async fn master_create(
    m: &'static Master,
    state: Arc<ApiState>,
    headers: HeaderMap,
    body: Bytes,
) -> DlResult<Response> {
    let ctx = ctx(&state, &headers).await?;
    ctx.need(Cap::MasterData)?;
    let b = body_object(&body)?;
    let mut row = pick(&b, m.fields);
    for f in m.required {
        if !row.contains_key(*f) {
            return Err(DlError::missing_fields(&[*f]));
        }
    }
    let mut tx = state.db.begin().await?;
    check_master(&mut tx, &ctx.workspace_id, m, &row).await?;
    row.insert("id".into(), json!(new_id(m.prefix)));
    row.insert("workspace_id".into(), json!(ctx.workspace_id));
    let v = insert_row(&mut tx, m.table, &row).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(keyed(m.singular, v))).into_response())
}

async fn master_patch(
    m: &'static Master,
    state: Arc<ApiState>,
    headers: HeaderMap,
    id: String,
    body: Bytes,
) -> DlResult<Response> {
    let ctx = ctx(&state, &headers).await?;
    ctx.need(Cap::MasterData)?;
    let b = body_object(&body)?;
    let set = pick(&b, m.fields);
    let mut tx = state.db.begin().await?;
    texts::lock(&mut tx, &ctx.workspace_id).await?;
    check_master(&mut tx, &ctx.workspace_id, m, &set).await?;
    let v = update_row(&mut tx, m.table, &id, &ctx.workspace_id, &set, "")
        .await?
        .ok_or_else(DlError::not_found)?;
    tx.commit().await?;
    Ok(Json(keyed(m.singular, v)).into_response())
}

async fn master_delete(
    m: &'static Master,
    state: Arc<ApiState>,
    headers: HeaderMap,
    id: String,
) -> DlResult<Response> {
    let ctx = ctx(&state, &headers).await?;
    ctx.need(Cap::MasterData)?;
    let mut tx = state.db.begin().await?;
    texts::lock(&mut tx, &ctx.workspace_id).await?;
    if m.table == "dl_trucks" {
        // A truck with routes keeps its history: it is retired, not deleted.
        let used: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM dl_routes WHERE truck_id = $1 AND workspace_id = $2)",
        )
        .bind(&id)
        .bind(&ctx.workspace_id)
        .fetch_one(&mut *tx)
        .await?;
        if used {
            sqlx::query("UPDATE dl_trucks SET active = false WHERE id = $1 AND workspace_id = $2")
                .bind(&id)
                .bind(&ctx.workspace_id)
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
            return Ok(StatusCode::NO_CONTENT.into_response());
        }
    }
    let sql = format!(
        "DELETE FROM {} WHERE id = $1 AND workspace_id = $2",
        m.table
    );
    let n = sqlx::query(&sql)
        .bind(&id)
        .bind(&ctx.workspace_id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    if n == 0 {
        return Err(DlError::not_found());
    }
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

// ---------------------------------------------------------------------------
// Order types and templates
// ---------------------------------------------------------------------------

async fn list_order_types(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
) -> DlResult<Response> {
    let ctx = ctx(&state, &headers).await?;
    let list: Value = sqlx::query_scalar(
        "SELECT COALESCE(jsonb_agg(to_jsonb(t.*) ORDER BY t.created_at, t.key), '[]'::jsonb) FROM dl_order_types t WHERE t.workspace_id = $1",
    )
    .bind(&ctx.workspace_id)
    .fetch_one(&state.db)
    .await?;
    Ok(Json(json!({ "order_types": list })).into_response())
}

const REQUIRED_FIELD_NAMES: [&str; 11] = [
    "order_no",
    "customer_name",
    "customer_phone",
    "items",
    "address_text",
    "lat",
    "lng",
    "booked_date",
    "window_start",
    "window_end",
    "store_id",
];

fn check_order_type_fields(set: &Map<String, Value>) -> DlResult<()> {
    if let Some(label) = set.get("label") {
        if !label
            .as_str()
            .is_some_and(|l| !l.trim().is_empty() && l.chars().count() <= 60)
        {
            return Err(DlError::bad("label is 1 to 60 characters."));
        }
    }
    if let Some(triggers) = set.get("triggers") {
        let list = triggers
            .as_array()
            .ok_or_else(|| DlError::bad("triggers is a list."))?;
        for t in list {
            let on_ok = s(t, "on").is_some_and(|o| STATUSES.contains(&o) || o == "start");
            let text_ok = s(t, "text").is_some_and(|k| TEMPLATE_KINDS.contains(&k));
            let to_ok = matches!(s(t, "to"), Some("customer" | "rep"));
            let enabled_ok = t.get("enabled").is_some_and(Value::is_boolean);
            if !(on_ok && text_ok && to_ok && enabled_ok) {
                return Err(DlError::bad(
                    "Each trigger is {on, text, to, enabled} with known values.",
                ));
            }
        }
    }
    if let Some(required) = set.get("required") {
        let obj = required
            .as_object()
            .ok_or_else(|| DlError::bad("required is {received:[...], booked:[...]}."))?;
        for (k, v) in obj {
            let ok = (k == "received" || k == "booked")
                && v.as_array().is_some_and(|a| {
                    a.iter().all(|f| {
                        f.as_str()
                            .is_some_and(|f| REQUIRED_FIELD_NAMES.contains(&f))
                    })
                });
            if !ok {
                return Err(DlError::bad(
                    "required lists known fields for received and booked.",
                ));
            }
        }
    }
    if let Some(steps) = set.get("steps") {
        let ok = steps.as_array().is_some_and(|a| {
            a.iter().all(|st| {
                s(st, "key").is_some_and(|k| STATUSES.contains(&k))
                    && s(st, "label").is_some_and(|l| l.chars().count() <= 60)
            })
        });
        if !ok {
            return Err(DlError::bad(
                "steps is a list of {key, label} with known statuses.",
            ));
        }
    }
    Ok(())
}

// Custom keys keep the seed family before "__" for the stop planner.
async fn create_order_type(
    State(state): State<Arc<ApiState>>, headers: HeaderMap, body: Bytes,
) -> DlResult<Response> {
    let ctx = ctx(&state, &headers).await?;
    ctx.need(Cap::OrderTypes)?;
    let b = body_object(&body)?;
    let base = b.get("base").and_then(Value::as_str).unwrap_or_default();
    let mut row = orders::seed_order_types().into_iter().find(|v| v["key"] == base)
        .and_then(|v| v.as_object().cloned()).ok_or_else(|| DlError::bad("Choose a supported workflow."))?;
    let label = b.get("label").and_then(Value::as_str).unwrap_or_default().trim();
    row.extend(pick(&b, &["triggers","required"]));
    row.insert("label".into(),json!(label));
    check_order_type_fields(&row)?;
    let mut tx=state.db.begin().await?;
    texts::lock(&mut tx,&ctx.workspace_id).await?;
    let duplicate:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM dl_order_types WHERE workspace_id=$1 AND lower(label)=lower($2))")
        .bind(&ctx.workspace_id).bind(label).fetch_one(&mut *tx).await?;
    if duplicate {return Err(DlError::bad("An order type already uses this name."));}
    let id=new_id("dlot_");
    let suffix:String=Sha256::digest(id.as_bytes()).iter().take(12).map(|n| char::from(b'a'+n%26)).collect();
    row.insert("key".into(),json!(format!("{base}__{suffix}")));
    row.insert("id".into(),json!(id));
    row.insert("workspace_id".into(),json!(ctx.workspace_id));
    let saved=insert_row(&mut tx,"dl_order_types",&row).await?;
    log_event(&mut tx,&ctx.workspace_id,None,None,&ctx.actor(),"order_type.created",json!({"order_type_id":id}),false).await?;
    tx.commit().await?;
    Ok(Json(json!({"order_type":saved})).into_response())
}

async fn patch_order_type(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Bytes,
) -> DlResult<Response> {
    let ctx = ctx(&state, &headers).await?;
    ctx.need(Cap::OrderTypes)?;
    let b = body_object(&body)?;
    if b.contains_key("flow") || b.contains_key("key") || b.contains_key("stops") {
        return Err(DlError::bad(
            "The flow, key and stops of an order type are fixed.",
        ));
    }
    let set = pick(&b, &["label", "triggers", "required", "steps"]);
    check_order_type_fields(&set)?;
    let mut tx = state.db.begin().await?;
    texts::lock(&mut tx, &ctx.workspace_id).await?;
    let v = update_row(&mut tx, "dl_order_types", &id, &ctx.workspace_id, &set, "")
        .await?
        .ok_or_else(DlError::not_found)?;
    let fields: Vec<&String> = set.keys().collect();
    log_event(
        &mut tx,
        &ctx.workspace_id,
        None,
        None,
        &ctx.actor(),
        "order_type.edited",
        json!({ "order_type_id": id, "fields": fields }),
        false,
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({ "order_type": v })).into_response())
}

async fn list_templates(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
) -> DlResult<Response> {
    let ctx = ctx(&state, &headers).await?;
    let list: Value = sqlx::query_scalar(
        "SELECT COALESCE(jsonb_agg(jsonb_build_object('kind', kind, 'version', version, 'body', body, 'enabled', enabled) \
         ORDER BY kind), '[]'::jsonb) FROM (SELECT DISTINCT ON (kind) kind, version, body, enabled FROM dl_templates \
         WHERE workspace_id = $1 ORDER BY kind, version DESC) cur",
    )
    .bind(&ctx.workspace_id)
    .fetch_one(&state.db)
    .await?;
    Ok(Json(json!({ "templates": list })).into_response())
}

/// `{{name}}` variables a template body uses.
pub fn template_vars(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = body;
    while let Some(start) = rest.find("{{") {
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else { break };
        out.push(after[..end].trim().to_string());
        rest = &after[end + 2..];
    }
    out
}

async fn put_template(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(kind): Path<String>,
    body: Bytes,
) -> DlResult<Response> {
    let ctx = ctx(&state, &headers).await?;
    ctx.need(Cap::MasterData)?;
    if !TEMPLATE_KINDS.contains(&kind.as_str()) {
        return Err(DlError::not_found());
    }
    let b = body_object(&body)?;
    let text = b
        .get("body")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    if text.is_empty() {
        return Err(DlError::missing_fields(&["body"]));
    }
    let unknown: Vec<String> = template_vars(&text)
        .into_iter()
        .filter(|v| !TEMPLATE_VARS.contains(&v.as_str()))
        .collect();
    let too_long = text.chars().count() > TEMPLATE_MAX_CHARS;
    if !unknown.is_empty() || too_long || !texts::template_syntax_valid(&text) {
        return Err(DlError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "template_invalid",
            "The template has unknown variables or is too long.",
        )
        .with(json!({ "unknown_vars": unknown, "too_long": too_long })));
    }
    let mut tx = state.db.begin().await?;
    texts::lock(&mut tx, &ctx.workspace_id).await?;
    let current: Option<(i32, bool)> = sqlx::query_as(
        "SELECT version, enabled FROM dl_templates WHERE workspace_id = $1 AND kind = $2 ORDER BY version DESC LIMIT 1 FOR UPDATE",
    )
    .bind(&ctx.workspace_id)
    .bind(&kind)
    .fetch_optional(&mut *tx)
    .await?;
    let (version, was_enabled) = current.unwrap_or((0, true));
    let enabled = b
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(was_enabled);
    // Dispatchers edit text; the owner switches the received/booked texts on or off (contract 3).
    if ctx.role != Role::Owner && enabled != was_enabled && (kind == "received" || kind == "booked")
    {
        return Err(DlError::forbidden());
    }
    let template: Value = sqlx::query_scalar(
        "INSERT INTO dl_templates (id, workspace_id, kind, version, body, enabled, approved_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7) \
         RETURNING jsonb_build_object('kind', kind, 'version', version, 'body', body, 'enabled', enabled)",
    )
    .bind(new_id("dlte_"))
    .bind(&ctx.workspace_id)
    .bind(&kind)
    .bind(version + 1)
    .bind(&text)
    .bind(enabled)
    .bind(ctx.actor())
    .fetch_one(&mut *tx)
    .await?;
    log_event(
        &mut tx,
        &ctx.workspace_id,
        None,
        None,
        &ctx.actor(),
        "template.saved",
        json!({ "kind": kind, "version": version + 1, "enabled": enabled }),
        false,
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({ "template": template })).into_response())
}

// ---------------------------------------------------------------------------
// Week board, today, load
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct WeekQuery {
    start: Option<String>,
}

async fn week(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Query(q): Query<WeekQuery>,
) -> DlResult<Response> {
    let ctx = ctx(&state, &headers).await?;
    ctx.need(Cap::OrdersWrite)?;
    let tz = tz_of(&ctx.tz);
    let start = match q.start.as_deref().filter(|x| !x.is_empty()) {
        Some(d) => parse_date(d)?,
        None => {
            let today = local_today(&ctx.tz);
            today - Duration::days(today.weekday().num_days_from_monday() as i64)
        }
    };
    if start.weekday() != Weekday::Mon {
        return Err(DlError::bad("start is a Monday."));
    }
    let end = start + Duration::days(6);
    let (day_start, day_end, slot): (i32, i32, i32) = sqlx::query_as(
        "SELECT day_start_min, day_end_min, slot_minutes FROM dl_workspaces WHERE id = $1",
    )
    .bind(&ctx.workspace_id)
    .fetch_one(&state.db)
    .await?;
    let sql = format!(
        "SELECT {ORDER_SUMMARY}, o.booked_date, o.window_start FROM dl_orders o JOIN dl_order_types t ON t.id = o.type_id \
         WHERE o.workspace_id = $1 AND o.booked_date BETWEEN $2 AND $3 AND o.status <> 'cancelled' \
         ORDER BY o.window_start NULLS LAST, o.id"
    );
    let rows: Vec<(Value, NaiveDate, Option<DateTime<Utc>>)> = sqlx::query_as(&sql)
        .bind(&ctx.workspace_id)
        .bind(start)
        .bind(end)
        .fetch_all(&state.db)
        .await?;
    let loads: Vec<(NaiveDate, String, f64, bool)> = sqlx::query_as(
        "SELECT o.booked_date, o.truck_id, COALESCE(SUM(i.qty * COALESCE(i.size_units, 0)), 0)::float8, bool_or(i.size_units IS NULL) \
         FROM dl_orders o JOIN dl_items i ON i.order_id = o.id \
         WHERE o.workspace_id = $1 AND o.booked_date BETWEEN $2 AND $3 AND o.status <> 'cancelled' \
         AND o.truck_id IS NOT NULL AND NOT i.is_removal GROUP BY 1, 2",
    )
    .bind(&ctx.workspace_id)
    .bind(start)
    .bind(end)
    .fetch_all(&state.db)
    .await?;
    let trucks: Value = sqlx::query_scalar(
        "SELECT COALESCE(jsonb_agg(jsonb_build_object('id', id, 'name', name, 'capacity_units', capacity_units, \
         'skills', skills, 'rig_profile', rig_profile) ORDER BY name), '[]'::jsonb) FROM dl_trucks WHERE workspace_id = $1 AND active",
    )
    .bind(&ctx.workspace_id)
    .fetch_one(&state.db)
    .await?;
    let unscheduled: Value = sqlx::query_scalar(&format!(
        "SELECT COALESCE(jsonb_agg({ORDER_SUMMARY} ORDER BY o.created_at), '[]'::jsonb) \
         FROM dl_orders o JOIN dl_order_types t ON t.id = o.type_id WHERE o.workspace_id = $1 \
         AND (o.status = 'received' OR (o.status = 'booked' AND (o.booked_date IS NULL OR o.truck_id IS NULL)))"
    ))
    .bind(&ctx.workspace_id)
    .fetch_one(&state.db)
    .await?;
    let capacity = |truck: &str| -> f64 {
        trucks
            .as_array()
            .and_then(|a| a.iter().find(|t| s(t, "id") == Some(truck)))
            .and_then(|t| t["capacity_units"].as_f64())
            .unwrap_or(0.0)
    };
    let slot = slot.max(30) as i64;
    let n_slots = (((day_end - day_start) as i64).max(slot) + slot - 1) / slot;
    let mut days = Vec::new();
    for d in 0..7 {
        let date = start + Duration::days(d);
        let mut slots: Vec<(Value, Vec<Value>)> = (0..n_slots)
            .map(|i| {
                let a = day_start as i64 + i * slot;
                let b = (a + slot).min(day_end.max(day_start + slot as i32) as i64);
                (
                    json!({ "start": local_to_utc(tz, date, a), "end": local_to_utc(tz, date, b) }),
                    Vec::new(),
                )
            })
            .collect();
        for (summary, booked, window_start) in rows.iter().filter(|r| r.1 == date) {
            let _ = booked;
            let minute = window_start
                .map(|w| {
                    let local = w.with_timezone(&tz);
                    (local.hour_min() - day_start as i64).max(0)
                })
                .unwrap_or(0);
            let idx = ((minute / slot) as usize).min(slots.len().saturating_sub(1));
            if let Some(cell) = slots.get_mut(idx) {
                cell.1.push(summary.clone());
            }
        }
        let load_by_truck: Vec<Value> = loads
            .iter()
            .filter(|l| l.0 == date)
            .map(|(_, truck, used, incomplete)| json!({ "truck_id": truck, "used_units": used, "capacity_units": capacity(truck.as_str()), "load_incomplete": incomplete }))
            .collect();
        let slots: Vec<Value> = slots
            .into_iter()
            .map(|(mut v, orders)| {
                v["orders"] = Value::Array(orders);
                v
            })
            .collect();
        days.push(json!({ "date": date.format("%Y-%m-%d").to_string(), "slots": slots, "load_by_truck": load_by_truck }));
    }
    Ok(Json(json!({ "days": days, "unscheduled": unscheduled, "trucks": trucks })).into_response())
}

trait HourMin {
    fn hour_min(&self) -> i64;
}
impl<T: chrono::Timelike> HourMin for T {
    fn hour_min(&self) -> i64 {
        self.hour() as i64 * 60 + self.minute() as i64
    }
}

#[derive(Debug, Deserialize)]
struct DateQuery {
    date: Option<String>,
}

/// SQL for one route card: route, truck, drivers, stops with their order summary, last crew ping.
const ROUTE_CARD: &str = "jsonb_build_object( \
    'route', to_jsonb(r.*) - 'vroom_request', \
    'truck', (SELECT jsonb_build_object('id', tr.id, 'name', tr.name, 'capacity_units', tr.capacity_units, 'rig_profile', tr.rig_profile) FROM dl_trucks tr WHERE tr.id = r.truck_id), \
    'drivers', COALESCE((SELECT jsonb_agg(jsonb_build_object('user_id', m.user_id, 'display_name', m.display_name)) \
        FROM dl_members m WHERE m.workspace_id = r.workspace_id AND m.user_id = ANY(r.driver_ids)), '[]'::jsonb), \
    'stops', COALESCE((SELECT jsonb_agg(to_jsonb(st.*) || jsonb_build_object('order', ORDER_SUMMARY_SQL) ORDER BY st.seq) \
        FROM dl_stops st JOIN dl_orders o ON o.id = st.order_id JOIN dl_order_types t ON t.id = o.type_id \
        WHERE st.route_id = r.id), '[]'::jsonb), \
    'crew', (SELECT jsonb_build_object('lat', p.lat, 'lng', p.lng, 'at', p.at) FROM dl_pings p \
        WHERE p.route_id = r.id ORDER BY p.at DESC LIMIT 1))";

pub(super) fn route_card_sql() -> String {
    ROUTE_CARD.replace("ORDER_SUMMARY_SQL", ORDER_SUMMARY)
}

async fn today(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Query(q): Query<DateQuery>,
) -> DlResult<Response> {
    let ctx = ctx(&state, &headers).await?;
    let date = match q.date.as_deref().filter(|x| !x.is_empty()) {
        Some(d) => parse_date(d)?,
        None => local_today(&ctx.tz),
    };
    let driver = if ctx.is_staff() {
        None
    } else {
        Some(ctx.user_id.clone())
    };
    let sql = format!(
        "SELECT COALESCE(jsonb_agg({} ORDER BY r.created_at), '[]'::jsonb) FROM dl_routes r \
         WHERE r.workspace_id = $1 AND r.date = $2 AND r.status <> 'cancelled' AND ($3::text IS NULL OR $3 = ANY(r.driver_ids))",
        route_card_sql()
    );
    let routes: Value = sqlx::query_scalar(&sql)
        .bind(&ctx.workspace_id)
        .bind(date)
        .bind(&driver)
        .fetch_one(&state.db)
        .await?;
    let pending = texts::pending(&state.db, &ctx).await?;
    let requests = if ctx.is_staff() {
        open_requests(&state, &ctx.workspace_id).await?
    } else {
        json!([])
    };
    Ok(Json(json!({ "date": date.format("%Y-%m-%d").to_string(), "routes": routes, "pending_texts": pending, "open_requests": requests }))
        .into_response())
}

async fn load(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path((truck_id, date)): Path<(String, String)>,
) -> DlResult<Response> {
    let ctx = ctx(&state, &headers).await?;
    let date = parse_date(&date)?;
    let truck: Option<(String, String, f64, Value)> =
        sqlx::query_as("SELECT id, name, capacity_units::float8, rig_profile FROM dl_trucks WHERE id = $1 AND workspace_id = $2")
            .bind(&truck_id)
            .bind(&ctx.workspace_id)
            .fetch_optional(&state.db)
            .await?;
    let (truck_id, truck_name, capacity, rig_profile) = truck.ok_or_else(DlError::not_found)?;
    let route: Option<(String, Vec<String>)> =
        sqlx::query_as("SELECT id, driver_ids FROM dl_routes WHERE workspace_id = $1 AND date = $2 AND truck_id = $3")
            .bind(&ctx.workspace_id)
            .bind(date)
            .bind(&truck_id)
            .fetch_optional(&state.db)
            .await?;
    if !ctx.is_staff() {
        // Contract 3: drivers see the load list of routes they drive.
        let drivers = route.as_ref().map(|r| r.1.clone()).unwrap_or_default();
        ctx.on_route(Cap::StopActions, &drivers)?;
    }
    let rows: Vec<Value> = match &route {
        None => Vec::new(),
        Some((route_id, _)) => sqlx::query_scalar(
            "SELECT jsonb_build_object('seq',st.seq,'kind',st.kind,'status',st.status,'order_id',o.id, \
             'order_no',o.order_no,'order_status',o.status,'type_key',ot.key,'items', \
             COALESCE((SELECT jsonb_agg(jsonb_build_object('sku',i.sku,'description',i.description,'qty',i.qty, \
             'size_units',i.size_units,'is_removal',i.is_removal,'removal_text',i.removal_text,'length_in',i.length_in,'width_in',i.width_in,'height_in',i.height_in,'weight_lb',i.weight_lb,'cargo_zone',i.cargo_zone) ORDER BY i.position) \
             FROM dl_items i WHERE i.order_id=o.id AND (CASE WHEN st.kind IN ('removal','dump') \
             THEN (i.is_removal OR split_part(ot.key,'__',1)='removal_only') ELSE NOT i.is_removal END)), '[]'::jsonb)) \
             FROM dl_stops st JOIN dl_orders o ON o.id=st.order_id \
             JOIN dl_order_types ot ON ot.id=o.type_id AND ot.workspace_id=o.workspace_id \
             WHERE st.route_id=$1 ORDER BY st.seq,st.id",
        ).bind(route_id).fetch_all(&state.db).await?,
    };
    let progress = load_progress(&rows, capacity);
    let mut load_order: Vec<Value> = rows.iter().rev()
        .filter(|r| r["kind"] == "delivery" && r["status"] != "done" && r["status"] != "skipped" && r["order_status"] != "cancelled")
        .map(|r| json!({"seq":r["seq"],"kind":r["kind"],"order_id":r["order_id"],"order_no":r["order_no"]})).collect();
    load_order.extend(rows.iter().filter(|r| r["kind"] == "removal" && r["status"] != "done" && r["status"] != "skipped" && r["order_status"] != "cancelled")
        .map(|r| json!({"seq":r["seq"],"kind":r["kind"],"order_id":r["order_id"],"order_no":r["order_no"]})));
    Ok(Json(json!({
        "truck": { "id": truck_id, "name": truck_name, "capacity_units": capacity, "rig_profile":rig_profile },
        "physical_plan":super::equipment::load_plan(&rows,&rig_profile),
        "date": date.format("%Y-%m-%d").to_string(),
        "used_units": progress["used_units"], "available_units": progress["available_units"],
        "peak_units": progress["peak_units"], "load_incomplete": progress["load_incomplete"],
        "over_capacity": progress["over_capacity"], "stops": rows, "load_order": load_order,
        "load_timeline": progress["timeline"]
    }))
    .into_response())
}

/// Current cargo follows completed physical actions; planned peak follows stop
/// order. Removals remain aboard until the corresponding dump is completed.
fn load_progress(rows: &[Value], capacity: f64) -> Value {
    let (mut current, mut planned, mut peak) = (0.0_f64, 0.0_f64, 0.0_f64);
    let mut incomplete = false;
    let mut current_incomplete = false;
    let mut timeline = Vec::new();
    for row in rows {
        if row["status"] == "skipped" {
            continue;
        }
        let kind = row["kind"].as_str().unwrap_or("");
        let sign = match kind {
            "pickup" | "removal" => 1.0,
            "delivery" | "dump" => -1.0,
            _ => continue,
        };
        let mut amount = 0.0;
        let mut unknown = false;
        for item in row["items"].as_array().into_iter().flatten() {
            match (item["qty"].as_f64(), item["size_units"].as_f64()) {
                (Some(q), Some(size))
                    if q > 0.0 && size >= 0.0 && q.is_finite() && size.is_finite() =>
                {
                    amount += q * size
                }
                _ => unknown = true,
            }
        }
        if row["status"] == "done" {
            current += sign * amount;
            current_incomplete |= unknown || current < -0.001;
        }
        if row["order_status"] != "cancelled" || row["status"] == "done" {
            planned += sign * amount;
            incomplete |= unknown || planned < -0.001;
            peak = peak.max(planned);
            timeline.push(json!({"seq":row["seq"],"kind":kind,"used_units":planned.max(0.0),"unknown_size":unknown}));
        }
    }
    incomplete |= current_incomplete;
    json!({"used_units":current.max(0.0),"available_units":if current_incomplete {Value::Null} else {json!((capacity-current).max(0.0))},
        "peak_units":peak,"load_incomplete":incomplete,"over_capacity":current>capacity || peak>capacity,"timeline":timeline})
}

// ---------------------------------------------------------------------------
// Routes (manifests)
// ---------------------------------------------------------------------------

struct RouteRow {
    route: Value,
    drivers: Vec<String>,
}

impl RouteRow {
    fn id(&self) -> String {
        s(&self.route, "id").unwrap_or_default().to_string()
    }
    fn status(&self) -> String {
        s(&self.route, "status").unwrap_or_default().to_string()
    }
}

async fn lock_route(conn: &mut PgConnection, ws: &str, id: &str) -> DlResult<RouteRow> {
    texts::lock(conn, ws).await?;
    let route: Option<Value> = sqlx::query_scalar(
        "SELECT to_jsonb(r.*) FROM dl_routes r WHERE r.id = $1 AND r.workspace_id = $2 FOR UPDATE",
    )
    .bind(id)
    .bind(ws)
    .fetch_optional(&mut *conn)
    .await?;
    let route = route.ok_or_else(DlError::not_found)?;
    let drivers = str_list(&route["driver_ids"]);
    Ok(RouteRow { route, drivers })
}

/// Log `route.<op>` and queue `delivery.route.updated` for the route's members.
async fn route_event(
    conn: &mut PgConnection,
    ctx: &Ctx,
    route: &Value,
    op: &str,
    emits: &mut Vec<Emit>,
) -> DlResult<()> {
    let id = s(route, "id").unwrap_or_default();
    let ev = log_event(
        conn,
        &ctx.workspace_id,
        None,
        Some(id),
        &ctx.actor(),
        &format!("route.{op}"),
        json!({ "status": route["status"], "revision": route["revision"] }),
        false,
    )
    .await?;
    emits.push(Emit {
        name: "delivery.route.updated",
        data: json!({
            "workspace_id": ctx.workspace_id, "route_id": id, "date": route["date"], "truck_id": route["truck_id"],
            "revision": route["revision"], "status": route["status"]
        }),
        row_id: ev.to_string(),
        drivers: Some(str_list(&route["driver_ids"])),
    });
    Ok(())
}

async fn get_route(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> DlResult<Response> {
    let ctx = ctx(&state, &headers).await?;
    let sql = format!(
        "SELECT {} || jsonb_build_object('revisions', COALESCE((SELECT jsonb_agg(jsonb_build_object('revision', v.revision, \
         'created_at', v.created_at) ORDER BY v.revision) FROM dl_route_revisions v WHERE v.route_id = r.id), '[]'::jsonb)), \
         r.driver_ids FROM dl_routes r WHERE r.id = $1 AND r.workspace_id = $2",
        route_card_sql()
    );
    let row: Option<(Value, Vec<String>)> = sqlx::query_as(&sql)
        .bind(&id)
        .bind(&ctx.workspace_id)
        .fetch_optional(&state.db)
        .await?;
    let (card, drivers) = row.ok_or_else(DlError::not_found)?;
    if !ctx.is_staff() {
        ctx.on_route(Cap::StopActions, &drivers)?;
    }
    Ok(Json(card).into_response())
}

async fn patch_route(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Bytes,
) -> DlResult<Response> {
    let ctx = ctx(&state, &headers).await?;
    ctx.need(Cap::OrdersWrite)?;
    let b = body_object(&body)?;
    let mut tx = state.db.begin().await?;
    let r = lock_route(&mut tx, &ctx.workspace_id, &id).await?;
    if matches!(r.status().as_str(), "done" | "cancelled") {
        return Err(DlError::invalid_transition(&[]));
    }
    if let Some(drivers) = b.get("driver_ids") {
        let list = drivers
            .as_array()
            .filter(|a| a.len() <= 10 && a.iter().all(Value::is_string))
            .ok_or_else(|| DlError::bad("driver_ids is a list of member user ids."))?;
        let ids: Vec<String> = list
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect();
        let members: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM dl_members WHERE workspace_id = $1 AND user_id = ANY($2)",
        )
        .bind(&ctx.workspace_id)
        .bind(&ids)
        .fetch_one(&mut *tx)
        .await?;
        let mut unique = ids.clone();
        unique.sort();
        unique.dedup();
        if members as usize != unique.len() {
            return Err(DlError::bad(
                "Every driver must be a member of this workspace.",
            ));
        }
        sqlx::query("UPDATE dl_routes SET driver_ids = $2 WHERE id = $1")
            .bind(&id)
            .bind(&unique)
            .execute(&mut *tx)
            .await?;
    }
    let mut reordered = false;
    if let Some(stops) = b.get("stops") {
        let existing: Vec<(String, i32, String, String, String)> = sqlx::query_as(
            "SELECT id,seq,status,order_id,kind FROM dl_stops WHERE route_id=$1 ORDER BY seq,id FOR UPDATE"
        ).bind(&id).fetch_all(&mut *tx).await?;
        let proposed = stops
            .as_array()
            .ok_or_else(|| DlError::bad("stops is a list."))?;
        let mut positions: std::collections::HashMap<String, i32> =
            existing.iter().map(|r| (r.0.clone(), r.1)).collect();
        let mut seen = std::collections::HashSet::new();
        for entry in proposed {
            let stop =
                s(entry, "stop_id").ok_or_else(|| DlError::bad("Each stop needs stop_id."))?;
            if !seen.insert(stop) {
                return Err(DlError::bad("A stop may appear only once."));
            }
            let row = existing
                .iter()
                .find(|r| r.0 == stop)
                .ok_or_else(|| DlError::bad("A stop is not on this route."))?;
            if let Some(value) = entry.get("seq") {
                let seq = value
                    .as_i64()
                    .filter(|n| (1..=10000).contains(n))
                    .ok_or_else(|| DlError::bad("Stop sequence must be a positive integer."))?
                    as i32;
                if seq != row.1 && row.2 != "pending" {
                    return Err(DlError::bad("An active or completed stop cannot move."));
                }
                reordered |= seq != row.1;
                positions.insert(stop.to_string(), seq);
            }
        }
        let unique: std::collections::HashSet<i32> = positions.values().copied().collect();
        if unique.len() != positions.len() {
            return Err(DlError::bad("Every stop needs a unique sequence."));
        }
        for row in &existing {
            let before = match row.4.as_str() {
                "delivery" => Some("pickup"),
                "dump" => Some("removal"),
                "removal" => Some("delivery"),
                _ => None,
            };
            if let Some(kind) = before {
                if let Some(predecessor) = existing.iter().find(|r| r.3 == row.3 && r.4 == kind) {
                    if positions[&predecessor.0] >= positions[&row.0] {
                        return Err(DlError::bad(
                            "Keep pickups before delivery, and removals before dump stops.",
                        ));
                    }
                }
            }
        }
        let list = stops
            .as_array()
            .ok_or_else(|| DlError::bad("stops is a list of {stop_id, seq?, locked?}."))?;
        for st in list {
            let stop_id =
                s(st, "stop_id").ok_or_else(|| DlError::bad("Each stop needs stop_id."))?;
            let seq = st.get("seq").and_then(Value::as_i64).map(|v| v as i32);
            // A stop moved by hand is locked unless the request says otherwise.
            let locked = st
                .get("locked")
                .and_then(Value::as_bool)
                .or(seq.map(|_| true));
            let n = sqlx::query(
                "UPDATE dl_stops SET seq = COALESCE($3, seq), locked = COALESCE($4, locked), revision = revision + 1 \
                 WHERE id = $1 AND route_id = $2",
            )
            .bind(stop_id)
            .bind(&id)
            .bind(seq)
            .bind(locked)
            .execute(&mut *tx)
            .await?
            .rows_affected();
            if n == 0 {
                return Err(DlError::bad("A stop_id is not on this route."));
            }
        }
    }
    if reordered {
        sqlx::query("INSERT INTO dl_route_revisions(route_id,revision,vroom_solution,created_by) SELECT id,revision,vroom_solution,$2 FROM dl_routes WHERE id=$1 ON CONFLICT DO NOTHING")
            .bind(&id).bind(ctx.actor()).execute(&mut *tx).await?;
        sqlx::query("UPDATE dl_routes SET vroom_request=NULL,vroom_solution=NULL,optimized_at=NULL WHERE id=$1")
            .bind(&id).execute(&mut *tx).await?;
        sqlx::query("UPDATE dl_stops SET eta=NULL,revision=revision+1 WHERE route_id=$1 AND status IN ('pending','en_route')")
            .bind(&id).execute(&mut *tx).await?;
    }
    let route: Value = sqlx::query_scalar(
        "UPDATE dl_routes AS r SET revision = r.revision + 1 WHERE r.id = $1 RETURNING to_jsonb(r.*) - 'vroom_request'",
    )
    .bind(&id)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO dl_route_revisions (route_id, revision, vroom_solution, created_by) \
         SELECT id, revision, vroom_solution, $2 FROM dl_routes WHERE id = $1 ON CONFLICT DO NOTHING",
    )
    .bind(&id)
    .bind(ctx.actor())
    .execute(&mut *tx)
    .await?;
    let mut emits = Vec::new();
    route_event(&mut tx, &ctx, &route, "edited", &mut emits).await?;
    tx.commit().await?;
    fire(&state.db, &ctx.workspace_id, emits);
    Ok(Json(json!({ "route": route })).into_response())
}

async fn set_route_status(conn: &mut PgConnection, id: &str, status: &str) -> DlResult<Value> {
    Ok(sqlx::query_scalar(
        "UPDATE dl_routes AS r SET status = $2, \
         started_at = CASE WHEN $2 = 'started' THEN now() ELSE r.started_at END, \
         finished_at = CASE WHEN $2 = 'done' THEN now() ELSE r.finished_at END \
         WHERE r.id = $1 RETURNING to_jsonb(r.*) - 'vroom_request'",
    )
    .bind(id)
    .bind(status)
    .fetch_one(&mut *conn)
    .await?)
}

async fn publish_route(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> DlResult<Response> {
    let ctx = ctx(&state, &headers).await?;
    ctx.need(Cap::OrdersWrite)?;
    let mut tx = state.db.begin().await?;
    let r = lock_route(&mut tx, &ctx.workspace_id, &id).await?;
    if r.status() != "draft" {
        return Err(DlError::invalid_transition(&[]));
    }
    let route = set_route_status(&mut tx, &id, "published").await?;
    let mut emits = Vec::new();
    route_event(&mut tx, &ctx, &route, "published", &mut emits).await?;
    tx.commit().await?;
    fire(&state.db, &ctx.workspace_id, emits);
    let date = s(&route, "date").unwrap_or_default().to_string();
    notify::spawn_crew_push(
        state.db.clone(),
        ctx.workspace_id.clone(),
        r.drivers.clone(),
        format!("Your route for {date} is ready"),
        format!("delivery:route:{id}"),
    );
    Ok(Json(json!({ "route": route })).into_response())
}

/// `POST /routes/:id/start`: route `started` and one `on_the_way` hold per
/// customer stop. Stops are not set en_route here (contract 7.5).
async fn start_route(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Bytes,
) -> DlResult<Response> {
    let ctx = ctx(&state, &headers).await?;
    ctx.need_some(Cap::StopActions)?;
    let b = body_object(&body)?;
    let dry = b.get("dry_run").and_then(Value::as_bool).unwrap_or(false);
    let mut tx = state.db.begin().await?;
    let r = lock_route(&mut tx, &ctx.workspace_id, &id).await?;
    ctx.on_route(Cap::StopActions, &r.drivers)?;
    if !matches!(r.status().as_str(), "draft" | "published" | "started") {
        return Err(DlError::invalid_transition(&[]));
    }
    let mut emits = Vec::new();
    let route = if dry || r.status() == "started" {
        r.route.clone()
    } else {
        let route = set_route_status(&mut tx, &id, "started").await?;
        route_event(&mut tx, &ctx, &route, "started", &mut emits).await?;
        route
    };
    let orders: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT st.order_id FROM dl_stops st JOIN dl_orders o ON o.id = st.order_id \
         JOIN dl_order_types t ON t.id = o.type_id \
         WHERE st.route_id = $1 AND st.kind IN ('delivery', 'removal') AND st.status = 'pending' \
         AND split_part(t.key,'__',1) <> 'transfer' AND o.status NOT IN ('delivered', 'cancelled')",
    )
    .bind(&id)
    .fetch_all(&mut *tx)
    .await?;
    let actor = ctx.actor();
    let mut holds = Vec::new();
    for order_id in &orders {
        let req = HoldRequest {
            workspace_id: &ctx.workspace_id,
            order_id: order_id.as_str(),
            on: "start",
            actor: &actor,
            track_url: None,
            dry_run: dry,
        };
        holds.extend(texts::create_hold(&mut tx, &req).await?);
    }
    tx.commit().await?;
    fire(&state.db, &ctx.workspace_id, emits);
    texts::fire_holds(&state.db, &ctx.workspace_id, &holds);
    let approved = approve_inline(&state, &ctx, &b).await?;
    Ok(
        Json(json!({ "route": route, "pending_texts": holds, "approved": approved }))
            .into_response(),
    )
}

/// `POST /routes/:id/finish`: open stops become `skipped` and their orders
/// that were loaded or on the way go back to `booked`.
async fn finish_route(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> DlResult<Response> {
    let ctx = ctx(&state, &headers).await?;
    ctx.need_some(Cap::StopActions)?;
    let mut tx = state.db.begin().await?;
    let r = lock_route(&mut tx, &ctx.workspace_id, &id).await?;
    ctx.on_route(Cap::StopActions, &r.drivers)?;
    if matches!(r.status().as_str(), "done" | "cancelled") {
        return Err(DlError::invalid_transition(&[]));
    }
    let left: Vec<String> = sqlx::query_scalar(
        "UPDATE dl_stops SET status = 'skipped', revision = revision + 1 \
         WHERE route_id = $1 AND status IN ('pending', 'en_route', 'arrived') RETURNING order_id",
    )
    .bind(&id)
    .fetch_all(&mut *tx)
    .await?;
    let mut emits = Vec::new();
    let mut seen: Vec<&String> = Vec::new();
    for order_id in &left {
        if seen.contains(&order_id) {
            continue;
        }
        seen.push(order_id);
        let l = orders::lock_order(&mut tx, &ctx.workspace_id, order_id).await?;
        if matches!(l.status().as_str(), "picked_up" | "en_route") {
            set_status(
                &mut tx,
                &ctx.workspace_id,
                &ctx.actor(),
                &l.order,
                "booked",
                &mut emits,
            )
            .await?;
        }
    }
    let route = set_route_status(&mut tx, &id, "done").await?;
    route_event(&mut tx, &ctx, &route, "finished", &mut emits).await?;
    tx.commit().await?;
    fire(&state.db, &ctx.workspace_id, emits);
    Ok(Json(json!({ "route": route })).into_response())
}

// ---------------------------------------------------------------------------
// Customer requests
// ---------------------------------------------------------------------------

async fn open_requests(state: &ApiState, ws: &str) -> DlResult<Value> {
    Ok(sqlx::query_scalar(
        "SELECT COALESCE(jsonb_agg(jsonb_build_object('id', q.id, 'order_id', q.order_id, 'order_no', o.order_no, \
         'kind', q.kind, 'note', q.note, 'preferred_start', q.preferred_start, 'preferred_end', q.preferred_end, \
         'status', q.status, 'created_at', q.created_at) ORDER BY q.created_at), '[]'::jsonb) \
         FROM dl_requests q JOIN dl_orders o ON o.id = q.order_id WHERE o.workspace_id = $1 AND q.status = 'open'",
    )
    .bind(ws)
    .fetch_one(&state.db)
    .await?)
}

async fn list_requests(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
) -> DlResult<Response> {
    let ctx = ctx(&state, &headers).await?;
    ctx.need(Cap::OrdersWrite)?;
    Ok(
        Json(json!({ "requests": open_requests(&state, &ctx.workspace_id).await? }))
            .into_response(),
    )
}

async fn handle_request(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> DlResult<Response> {
    let ctx = ctx(&state, &headers).await?;
    ctx.need(Cap::OrdersWrite)?;
    let mut tx = state.db.begin().await?;
    let request: Option<Value> = sqlx::query_scalar(
        "UPDATE dl_requests AS q SET status = 'handled', handled_by = $3 FROM dl_orders o \
         WHERE q.id = $1 AND o.id = q.order_id AND o.workspace_id = $2 RETURNING to_jsonb(q.*)",
    )
    .bind(&id)
    .bind(&ctx.workspace_id)
    .bind(ctx.actor())
    .fetch_optional(&mut *tx)
    .await?;
    let request = request.ok_or_else(DlError::not_found)?;
    log_event(
        &mut tx,
        &ctx.workspace_id,
        s(&request, "order_id"),
        None,
        &ctx.actor(),
        "request.handled",
        json!({ "request_id": id }),
        false,
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({ "request": request })).into_response())
}

// ---------------------------------------------------------------------------
// Photos (JSON/base64 or bounded multipart file + kind; contract 7.2)
// ---------------------------------------------------------------------------

fn looks_like(mime: &str, bytes: &[u8]) -> bool {
    match mime {
        "image/jpeg" => bytes.starts_with(&[0xFF, 0xD8, 0xFF]),
        "image/png" => bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]),
        _ => false,
    }
}

/// Parse only the two contract fields. Body size is capped by the route before
/// this runs; binary file bytes are never interpreted as text or logged. This
/// small parser avoids adding axum's optional multipart dependency in S3's lane.
fn decode_photo(headers: &HeaderMap, body: &[u8]) -> DlResult<(String, String, Vec<u8>)> {
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/json");
    let media = content_type.split(';').next().unwrap_or("").trim();
    let (kind, mime, bytes) = if media.eq_ignore_ascii_case("multipart/form-data") {
        multipart_photo(content_type, body)?
    } else if media.eq_ignore_ascii_case("application/json") {
        let b = body_object(body)?;
        let kind = b
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let mime = b
            .get("mime")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let data = b
            .get("data_base64")
            .and_then(Value::as_str)
            .ok_or_else(|| DlError::missing_fields(&["data_base64"]))?;
        if data.len() > PHOTO_MAX_BYTES / 3 * 4 + 8 {
            return Err(DlError::payload_too_large());
        }
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(data.trim())
            .map_err(|_| DlError::bad("data_base64 is not base64."))?;
        (kind, mime, bytes)
    } else {
        return Err(DlError::bad("Use application/json or multipart/form-data."));
    };
    if !matches!(kind.as_str(), "intake" | "proof" | "signature" | "logo") {
        return Err(DlError::bad("kind is intake, proof, signature or logo."));
    }
    if !matches!(mime.as_str(), "image/jpeg" | "image/png") {
        return Err(DlError::bad("mime is image/jpeg or image/png."));
    }
    if kind == "logo" && bytes.len() > LOGO_MAX_BYTES {
        return Err(DlError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "payload_too_large",
            "The logo is over 1 MB.",
        ));
    }
    if bytes.len() > PHOTO_MAX_BYTES {
        return Err(DlError::payload_too_large());
    }
    if !looks_like(&mime, &bytes) {
        return Err(DlError::bad("The data is not that kind of image."));
    }
    Ok((kind, mime, bytes))
}

fn multipart_photo(content_type: &str, body: &[u8]) -> DlResult<(String, String, Vec<u8>)> {
    fn bad() -> DlError {
        DlError::bad("Expected multipart file and kind fields.")
    }
    fn find(bytes: &[u8], needle: &[u8]) -> Option<usize> {
        bytes.windows(needle.len()).position(|w| w == needle)
    }
    // Split delimiters only outside quoted strings, then validate and decode
    // every parameter, including ignored filenames. Never use filename as a
    // path or let text inside it become a name/boundary parameter.
    fn params(value: &str) -> DlResult<(&str, Vec<(&str, String)>)> {
        fn token(s: &str) -> bool {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
        }
        if value.chars().any(char::is_control) {
            return Err(bad());
        }
        let mut parts = Vec::new();
        let (mut start, mut quoted, mut escaped) = (0, false, false);
        for (i, ch) in value.char_indices() {
            if escaped {
                escaped = false;
                continue;
            }
            if quoted && ch == '\\' {
                escaped = true;
                continue;
            }
            if ch == '"' {
                quoted = !quoted;
            }
            if ch == ';' && !quoted {
                parts.push(&value[start..i]);
                start = i + 1;
            }
        }
        if quoted || escaped {
            return Err(bad());
        }
        parts.push(&value[start..]);
        let head = parts[0].trim();
        if head.is_empty() {
            return Err(bad());
        }
        let mut parsed = Vec::new();
        for part in parts.into_iter().skip(1) {
            let (key, raw) = part.trim().split_once('=').ok_or_else(bad)?;
            let (key, raw) = (key.trim(), raw.trim());
            if !token(key) {
                return Err(bad());
            }
            let decoded = if let Some(inner) = raw.strip_prefix('"') {
                let inner = inner.strip_suffix('"').ok_or_else(bad)?;
                let mut decoded = String::new();
                let mut chars = inner.chars();
                while let Some(ch) = chars.next() {
                    match ch {
                        '\\' => match chars.next() {
                            Some(ch @ ('"' | '\\')) => decoded.push(ch),
                            _ => return Err(bad()),
                        },
                        '"' => return Err(bad()),
                        _ => decoded.push(ch),
                    }
                }
                decoded
            } else {
                if !token(raw) {
                    return Err(bad());
                }
                raw.to_owned()
            };
            parsed.push((key, decoded));
        }
        Ok((head, parsed))
    }
    let mut boundary = None;
    for (key, value) in params(content_type)?.1 {
        if key.eq_ignore_ascii_case("boundary") {
            if boundary.is_some() {
                return Err(bad());
            }
            if value.is_empty()
                || value.len() > 70
                || !value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"'()+_,-./:=?".contains(&b))
            {
                return Err(bad());
            }
            boundary = Some(value);
        }
    }
    let boundary = boundary.ok_or_else(bad)?;
    let first = format!("--{boundary}\r\n");
    let marker = format!("\r\n--{boundary}");
    let mut rest = body.strip_prefix(first.as_bytes()).ok_or_else(bad)?;
    let mut kind = None;
    let mut file = None;
    // Exactly two fields, in either order. Reject duplicate/unknown fields,
    // malformed framing and excess header data, never split on bare boundary text.
    for _ in 0..2 {
        let header_end = find(rest, b"\r\n\r\n")
            .filter(|n| *n <= 8192)
            .ok_or_else(bad)?;
        let header_text = std::str::from_utf8(&rest[..header_end]).map_err(|_| bad())?;
        let mut name = None;
        let mut mime = None;
        let mut disposition = false;
        for line in header_text.split("\r\n") {
            if line.chars().any(char::is_control) {
                return Err(bad());
            }
            let (key, value) = line.split_once(':').ok_or_else(bad)?;
            if key.eq_ignore_ascii_case("content-disposition") {
                if disposition {
                    return Err(bad());
                }
                disposition = true;
                let (head, parameters) = params(value.trim())?;
                if !head.eq_ignore_ascii_case("form-data") {
                    return Err(bad());
                }
                for (key, value) in parameters {
                    if key.eq_ignore_ascii_case("name") {
                        if name.is_some() {
                            return Err(bad());
                        }
                        name = Some(value);
                    }
                    // filename/filename* and other metadata are validated by
                    // params, then ignored. Only name selects a form field.
                }
            } else if key.eq_ignore_ascii_case("content-type") {
                if mime.is_some() {
                    return Err(bad());
                }
                mime = Some(value.trim().to_ascii_lowercase());
            } else {
                return Err(bad());
            }
        }
        rest = &rest[header_end + 4..];
        // A delimiter is valid only if followed by CRLF or the closing --.
        let mut offset = 0;
        let end = loop {
            let n = find(&rest[offset..], marker.as_bytes()).ok_or_else(bad)? + offset;
            let suffix = &rest[n + marker.len()..];
            if suffix.starts_with(b"\r\n") || suffix.starts_with(b"--") {
                break n;
            }
            offset = n + 1;
        };
        let value = &rest[..end];
        match name.as_deref() {
            Some("kind") if kind.is_none() && value.len() <= 16 => {
                kind = Some(
                    std::str::from_utf8(value)
                        .map_err(|_| bad())?
                        .trim()
                        .to_owned(),
                );
            }
            Some("file") if file.is_none() => {
                if value.len() > PHOTO_MAX_BYTES {
                    return Err(DlError::payload_too_large());
                }
                file = Some((mime.ok_or_else(bad)?, value.to_vec()));
            }
            _ => return Err(bad()),
        }
        rest = &rest[end + marker.len()..];
        if let Some(tail) = rest.strip_prefix(b"--") {
            if !tail.is_empty() && tail != b"\r\n" {
                return Err(bad());
            }
            let (mime, bytes) = file.ok_or_else(bad)?;
            return Ok((kind.ok_or_else(bad)?, mime, bytes));
        }
        rest = rest.strip_prefix(b"\r\n").ok_or_else(bad)?;
    }
    Err(bad())
}

async fn upload_photo(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    body: Bytes,
) -> DlResult<Response> {
    let ctx = ctx(&state, &headers).await?;
    ctx.need_some(Cap::StopActions)?;
    let (kind, mime, bytes) = decode_photo(&headers, &body)?;
    if kind == "intake" {
        ctx.need(Cap::OrdersWrite)?;
    }
    if kind == "logo" {
        return upload_logo(&state, &ctx, &mime, &bytes).await;
    }
    let id = new_id("dlp_");
    sqlx::query(
        "INSERT INTO dl_photos (id, workspace_id, kind, mime, bytes, sha256, created_by) VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(&id)
    .bind(&ctx.workspace_id)
    .bind(kind)
    .bind(mime)
    .bind(&bytes)
    .bind(hex::encode(Sha256::digest(&bytes)))
    .bind(ctx.actor())
    .execute(&state.db)
    .await?;
    Ok((StatusCode::CREATED, Json(json!({ "photo_id": id }))).into_response())
}

async fn get_photo(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> DlResult<Response> {
    let ctx = ctx(&state, &headers).await?;
    let row: Option<(String, Vec<u8>)> =
        sqlx::query_as("SELECT mime, bytes FROM dl_photos WHERE id = $1 AND workspace_id = $2")
            .bind(&id)
            .bind(&ctx.workspace_id)
            .fetch_optional(&state.db)
            .await?;
    let (mime, bytes) = row.ok_or_else(DlError::not_found)?;
    Ok((
        [
            (header::CONTENT_TYPE, mime),
            (header::CACHE_CONTROL, "private, no-store".to_string()),
        ],
        bytes,
    )
        .into_response())
}

/// Public address of a stored logo. Uses the API's public base, so the
/// customer tracking page (another origin) can show it in an `<img>`.
fn logo_url(workspace_id: &str, photo_id: &str) -> String {
    format!(
        "{}/api/v2/public/delivery/brand/{workspace_id}/logo/{photo_id}",
        crate::routes::phone_live::public_base()
    )
}

/// Store the workspace logo and point `logo_url` at it. Owner or dispatcher
/// (`logo_url` is a brand field). The old logo row is deleted.
async fn upload_logo(
    state: &ApiState,
    ctx: &Ctx,
    mime: &str,
    bytes: &[u8],
) -> DlResult<Response> {
    ctx.need(Cap::WorkspaceBrandHours)?;
    let id = new_id("dlp_");
    let mut set = Map::new();
    set.insert("logo_url".into(), json!(logo_url(&ctx.workspace_id, &id)));
    check_workspace_fields(&set)?;
    let mut tx = state.db.begin().await?;
    sqlx::query("SELECT id FROM dl_workspaces WHERE id = $1 FOR UPDATE")
        .bind(&ctx.workspace_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO dl_photos (id, workspace_id, kind, mime, bytes, sha256, created_by) VALUES ($1, $2, 'logo', $3, $4, $5, $6)",
    )
    .bind(&id)
    .bind(&ctx.workspace_id)
    .bind(mime)
    .bind(bytes)
    .bind(hex::encode(Sha256::digest(bytes)))
    .bind(ctx.actor())
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM dl_photos WHERE workspace_id = $1 AND kind = 'logo' AND id <> $2")
        .bind(&ctx.workspace_id)
        .bind(&id)
        .execute(&mut *tx)
        .await?;
    let w = update_workspace(&mut tx, &ctx.workspace_id, &set).await?;
    log_event(
        &mut tx,
        &ctx.workspace_id,
        None,
        None,
        &ctx.actor(),
        "workspace.edited",
        json!({ "fields": ["logo_url"], "logo": { "mime": mime, "size": bytes.len() } }),
        false,
    )
    .await?;
    tx.commit().await?;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "photo_id": id, "logo_url": w["logo_url"], "workspace": workspace_view(w, ctx.role) })),
    )
        .into_response())
}

/// No session: the customer tracking page shows it. Only the logo the
/// workspace currently points at is served; anything else is 404.
async fn brand_logo(
    State(state): State<Arc<ApiState>>,
    Path((workspace_id, photo_id)): Path<(String, String)>,
) -> DlResult<Response> {
    let row: Option<(String, Vec<u8>)> = sqlx::query_as(
        "SELECT p.mime, p.bytes FROM dl_photos p JOIN dl_workspaces w ON w.id = p.workspace_id \
         WHERE p.id = $1 AND p.workspace_id = $2 AND p.kind = 'logo' AND w.deleted_at IS NULL \
         AND w.logo_url = $3",
    )
    .bind(&photo_id)
    .bind(&workspace_id)
    .bind(logo_url(&workspace_id, &photo_id))
    .fetch_optional(&state.db)
    .await?;
    let (mime, bytes) = row.ok_or_else(DlError::not_found)?;
    Ok((
        [
            (header::CONTENT_TYPE, mime),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
            (header::CONTENT_SECURITY_POLICY, "default-src 'none'".to_string()),
            (header::CACHE_CONTROL, "public, max-age=86400".to_string()),
        ],
        bytes,
    )
        .into_response())
}

#[derive(Debug, Deserialize)]
struct GeocodeQuery {
    q: Option<String>,
}

/// Settings address search through the private geocoder (never a public one).
async fn geocode_search(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Query(q): Query<GeocodeQuery>,
) -> DlResult<Response> {
    let ctx = ctx(&state, &headers).await?;
    if !ctx.is_staff() {
        return Err(DlError::forbidden());
    }
    let query = q.q.as_deref().map(str::trim).unwrap_or("");
    if !(3..=200).contains(&query.chars().count()) {
        return Err(DlError::bad("q is 3 to 200 characters."));
    }
    let results = super::intake::geocode_search(query).await.ok_or_else(|| {
        DlError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "geocoder_unavailable",
            "Address search is not set up yet. Enter the address; the map pin is added when search is available.",
        )
    })?;
    Ok(Json(json!({ "results": results })).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truck_load_counts_removals_until_dump_and_tracks_planned_peak() {
        let item = json!({"qty":1,"size_units":6});
        let rows = vec![
            json!({"seq":1,"kind":"pickup","status":"done","items":[item]}),
            json!({"seq":2,"kind":"delivery","status":"done","items":[item]}),
            json!({"seq":3,"kind":"removal","status":"done","items":[item]}),
            json!({"seq":4,"kind":"dump","status":"pending","items":[item]}),
        ];
        let load = load_progress(&rows, 10.0);
        assert_eq!(load["used_units"], 6.0);
        assert_eq!(load["available_units"], 4.0);
        assert_eq!(load["peak_units"], 6.0);
        assert_eq!(load["load_incomplete"], false);
        let mut dumped = rows;
        dumped[3]["status"] = json!("done");
        assert_eq!(load_progress(&dumped, 10.0)["used_units"], 0.0);
        dumped[2]["items"][0]["size_units"] = Value::Null;
        let unknown = load_progress(&dumped, 10.0);
        assert_eq!(unknown["load_incomplete"], true);
        assert!(unknown["available_units"].is_null());
    }

    #[test]
    fn logo_upload_takes_small_png_or_jpeg_only() {
        let mut headers = HeaderMap::new();
        headers.insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
        fn b64(b: &[u8]) -> String {
            base64::engine::general_purpose::STANDARD.encode(b)
        }
        let png = b"\x89PNG\r\n\x1a\nrest";
        let body = |mime: &str, data: String| {
            json!({"kind":"logo","mime":mime,"data_base64":data}).to_string().into_bytes()
        };
        assert_eq!(
            decode_photo(&headers, &body("image/png", b64(png))).unwrap(),
            ("logo".into(), "image/png".into(), png.to_vec())
        );
        // Magic bytes must match the declared type.
        assert!(decode_photo(&headers, &body("image/jpeg", b64(png))).is_err());
        assert!(decode_photo(&headers, &body("image/svg+xml", b64(b"<svg/>"))).is_err());
        assert!(decode_photo(&headers, &body("image/webp", b64(b"RIFF\0\0\0\0WEBP"))).is_err());
        assert!(decode_photo(&headers, &body("image/png", "not base64!".into())).is_err());
        // 1 MiB for logos; the same bytes are a valid proof photo.
        let mut big = vec![0xFF, 0xD8, 0xFF];
        big.resize(LOGO_MAX_BYTES + 1, 0);
        let err = decode_photo(&headers, &body("image/jpeg", b64(&big))).unwrap_err();
        assert_eq!(err.status, StatusCode::PAYLOAD_TOO_LARGE);
        let proof = json!({"kind":"proof","mime":"image/jpeg","data_base64":b64(&big)});
        assert!(decode_photo(&headers, proof.to_string().as_bytes()).is_ok());
    }

    #[test]
    fn photo_upload_preserves_binary_multipart_and_json() {
        let bytes = b"\xff\xd8\xffbinary\r\n--BOUNDnot-a-delimiter";
        let mut headers = HeaderMap::new();
        headers.insert(
            header::CONTENT_TYPE,
            "multipart/form-data; boundary=\"BOUND\"".parse().unwrap(),
        );
        let mut body = b"--BOUND\r\nContent-Disposition: form-data; name=\"file\"; filename=\"sheet.jpg\"\r\nContent-Type: image/jpeg\r\n\r\n".to_vec();
        body.extend_from_slice(bytes);
        body.extend_from_slice(b"\r\n--BOUND\r\nContent-Disposition: form-data; name=\"kind\"\r\n\r\nintake\r\n--BOUND--\r\n");
        assert_eq!(
            decode_photo(&headers, &body).unwrap(),
            ("intake".into(), "image/jpeg".into(), bytes.to_vec())
        );
        let mut kind_first = b"--BOUND\r\nContent-Disposition: form-data; name=\"kind\"\r\n\r\nintake\r\n--BOUND\r\nContent-Disposition: form-data; name=\"file\"; filename=\"web; sample.jpg\"\r\nContent-Type: image/jpeg\r\n\r\n".to_vec();
        kind_first.extend_from_slice(bytes);
        kind_first.extend_from_slice(b"\r\n--BOUND--\r\n");
        assert_eq!(decode_photo(&headers, &kind_first).unwrap().2, bytes);
        headers.insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
        let json = json!({"kind":"intake","mime":"image/jpeg","data_base64":base64::engine::general_purpose::STANDARD.encode(bytes)});
        assert_eq!(
            decode_photo(&headers, json.to_string().as_bytes())
                .unwrap()
                .2,
            bytes
        );
        headers.insert(
            header::CONTENT_TYPE,
            "multipart/form-data; boundary=BOUND".parse().unwrap(),
        );
        assert!(decode_photo(&headers, &body[..body.len() - 5]).is_err());
        let duplicate = b"--BOUND\r\nContent-Disposition: form-data; name=\"kind\"\r\n\r\nintake\r\n--BOUND\r\nContent-Disposition: form-data; name=\"kind\"\r\n\r\nproof\r\n--BOUND--";
        assert!(decode_photo(&headers, duplicate).is_err());
    }

    #[test]
    fn multipart_filename_parameters_respect_quotes_and_reject_malformed_values() {
        let bytes = b"\xff\xd8\xffsynthetic";
        let mut headers = HeaderMap::new();
        headers.insert(
            header::CONTENT_TYPE,
            "multipart/form-data; boundary=BOUND".parse().unwrap(),
        );
        let body_for = |filename: &str| {
            // Put name after filename to prove filename text cannot select the
            // field, even if it contains semicolons and apparent parameters.
            let mut body = format!("--BOUND\r\nContent-Disposition: form-data; filename={filename}; name=\"file\"\r\nContent-Type: image/jpeg\r\n\r\n").into_bytes();
            body.extend_from_slice(bytes);
            body.extend_from_slice(b"\r\n--BOUND\r\nContent-Disposition: form-data; name=\"kind\"\r\n\r\nintake\r\n--BOUND--\r\n");
            body
        };
        for filename in [
            r#""sheet;part.jpg""#,
            r#""sheet\";part.jpg""#,
            r#""folder\\sheet;part.jpg""#,
            r#""sheet; name=kind; boundary=WRONG.jpg""#,
        ] {
            assert_eq!(
                decode_photo(&headers, &body_for(filename)).unwrap(),
                ("intake".into(), "image/jpeg".into(), bytes.to_vec()),
                "{filename}"
            );
        }
        for filename in [
            "\"unterminated.jpg",
            "\"dangling\\",
            "\"sheet\"junk",
            "sheet\"part\".jpg",
            r#""sheet"part".jpg""#,
            r#""sheet\q.jpg""#,
            "",
            "sheet part.jpg",
            "\"sheet\tpart.jpg\"",
            "\"sheet\0part.jpg\"",
            "\"sheet\u{7f}part.jpg\"",
            "\"sheet\rpart.jpg\"",
            "\"sheet\npart.jpg\"",
            "\"sheet\\\tpart.jpg\"",
        ] {
            assert!(
                decode_photo(&headers, &body_for(filename)).is_err(),
                "accepted malformed filename: {filename:?}"
            );
        }
    }

    #[test]
    fn dispatcher_cannot_touch_owner_only_workspace_fields() {
        // The PATCH /workspace rule: any owner-only key from a dispatcher is 403.
        for k in [
            "sms_enabled",
            "retention_months",
            "tz",
            "warehouse_address",
            "max_texts_per_day",
        ] {
            assert!(
                WS_OWNER_FIELDS.contains(&k) && !WS_DISPATCHER_FIELDS.contains(&k),
                "{k}"
            );
        }
        for k in WS_DISPATCHER_FIELDS {
            assert!(WS_OWNER_FIELDS.contains(k), "{k}");
        }
        assert!(!WS_OWNER_FIELDS.contains(&"custom_domain"));
        assert!(!WS_OWNER_FIELDS.contains(&"square_merchant_id"));
    }

    #[test]
    fn seed_templates_use_only_known_variables_and_fit() {
        for (kind, body) in seed_templates() {
            assert!(TEMPLATE_KINDS.contains(&kind));
            assert!(body.chars().count() <= TEMPLATE_MAX_CHARS);
            for v in template_vars(body) {
                assert!(TEMPLATE_VARS.contains(&v.as_str()), "{kind}: {v}");
            }
        }
        assert_eq!(
            template_vars("Hi {{ customer_first_name }} {{oops}}"),
            vec!["customer_first_name", "oops"]
        );
    }
}
