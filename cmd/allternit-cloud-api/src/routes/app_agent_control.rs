//! Workspace-only control plane. Pages cannot select a viewer, impersonate
//! a trusted origin, grant themselves capabilities, or supply executable code.
use super::{caller, load_with_access, Access, ApiState, ArtifactError, Result};
use axum::{
    extract::{DefaultBodyLimit, Path, State},
    http::{HeaderMap, StatusCode},
    routing::post,
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

pub(super) fn routes() -> Router<Arc<ApiState>> {
    Router::new().route(
        "/api/v2/artifact-runtime/:id/control",
        post(control).layer(DefaultBodyLimit::max(4096)),
    )
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Command {
    op: String,
    version: Option<i32>,
    mode: Option<String>,
    limit: Option<i32>,
    request: Option<String>,
    target: Option<String>,
    status: Option<String>,
    confirmed: Option<bool>,
}
fn invalid() -> ArtifactError {
    ArtifactError::bad_request("Review the requested app action.")
}
fn denied() -> ArtifactError {
    ArtifactError::coded(
        StatusCode::FORBIDDEN,
        "app_action_denied",
        "Review this version's automation settings.",
    )
}
fn identifier(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_./:".contains(&b))
}
fn allowed(op: &str, mode: &str, stopped: bool, confirmed: bool) -> bool {
    match op {
        "context.follow" | "computer.run" | "tasks.schedule" | "tasks.retry" => {
            !stopped && mode != "watch" && confirmed
        }
        "session.setMode" | "session.resume" | "configure" => confirmed,
        "context.lookup" | "context.bind" | "context.finish" | "context.release"
        | "session.stop" | "session.state" | "receipt" | "device" => true,
        _ => false,
    }
}
async fn control(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(c): Json<Command>,
) -> Result<Json<Value>> {
    let user = caller(&state, &headers).await?;
    let (row, access) = load_with_access(&state.db, &id, &user).await?;
    if access != Access::Owner
        || row.kind != "page"
        || (row.org_id.is_some() && row.org_id != user.org_id)
        || crate::routes::share_links::subject_killed(&state.db, Some(&id), None).await?
    {
        return Err(ArtifactError::not_found());
    }
    let mut tx = state.db.begin().await?;
    let (version,tier)=sqlx::query_as::<_,(i32,String)>("SELECT COALESCE((SELECT i.pinned_version FROM app_installs i WHERE i.app_kind='artifact' AND i.app_ref=a.id AND i.user_id=$2 AND i.pinned),a.app_pinned_version),a.app_permission_tier
        FROM artifacts a LEFT JOIN org_artifact_settings o ON o.org_id=a.org_id
        WHERE a.id=$1 AND a.owner_id=$2 AND a.app_slug IS NOT NULL AND a.app_pinned_version IS NOT NULL
        AND a.app_permission_tier IN ('app','full') AND COALESCE(o.enabled,true) FOR SHARE OF a")
        .bind(&id).bind(&user.id).fetch_optional(&mut *tx).await?.ok_or_else(denied)?;
    if c.version.is_some_and(|v| v != version) {
        return Err(ArtifactError::coded(
            StatusCode::CONFLICT,
            "release_changed",
            "Reload the selected version.",
        ));
    }
    let fresh = format!("ses_{}", hex::encode(rand::random::<[u8; 16]>()));
    sqlx::query("INSERT INTO app_agent_sessions(id,artifact_id,viewer,version) VALUES ($1,$2,$3,$4) ON CONFLICT DO NOTHING")
        .bind(fresh).bind(&id).bind(&user.id).bind(version).execute(&mut *tx).await?;
    let (sid,mut mode,mut stopped,mut limit)=sqlx::query_as::<_,(String,String,bool,i32)>(
        "SELECT id,mode,stopped,daily_limit FROM app_agent_sessions WHERE artifact_id=$1 AND viewer=$2 AND version=$3 FOR UPDATE")
        .bind(&id).bind(&user.id).bind(version).fetch_one(&mut *tx).await?;
    if !allowed(&c.op, &mode, stopped, c.confirmed == Some(true)) {
        return Err(denied());
    }
    // A receipt is scoped to one owner, installed revision and immutable input.
    // Serializing through the session row prevents two tabs dispatching a save.
    let mut context = Value::Null;
    if c.op.starts_with("context.") {
        if c.version != Some(version) || tier != "full" {
            return Err(denied());
        }
        let valid: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM private_app_releases p
           JOIN artifacts a ON a.id=p.artifact_id AND p.owner_id=a.owner_id
           WHERE a.id=$1 AND p.owner_id=$2 AND p.version=$3 AND p.grants ? 'context'
           AND p.grants ? 'storage' AND p.grants ? 'session'
           AND a.visibility='private' AND a.app_install_scope='private')",
        )
        .bind(&id)
        .bind(&user.id)
        .bind(version)
        .fetch_one(&mut *tx)
        .await?;
        if !valid {
            return Err(denied());
        }
        let request = c
            .request
            .as_deref()
            .filter(|key| identifier(key) && key.starts_with("ctx:"))
            .ok_or_else(invalid)?;
        let target = c
            .target
            .as_deref()
            .filter(|key| identifier(key))
            .ok_or_else(invalid)?;
        let found = sqlx::query_as::<_, (String, String)>(
            "SELECT target,state FROM app_agent_receipts
            WHERE session_id=$1 AND request_key=$2 AND operation='context.follow' FOR UPDATE",
        )
        .bind(&sid)
        .bind(request)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some((digest, old)) = found {
            if digest != target {
                return Err(invalid());
            }
            let next = match c.op.as_str() {
                "context.lookup" => old.clone(),
                "context.bind" if old == "reserved" && !stopped && mode != "watch" => {
                    let chat = c
                        .status
                        .as_deref()
                        .filter(|v| identifier(v))
                        .ok_or_else(invalid)?;
                    format!("bound:{chat}")
                }
                "context.finish"
                    if old.starts_with("bound:")
                        && c.status.as_deref() == old.strip_prefix("bound:") =>
                {
                    format!("complete:{}", &old[6..])
                }
                // Only a pre-dispatch failure can release an unbound reservation.
                "context.release" if old == "reserved" => String::new(),
                _ => {
                    return Err(ArtifactError::coded(
                        StatusCode::CONFLICT,
                        "context_conflict",
                        "Reload the linked conversation.",
                    ))
                }
            };
            if next.is_empty() {
                sqlx::query(
                    "DELETE FROM app_agent_receipts WHERE session_id=$1 AND request_key=$2",
                )
                .bind(&sid)
                .bind(request)
                .execute(&mut *tx)
                .await?;
            } else {
                if next != old {
                    sqlx::query("UPDATE app_agent_receipts SET state=$3 WHERE session_id=$1 AND request_key=$2")
                        .bind(&sid).bind(request).bind(&next).execute(&mut *tx).await?;
                }
                context = json!(next);
            }
        } else if !matches!(c.op.as_str(), "context.follow" | "context.lookup") {
            return Err(invalid());
        }
    }
    let mut ticket = None;
    match c.op.as_str() {
        "context.lookup" | "context.bind" | "context.finish" | "context.release"
        | "session.state" => {}
        "session.stop" => stopped = true,
        "session.resume" => stopped = false,
        "session.setMode" => {
            mode = c
                .mode
                .filter(|s| matches!(s.as_str(), "watch" | "ask" | "auto"))
                .ok_or_else(invalid)?;
            if mode != "watch" && tier != "full" {
                return Err(denied());
            }
        }
        "configure" => {
            limit = c
                .limit
                .filter(|n| (0..=100).contains(n))
                .ok_or_else(invalid)?
        }
        "receipt" => {
            let request = c.request.filter(|k| identifier(k)).ok_or_else(invalid)?;
            let status = c
                .status
                .filter(|s| matches!(s.as_str(), "accepted" | "failed" | "unknown" | "cancelled"))
                .ok_or_else(invalid)?;
            sqlx::query("UPDATE app_agent_receipts SET state=$3 WHERE session_id=$1 AND request_key=$2 AND state='reserved' AND operation!='context.follow'")
              .bind(&sid).bind(request).bind(status).execute(&mut *tx).await?;
        }
        op => {
            let target = c.target.filter(|s| identifier(s)).ok_or_else(invalid)?;
            let key = c.request.filter(|s| identifier(s)).ok_or_else(invalid)?;
            let device = op == "device";
            if !device {
                if tier != "full" || c.version != Some(version) {
                    return Err(denied());
                }
                let permission = if op == "context.follow" {
                    "context"
                } else if op == "computer.run" {
                    "computer"
                } else {
                    "tasks"
                };
                let granted:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM private_app_releases p JOIN artifacts a ON a.id=p.artifact_id
                    WHERE p.artifact_id=$1 AND p.owner_id=$2 AND p.version=$3 AND p.grants ? $4
                    AND a.visibility='private' AND a.app_install_scope='private')")
                    .bind(&id).bind(&user.id).bind(version).bind(permission).fetch_one(&mut *tx).await?;
                if !granted {
                    return Err(denied());
                }
                let used=sqlx::query_scalar::<_,i64>("SELECT count(*) FROM app_agent_receipts r JOIN app_agent_sessions s ON s.id=r.session_id WHERE s.artifact_id=$1 AND s.viewer=$2 AND r.operation!='device' AND r.created_at>now()-interval '24 hours'")
                    .bind(&id).bind(&user.id).fetch_one(&mut *tx).await?;
                if used >= i64::from(limit) {
                    return Err(ArtifactError::coded(
                        StatusCode::TOO_MANY_REQUESTS,
                        "run_limit",
                        "Daily app run limit reached.",
                    ));
                }
            } else if !matches!(
                target.as_str(),
                "camera"
                    | "microphone"
                    | "screen"
                    | "files"
                    | "Location"
                    | "Bluetooth"
                    | "NFC"
                    | "Motion"
            ) {
                return Err(invalid());
            }
            ticket=sqlx::query_scalar::<_,i64>("INSERT INTO app_agent_receipts(session_id,request_key,operation,target,state) VALUES($1,$2,$3,$4,$5) ON CONFLICT DO NOTHING RETURNING seq")
              .bind(&sid).bind(&key).bind(op).bind(target).bind(if device{"shared"}else{"reserved"}).fetch_optional(&mut *tx).await?;
            if ticket.is_none() {
                return Err(ArtifactError::coded(
                    StatusCode::CONFLICT,
                    "duplicate_request",
                    "Check activity before retrying.",
                ));
            }
        }
    }
    if matches!(
        c.op.as_str(),
        "configure" | "session.setMode" | "session.stop" | "session.resume"
    ) {
        sqlx::query("UPDATE app_agent_sessions SET mode=$2,stopped=$3,daily_limit=$4 WHERE id=$1")
            .bind(&sid)
            .bind(&mode)
            .bind(stopped)
            .bind(limit)
            .execute(&mut *tx)
            .await?;
    }
    let activity:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('seq',seq,'operation',operation,'target',target,'state',state,'at',created_at) FROM app_agent_receipts WHERE session_id=$1 ORDER BY seq DESC LIMIT 30")
        .bind(&sid).fetch_all(&mut *tx).await?;
    tx.commit().await?;
    Ok(Json(
        json!({"session_id":sid,"version":version,"mode":mode,"stopped":stopped,"limit":limit,"tier":tier,"ticket":ticket,"activity":activity,"context":context}),
    ))
}
#[cfg(test)]
mod tests {
    #[test]
    fn stopped_and_watch_cannot_execute() {
        for op in [
            "context.follow",
            "computer.run",
            "tasks.schedule",
            "tasks.retry",
        ] {
            assert!(!super::allowed(op, "watch", false, true));
            assert!(!super::allowed(op, "auto", true, true));
            assert!(!super::allowed(op, "ask", false, false));
            assert!(super::allowed(op, "ask", false, true));
        }
        assert!(!super::allowed("shell", "auto", false, true));
    }
}
