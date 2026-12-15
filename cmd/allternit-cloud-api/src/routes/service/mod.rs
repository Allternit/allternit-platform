//! App-bound service requests. Session secrets never double as order numbers.
use super::{
    artifacts_v2::{hosted_forms, hosted_sites},
    delivery::{self, public_track},
};
use crate::{artifacts::error::ArtifactError as Error, ApiState};
use axum::{
    extract::{Path, Request, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::PgConnection;
use std::sync::Arc;
mod agreement;
mod engine;
mod google;
mod journey;
mod media;
mod pricing;
mod slots;
pub(crate) type Result<T> = std::result::Result<T, Error>;
#[derive(Default, Clone)]
pub(crate) struct Scope {
    pub artifact_id: String,
    pub workspace: String,
    pub handle: String,
    pub actor: String,
    pub role: String,
    pub request_id: String,
    pub order_id: String,
    pub form: String,
    pub revision: i64,
    pub config: Value,
    pub answers: Value,
    pub details: Value,
    pub estimate: Value,
    pub slot: Value,
}
pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route("/api/v2/artifacts/:id/google-reviews", get(google::list))
        .route("/api/v2/public/forms/:handle/service", post(public))
        .route("/api/v2/public/forms/:handle/service/:asset", get(asset))
        .route("/api/v2/delivery/service", post(crew))
        .merge(engine::routes())
}
fn bad() -> Error {
    Error::bad_request("Check the request details.")
}
fn denied() -> Error {
    Error::forbidden("This action is unavailable.")
}
fn stale() -> Error {
    Error::coded(
        StatusCode::CONFLICT,
        "request_changed",
        "Reload the request to see the latest changes.",
    )
}
fn string<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default()
}
fn digest(s: &str) -> String {
    format!("{:x}", Sha256::digest(s.as_bytes()))
}
fn secret() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}
fn seal(id: &str, v: &str) -> Result<String> {
    public_track::token_cipher()
        .map_err(|_| denied())?
        .encrypt(&format!("{id}:{v}"))
        .map_err(|_| denied())
}
fn open(id: &str, v: &str) -> Result<String> {
    public_track::token_cipher()
        .map_err(|_| denied())?
        .decrypt(v)
        .map_err(|_| denied())?
        .strip_prefix(&format!("{id}:"))
        .map(str::to_owned)
        .ok_or_else(denied)
}
async fn asset(
    State(state): State<Arc<ApiState>>,
    Path((handle, asset)): Path<(String, String)>,
) -> Result<Response> {
    let (id, _, _) = hosted_forms::service_form(&state, &handle).await?;
    hosted_sites::authorize_service(&state.db, &handle, &id, None).await?;
    if !matches!(asset.as_str(), "catalog" | "removal") {
        return Err(Error::not_found());
    }
    let image=sqlx::query_scalar::<_,Option<Vec<u8>>>("SELECT CASE WHEN $2 THEN catalog ELSE removal END FROM svc_config WHERE artifact_id=$1 AND enabled").bind(id).bind(asset=="catalog").fetch_optional(&state.db).await?.flatten().ok_or_else(Error::not_found)?;
    Ok((
        [
            ("content-type", "image/jpeg"),
            ("cache-control", "private, no-store"),
            ("x-content-type-options", "nosniff"),
        ],
        image,
    )
        .into_response())
}
async fn public(
    State(state): State<Arc<ApiState>>,
    Path(handle): Path<String>,
    req: Request,
) -> Result<Response> {
    let ip = public_track::client_ip(&req);
    if let Err(r) = public_track::check_limit(&state, &format!("service:{ip}"), 600).await {
        return Ok(r);
    }
    let bytes = axum::body::to_bytes(req.into_body(), 1572864)
        .await
        .map_err(|_| bad())?;
    let input: Value = serde_json::from_slice(&bytes).map_err(|_| bad())?;
    let op = string(&input, "op");
    if !matches!(op, "media_chunk" | "media_read" | "sign_agreement") && bytes.len() > 65536 {
        return Err(bad());
    }
    let (artifact_id, spec, destination) = hosted_forms::service_form(&state, &handle).await?;
    hosted_sites::authorize_service(&state.db, &handle, &artifact_id, Some(op)).await?;
    let (workspace,config):(String,Value)=sqlx::query_as("SELECT workspace_id,config FROM svc_config WHERE artifact_id=$1 AND enabled AND workspace_id=$2").bind(&artifact_id).bind(string(&destination,"workspace")).fetch_optional(&state.db).await?.ok_or_else(Error::not_found)?;
    let mut scope = Scope {
        workspace,
        config,
        handle,
        artifact_id,
        role: "visitor".into(),
        ..Default::default()
    };
    if op == "begin" {
        if let Err(r) = public_track::check_limit(&state, &format!("service:begin:{ip}"), 12).await
        {
            return Ok(r);
        }
        // Retire abandoned uploads with their expired, unsubmitted session.
        sqlx::query("DELETE FROM svc_requests WHERE id IN (SELECT id FROM svc_requests WHERE artifact_id=$1 AND order_id IS NULL AND expires_at<now() LIMIT 25 FOR UPDATE SKIP LOCKED)").bind(&scope.artifact_id).execute(&state.db).await?;
        let form = string(&input, "form");
        if !matches!(form, "customer" | "rep")
            || !spec["forms"]
                .as_array()
                .is_some_and(|a| a.iter().any(|f| f["key"] == form))
        {
            return Err(bad());
        }
        let id = delivery::new_id("sr_");
        let customer = secret();
        let rep = (form == "rep").then(secret);
        let sealed = seal(&id, &json!({"customer":customer,"rep":rep}).to_string())?;
        sqlx::query("INSERT INTO svc_requests(id,artifact_id,form_key,customer_hash,rep_hash,secrets,receipt) VALUES($1,$2,$3,$4,$5,$6,$7)").bind(&id).bind(&scope.artifact_id).bind(form).bind(digest(&customer)).bind(rep.as_deref().map(digest)).bind(sealed).bind(&secret()[..16]).execute(&state.db).await?;
        return Ok(Json(json!({"session":rep.unwrap_or(customer),"revision":1})).into_response());
    }
    let token = string(&input, "session");
    if token.is_empty() {
        if !matches!(
            op,
            "gallery" | "media_read" | "testimonials" | "availability"
        ) {
            return Err(denied());
        }
    } else {
        if token.len() != 64 {
            return Err(Error::not_found());
        }
        let (id,role):(String,String)=sqlx::query_as("SELECT id,CASE WHEN customer_hash=$2 THEN 'customer' ELSE 'rep' END FROM svc_requests WHERE artifact_id=$1 AND (customer_hash=$2 OR rep_hash=$2) AND expires_at>now()").bind(&scope.artifact_id).bind(digest(token)).fetch_optional(&state.db).await?.ok_or_else(Error::not_found)?;
        scope.role = role;
        scope.request_id = id;
    }
    if !matches!(
        op,
        "availability"
            | "estimate"
            | "submit"
            | "status"
            | "book_slot"
            | "media_begin"
            | "media_chunk"
            | "media_finish"
            | "media_list"
            | "media_read"
            | "media_delete"
            | "media_retry"
            | "gallery"
            | "analyze"
            | "analysis_get"
            | "journey"
            | "service_review"
            | "sign_agreement"
            | "testimonials"
            | "issue"
    ) {
        return Err(denied());
    }
    Ok(Json(dispatch(&state, scope, &input, spec, destination).await?).into_response())
}
async fn crew(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Json(input): Json<Value>,
) -> Result<Json<Value>> {
    let ctx = delivery::ctx(&state, &headers)
        .await
        .map_err(|_| denied())?;
    let (artifact_id,handle,config):(String,String,Value)=sqlx::query_as("SELECT c.artifact_id,f.handle,c.config FROM svc_config c JOIN hosted_forms f USING(artifact_id) WHERE c.workspace_id=$1 AND c.enabled AND f.destination->>'workspace'=c.workspace_id").bind(&ctx.workspace_id).fetch_optional(&state.db).await?.ok_or_else(Error::not_found)?;
    let order_id = string(&input, "order_id").to_owned();
    if !ctx.is_staff() && (order_id.is_empty()||!sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT 1 FROM dl_stops s JOIN dl_routes r ON r.id=s.route_id WHERE r.workspace_id=$1 AND s.order_id=$2 AND $3=ANY(r.driver_ids) AND r.status IN ('published','started') AND s.status<>'skipped')").bind(&ctx.workspace_id).bind(&order_id).bind(&ctx.user_id).fetch_one(&state.db).await?){return Err(denied())}
    let request_id = if order_id.is_empty() {
        String::new()
    } else {
        sqlx::query_scalar::<_,String>("SELECT s.id FROM svc_requests s JOIN dl_orders o ON o.id=s.order_id WHERE s.artifact_id=$1 AND o.id=$2 AND o.workspace_id=$3").bind(&artifact_id).bind(&order_id).bind(&ctx.workspace_id).fetch_optional(&state.db).await?.ok_or_else(Error::not_found)?
    };
    let scope = Scope {
        workspace: ctx.workspace_id,
        artifact_id,
        handle,
        config,
        actor: ctx.user_id,
        role: ctx.role.as_str().into(),
        request_id,
        order_id,
        ..Default::default()
    };
    Ok(Json(
        dispatch(&state, scope, &input, Value::Null, Value::Null).await?,
    ))
}
async fn load(conn: &mut PgConnection, s: &mut Scope) -> Result<Value> {
    let row:Value=sqlx::query_scalar("SELECT to_jsonb(q)||jsonb_build_object('status',o.status,'current_order_revision',o.revision) FROM svc_requests q LEFT JOIN dl_orders o ON q.order_id=o.id AND o.workspace_id=$3 WHERE q.id=$1 AND q.artifact_id=$2 FOR UPDATE OF q").bind(&s.request_id).bind(&s.artifact_id).bind(&s.workspace).fetch_optional(conn).await?.ok_or_else(Error::not_found)?;
    s.form = string(&row, "form_key").into();
    s.order_id = string(&row, "order_id").into();
    s.answers = row["answers"].clone();
    s.estimate = row["estimate"].clone();
    s.details = row["details"].clone();
    s.slot = row["slot"].clone();
    s.revision = row["revision"].as_i64().ok_or_else(bad)?;
    Ok(row)
}
fn safe_slot(slot: &Value) -> Value {
    if slot["request_only"] == true && slot["start"].is_null() && slot["end"].is_null() {
        return json!({"request_only":true});
    }
    json!({"start":slot["start"],"end":slot["end"],"expires_at":slot["expires_at"]})
}
async fn dispatch(
    state: &ApiState,
    mut s: Scope,
    input: &Value,
    spec: Value,
    destination: Value,
) -> Result<Value> {
    let op = string(input, "op");
    let staff = matches!(s.role.as_str(), "owner" | "dispatcher");
    let mut tx = state.db.begin().await?;
    let row = if s.request_id.is_empty() {
        Value::Null
    } else {
        load(&mut tx, &mut s).await?
    };
    let id = &s.request_id;
    if matches!(op, "estimate" | "submit" | "approve_quote") {
        if id.is_empty() || input["revision"].as_i64() != Some(s.revision) {
            return Err(stale());
        }
        if !s.order_id.is_empty()
            && (row["status"] != "draft" || row["current_order_revision"] != row["order_revision"])
        {
            return Err(stale());
        }
        let rev = s.revision + 1;
        let mut notice = None;
        let response = match op {
            "estimate" if s.role == s.form => {
                let answers =
                    hosted_forms::service_answers(spec, &s.form, input["answers"].clone())?;
                let details = &input["details"];
                let estimate = pricing::quote(&s.config["pricing"], &answers, details)?;
                let slot = safe_slot(&input["slot"]);
                let code = match input.get("access_code").and_then(Value::as_str) {
                    Some(v) if v.len() > 128 => return Err(bad()),
                    Some(v) if !v.is_empty() => Some(seal(&format!("entry:{id}"), v)?),
                    _ => None,
                };
                let pending = json!({"answers":answers,"details":details,"estimate":estimate,"slot":slot,"access":code});
                sqlx::query(
                    "UPDATE svc_requests SET pending=$2,revision=$3,updated_at=now() WHERE id=$1",
                )
                .bind(id)
                .bind(pending)
                .bind(rev)
                .execute(&mut *tx)
                .await?;
                json!({"estimate":estimate,"revision":rev,"slot":slot})
            }
            "submit" if s.role == s.form => {
                let p = &row["pending"];
                if !p.is_object() {
                    return Err(stale());
                }
                s.answers = hosted_forms::service_answers(spec, &s.form, p["answers"].clone())?;
                s.details = p["details"].clone();
                s.estimate = pricing::quote(&s.config["pricing"], &s.answers, &s.details)?;
                if s.estimate != p["estimate"] {
                    return Err(stale());
                }
                media::validate(&mut tx, &s).await?;
                let slot = slots::reserve(&mut tx, &s, &p["slot"]).await?;
                let receipt = string(&row, "receipt");
                let order = delivery::orders::service_draft(
                    &mut tx,
                    &destination,
                    &s.form,
                    &s.answers,
                    receipt,
                    (!s.order_id.is_empty()).then_some(s.order_id.as_str()),
                )
                .await
                .map_err(|_| bad())?;
                sqlx::query("UPDATE svc_requests SET order_id=$2,rep_verified=false,order_revision=(SELECT revision FROM dl_orders WHERE id=$2),answers=pending->'answers',details=pending->'details',estimate=pending->'estimate',access_secret=coalesce(pending->>'access',access_secret),slot=$3,revision=$4,pending=NULL,updated_at=now(),expires_at=now()+interval '180 days' WHERE id=$1").bind(id).bind(&order).bind(&slot).bind(rev).execute(&mut *tx).await?;
                sqlx::query(
                    "UPDATE svc_media SET order_id=$2 WHERE request_id=$1 AND order_id IS NULL",
                )
                .bind(id)
                .bind(&order)
                .execute(&mut *tx)
                .await?;
                notice = Some(delivery::Emit {
                    name: if s.order_id.is_empty() {
                        "delivery.order.created"
                    } else {
                        "delivery.order.updated"
                    },
                    data: json!({"workspace_id":s.workspace,"order_id":order,"order_no":format!("WEB-{receipt}"),"source":"public_form","status":"draft"}),
                    row_id: format!("{id}-{rev}"),
                    drivers: None,
                });
                json!({"receipt":receipt,"revision":rev,"estimate":s.estimate,"slot":safe_slot(&slot),"status":"requested"})
            }
            "approve_quote" if staff && !s.order_id.is_empty() => {
                let cents = input["amount_cents"]
                    .as_i64()
                    .filter(|a| (1..=100_000_000).contains(a))
                    .ok_or_else(bad)?;
                s.estimate["approved_cents"] = json!(cents);
                sqlx::query("UPDATE svc_requests SET estimate=$2,revision=$3,pending=NULL,updated_at=now() WHERE id=$1").bind(id).bind(&s.estimate).bind(rev).execute(&mut *tx).await?;
                json!({"estimate":s.estimate,"revision":rev})
            }
            _ => return Err(denied()),
        };
        sqlx::query("INSERT INTO svc_events(request_id,kind,actor,payload) VALUES($1,$2,$3,$4)")
            .bind(id)
            .bind(match op {
                "submit" => "submitted",
                "approve_quote" => "quote_approved",
                _ => op,
            })
            .bind(if staff { &s.actor } else { &s.role })
            .bind(json!({"revision":rev,"amount_cents":response["estimate"]["approved_cents"]}))
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        if let Some(event) = notice {
            delivery::fire(&state.db, &s.workspace, vec![event]);
        }
        return Ok(response);
    }
    if op == "verify_rep" && staff && s.form == "rep" && !s.order_id.is_empty() {
        if input["revision"] != s.revision {
            return Err(stale());
        }
        let granted = input["approved"].as_bool().ok_or_else(bad)?;
        sqlx::query("UPDATE svc_requests SET rep_verified=$2 WHERE id=$1")
            .bind(id)
            .bind(granted)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT INTO svc_events(request_id,kind,actor,payload) VALUES($1,'rep_access',$2,$3)",
        )
        .bind(id)
        .bind(&s.actor)
        .bind(json!({"granted":granted}))
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        return Ok(json!({"rep_verified":granted}));
    }
    if op == "sign_agreement" {
        if row["status"] != "draft" || row["pending"].is_object() {
            return Err(stale());
        }
        let value = agreement::sign(&mut tx, &s, input).await?;
        tx.commit().await?;
        return Ok(value);
    }
    tx.commit().await?;
    match op {
        "links" if staff && !s.order_id.is_empty() => {
            let tokens: Value =
                serde_json::from_str(&open(id, string(&row, "secrets"))?).map_err(|_| denied())?;
            let base = if s.config["root"] == true {
                ""
            } else {
                "/forms"
            };
            let link = |k: &str| {
                tokens[k].as_str().map(|t| {
                    format!(
                        "https://{}.allternitusercontent.com{base}/status#{t}",
                        s.handle
                    )
                })
            };
            Ok(json!({"customer_url":link("customer"),"rep_url":link("rep")}))
        }
        "reveal_access" if !s.actor.is_empty() && !id.is_empty() => {
            let active:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM dl_stops s JOIN dl_routes r ON r.id=s.route_id WHERE r.workspace_id=$1 AND s.order_id=$2 AND $3=ANY(r.driver_ids) AND r.status='started' AND s.status IN ('en_route','arrived'))").bind(&s.workspace).bind(&s.order_id).bind(&s.actor).fetch_one(&state.db).await?;
            if !active {
                return Err(denied());
            }
            sqlx::query(
                "INSERT INTO svc_events(request_id,kind,actor) VALUES($1,'access_viewed',$2)",
            )
            .bind(id)
            .bind(&s.actor)
            .execute(&state.db)
            .await?;
            Ok(
                json!({"access_code":row["access_secret"].as_str().map(|v|open(&format!("entry:{id}"),v)).transpose()?}),
            )
        }
        "service_summary" | "status" if !id.is_empty() => {
            let status = match string(&row, "status") {
                "" => "editing",
                "draft" => "requested",
                v => v,
            };
            let mut journey = if s.order_id.is_empty() {
                json!({})
            } else {
                journey::view(state, &s).await?
            };
            journey["agreement"] = agreement::view(state, &s).await?;
            let media = media::call(state, &s, &json!({"op":"media_list"})).await?;
            let mut answers = s.answers.clone();
            if s.role == "customer" && s.form == "rep" {
                if let Some(map) = answers.as_object_mut() {
                    map.retain(|k, _| !k.starts_with("rep_") && k != "ticket");
                }
            }
            Ok(
                json!({"receipt":row["receipt"],"role":s.role,"rep_verified":row["rep_verified"],"form":s.form,"status":status,"revision":s.revision,"answers":answers,"details":s.details,"estimate":s.estimate,"slot":safe_slot(&s.slot),"journey":journey,"media":media["media"]}),
            )
        }
        "availability" | "book_slot" => slots::call(state, &s, input).await,
        "analyze" | "analysis_get" | "brain_settings" => engine::call(state, &s, input).await,
        "gallery" => media::call(state, &s, input).await,
        v if v.starts_with("media_") => media::call(state, &s, input).await,
        _ => journey::call(state, &s, input).await,
    }
}

#[cfg(test)]
mod integration;
